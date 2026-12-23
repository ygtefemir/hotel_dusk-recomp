//! Plays the sound the game asks for: takes its commands, reads the music and
//! mixes the voices.
//!
//! The ARM7 program does this in a thread that a timer wakes up 192 times a
//! second (0x02387870). Here the time of the game drives it, so that music
//! and pictures stay together and every run gives the same result.

mod channel;
mod mixer;
mod sequence;

use crate::Memory;
use crate::timers::CLOCKS_PER_LINE;
use mixer::{Voice, mix};
use sequence::Sequencer;

pub const CHANNEL : u32 = 7;

/// The game has room for this many commands (0x020c6d6c).
const MAX_COMMANDS : usize = 256;

/// Bus clocks: a step of the music (2728 times 64, set at 0x02387990) and a
/// sample of the mixer.
const CLOCKS_PER_STEP : u32 = 2728 * 64;
const CLOCKS_PER_SAMPLE : u32 = 1024;

/// Samples per second, for a bus clock of 33.513982 MHz.
pub const SAMPLE_RATE : u32 = 32_728;

/// Gets the sound in pieces of about 5 ms, a left and a right level each.
pub type SoundOutput = Box<dyn FnMut(&[[i16; 2]]) + Send>;

#[derive(Default)]
pub struct Sound {
    sequencer : Sequencer,
    voices : [Voice; 16],
    /// Command lists of the game that were not read yet.
    lists : Vec<u32>,
    /// Clocks since the last step and the last sample.
    step_clocks : u32,
    sample_clocks : u32,
    samples : Vec<[i16; 2]>,
    pub output : Option<SoundOutput>,
}

impl Sound {
    /// A message of the game: the address of a list of commands, or 0 to have
    /// the lists read now instead of at the next step.
    pub fn receive(&mut self, mem : &mut Memory, message : u32) {
        match message {
            0 => self.step(mem, false),
            _ => self.lists.push(message),
        }
    }

    /// Lets the time of a screen line pass.
    pub fn next_line(&mut self, mem : &mut Memory) {
        self.step_clocks += CLOCKS_PER_LINE;
        if self.step_clocks >= CLOCKS_PER_STEP {
            self.step_clocks -= CLOCKS_PER_STEP;
            self.step(mem, true);
            if let Some(output) = &mut self.output {
                output(&self.samples);
            }
            self.samples.clear();
        }
        self.sample_clocks += CLOCKS_PER_LINE;
        while self.sample_clocks >= CLOCKS_PER_SAMPLE {
            self.sample_clocks -= CLOCKS_PER_SAMPLE;
            self.samples.push(mix(&mut self.voices, mem));
        }
    }

    /// Things the game wanted that are not there yet.
    pub fn missing(&mut self) -> Vec<String> {
        std::mem::take(&mut self.sequencer.missing)
    }

    /// The order is that of the ARM7 program: the voices get what the step
    /// before calculated.
    fn step(&mut self, mem : &mut Memory, moves : bool) {
        for (channel, voice) in self.sequencer.channels.iter_mut().zip(&mut self.voices) {
            channel.update_voice(mem, voice);
        }
        for list in std::mem::take(&mut self.lists) {
            self.run_commands(mem, list);
        }
        self.sequencer.step(mem, &self.voices, moves);
    }

    /// Runs a list of commands. Each is the address of the next one, its
    /// number and four arguments.
    fn run_commands(&mut self, mem : &mut Memory, first : u32) {
        let mut count = 0;
        let mut at = first;
        while at != 0 {
            assert!(count < MAX_COMMANDS, "{first:#010x}: ses komutlarının sonu gelmiyor");
            let [next, number, arguments @ ..] = [0, 4, 8, 12, 16, 20].map(|n| mem.read32(at + n));
            if !self.run_command(mem, number, arguments) {
                self.sequencer.missing.push(format!("ses komutu {number:#04x} {arguments:x?}"));
            }
            (at, count) = (next, count + 1);
        }
        // The game waits for this count to change before it uses the commands
        // of the list again (0x020c6c0c)
        if let Some(shared) = self.sequencer.shared {
            let done = mem.read32(shared);
            mem.write32(shared, done.wrapping_add(1));
        }
    }

