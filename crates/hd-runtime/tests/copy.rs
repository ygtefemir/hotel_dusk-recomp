//! The game's functions for the last few bytes of a copy or a fill, which
//! jump into the middle of an unrolled loop.
#![cfg(has_generated)]

use hd_runtime::{Cpu, Memory, call};

const FILL : u32 = 0x01FF_8F5C;
const COPY : u32 = 0x01FF_9008;
const SOURCE : u32 = 0x0200_0000;
const TARGET : u32 = 0x0200_0100;

/// Runs a function for every possible length on memory full of 0xEE.
fn run(function : u32, end : (u32, u32), longest : usize, r0 : u32, r1 : u32, expected : impl Fn(usize) -> Vec<u8>) {
    for length in 0..=longest {
        let mut mem = Memory::default();
        mem.write32(end.0, end.1); // the constant after the function
        mem.load(SOURCE, &(1..=8).collect::<Vec<u8>>());
        mem.load(TARGET, &[0xEE; 80]);
        let mut cpu = Cpu::default();
        cpu.r[..3].copy_from_slice(&[r0, r1, length as u32]);
        cpu.r[13] = 0x0230_0000;
        call(function, &mut cpu, &mut mem);
        let mut wanted = expected(length);
        wanted.resize(80, 0xEE);
        assert_eq!(mem.dump(TARGET, 80), wanted, "{function:#x}, {length} bytes");
    }
}

/// Exactly as many bytes are copied as asked for.
#[test]
fn copies_every_length() {
    run(COPY, (0x01FF_9054, 0x01FF_9050), 7, SOURCE, TARGET, |length| (1..=length as u8).collect());
}

/// The same for filling with one byte, here up to 63 bytes. Display memory
/// takes no single bytes, so the function writes two at a time.
#[test]
fn fills_every_length() {
    run(FILL, (0x01FF_9004, 0x01FF_8FF8), 63, TARGET, 0x77, |length| vec![0x77; length]);
}
