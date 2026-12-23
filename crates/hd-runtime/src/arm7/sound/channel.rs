//! One note while it sounds: how loud and how high it is at every step. Does
//! what the function at 0x0238849c of the ARM7 program does.

use super::mixer::{Setting, Source, Voice};
use crate::Memory;

/// Loudness is counted in tenths of a decibel. A note this quiet is over.
const SILENCE : i32 = -723;
/// The loudness of a note has 7 more bits while it rises and falls.
const FINE : i32 = 128;
/// Steps between two keys. An octave has 768.
const STEPS_PER_KEY : i32 = 64;
const STEPS_PER_OCTAVE : i32 = 12 * STEPS_PER_KEY;

/// What remains of the loudness in every step, for the highest attack rates
/// from 127 down. All others remain at 255 minus the rate. From the table at
/// 0x023900f0 of the ARM7 program.
const FAST_ATTACKS : [u8; 19] = [0, 1, 5, 14, 26, 38, 51, 63, 73, 84, 92, 100, 109, 116, 123, 127, 132, 137, 143];

/// Noise has no original pitch; 440 Hz times 8 at key 60.
const NOISE_PERIOD : u16 = 0x1F46;

#[derive(Clone, Copy, Default, PartialEq)]
enum Stage {
    #[default]
    Attack,
    Decay,
    Sustain,
    Release,
}

/// How a note rises and falls.
#[derive(Clone, Copy, Default)]
pub struct Envelope {
    pub attack : u8,
    pub decay : u8,
    pub sustain : u8,
    pub release : u8,
}

/// What the track of a note adds to it.
#[derive(Clone, Copy, Default)]
pub struct Shape {
    pub volume : i16,
    pub fade : i16,
    pub pitch : i16,
    pub pan : i8,
    /// How far the pitch swings up and down.
    pub vibrato : u8,
}

/// Everything about a note that does not change while it sounds.
#[derive(Clone, Copy)]
pub struct Note {
    pub key : u8,
    pub velocity : u8,
    /// The key at which the wave has its original pitch.
    pub root : u8,
    /// -64 to 63.
    pub pan : i8,
    /// Ticks until the note is released, None for never.
    pub length : Option<u32>,
    pub envelope : Envelope,
    pub source : Source,
}

#[derive(Default)]
pub struct Channel {
    note : Option<Note>,
    /// The track that controls the note.
    pub track : Option<usize>,
    pub priority : u8,
    pub ticks_left : Option<u32>,
    pub shape : Shape,
    stage : Stage,
    loudness : i32,
    /// Where the vibrato is, 0x8000 is once around.
    swing : i32,
    setting : Setting,
    /// What the voice has to do at the beginning of the next step.
    start : bool,
    stop : bool,
}

impl Channel {
    /// For the choice of the channel to give up.
    pub fn volume(&self) -> u32 {
        ((self.setting.volume as u32) << 4) >> self.setting.shift
    }

    pub fn play(&mut self, note : Note, track : usize, priority : u8) {
        *self = Channel {
            note : Some(note),
            track : Some(track),
            priority,
            ticks_left : note.length,
            loudness : SILENCE * FINE,
            // Counts as loud until the first step, so that the next note does not
            // take the channel away at once
            setting : Setting { volume : 127, ..Setting::default() },
            start : true,
            stop : true,
            ..Channel::default()
        };
    }

    /// The note fades out from now on, and gives way to any other.
    pub fn release(&mut self) {
        self.stage = Stage::Release;
        self.priority = 1;
    }

    /// Makes the release as short as possible.
    pub fn cut(&mut self) {
        self.note.iter_mut().for_each(|note| note.envelope.release = 127);
    }

    /// Changes what the track adds. A released note only follows the fader.
    pub fn follow(&mut self, shape : Shape) {
        self.shape = match self.stage {
            Stage::Release => Shape { fade : shape.fade, ..self.shape },
            _ => shape,
        };
    }

    /// The wave at `data`, if this is what sounds.
    pub fn wave(&self) -> Option<u32> {
        match self.note?.source {
            Source::Wave(wave) => Some(wave.data),
            Source::Noise => None,
        }
    }

    /// Passes the results of the last step on to the voice.
    pub fn update_voice(&mut self, mem : &mut Memory, voice : &mut Voice) {
        if std::mem::take(&mut self.stop) {
            voice.stop();
        }
        let Some(note) = self.note else { return };
        if std::mem::take(&mut self.start) {
            voice.start(mem, note.source, self.setting);
        } else {
            voice.setting = self.setting;
        }
    }

    /// Calculates how the note sounds now. With `moves` time goes on.
    pub fn step(&mut self, voice : &Voice, moves : bool) {
        let Some(note) = self.note else { return };
        if !self.start && !voice.playing() {
            return self.end();
        }
        let shape = self.shape;
        let mut volume = decibels(note.velocity) + self.envelope(note.envelope, moves);
        volume += shape.volume as i32 + shape.fade as i32;
        if self.stage == Stage::Release && volume <= SILENCE {
            self.stop = true;
            return self.end();
        }
        let pitch = (note.key as i32 - note.root as i32) * STEPS_PER_KEY + shape.pitch as i32 + self.vibrato(moves);
        let original = match note.source {
            Source::Wave(wave) => wave.period,
            Source::Noise => NOISE_PERIOD,
        };
        let (volume, shift) = hardware_volume(volume);
        let pan = (note.pan as i32 + shape.pan as i32 + 64).clamp(0, 127) as u8;
        self.setting = Setting { volume, shift, pan, period : period(original, pitch) };
    }

    fn end(&mut self) {
        *self = Channel { stop : self.stop, ..Channel::default() };
    }

