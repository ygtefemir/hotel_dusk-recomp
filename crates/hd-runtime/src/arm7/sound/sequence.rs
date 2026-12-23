//! Reads the music: players with up to 16 tracks each, which start notes in
//! the 16 channels. Source: GBATEK, "DS Sound Files - SSEQ" and "SBNK", and
//! the ARM7 program from 0x02388b08 on.
//!
//! Only what the sequences of this game contain is there; anything else is
//! reported.

use super::channel::{Channel, Envelope, Note, Shape, decibels};
use super::mixer::{Source, Voice, Wave};
use crate::Memory;
use std::ops::RangeInclusive;

/// A player reads one tick when this much tempo has come together.
const TICK : u32 = 240;
const NEW_TEMPO : u16 = 120;
const NEW_PRIORITY : u8 = 64;

/// Which channel gets a note, if several are equally good (0x023900e0).
const CHANNEL_ORDER : [usize; 16] = [4, 5, 6, 7, 2, 0, 3, 1, 8, 9, 10, 11, 14, 12, 15, 13];
/// The channels that can make noise.
const NOISE_CHANNELS : RangeInclusive<usize> = 14..=15;

/// A track that reads this many events without a pause is broken.
const MAX_EVENTS : usize = 10_000;

/// The variables of the players in the area shared with the game, and of all
/// players together.
const VARIABLES : u32 = 0x20;
const PLAYER_SIZE : u32 = 0x24;
const COMMON_VARIABLES : u32 = 0x260;

/// Where the track numbers of the players are in the copy of the driver's
/// memory that the game can ask for.
const TRACK_NUMBERS : u32 = 0x548;

#[derive(Default)]
struct Player {
    active : bool,
    /// Prepared players wait for this.
    started : bool,
    paused : bool,
    priority : u8,
    volume : u8,
    fade : i16,
    tempo : u16,
    /// 256 is the normal speed.
    speed : u16,
    collected : u32,
    bank : u32,
    /// Numbers of its tracks in the list of all tracks.
    tracks : [Option<usize>; 16],
}

#[derive(Clone, Default)]
struct Track {
    used : bool,
    /// Addresses in the sequence are relative to this.
    base : u32,
    at : u32,
    returns : Vec<u32>,
    /// Ticks until the next event.
    wait : i32,
    /// A note without a length has to end before the next event.
    wait_for_notes : bool,
    /// Events after a note wait until it is over.
    one_by_one : bool,
    /// Result of the last comparison.
    condition : bool,
    program : u32,
    priority : u8,
    volume : u8,
    expression : u8,
    pan : i8,
    bend : i8,
    /// In keys.
    bend_range : u8,
    transpose : i8,
    vibrato : u8,
    /// Set by the game itself, in 64ths of a key.
    extra_pitch : i16,
}

impl Track {
    fn new() -> Track {
        Track {
            used : true,
            one_by_one : true,
            condition : true,
            priority : NEW_PRIORITY,
            volume : 127,
            expression : 127,
            bend_range : 2,
            ..Track::default()
        }
    }
}

/// How the argument of an event is stored.
#[derive(Clone, Copy)]
enum Argument {
    Byte,
    Half,
    /// 7 bits per byte, the highest first; bit 7 means that more follow.
    Variable,
}

pub struct Sequencer {
    players : [Player; 16],
    tracks : [Track; 32],
    pub channels : [Channel; 16],
    random : u32,
    /// The area shared with the game, once it is known.
    pub shared : Option<u32>,
    /// Things that are not there yet.
    pub missing : Vec<String>,
}

impl Default for Sequencer {
    fn default() -> Sequencer {
        Sequencer {
            players : Default::default(),
            tracks : Default::default(),
            channels : Default::default(),
            random : 0x1234_5678,
            shared : None,
            missing : Vec::new(),
        }
    }
}

impl Sequencer {
    /// Command 2: sets up a player for the sequence at `base + offset`.
    pub fn prepare(&mut self, mem : &mut Memory, player : usize, base : u32, offset : u32, bank : u32) {
        self.stop(player);
        self.players[player] = Player {
            priority : NEW_PRIORITY,
            volume : 127,
            tempo : NEW_TEMPO,
            speed : 256,
            collected : TICK,
            bank,
            ..Player::default()
        };
        if self.shared.is_some() {
            (0..16).for_each(|n| self.write_variable(mem, player, n, -1));
        }
        let Some(first) = self.add_track(player, 0) else { return };
        (self.tracks[first].base, self.tracks[first].at) = (base, base + offset);
        // More tracks have to be announced at the beginning
        if mem.read8(base + offset) == 0xFE {
            self.tracks[first].at += 1;
            let tracks = self.argument(mem, first, Argument::Half);
            for n in (1..16).filter(|n| tracks >> n & 1 == 1) {
                self.add_track(player, n);
            }
        }
        self.players[player].active = true;
    }

