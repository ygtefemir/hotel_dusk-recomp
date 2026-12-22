//! The sound hardware: 16 voices and what mixes them. Source: GBATEK, "DS
//! Sound Channels 0..15" and "DS Sound Notes".

use crate::Memory;

/// Clocks of a voice between two samples of the mixer. The clock is half of
/// the bus clock, which makes about 32.7 kHz.
const CLOCKS_PER_SAMPLE : u32 = 512;

/// Halfbytes in a word, the unit for positions in a wave. The first word of
/// a wave is a header.
const HALFBYTES : u32 = 8;

const STEPS : [i32; 89] = adpcm_steps();
const INDEX_CHANGES : [i32; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];

/// GBATEK, "IMA-ADPCM Format": the integer formula and its three exceptions.
const fn adpcm_steps() -> [i32; 89] {
    let mut steps = [0; 89];
    let mut value = 0x0007_76D2_u32;
    let mut n = 0;
    while n < steps.len() {
        steps[n] = (value >> 16) as i32;
        value += value / 10;
        n += 1;
    }
    (steps[3], steps[4], steps[88]) = (0xA, 0xB, 0x7FFF);
    steps
}

/// Where a wave is, as its header in the game's files says it.
#[derive(Clone, Copy, Default)]
pub struct Wave {
    pub looped : bool,
    /// Clocks per sample at the original pitch.
    pub period : u16,
    /// Both in words. The part before the loop start includes the header.
    pub loop_start : u32,
    pub loop_length : u32,
    pub data : u32,
}

#[derive(Clone, Copy)]
pub enum Source {
    Wave(Wave),
    Noise,
}

/// Loudness and speed of a voice.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Setting {
    /// 0 to 127, then divided by 2 to the power of `shift`.
    pub volume : u8,
    pub shift : u8,
    /// 0 (left) to 127 (right).
    pub pan : u8,
    /// Clocks per sample.
    pub period : u16,
}

#[derive(Default)]
pub struct Voice {
    generator : Option<Generator>,
    pub setting : Setting,
    /// Clocks since the last sample.
    clocks : u32,
}

enum Generator {
    Adpcm(Adpcm),
    /// The state of the shift register and what it puts out.
    Noise(u16, i32),
}

struct Adpcm {
    wave : Wave,
    /// The next halfbyte.
    at : u32,
    now : Decoder,
    /// What was decoded when the loop was entered.
    at_loop : Decoder,
}

#[derive(Clone, Copy)]
struct Decoder {
    level : i32,
    index : i32,
}

impl Voice {
    pub fn start(&mut self, mem : &mut Memory, source : Source, setting : Setting) {
        self.generator = Some(match source {
            Source::Wave(wave) => {
                let header = mem.read32(wave.data);
                let now = Decoder { level : header as i16 as i32, index : (header >> 16 & 0x7F).min(88) as i32 };
                Generator::Adpcm(Adpcm { wave, at : HALFBYTES, now, at_loop : now })
            }
            Source::Noise => Generator::Noise(0x7FFF, 0),
        });
        self.setting = setting;
        self.clocks = 0;
    }

    pub fn stop(&mut self) {
        self.generator = None;
    }

    pub fn playing(&self) -> bool {
        self.generator.is_some()
    }

    /// Moves on by one sample of the mixer and returns the level there.
    fn next(&mut self, mem : &mut Memory) -> i32 {
        self.clocks += CLOCKS_PER_SAMPLE;
        while self.clocks >= self.setting.period.max(1) as u32 {
            self.clocks -= self.setting.period.max(1) as u32;
            let goes_on = match &mut self.generator {
                None => return 0,
                Some(Generator::Adpcm(adpcm)) => adpcm.step(mem),
                Some(Generator::Noise(state, level)) => {
                    let low = *state & 1 == 1;
                    *state = *state >> 1 ^ if low { 0x6000 } else { 0 };
                    *level = if low { -0x7FFF } else { 0x7FFF };
                    true
                }
            };
            if !goes_on {
                self.stop();
            }
        }
        match &self.generator {
            None => 0,
            Some(Generator::Adpcm(adpcm)) => adpcm.now.level,
            Some(Generator::Noise(_, level)) => *level,
        }
    }
}

impl Adpcm {
    /// Decodes the next sample. False at the end of a wave without a loop.
    fn step(&mut self, mem : &mut Memory) -> bool {
        let loop_start = (self.wave.loop_start * HALFBYTES).max(HALFBYTES);
        if self.at >= (self.wave.loop_start + self.wave.loop_length) * HALFBYTES {
            if !self.wave.looped {
                return false;
            }
            (self.at, self.now) = (loop_start, self.at_loop);
        } else if self.at == loop_start {
            self.at_loop = self.now;
        }
        let byte = mem.read8(self.wave.data + self.at / 2);
        self.now.decode(byte >> (self.at % 2 * 4) & 0xF);
        self.at += 1;
        true
    }
}

