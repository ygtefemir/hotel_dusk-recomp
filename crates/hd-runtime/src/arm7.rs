//! Stands in for the ARM7: its program is not run, only its side of the
//! conversation with the ARM9 is played here.

use crate::Memory;
use std::collections::BTreeSet;

/// The game waits here until the ARM7 has set the bit of a channel, seen in
/// the function at 0x020c77f4.
const LISTENING : u32 = 0x027F_FF8C;

/// Where the start-up count begins. The game (0x020c7888) needs at least five
/// changes and then a 0; what the real ARM7 sends was not checked.
const FIRST_COUNT : u16 = 8;

#[derive(Default)]
pub struct Arm7 {
    /// The number shown to the ARM9 during start-up, then 0. None before that.
    count : Option<u16>,
    /// Messages that were already reported.
    seen : BTreeSet<u32>,
}

/// Lets the ARM7 react to what happened since the last call.
pub fn run(mem : &mut Memory) {
    if mem.arm7.count != Some(0) {
        return start_up(mem);
    }
    while let Some(message) = mem.io.take_message() {
        handle(mem, message);
    }
}

/// Both CPUs show that they are running: the ARM7 counts down, one step each
/// time the ARM9 has repeated its number.
fn start_up(mem : &mut Memory) {
    let count = match mem.arm7.count {
        None => FIRST_COUNT,
        Some(count) if mem.io.sync_from_arm9() == count => count - 1,
        Some(_) => return,
    };
    mem.arm7.count = Some(count);
    mem.io.sync_to_arm9(count);
    if count == 0 {
        mem.write32(LISTENING, u32::MAX);
    }
}

/// Bits 0-4 of a message are the channel, bit 5 marks an error and the rest is
/// data, as the game builds it at 0x020c7740.
fn handle(mem : &mut Memory, message : u32) {
    if mem.io.verbose && mem.arm7.seen.insert(message) {
        let (channel, error, data) = (message & 0x1F, message >> 5 & 1, message >> 6);
        let error = if error == 1 { " (hata biti açık)" } else { "" };
        eprintln!("arm7  kanal {channel:#04x} <- {data:#x}{error}  kare {}, cevap yok", mem.io.frame);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IPCSYNC : u32 = 0x0400_0180;

    /// An ARM9 that repeats every number sees 8 to 0, and only then the ARM7
    /// is listening.
    #[test]
    fn start_up_counts_down() {
        let mut mem = Memory::default();
        let mut numbers = Vec::new();
        for _ in 0..12 {
            run(&mut mem);
            let number = mem.read16(IPCSYNC) & 0xF;
            numbers.push(number);
            assert_eq!(mem.read32(LISTENING) != 0, number == 0);
            mem.write16(IPCSYNC, number << 8);
        }
        assert_eq!(numbers, [8, 7, 6, 5, 4, 3, 2, 1, 0, 0, 0, 0]);
    }

    /// Without an answer from the ARM9 the count does not move.
    #[test]
    fn start_up_waits_for_the_arm9() {
        let mut mem = Memory::default();
        (0..5).for_each(|_| run(&mut mem));
        assert_eq!(mem.read16(IPCSYNC) & 0xF, 8);
    }
}