    fn add_track(&mut self, player : usize, n : usize) -> Option<usize> {
        let free = self.tracks.iter().position(|track| !track.used)?;
        self.tracks[free] = Track::new();
        self.players[player].tracks[n] = Some(free);
        Some(free)
    }

    /// Command 3.
    pub fn start(&mut self, player : usize) {
        self.players[player].started = true;
    }

    /// Command 4, 0x0238a358. The music stops where it is, or goes on from
    /// there. Its notes do not wait: they end at once and do not come back.
    pub fn pause(&mut self, player : usize, paused : bool) {
        self.players[player].paused = paused;
        for track in self.players[player].tracks.into_iter().flatten().filter(|_| paused) {
            self.notes(track).for_each(|channel| channel.cut());
            self.release_notes(player, track);
        }
    }

    /// Command 1. The notes fade out.
    pub fn stop(&mut self, player : usize) {
        if self.players[player].active {
            (0..16).for_each(|n| self.end_track(player, n));
            self.players[player].active = false;
        }
    }

    fn end_track(&mut self, player : usize, n : usize) {
        if let Some(track) = self.players[player].tracks[n].take() {
            self.release_notes(player, track);
            self.tracks[track].used = false;
        }
    }

    fn release_notes(&mut self, player : usize, track : usize) {
        let shape = self.shape(player, track);
        for channel in self.notes(track) {
            channel.follow(shape);
            channel.release();
            channel.track = None;
        }
    }

    /// The channels with notes of a track.
    fn notes(&mut self, track : usize) -> impl Iterator<Item = &mut Channel> {
        self.channels.iter_mut().filter(move |channel| channel.track == Some(track))
    }

    /// Command 6 writes into the player like into memory. False if this
    /// setting is not known.
    pub fn set_player(&mut self, player : usize, offset : u32, value : u32, size : u32) -> bool {
        let player = &mut self.players[player];
        match (offset, size) {
            (4, 1) => player.priority = value as u8,
            (5, 1) => player.volume = value as u8,
            (6, 2) => player.fade = value as i16,
            (0x1A, 2) => player.speed = value as u16,
            _ => return false,
        }
        true
    }

    /// Command 7 does the same with the tracks in `mask`.
    pub fn set_tracks(&mut self, player : usize, mask : u32, offset : u32, value : u32, size : u32) -> bool {
        if (offset, size) != (0xC, 2) {
            return false;
        }
        for (n, track) in self.players[player].tracks.iter().enumerate() {
            if let Some(track) = track && mask >> n & 1 != 0 {
                self.tracks[*track].extra_pitch = value as i16;
            }
        }
        true
    }

    /// Command 0x21 copies the whole memory of the driver to the game. This
    /// game only looks up which tracks a player has (0x020c6fec).
    pub fn show_tracks(&self, mem : &mut Memory, to : u32) {
        for (player, state) in (0..).zip(&self.players) {
            for (n, track) in (0..).zip(&state.tracks) {
                let number = track.map_or(0xFF, |track| track as u32);
                mem.write8(to + TRACK_NUMBERS + player * PLAYER_SIZE + n, number as u8);
            }
        }
    }

    /// Commands 0x1E to 0x20: the game is about to use this memory for
    /// something else, so whatever still reads there has to stop.
    pub fn forget_sequences(&mut self, area : RangeInclusive<u32>) {
        for player in 0..16 {
            let tracks = self.players[player].tracks;
            if tracks.iter().flatten().any(|track| area.contains(&self.tracks[*track].at)) {
                self.stop(player);
            }
        }
    }

    pub fn forget_banks(&mut self, area : RangeInclusive<u32>) {
        for player in 0..16 {
            if area.contains(&self.players[player].bank) {
                self.stop(player);
            }
        }
    }

    pub fn forget_waves(&mut self, voices : &mut [Voice; 16], area : RangeInclusive<u32>) {
        for (channel, voice) in self.channels.iter().zip(voices) {
            if channel.wave().is_some_and(|wave| area.contains(&wave)) {
                voice.stop();
            }
        }
    }