    /// The table of all commands is at 0x0238b064. False if this one is not
    /// there yet.
    fn run_command(&mut self, mem : &mut Memory, number : u32, arguments : [u32; 4]) -> bool {
        let [a, b, c, d] = arguments;
        let player = a as usize;
        match number {
            0x01 => self.sequencer.stop(player),
            0x02 => self.sequencer.prepare(mem, player, b, c, d),
            0x03 => self.sequencer.start(player),
            0x04 => self.sequencer.pause(player, b != 0),
            0x06 => return self.sequencer.set_player(player, b, c, d),
            0x07 => return self.sequencer.set_tracks(player & 0xFF, b, c, d, a >> 24),
            // Stops voices, captures and alarms that the game started without
            // a player. It never does, so only the empty list comes, when the
            // console is closed.
            0x0D => return [a, b, c] == [0; 3],
            0x1D => self.sequencer.shared = Some(a),
            0x1E => self.sequencer.forget_sequences(a..=b),
            0x1F => self.sequencer.forget_banks(a..=b),
            0x20 => self.sequencer.forget_waves(&mut self.voices, a..=b),
            0x21 => self.sequencer.show_tracks(mem, a),
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST : u32 = 0x0200_1000;
    const SHARED : u32 = 0x0200_2000;
    const SEQUENCE : u32 = 0x0200_3000;
    const BANK : u32 = 0x0200_4000;
    const ARCHIVE : u32 = 0x0200_5000;

    /// Writes a list of commands to `LIST`.
    fn write_list(mem : &mut Memory, commands : &[[u32; 5]]) {
        for (n, command) in commands.iter().enumerate() {
            let at = LIST + n as u32 * 24;
            mem.write32(at, if n + 1 < commands.len() { at + 24 } else { 0 });
            (at + 4..).step_by(4).zip(command).for_each(|(at, value)| mem.write32(at, *value));
        }
    }

    /// Lets the time of `count` steps pass.
    fn steps(sound : &mut Sound, mem : &mut Memory, count : u32) {
        (0..(count * CLOCKS_PER_STEP).div_ceil(CLOCKS_PER_LINE)).for_each(|_| sound.next_line(mem));
    }

    /// A list waits for the next step and is then counted once, however many
    /// commands it has. The message 0 has it read at once.
    #[test]
    fn every_list_is_counted_once() {
        let (mut mem, mut sound) = (Memory::default(), Sound::default());
        write_list(&mut mem, &[[0x1D, SHARED, 0, 0, 0], [3, 1, 0, 0, 0]]);
        sound.receive(&mut mem, LIST);
        assert_eq!(mem.read32(SHARED), 0);
        steps(&mut sound, &mut mem, 1);
        assert_eq!(mem.read32(SHARED), 1);
        sound.receive(&mut mem, LIST);
        sound.receive(&mut mem, 0);
        assert_eq!(mem.read32(SHARED), 2);
        assert!(sound.missing().is_empty());
        write_list(&mut mem, &[[0x15, 7, 0, 0, 0]]);
        sound.receive(&mut mem, LIST);
        sound.receive(&mut mem, 0);
        assert_eq!(sound.missing(), ["ses komutu 0x15 [7, 0, 0, 0]"]);
    }

    /// A list that leads back to itself must not hang the program.
    #[test]
    #[should_panic(expected = "sonu gelmiyor")]
    fn endless_list_is_an_error() {
        let (mut mem, mut sound) = (Memory::default(), Sound::default());
        write_list(&mut mem, &[[3, 0, 0, 0, 0]]);
        mem.write32(LIST, LIST);
        sound.receive(&mut mem, LIST);
        sound.receive(&mut mem, 0);
    }

    /// Plays `events` in player 5 with one instrument, an endless square wave
    /// that falls silent at once when the note is released.
    fn play(events : &[u8]) -> (Memory, Sound) {
        let (mut mem, mut sound) = (Memory::default(), Sound::default());
        mem.load(SEQUENCE + 0x1C, events);
        mem.write32(BANK + 0x18, ARCHIVE);
        mem.write32(BANK + 0x38, 1);
        mem.write32(BANK + 0x3C, 0x40 << 8 | 1);
        mem.load(BANK + 0x40, &[0, 0, 0, 0, 60, 127, 127, 127, 127, 64]);
        mem.write32(ARCHIVE + 0x38, 1);
        mem.write32(ARCHIVE + 0x3C, 0x40);
        // ADPCM, looped; the loop has 4 words, 8000 up and down
        mem.load(ARCHIVE + 0x40, &[2, 1, 0, 0, 0, 2, 1, 0, 4, 0, 0, 0]);
        [0x0058_0000, 0x7777_7777, 0xFFFF_FFFF, 0x7777_7777, 0xFFFF_FFFF]
            .into_iter()
            .zip((ARCHIVE + 0x4C..).step_by(4))
            .for_each(|(word, at)| mem.write32(at, word));
        write_list(&mut mem, &[[0x1D, SHARED, 0, 0, 0], [2, 5, SEQUENCE, 0x1C, BANK], [3, 5, 0, 0, 0]]);
        sound.receive(&mut mem, LIST);
        (mem, sound)
    }

    /// The game sees the player as busy exactly as long as the sequence plays,
    /// its voice from one step later on, and there is sound during the note.
    #[test]
    fn sequence_plays_and_ends() {
        // Tempo 240 is one tick per step: a note of 20 ticks, then the end
        let (mut mem, mut sound) = play(&[0xE1, 240, 0, 60, 127, 20, 0xFF]);
        let heard = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let copy = heard.clone();
        sound.output = Some(Box::new(move |samples| copy.lock().unwrap().push(samples.iter().any(|s| *s != [0, 0]))));
        let mut busy = Vec::new();
        for _ in 0..40 {
            steps(&mut sound, &mut mem, 1);
            busy.push((mem.read32(SHARED + 4), mem.read16(SHARED + 8)));
        }
        assert_eq!(busy[1], (1 << 5, 1 << 4));
        assert_eq!(busy.iter().filter(|busy| busy.0 != 0).count(), 20);
        assert_eq!(busy[39], (0, 0));
        let heard = heard.lock().unwrap();
        assert!(!heard[0] && heard[5] && heard[18] && !heard[35]);
        assert!(sound.missing().is_empty());
    }

    /// Jumps repeat, calls return, and a second track plays along.
    #[test]
    fn events_lead_elsewhere() {
        let events = [
            0xFE, 3, 0, // tracks 0 and 1
            0x93, 1, 16, 0, 0, // track 1 begins at 16
            0x95, 24, 0, 0, // a rest in a subroutine
            0x94, 8, 0, 0, // again from the call on
            0xC7, 0, 60, 127, 0, 0x80, 127, 0xFF, // track 1: one long note
            0x80, 2, 0xFD,
        ];
        let (mut mem, mut sound) = play(&events);
        mem.write32(LIST + 24 + 12, SEQUENCE + 0x1C);
        mem.write32(LIST + 24 + 16, 0);
        steps(&mut sound, &mut mem, 200);
        assert_eq!((mem.read32(SHARED + 4), mem.read16(SHARED + 8)), (1 << 5, 1 << 4));
        steps(&mut sound, &mut mem, 100);
        assert_eq!((mem.read32(SHARED + 4), mem.read16(SHARED + 8)), (1 << 5, 0));
        assert!(sound.missing().is_empty());
    }

    /// Variables: set, compare, and an event that depends on the result.
    #[test]
    fn condition_skips_events() {
        for (value, busy) in [(7, 0), (8, 1 << 5)] {
            let events = [0xB0, 3, value, 0, 0xB8, 3, 7, 0, 0xA2, 0xFF, 0x80, 100, 0xFF];
            let (mut mem, mut sound) = play(&events);
            steps(&mut sound, &mut mem, 10);
            assert_eq!((mem.read32(SHARED + 4), mem.read16(SHARED + 0x20 + 5 * 0x24 + 6)), (busy, value as u16));
        }
    }

    /// The music makes room for the melody of a new item, and goes on where it
    /// was: the note of 20 ticks before the end is cut, the rest of the wait and
    /// the second note come after the break.
    #[test]
    fn music_can_pause() {
        let (mut mem, mut sound) = play(&[0xE1, 240, 0, 60, 127, 20, 62, 127, 20, 0xFF]);
        let state = |mem : &mut Memory| (mem.read32(SHARED + 4), mem.read16(SHARED + 8));
        steps(&mut sound, &mut mem, 10);
        assert_eq!(state(&mut mem), (1 << 5, 1 << 4));
        for (paused, count, voices) in [(1, 100, 0), (0, 5, 0), (0, 15, 1 << 4)] {
            write_list(&mut mem, &[[4, 5, paused, 0, 0]]);
            sound.receive(&mut mem, LIST);
            steps(&mut sound, &mut mem, count);
            assert_eq!(state(&mut mem), (1 << 5, voices));
        }
        steps(&mut sound, &mut mem, 20);
        assert_eq!(state(&mut mem), (0, 0));
        assert!(sound.missing().is_empty());
    }

    /// The bowling ball: the game asks which tracks the sound has and makes
    /// the first one an octave higher.
    #[test]
    fn game_changes_the_pitch() {
        const COPY : u32 = 0x0200_6000;
        let (mut mem, mut sound) = play(&[0xC7, 0, 60, 127, 0, 0x80, 0x87, 0x68, 0xFF]);
        steps(&mut sound, &mut mem, 5);
        let before = sound.voices[4].setting.period;
        write_list(&mut mem, &[[0x21, COPY, 0, 0, 0], [7, 2 << 24 | 5, 1, 0xC, 12 * 64]]);
        sound.receive(&mut mem, LIST);
        steps(&mut sound, &mut mem, 3);
        assert_eq!((mem.read8(COPY + 0x548 + 5 * 0x24), mem.read8(COPY + 0x548 + 5 * 0x24 + 1)), (0, 0xFF));
        assert!(before.abs_diff(sound.voices[4].setting.period * 2) <= 2);
        assert!(sound.missing().is_empty());
    }

    /// The game reuses the memory of a wave: the note ends, the music goes on.
    #[test]
    fn forgotten_wave_is_silent() {
        let (mut mem, mut sound) = play(&[0xC7, 0, 60, 127, 0, 0x80, 0x87, 0x68, 0xFF]);
        steps(&mut sound, &mut mem, 5);
        assert_eq!(mem.read16(SHARED + 8), 1 << 4);
        write_list(&mut mem, &[[0x20, ARCHIVE, ARCHIVE + 0x100, 0, 0]]);
        sound.receive(&mut mem, LIST);
        steps(&mut sound, &mut mem, 1);
        assert_eq!((mem.read32(SHARED + 4), mem.read16(SHARED + 8)), (1 << 5, 0));
        write_list(&mut mem, &[[0x1F, BANK, BANK, 0, 0]]);
        sound.receive(&mut mem, LIST);
        steps(&mut sound, &mut mem, 1);
        assert_eq!(mem.read32(SHARED + 4), 0);
    }
}
