//! Lets the game's own code set up the touch panel from our settings. Needs
//! `generated/` and `extracted/`, which only exist after running hd-recomp on
//! a ROM.
#![cfg(has_generated)]

use hd_runtime::{Cpu, Memory, call, settings};

/// R0 = where to put the conversion, made from the user settings. All zero if
/// the settings make no sense.
const READ_CALIBRATION: u32 = 0x020C_AD34;
/// R0 = conversion to use from now on.
const SET_CALIBRATION: u32 = 0x020C_ABEC;
/// R0 = result, R1 = measurement: x, y, touched, validity, 16 bits each.
const TO_PIXELS: u32 = 0x020C_A754;

const CALIBRATION: u32 = 0x0230_0000;
const MEASURED: u32 = 0x0230_0010;
const PIXELS: u32 = 0x0230_0020;

/// The game must turn a measurement of any pixel back into that pixel. This
/// goes through the user settings and the division unit.
#[test]
fn game_converts_touch_positions() {
    let Ok(arm9) = std::fs::read("../../extracted/arm9.bin") else {
        eprintln!("skipped: run hd-recomp --extract first");
        return;
    };
    let mut mem = Memory::default();
    mem.load(0x0200_4000, &arm9);
    settings::write(&mut mem);
    let run = |mem: &mut Memory, function, arguments: [u32; 2]| {
        let mut cpu = Cpu::default();
        cpu.r[13] = 0x0200_1000;
        cpu.r[..2].copy_from_slice(&arguments);
        call(function, &mut cpu, mem);
    };
    run(&mut mem, READ_CALIBRATION, [CALIBRATION, 0]);
    assert_ne!(mem.read32(CALIBRATION + 4), 0);
    run(&mut mem, SET_CALIBRATION, [CALIBRATION, 0]);
    for (x, y) in [(0, 0), (1, 191), (128, 96), (200, 3), (255, 191)] {
        for (n, value) in [x * settings::STEPS_PER_PIXEL, y * settings::STEPS_PER_PIXEL, 1, 0].into_iter().enumerate() {
            mem.write16(MEASURED + 2 * n as u32, value);
        }
        run(&mut mem, TO_PIXELS, [PIXELS, MEASURED]);
        assert_eq!((mem.read16(PIXELS), mem.read16(PIXELS + 2)), (x, y));
    }
}