    /// One step of all players and channels, 192 times a second. Without
    /// `moves` only changed settings take effect.
    pub fn step(&mut self, mem : &mut Memory, voices : &[Voice; 16], moves : bool) {
        for player in 0..16 {
            if !(self.players[player].active && self.players[player].started) {
                continue;
            }
            if moves && !self.players[player].paused {
                self.move_player(mem, player);
            }
            for track in self.players[player].tracks.into_iter().flatten() {
                let shape = self.shape(player, track);
                for channel in self.notes(track) {
                    channel.follow(shape);
                    if channel.ticks_left == Some(0) {
                        channel.release();
                    }
                }
            }
        }
        for (channel, voice) in self.channels.iter_mut().zip(voices) {
            channel.step(voice, moves);
        }
        self.show_state(mem, voices);
        self.random();
    }

    fn move_player(&mut self, mem : &mut Memory, player : usize) {
        let ticks = self.players[player].collected / TICK;
        self.players[player].collected %= TICK;
        let mut done = 0;
        while done < ticks {
            if !self.tick(mem, player) {
                self.stop(player);
                break;
            }
            done += 1;
        }
        if let Some(shared) = self.shared {
            let count = shared + 0x40 + player as u32 * PLAYER_SIZE;
            let before = mem.read32(count);
            mem.write32(count, before.wrapping_add(done));
        }
        let player = &mut self.players[player];
        player.collected += (player.tempo as u32 * player.speed as u32) >> 8;
    }

    /// False if there is no track left.
    fn tick(&mut self, mem : &mut Memory, player : usize) -> bool {
        let mut goes_on = false;
        for n in 0..16 {
            // A track without an address was announced but not opened yet
            let track = self.players[player].tracks[n].filter(|track| self.tracks[*track].at != 0);
            if let Some(track) = track {
                match self.read_track(mem, player, track) {
                    true => goes_on = true,
                    false => self.end_track(player, n),
                }
            }
        }
        goes_on
    }

    /// Reads the events that are due. False at the end of the track.
    fn read_track(&mut self, mem : &mut Memory, player : usize, track : usize) -> bool {
        let mut sounding = false;
        for channel in self.notes(track) {
            channel.ticks_left = channel.ticks_left.map(|ticks| ticks.saturating_sub(1));
            sounding = true;
        }
        let state = &mut self.tracks[track];
        state.wait_for_notes &= sounding;
        if state.wait_for_notes {
            return true;
        }
        state.wait -= (state.wait > 0) as i32;
        for _ in 0..MAX_EVENTS {
            if self.tracks[track].wait != 0 || self.tracks[track].wait_for_notes {
                return true;
            }
            if !self.event(mem, player, track) {
                return false;
            }
        }
        panic!("{:#010x}: ses dizisi hiç beklemeden dönüyor", self.tracks[track].at);
    }

    fn byte(&mut self, mem : &mut Memory, track : usize) -> u8 {
        self.tracks[track].at += 1;
        mem.read8(self.tracks[track].at - 1)
    }

    fn argument(&mut self, mem : &mut Memory, track : usize, kind : Argument) -> i32 {
        match kind {
            Argument::Byte => self.byte(mem, track) as i32,
            Argument::Half => u16::from_le_bytes([(); 2].map(|_| self.byte(mem, track))) as i32,
            Argument::Variable => {
                let mut value = 0;
                loop {
                    let byte = self.byte(mem, track) as i32;
                    value = value << 7 | byte & 0x7F;
                    if byte & 0x80 == 0 {
                        return value;
                    }
                }
            }
        }
    }

    /// An address in the sequence, 3 bytes.
    fn address(&mut self, mem : &mut Memory, track : usize) -> u32 {
        let low = self.argument(mem, track, Argument::Half) as u32;
        self.tracks[track].base + (low | (self.byte(mem, track) as u32) << 16)
    }