impl Decoder {
    fn decode(&mut self, bits : u8) {
        let step = STEPS[self.index as usize];
        let parts = [(1, step / 4), (2, step / 2), (4, step)];
        let change = step / 8 + parts.iter().filter(|(bit, _)| bits & bit != 0).map(|(_, part)| part).sum::<i32>();
        self.level = match bits & 8 {
            0 => (self.level + change).min(0x7FFF),
            _ => (self.level - change).max(-0x7FFF),
        };
        self.index = (self.index + INDEX_CHANGES[bits as usize & 7]).clamp(0, 88);
    }
}

/// The next sample for the left and the right speaker. The console cuts the
/// result down to 10 bits; here all 16 are kept.
pub fn mix(voices : &mut [Voice; 16], mem : &mut Memory) -> [i16; 2] {
    // 127 means all of it
    let part = |setting : u8| if setting == 127 { 128 } else { setting as i64 };
    let mut sum = [0; 2];
    for voice in voices {
        // Bits after the point: 4 for the level, then 7 more for each factor
        let level = (voice.next(mem) as i64) << 4 >> voice.setting.shift;
        let level = level * part(voice.setting.volume);
        let right = part(voice.setting.pan);
        for (sum, side) in sum.iter_mut().zip([128 - right, right]) {
            *sum += (level * side) >> 10;
        }
    }
    sum.map(|sum : i64| (sum >> 8).clamp(i16::MIN as i64, i16::MAX as i64) as i16)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DATA : u32 = 0x0200_1000;

    /// The formula gives the values of the table in GBATEK.
    #[test]
    fn adpcm_steps_match() {
        assert_eq!(STEPS[..12], [7, 8, 9, 0xA, 0xB, 0xC, 0xD, 0xE, 0x10, 0x11, 0x13, 0x15]);
        assert_eq!([STEPS[40], STEPS[60], STEPS[87], STEPS[88]], [0x151, 0x8E0, 0x7462, 0x7FFF]);
    }

    fn start(words : &[u32], looped : bool, loop_start : u32) -> (Memory, [Voice; 16]) {
        let mut mem = Memory::default();
        (DATA..).step_by(4).zip(words).for_each(|(at, word)| mem.write32(at, *word));
        let loop_length = words.len() as u32 - loop_start;
        let wave = Wave { looped, period : 512, loop_start, loop_length, data : DATA };
        let mut voices = <[Voice; 16]>::default();
        let setting = Setting { volume : 127, shift : 0, pan : 0, period : 512 };
        voices[3].start(&mut mem, Source::Wave(wave), setting);
        (mem, voices)
    }

    /// A wave ends after its last halfbyte. The header sets the first level,
    /// the lower half of a byte comes first.
    #[test]
    fn wave_without_loop_ends() {
        let (mut mem, mut voices) = start(&[1000, 0x0000_0087], false, 1);
        let levels = Vec::from_iter((0..9).map(|_| mix(&mut voices, &mut mem)[0]));
        // +7/8 +7/4 +7/2 +7, then the step is 16: -16/8, then small steps up
        assert_eq!(levels[..3], [1011, 1009, 1010]);
        assert!(levels[7] > 1000);
        assert_eq!((levels[8], voices[3].playing()), (0, false));
    }

    /// The loop repeats exactly what was heard the first time, because level
    /// and step go back to what they were there.
    #[test]
    fn loop_repeats() {
        let (mut mem, mut voices) = start(&[5, 0x7351_7124, 0x1987_2A7F, 0xF1E2_B377], true, 2);
        let levels = Vec::from_iter((0..40).map(|_| mix(&mut voices, &mut mem)[0]));
        assert_eq!(levels[8..24], levels[24..40]);
        assert_ne!(levels[8..16], levels[16..24]);
    }

    /// Volume, division and panning take their share; too loud is cut off.
    #[test]
    fn mixing_is_scaled() {
        let (mut mem, mut voices) = start(&[16000, 0, 0, 0], true, 1);
        assert_eq!(mix(&mut voices, &mut mem), [16000, 0]);
        voices[3].setting = Setting { volume : 64, shift : 1, pan : 64, period : 512 };
        assert_eq!(mix(&mut voices, &mut mem), [2000, 2000]);
        for voice in &mut voices[8..12] {
            let setting = Setting { volume : 127, shift : 0, pan : 127, period : 512 };
            voice.start(&mut mem, Source::Noise, setting);
        }
        assert_eq!(mix(&mut voices, &mut mem)[1], i16::MIN);
    }

    /// Twice the period makes a wave twice as long.
    #[test]
    fn period_is_the_speed() {
        for (period, samples) in [(512, 9), (1024, 18), (256, 5)] {
            let (mut mem, mut voices) = start(&[0, 0], false, 1);
            voices[3].setting.period = period;
            let count = (1..).find(|_| {
                mix(&mut voices, &mut mem);
                !voices[3].playing()
            });
            assert_eq!(count, Some(samples));
        }
    }
}
