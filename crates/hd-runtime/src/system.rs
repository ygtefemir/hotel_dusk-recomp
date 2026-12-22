//! Time, the system control coprocessor and BIOS functions.

use crate::{Cpu, Memory};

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
    }
}

/// Source: GBATEK, "ARM CP15 System Control Coprocessor".
#[unsafe(no_mangle)]
unsafe extern "C" fn cp15_read(mem : *mut Memory, crn : u32, crm : u32, op2 : u32) -> u32 {
    let mem = unsafe { &mut *mem };
    match (crn, crm, op2) {
        (0, 0, 0) => 0x4105_9461, // ARM946
        (1, 0, 0) => mem.cp15_control,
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
        (2 | 3 | 5 | 6, _, _) | (7, 5 | 6 | 10 | 13 | 14, _) => {}
        (9, 1, 0) => mem.dtcm_base = Some(value & 0xFFFF_F000),
        (9, 1, 1) => {} // ITCM always starts at 0
        _ => panic!("bilinmeyen CP15 register'ı yazıldı: c{crn}, c{crm}, {op2} <- {value:#x}"),
    }
}

/// Source: GBATEK, "BIOS Functions".
#[unsafe(no_mangle)]
extern "C" fn bios_call(_ : *mut Cpu, _ : *mut Memory, number : u32) {
    panic!("BIOS çağrısı {number:#04x} henüz yok");
}