    /// Reads one event. False if it ends the track.
    fn event(&mut self, mem : &mut Memory, player : usize, track : usize) -> bool {
        let mut code = self.byte(mem, track);
        // A2 makes the event depend on the last comparison
        let mut happens = true;
        if code == 0xA2 {
            code = self.byte(mem, track);
            happens = self.tracks[track].condition;
        }
        // A1 takes its last argument from a variable
        let from_variable = code == 0xA1;
        if from_variable {
            code = self.byte(mem, track);
        }
        let velocity = if code < 0x80 { self.byte(mem, track) } else { 0 };
        let number = if code & 0xF0 == 0xB0 { self.byte(mem, track) } else { 0 };
        let kind = match code {
            0..=0x81 => Some(Argument::Variable),
            0xB0..=0xBF | 0xE0..=0xEF => Some(Argument::Half),
            0xC0..=0xDF => Some(Argument::Byte),
            _ => None,
        };
        let value = match kind {
            Some(_) if from_variable => {
                let n = self.byte(mem, track);
                self.read_variable(mem, player, n)
            }
            Some(kind) => self.argument(mem, track, kind),
            None => 0,
        };
        if matches!(code, 0x93..=0x95) {
            let opened = if code == 0x93 { self.byte(mem, track) } else { 0 };
            let address = self.address(mem, track);
            if happens {
                self.go(player, track, code, opened, address);
            }
            return true;
        }
        if !happens {
            return true;
        }
        if code < 0x80 {
            self.note(mem, player, track, code, velocity, value);
            return true;
        }
        let state = &mut self.tracks[track];
        match code {
            0x80 => state.wait = value,
            0x81 => state.program = value as u32,
            0xB0 => self.write_variable(mem, player, number, value as i16),
            0xB6 => {
                let (limit, sign) = ((value as i16).unsigned_abs() as i32, (value as i16).signum() as i32);
                let random = (self.random() as i32 * (limit + 1)) >> 16;
                self.write_variable(mem, player, number, (random * sign) as i16);
            }
            0xB8 => {
                let equal = self.read_variable(mem, player, number) == value as i16 as i32;
                self.tracks[track].condition = equal;
            }
            0xC0 => state.pan = (value - 64) as i8,
            0xC1 => state.volume = value as u8,
            0xC3 => state.transpose = value as i8,
            0xC4 => state.bend = value as i8,
            0xC5 => state.bend_range = value as u8,
            0xC6 => state.priority = value as u8,
            0xC7 => state.one_by_one = value & 1 == 1,
            0xCA => state.vibrato = value as u8,
            0xD5 => state.expression = value as u8,
            0xE1 => self.players[player].tempo = value as u16,
            0xFD => {
                if let Some(address) = state.returns.pop() {
                    state.at = address;
                }
            }
            0xFF => return false,
            _ => {
                self.missing.push(format!("ses dizisi olayı {code:#04x}"));
                // Without a known length nothing after it can be read
                return kind.is_some();
            }
        }
        true
    }

    /// The events that lead somewhere else: 93 opens a track there, 94 jumps
    /// and 95 calls.
    fn go(&mut self, player : usize, track : usize, code : u8, opened : u8, address : u32) {
        let base = self.tracks[track].base;
        match code {
            0x93 => {
                let other = self.players[player].tracks.get(opened as usize).copied().flatten();
                if let Some(other) = other.filter(|other| *other != track) {
                    self.release_notes(player, other);
                    (self.tracks[other].base, self.tracks[other].at) = (base, address);
                }
            }
            0x94 => self.tracks[track].at = address,
            // Three levels are all there is
            _ if self.tracks[track].returns.len() == 3 => {}
            _ => {
                let back = std::mem::replace(&mut self.tracks[track].at, address);
                self.tracks[track].returns.push(back);
            }
        }
    }

    fn note(&mut self, mem : &mut Memory, player : usize, track : usize, code : u8, velocity : u8, length : i32) {
        let key = (code as i32 + self.tracks[track].transpose as i32).clamp(0, 127) as u8;
        let note = self.instrument(mem, self.players[player].bank, self.tracks[track].program, key);
        if let Some(note) = note {
            // An instrument without a release sounds to the end of its wave
            let length = note.length.and(u32::try_from(length).ok().filter(|ticks| *ticks > 0));
            let priority = self.players[player].priority.saturating_add(self.tracks[track].priority);
            if let Some(channel) = self.free_channel(note.source, priority) {
                self.channels[channel].play(Note { key, velocity, length, ..note }, track, priority);
            }
        }
        let state = &mut self.tracks[track];
        if state.one_by_one {
            state.wait = length;
            state.wait_for_notes = length == 0;
        }
    }

    /// The channel with the least important note, among those the quietest.
    fn free_channel(&self, source : Source, priority : u8) -> Option<usize> {
        let noise = matches!(source, Source::Noise);
        let fits = CHANNEL_ORDER.into_iter().filter(|n| !noise || NOISE_CHANNELS.contains(n));
        let best = fits.min_by_key(|n| (self.channels[*n].priority, self.channels[*n].volume()))?;
        (self.channels[best].priority <= priority).then_some(best)
    }

