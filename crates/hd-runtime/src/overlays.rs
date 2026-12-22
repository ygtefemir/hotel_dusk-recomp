//! Keeps track of which overlays are in memory.

use crate::{Cpu, Memory};
use std::collections::BTreeMap;
use std::ops::Range;

/// The addresses each loaded overlay takes up, by its id.
pub type Overlays = BTreeMap<u32, Range<u32>>;

/// The game is about to unpack and start an overlay it has read. R0 points to
/// its entry of the overlay table: id, address, size and size of the zeroed
/// part. GBATEK, "DS Cartridge NitroROM and NitroARC File Systems".
///
/// There is nothing to do when the game drops an overlay: its code stays in
/// memory, and is still used for cleaning up, until another one replaces it.
#[unsafe(no_mangle)]
unsafe extern "C" fn overlay_started(cpu : *const Cpu, mem : *mut Memory) {
    let (cpu, mem) = unsafe { (&*cpu, &mut *mem) };
    let [id, start, size, zeroed] = [0, 4, 8, 12].map(|offset| mem.read32(cpu.r[0] + offset));
    add(&mut mem.overlays, id, start..start + size + zeroed);
    if mem.io.verbose {
        eprintln!("overlay {id} yüklendi: {start:#010x}  kare {}", mem.io.frame);
    }
}

/// Adds an overlay and removes those it overwrites.
fn add(overlays : &mut Overlays, id : u32, range : Range<u32>) {
    overlays.retain(|_, old| old.end <= range.start || range.end <= old.start);
    overlays.insert(id, range);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Overlay 2 takes the place of 1 at the same address; 0 lies elsewhere
    /// and 3 begins exactly where 2 ends, so they stay.
    #[test]
    fn only_overwritten_overlays_are_removed() {
        let mut mem = Memory::default();
        let mut cpu = Cpu::default();
        cpu.r[0] = 0x0200_0000;
        for (id, start, size, zeroed) in [(0, 0x1000, 0x10, 0), (1, 0x2000, 0x80, 0), (2, 0x2000, 0x20, 0x20), (3, 0x2040, 4, 0)] {
            for (n, value) in [id, start, size, zeroed].into_iter().enumerate() {
                mem.write32(cpu.r[0] + 4 * n as u32, value);
            }
            unsafe { overlay_started(&cpu, &mut mem) };
        }
        assert_eq!(mem.overlays, Overlays::from([(0, 0x1000..0x1010), (2, 0x2000..0x2040), (3, 0x2040..0x2044)]));
    }
}
