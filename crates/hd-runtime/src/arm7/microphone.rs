//! The microphone. A key stands in for it: while it is held, the game hears
//! somebody blow, otherwise silence.
//!
//! The requests were read from the functions of the game at 0x020cb158-0x020cb6d8
//! and from their other side in the program of the ARM7 (0x0238e448-0x0238eba8).

use super::{Parts, Reply, result};
use crate::Memory;

pub const CHANNEL : u32 = 9;

// Commands
const START : u16 = 0x41;
const STOP : u16 = 0x42;
/// Not an answer: the buffer is full.
const FULL : u16 = 0x51;

const DONE : u32 = 0;
const NOT_RUNNING : u32 = 3;

/// The only kind of samples the game asks for (0x0200a6d8): 12 bits with a sign
/// at the top of 16, over and over into the same buffer.
const KIND : u16 = 0x13;

/// The last sample and where it was written to.
const SAMPLE_AT : u32 = 0x027F_FF90;
const SAMPLE : u32 = 0x027F_FF94;

/// GBATEK, "DS Video Stuff": 355 dots of 6 clocks. The time between two samples
/// is counted in the same clocks.
const CLOCKS_PER_LINE : u32 = 355 * 6;

#[derive(Default)]
pub struct Microphone {
    parts : Parts,
    recording : Option<Recording>,
    noise : u16,
}

#[derive(Clone, Copy)]
struct Recording {
    buffer : u32,
    size : u32,
    /// Clocks between two samples.
    rate : u32,
    at : u32,
    clocks : u32,
}

impl Microphone {
    /// Air on a microphone is noise, often as loud as it can measure. The game
    /// waits for samples above 30000 (0x02201120 in overlay 17).
    fn sample(&mut self, blowing : bool) -> u16 {
        // A shift register with 65535 steps until it repeats
        let noise = if self.noise == 0 { 1 } else { self.noise };
        self.noise = noise >> 1 ^ if noise & 1 == 1 { 0xB400 } else { 0 };
        if blowing { self.noise & 0xFFF0 } else { 0 }
    }
}

/// Records for the time of a screen line. Tells the game when the buffer is full.
pub(super) fn next_line(mem : &mut Memory) -> Option<u32> {
    let mut recording = mem.arm7.microphone.recording?;
    let mut full = None;
    recording.clocks += CLOCKS_PER_LINE;
    while recording.clocks >= recording.rate {
        recording.clocks -= recording.rate;
        let sample = mem.arm7.microphone.sample(mem.video.input.blowing);
        let at = recording.buffer + recording.at;
        mem.write16(at, sample);
        mem.write32(SAMPLE_AT, at);
        mem.write16(SAMPLE, sample);
        recording.at += 2;
        if recording.at >= recording.size {
            recording.at = 0;
            full = Some(super::LAST | (FULL as u32) << 8);
        }
    }
    mem.arm7.microphone.recording = Some(recording);
    full
}

pub(super) fn answer(mem : &mut Memory, data : u32) -> Reply {
    let microphone = &mut mem.arm7.microphone;
    let Some(words) = microphone.parts.receive(data) else { return Reply::Nothing };
    let long = |at : usize| (words[at] as u32) << 16 | words[at + 1] as u32;
    let (command, kind) = (words[0] >> 8, words[0] & 0xFF);
    match command {
        START if kind == KIND && long(5) > 0 => {
            microphone.recording = Some(Recording { buffer : long(1), size : long(3), rate : long(5), at : 0, clocks : 0 });
            result(command, DONE)
        }
        STOP => result(command, if microphone.recording.take().is_some() { DONE } else { NOT_RUNNING }),
        _ => Reply::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUFFER : u32 = 0x0211_B8E0;

    /// Starts to record like the game, with `size` bytes at `BUFFER`.
    fn start(mem : &mut Memory, size : u16) -> Reply {
        let words = [0x4113, (BUFFER >> 16) as u16, BUFFER as u16, 0, size, 0, 0x082E];
        let send = |(n, word) : (usize, u16)| {
            let ends = ((n == 0) as u32 * 0x0200_0000) | ((n == 6) as u32 * 0x0100_0000);
            answer(mem, ends | (n as u32) << 16 | word as u32)
        };
        words.into_iter().enumerate().map(send).last().unwrap()
    }

    /// The buffer fills again and again until the game stops it, and only
    /// blowing is louder than what the game waits for.
    #[test]
    fn hears_blowing() {
        let mut mem = Memory::default();
        assert_eq!(start(&mut mem, 0x400), Reply::Send(0x0100_4100));
        for blowing in [false, true] {
            mem.video.input.blowing = blowing;
            let lines = (0..).take_while(|_| next_line(&mut mem).is_none()).count();
            assert!((500..512).contains(&lines), "{lines}");
            let loudest = (0..0x200).map(|n| mem.read16(BUFFER + 2 * n) as i16).max().unwrap();
            assert_eq!(loudest > 30000, blowing, "{loudest}");
        }
        assert_eq!(answer(&mut mem, 0x0300_4200), Reply::Send(0x0100_4200));
        assert_eq!(answer(&mut mem, 0x0300_4200), Reply::Send(0x0100_4203));
        assert_eq!(next_line(&mut mem), None);
    }
}