    /// Looks up what `program` of the bank plays for `key`: 0x0238a884.
    fn instrument(&mut self, mem : &mut Memory, bank : u32, program : u32, key : u8) -> Option<Note> {
        if program >= mem.read32(bank + 0x38) {
            return None;
        }
        let record = mem.read32(bank + 0x3C + program * 4);
        let at = bank + (record >> 8);
        let (kind, at) = match record as u8 {
            0 => return None,
            // A range of keys, each with an instrument of its own
            16 => {
                let (low, high) = (mem.read8(at), mem.read8(at + 1));
                (low..=high).contains(&key).then(|| at + 2 + (key - low) as u32 * 12)
            }
            // Up to 8 areas, given by their last keys
            17 => (0..8).find(|n| key <= mem.read8(at + n)).map(|n| at + 8 + n * 12),
            // A single instrument has its kind in the record
            _ => Some(at - 2),
        }
        .map(|at| (if record as u8 >= 16 { mem.read8(at) } else { record as u8 }, at + 2))?;
        let [wave, wave_high, archive, archive_high, root, attack, decay, sustain, release, pan] =
            std::array::from_fn(|n| mem.read8(at + n as u32));
        let [wave, archive] = [[wave, wave_high], [archive, archive_high]].map(u16::from_le_bytes);
        let source = match kind {
            1 => Source::Wave(find_wave(mem, bank, archive as u32, wave as u32)?),
            3 => Source::Noise,
            _ => {
                self.missing.push(format!("çalgı türü {kind}"));
                return None;
            }
        };
        let endless = release == 0xFF;
        let envelope = Envelope { attack, decay, sustain, release : if endless { 0 } else { release } };
        let length = (!endless).then_some(0);
        Some(Note { key, velocity : 0, root, pan : (pan as i32 - 64) as i8, length, envelope, source })
    }

    /// What the player and the track add to their notes, 0x023897a4.
    fn shape(&self, player : usize, track : usize) -> Shape {
        let (player, track) = (&self.players[player], &self.tracks[track]);
        let volume = [player.volume, track.volume, track.expression].map(decibels).iter().sum::<i32>();
        Shape {
            volume : volume.max(i16::MIN as i32) as i16,
            fade : player.fade,
            pitch : (track.extra_pitch as i32 + ((track.bend as i32 * track.bend_range as i32 * 64) >> 7)) as i16,
            pan : track.pan,
            vibrato : track.vibrato,
        }
    }

    /// 0x02387618.
    fn random(&mut self) -> u16 {
        self.random = self.random.wrapping_mul(0x19_660D).wrapping_add(0x3C6E_F35F);
        (self.random >> 16) as u16
    }

    fn variable(&self, player : usize, n : u8) -> Option<u32> {
        let own = VARIABLES + player as u32 * PLAYER_SIZE;
        let place = if n < 16 { own + n as u32 * 2 } else { COMMON_VARIABLES + (n as u32 - 16) * 2 };
        Some(self.shared? + place)
    }

    fn read_variable(&self, mem : &mut Memory, player : usize, n : u8) -> i32 {
        self.variable(player, n).map_or(0, |at| mem.read16(at) as i16 as i32)
    }

    fn write_variable(&self, mem : &mut Memory, player : usize, n : u8, value : i16) {
        if let Some(at) = self.variable(player, n) {
            mem.write16(at, value as u16);
        }
    }

    /// Tells the game which players are busy and which voices play.
    fn show_state(&self, mem : &mut Memory, voices : &[Voice; 16]) {
        let Some(shared) = self.shared else { return };
        let bits = |busy : [bool; 16]| busy.iter().rev().fold(0, |bits, busy| bits << 1 | *busy as u32);
        mem.write32(shared + 4, bits(std::array::from_fn(|n| self.players[n].active)));
        mem.write16(shared + 8, bits(std::array::from_fn(|n| voices[n].playing())) as u16);
    }
}

/// Wave number `n` in one of the four archives of the bank.
fn find_wave(mem : &mut Memory, bank : u32, archive : u32, n : u32) -> Option<Wave> {
    let archive = mem.read32(bank + 0x18 + archive * 8);
    if archive == 0 || n >= mem.read32(archive + 0x38) {
        return None;
    }
    let at = match mem.read32(archive + 0x3C + n * 4) {
        0 => return None,
        offset @ 1..0x0200_0000 => archive + offset,
        address => address,
    };
    // Format 2 is ADPCM, there are no others in this game
    let [format, looped] = [0, 1].map(|n| mem.read8(at + n));
    assert_eq!(format, 2, "{at:#010x}: ses örneğinin biçimi henüz yok");
    Some(Wave {
        looped : looped != 0,
        period : mem.read16(at + 4),
        loop_start : mem.read16(at + 6) as u32,
        loop_length : mem.read32(at + 8),
        data : at + 12,
    })
}