    fn envelope(&mut self, envelope : Envelope, moves : bool) -> i32 {
        if moves {
            match self.stage {
                Stage::Attack => {
                    self.loudness = -((-self.loudness * remaining(envelope.attack)) >> 8);
                    if self.loudness == 0 {
                        self.stage = Stage::Decay;
                    }
                }
                Stage::Decay => {
                    let sustain = decibels(envelope.sustain) * FINE;
                    self.loudness -= fall(envelope.decay);
                    if self.loudness <= sustain {
                        (self.loudness, self.stage) = (sustain, Stage::Sustain);
                    }
                }
                Stage::Sustain => {}
                Stage::Release => self.loudness -= fall(envelope.release),
            }
        }
        self.loudness >> 7
    }

    fn vibrato(&mut self, moves : bool) -> i32 {
        let angle = (self.swing >> 8) as f64 / 128.0 * std::f64::consts::TAU;
        let pitch = ((127.0 * angle.sin()).round() as i32 * self.shape.vibrato as i32 * 64) >> 14;
        if moves {
            self.swing = (self.swing + 0x400) % 0x8000;
        }
        pitch
    }
}

/// How loud a setting of 0 to 127 is. The ARM7 program has a table for this
/// (0x0238ffdc) that has exactly these values.
pub fn decibels(setting : u8) -> i32 {
    match setting {
        0 => i16::MIN as i32,
        _ => ((400.0 * (setting as f64 / 127.0).log10()).round() as i32).max(SILENCE + 1),
    }
}

/// 0x023882e8.
fn remaining(attack : u8) -> i32 {
    match FAST_ATTACKS.get(127_usize.wrapping_sub(attack as usize)) {
        Some(part) => *part as i32,
        None => 255 - attack as i32,
    }
}

/// How much quieter a note gets in every step, 0x02387d54.
fn fall(rate : u8) -> i32 {
    match rate {
        127.. => 0xFFFF,
        126 => 0x3C00,
        50.. => 0x1E00 / (126 - rate as i32),
        _ => rate as i32 * 2 + 1,
    }
}

/// Volume and divider for a loudness, 0x023876b8. The console has a table for
/// this in its BIOS (GBATEK, "GetVolumeTable"), which was not available; this
/// formula is a guess and may be off by one in places.
fn hardware_volume(loudness : i32) -> (u8, u8) {
    let loudness = loudness.clamp(SILENCE, 0);
    let shift = match loudness {
        SILENCE..-240 => 4,
        -240..-120 => 2,
        -120..-60 => 1,
        _ => 0,
    };
    let volume = 127.0 * 10_f64.powf(loudness as f64 / 200.0) * (1 << shift) as f64;
    (volume.round().min(127.0) as u8, shift)
}

/// Clocks per sample for a wave that has `original` clocks and is moved by
/// `pitch` steps, 0x0238773c. The table for the part within an octave is in
/// the BIOS too; the formula gives its known last entry, 0xFF8A.
fn period(original : u16, pitch : i32) -> u16 {
    let octave = (-pitch).div_euclid(STEPS_PER_OCTAVE);
    let within = (-pitch).rem_euclid(STEPS_PER_OCTAVE);
    let factor = (65536.0 * 2_f64.powf(within as f64 / STEPS_PER_OCTAVE as f64)).round() as u64;
    let Ok(shift) = u32::try_from(16 - octave) else { return u16::MAX };
    (factor * original as u64).checked_shr(shift).unwrap_or(0).clamp(0x10, 0xFFFF) as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Values read from the table of the ARM7 program.
    #[test]
    fn decibels_match_the_program() {
        assert_eq!([0, 1, 2, 3, 64, 126, 127].map(decibels), [-32768, -722, -721, -651, -119, -1, 0]);
    }

    /// One octave up halves the period, one down doubles it; the ends of the
    /// range hold.
    #[test]
    fn period_follows_the_pitch() {
        assert_eq!([0, 768, -768, 64].map(|pitch| period(1000, pitch)), [1000, 500, 2000, 943]);
        assert_eq!([20000, -20000].map(|pitch| period(1000, pitch)), [0x10, 0xFFFF]);
    }

    /// Every divider goes on where the one before ended.
    #[test]
    fn volume_has_no_gaps() {
        let real = |loudness| {
            let (volume, shift) = hardware_volume(loudness);
            volume as f64 / (1 << shift) as f64
        };
        assert_eq!((hardware_volume(0), hardware_volume(-1000)), ((127, 0), (0, 4)));
        for loudness in -722..0 {
            let step = real(loudness + 1) - real(loudness);
            assert!((0.0..=2.0).contains(&step), "{loudness}: {step}");
        }
    }

    fn note(envelope : Envelope) -> Note {
        Note { key : 60, velocity : 127, root : 60, pan : 0, length : Some(4), envelope, source : Source::Noise }
    }

    /// Up at once, slowly down to the sustain level, and after the release to
    /// the end, where the voice is stopped.
    #[test]
    fn note_rises_and_falls() {
        let mut mem = Memory::default();
        let (mut channel, mut voice) = (Channel::default(), Voice::default());
        channel.play(note(Envelope { attack : 127, decay : 100, sustain : 100, release : 120 }), 0, 64);
        let mut volumes = Vec::new();
        for _ in 0..60 {
            channel.step(&voice, true);
            channel.update_voice(&mut mem, &mut voice);
            volumes.push(voice.setting.volume >> voice.setting.shift);
        }
        assert!(volumes.is_sorted_by(|a, b| a >= b));
        assert_eq!((volumes[0], volumes[59]), (127, hardware_volume(decibels(100)).0));
        channel.release();
        let steps = (0..).find(|_| {
            channel.step(&voice, true);
            channel.update_voice(&mut mem, &mut voice);
            channel.note.is_none()
        });
        assert!(steps < Some(100) && !voice.playing());
    }
}
