//! Lets the game's own code read the clock values the runtime writes.
//! Needs `generated/` and `extracted/`, which only exist after running
//! hd-recomp on a ROM.
#![cfg(has_generated)]

use hd_runtime::{Cpu, Memory, call};

/// Handles the ARM7's answers about the clock: R0 channel, R1 data, R2 error.
const ANSWER_ARRIVED: u32 = 0x020C_C4C0;
const CLOCK_STATE: u32 = 0x021F_EBB8;
const DATE: u32 = 0x0230_0000;
const TIME: u32 = 0x0230_0010;

/// The game must get the date and time back from the values that the unit test
/// in src/arm7/clock.rs expects: 23:59:08 on Thursday 31 December 2026.
#[test]
fn game_reads_the_clock() {
    let Ok(arm9) = std::fs::read("../../extracted/arm9.bin") else {
        eprintln!("skipped: run hd-recomp --extract first");
        return;
    };
    let mut mem = Memory::default();
    mem.load(0x0200_4000, &arm9);
    mem.write32(0x027F_FDE8, 0x0331_1226);
    mem.write32(0x027F_FDEC, 0x0008_5963);
    // What the request at 0x020cca84 leaves behind: where to put the results,
    // and that both date and time were asked for
    mem.write32(CLOCK_STATE + 8, DATE);
    mem.write32(CLOCK_STATE + 12, TIME);
    mem.write32(CLOCK_STATE + 20, 2);

    let mut cpu = Cpu::default();
    cpu.r[13] = 0x0200_1000;
    cpu.r[0] = 5;
    cpu.r[1] = 0x1000;
    call(ANSWER_ARRIVED, &mut cpu, &mut mem);

    let mut words = |at: u32, count: u32| Vec::from_iter((0..count).map(|n| mem.read32(at + 4 * n)));
    assert_eq!(words(DATE, 4), [26, 12, 31, 4]); // Sunday is 0
    assert_eq!(words(TIME, 3), [23, 59, 8]);
}
