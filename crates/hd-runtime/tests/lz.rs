//! Runs the game's own LZ decompressor, translated to C, and compares it with
//! the Rust version in hd-format. Needs `generated/` and `extracted/`, which
//! only exist after running hd-recomp on a ROM.
#![cfg(has_generated)]

use hd_runtime::{Cpu, Memory, call};

const OVERLAY: u32 = 0x01FF_A5A0;
/// Header check: R1 = data, returns the unpacked size or 0 in R0.
const CHECK_HEADER: u32 = 0x01FF_C148;
/// R0 = state, R1 = output, R2 = data, R3 = byte budget. Returns the number
/// of input bytes left in R0.
const STEP: u32 = 0x01FF_C278;
const STATE: u32 = 0x0210_0000;
const WINDOW: u32 = 0x0211_0000;
const SOURCE: u32 = 0x0220_0000;
const OUTPUT: u32 = 0x0230_0000;
const STACK_TOP: u32 = 0x027E_4000;

/// Memory with overlay 0 and its zeroed globals, or `None` without a ROM.
fn memory() -> Option<Memory> {
    let Ok(mut overlay) = std::fs::read("../../extracted/overlay_00.bin") else {
        eprintln!("skipped: run hd-recomp --extract first");
        return None;
    };
    overlay.resize(overlay.len() + 0x100, 0);
    let mut mem = Memory::default();
    mem.add(OVERLAY, overlay);
    mem.overlays.push(0);
    Some(mem)
}

/// Unpacked size according to the game's header check, 0 if not LZ data.
fn check_header(mem: &mut Memory) -> u32 {
    let mut cpu = Cpu::default();
    cpu.r[1] = SOURCE;
    call(CHECK_HEADER, &mut cpu, mem);
    cpu.r[0]
}

/// Decompresses `data` with the game's code, called the way the game does:
/// once to set up, then in steps until no input is left.
fn game_decompress(data: &[u8], budget: u32) -> Option<Vec<u8>> {
    let mut mem = memory()?;
    mem.add(SOURCE, data.to_vec());
    let size = check_header(&mut mem);
    assert_ne!(size, 0, "header rejected");

    mem.add(STATE, vec![0; 0x10]);
    mem.add(WINDOW, vec![0; 0x10102]);
    mem.add(OUTPUT, vec![0; size as usize]);
    mem.add(STACK_TOP - 0x100, vec![0; 0x100]);
    mem.write(STATE, &OUTPUT.to_le_bytes());
    mem.write(STATE + 4, &SOURCE.to_le_bytes());
    mem.write(STATE + 8, &WINDOW.to_le_bytes());

    let mut step = |budget: u32| {
        let mut cpu = Cpu::default();
        cpu.r[..4].copy_from_slice(&[STATE, OUTPUT, SOURCE, budget]);
        cpu.r[4..12].copy_from_slice(&[4, 5, 6, 7, 8, 9, 10, 11]);
        cpu.r[13] = STACK_TOP;
        call(STEP, &mut cpu, &mut mem);
        assert_eq!(cpu.r[4..12], [4, 5, 6, 7, 8, 9, 10, 11], "callee-saved registers");
        assert_eq!(cpu.r[13], STACK_TOP, "stack pointer");
        cpu.r[0]
    };
    step(0);
    let mut left = u32::MAX;
    while left != 0 {
        let now = step(budget);
        assert!(now < left, "no progress, {now} bytes left");
        left = now;
    }
    Some(mem.slice(OUTPUT, size as usize).to_vec())
}

/// Valid compressed data made of pseudo-random literals and copies, at least
/// `size` bytes when unpacked.
fn compressed(size: usize, mut seed: u32) -> Vec<u8> {
    let mut random = move |limit: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as usize % limit
    };
    let (mut body, mut unpacked) = (Vec::new(), 0);
    while unpacked < size {
        let flags_at = body.len();
        body.push(0);
        for bit in 0..8 {
            if unpacked < 300 || random(10) < 3 {
                body[flags_at] |= 1 << bit;
                body.push(random(256) as u8);
                unpacked += 1;
            } else {
                // Farther back, the copy could overtake the write position
                let distance = 1 + random(unpacked.min(0x1_0000 - 259));
                let length = random(256);
                body.extend(((0xFEFD + unpacked - distance) as u16).to_le_bytes());
                body.push(length as u8);
                unpacked += length + 4;
            }
        }
    }
    let mut data = vec![0x12, 0x3D, 0xDA, 1];
    data.extend((unpacked as u32).to_le_bytes());
    data.extend((body.len() as u32).to_le_bytes());
    data.extend([0; 4]);
    data.extend(body);
    data
}

/// Same bytes as hd-format, also after the 64 KiB window wrapped several times.
#[test]
fn matches_hd_format() {
    for (size, seed) in [(1, 1), (500, 2), (70_000, 3), (200_000, 4), (400_000, 5)] {
        let data = compressed(size, seed);
        let expected = hd_format::lz::decompress(&data).unwrap();
        assert!(expected.len() >= size);
        let Some(actual) = game_decompress(&data, 0x1_0000) else { return };
        assert!(actual == expected, "output differs for size {size}");
    }
}

/// The game splits the work over several calls; the split must not matter.
#[test]
fn resumes_between_steps() {
    let data = compressed(20_000, 6);
    let expected = hd_format::lz::decompress(&data).unwrap();
    let Some(actual) = game_decompress(&data, 100) else { return };
    assert!(actual == expected);
}

/// The header check returns the unpacked size only for the right magic.
#[test]
fn header_check() {
    let good = compressed(500, 7);
    let expected = hd_format::lz::decompress(&good).unwrap().len() as u32;
    for (changed, expected) in [(3, expected), (0, 0), (1, 0), (2, 0)] {
        let mut data = good.clone();
        data[changed] ^= 0x40;
        let Some(mut mem) = memory() else { return };
        mem.add(SOURCE, data);
        assert_eq!(check_header(&mut mem), expected, "byte {changed} changed");
    }
}

/// Entries from the game itself, if HD_ROM names the ROM. They sit inside
/// archives, so the whole ROM is searched for them; at most 200, spread evenly
/// over the ROM, are compared.
#[test]
fn matches_on_game_files() {
    let Some(path) = std::env::var_os("HD_ROM") else {
        eprintln!("skipped: HD_ROM is not set");
        return;
    };
    let rom = std::fs::read(path).unwrap();
    // A flag of 0 means stored; the game does not call this code for those
    let entries: Vec<(&[u8], Vec<u8>)> = (0..rom.len())
        .filter(|&at| rom[at..].starts_with(&[0x12, 0x3D, 0xDA]) && rom.get(at + 3) != Some(&0))
        .filter_map(|at| Some((&rom[at..], hd_format::lz::decompress(&rom[at..])?)))
        .collect();
    assert!(!entries.is_empty(), "no compressed entries found");

    let mut compared = 0;
    for (data, expected) in entries.iter().step_by(entries.len().div_ceil(200)) {
        let packed = u32::from_le_bytes(data[8..12].try_into().unwrap()) as usize;
        let Some(actual) = game_decompress(&data[..16 + packed], 0x1_0000) else { return };
        assert!(actual == *expected);
        compared += 1;
    }
    println!("{compared} of {} entries compared", entries.len());
}
