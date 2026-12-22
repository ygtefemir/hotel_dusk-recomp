//! The touch panel and the buttons that only the ARM7 can read. No button
//! is pressed yet.

use super::Reply;
use crate::Memory;
use crate::settings::STEPS_PER_PIXEL;

pub const CHANNEL : u32 = 6;

/// The buttons X and Y, in the bits after those of KEYINPUT (0x02009510).
const BUTTONS : u32 = 0x027F_FFA8;
/// X, Y and a debug button are up; bit 15, not set, would be a closed lid.
const RELEASED : u16 = 0x2C00;

/// The last measurement: position (12 bits each), then whether the panel is
/// touched. Seen in the function at 0x020cae70.
const SAMPLE : u32 = 0x027F_FFAA;
const TOUCHED : u32 = 1 << 24;

/// Measure once, the only request of the game (0x020cab4c).
const MEASURE : u32 = 0;
/// Marks the last message of an answer.
const LAST : u32 = 1 << 24;

/// Shows the game that no button is pressed.
pub(super) fn release_buttons(mem : &mut Memory) {
    mem.write16(BUTTONS, RELEASED);
}

pub(super) fn answer(mem : &mut Memory, data : u32) -> Reply {
    // Bits 8-14 are the command; the answer repeats it, with 0 (success) below
    let command = (data >> 8) & 0x7F;
    if command != MEASURE {
        return Reply::Unknown;
    }
    let sample = mem.video.pen.map_or(0, |(x, y)| {
        let steps = |pixel : u8| pixel as u32 * STEPS_PER_PIXEL as u32;
        TOUCHED | steps(y) << 12 | steps(x)
    });
    mem.write16(SAMPLE, sample as u16);
    mem.write16(SAMPLE + 2, (sample >> 16) as u16);
    Reply::Send(LAST | command << 8)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A measurement replaces the old one, with or without the pen; other
    /// requests have no answer.
    #[test]
    fn measures_the_pen() {
        let mut mem = Memory::default();
        mem.write16(SAMPLE + 2, 0xFFFF);
        assert_eq!(answer(&mut mem, 0x0300_0100), Reply::Unknown);
        assert_eq!(mem.read16(SAMPLE + 2), 0xFFFF);
        assert_eq!(answer(&mut mem, 0x0300_0000), Reply::Send(0x0100_0000));
        assert_eq!(mem.read16(SAMPLE + 2), 0);
        mem.video.pen = Some((0x12, 0x34));
        answer(&mut mem, 0x0300_0000);
        assert_eq!((mem.read16(SAMPLE), mem.read16(SAMPLE + 2)), (0x0120, 0x0134));
    }
}
