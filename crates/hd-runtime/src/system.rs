//! Time, the system control coprocessor and BIOS functions.

use crate::{Cpu, Memory, arm7};

/// Instructions the ARM9 runs per line of the screen. A line has 2130 cycles
/// of the 33 MHz clock (GBATEK, "DS Video Stuff"); the ARM9 runs at twice that
/// speed. Two cycles per instruction is a guess, not a measurement.
const INSTRUCTIONS_PER_LINE : i32 = 2130;

// Entry points for the generated C code. SAFETY for all of them: the pointers
// are those that `call` passed in, which are not used elsewhere while the
// generated code runs.

#[unsafe(no_mangle)]
unsafe extern "C" fn tick(cpu : *mut Cpu, mem : *mut Memory) {
    let (cpu, mem) = unsafe { (&mut *cpu, &mut *mem) };
    while cpu.budget < 0 {
        cpu.budget += INSTRUCTIONS_PER_LINE;
        mem.io.next_line();
        arm7::run(mem);
    }
}

/// Source: GBATEK, "ARM CP15 System Control Coprocessor".
#[unsafe(no_mangle)]
unsafe extern "C" fn cp15_read(mem : *mut Memory, crn : u32, crm : u32, op2 : u32) -> u32 {
    let mem = unsafe { &mut *mem };
    match (crn, crm, op2) {
        (0, 0, 0) => 0x4105_9461, // ARM946
        (1, 0, 0) => mem.cp15_control,
        (2 | 3 | 5 | 6, _, _) => mem.cp15_protection.get(&(crn, crm, op2)).copied().unwrap_or(0),
        _ => panic!("bilinmeyen CP15 register'ı okundu: c{crn}, c{crm}, {op2}"),
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn cp15_write(cpu : *mut Cpu, mem : *mut Memory, crn : u32, crm : u32, op2 : u32, value : u32) {
    let (_, mem) = unsafe { (&mut *cpu, &mut *mem) };
    match (crn, crm, op2) {
        // Bits 3-6 are always set, the others exist only where the mask is 1
        (1, 0, 0) => mem.cp15_control = value & 0x000F_F085 | 0x78,
        // Protection regions and caches do not change results
        (2 | 3 | 5 | 6, _, _) => _ = mem.cp15_protection.insert((crn, crm, op2), value),
        (7, 5 | 6 | 10 | 13 | 14, _) => {}
        (9, 1, 0) => mem.dtcm_base = Some(value & 0xFFFF_F000),
        (9, 1, 1) => {} // ITCM always starts at 0
        _ => panic!("bilinmeyen CP15 register'ı yazıldı: c{crn}, c{crm}, {op2} <- {value:#x}"),
    }
}

/// Source: GBATEK, "BIOS Functions".
#[unsafe(no_mangle)]
unsafe extern "C" fn bios_call(cpu : *mut Cpu, mem : *mut Memory, number : u32) {
    let (cpu, mem) = unsafe { (&mut *cpu, &mut *mem) };
    match number {
        0x03 => wait_by_loop(cpu),
        0x0B => cpu_set(mem, cpu.r[0], cpu.r[1], cpu.r[2]),
        _ => panic!("BIOS çağrısı {number:#04x} henüz yok"),
    }
}

/// Lets time pass: R0 rounds of a loop of two instructions.
fn wait_by_loop(cpu : &mut Cpu) {
    let instructions = cpu.r[0].saturating_mul(2).min(i32::MAX as u32) as i32;
    cpu.budget = cpu.budget.saturating_sub(instructions);
    cpu.r[0] = 0;
}

/// Copies halfwords or words, or fills memory with the first one.
fn cpu_set(mem : &mut Memory, source : u32, target : u32, mode : u32) {
    let fill = mode >> 24 & 1 == 1;
    let words = mode >> 26 & 1 == 1;
    let size = if words { 4 } else { 2 };
    for n in 0..mode & 0x1F_FFFF {
        let from = if fill { source } else { source + n * size };
        let to = target + n * size;
        if words {
            let value = mem.read32(from);
            mem.write32(to, value);
        } else {
            let value = mem.read16(from);
            mem.write16(to, value);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// All four combinations of copy/fill and halfword/word.
    #[test]
    fn cpu_set_modes() {
        let run = |mode : u32| {
            let mut mem = Memory::default();
            mem.load(0x0200_0000, &[1, 2, 3, 4, 5, 6, 7, 8]);
            cpu_set(&mut mem, 0x0200_0000, 0x0200_0100, mode | 2);
            mem.dump(0x0200_0100, 9)
        };
        assert_eq!(run(0), [1, 2, 3, 4, 0, 0, 0, 0, 0]);
        assert_eq!(run(1 << 24), [1, 2, 1, 2, 0, 0, 0, 0, 0]);
        assert_eq!(run(1 << 26), [1, 2, 3, 4, 5, 6, 7, 8, 0]);
        assert_eq!(run(1 << 26 | 1 << 24), [1, 2, 3, 4, 1, 2, 3, 4, 0]);
    }
}
