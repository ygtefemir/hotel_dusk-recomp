//! The touch panel and the buttons that only the ARM7 can read. Nothing is
//! touched or pressed yet.

use super::Reply;
use crate::Memory;

pub const CHANNEL : u32 = 6;

/// The buttons X and Y, in the bits after those of KEYINPUT (0x02009510).
const BUTTONS : u32 = 0x027F_FFA8;
/// X, Y and a debug button are up; bit 15, not set, would be a closed lid.
const RELEASED : u16 = 0x2C00;

/// The last measurement: position (12 bits each), then whether the panel is
/// touched. Seen in the function at 0x020cae70.
const SAMPLE : u32 = 0x027F_FFAA;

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
    mem.write16(SAMPLE, 0);
    mem.write16(SAMPLE + 2, 0);
    Reply::Send(LAST | command << 8)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A measurement replaces the old one with "not touched"; other requests
    /// have no answer.
    #[test]
    fn panel_is_not_touched() {
        let mut mem = Memory::default();
        mem.write16(SAMPLE + 2, 0xFFFF);
        assert_eq!(answer(&mut mem, 0x0300_0100), Reply::Unknown);
        assert_eq!(mem.read16(SAMPLE + 2), 0xFFFF);
        assert_eq!(answer(&mut mem, 0x0300_0000), Reply::Send(0x0100_0000));
        assert_eq!(mem.read16(SAMPLE + 2), 0);
    }
}
