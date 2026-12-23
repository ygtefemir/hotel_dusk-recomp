//! Time, the system control coprocessor and BIOS functions.

use crate::dispatch::call_raw;
use crate::{Cpu, Memory, arm7, threads, video};

/// Instructions the ARM9 runs per line of the screen. A line has 2130 cycles
/// of the 33 MHz clock (GBATEK, "DS Video Stuff"); the ARM9 runs at twice that
/// speed. Two cycles per instruction is a guess, not a measurement.
const INSTRUCTIONS_PER_LINE : i32 = 2130;

// Entry points for the generated C code. SAFETY for all of them: the pointers
// are those that `call` passed in, which are not used elsewhere while the
// generated code runs.

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tick(cpu : *mut Cpu, mem : *mut Memory) {
    unsafe {
        while (*cpu).budget < 0 {
            (*cpu).budget += INSTRUCTIONS_PER_LINE;
            next_line(&mut *mem);
            interrupt(cpu, mem);
        }
    }
}

/// While the console sleeps nothing runs, not even the ARM9: only the window
/// goes on, which tells when the lid is open again.
fn next_line(mem : &mut Memory) {
    loop {
        let line = mem.io.next_line();
        video::line_started(mem, line);
        arm7::run(mem);
        if !mem.arm7.power.is_asleep() {
            break;
        }
    }
}

/// Stops the ARM9 until an interrupt is requested.
unsafe fn halt(cpu : *mut Cpu, mem : *mut Memory) {
    unsafe {
        while !(*mem).io.interrupt_pending() {
            next_line(&mut *mem);
        }
        interrupt(cpu, mem);
    }
}

/// Runs the interrupt handler of the game as long as there are requests. This
/// does what the CPU and the BIOS do: GBATEK, "BIOS Interrupt handling" and
/// "DS Interrupts".
unsafe fn interrupt(cpu : *mut Cpu, mem : *mut Memory) {
    while unsafe { !(*cpu).irq_disabled && (*mem).io.interrupt_pending() } {
        let here = unsafe { &*mem }.threads.interrupt();
        let handler = unsafe { enter_interrupt(&mut *cpu, &mut *mem, here.address) };
        unsafe { call_raw(handler, cpu, mem) };
        // The handler may have put another thread in the place of this one
        let next = unsafe { leave_interrupt(&mut *cpu, &mut *mem) };
        if next == here.address {
            unsafe { &*mem }.threads.interrupt_done(here);
        } else {
            unsafe { threads::jump(cpu, mem, next) };
        }
    }
}

const IRQ_MODE : u32 = 0x92; // with interrupts disabled

/// Returns the address of the handler. `next` is the address to continue at.
fn enter_interrupt(cpu : &mut Cpu, mem : &mut Memory, next : u32) -> u32 {
    let old = cpu.cpsr();
    cpu.set_cpsr(old & !0x3F | IRQ_MODE);
    *cpu.spsr() = old;
    cpu.r[14] = next + 4;
    cpu.r[13] -= 24;
    for (n, reg) in [0, 1, 2, 3, 12, 14].into_iter().enumerate() {
        mem.write32(cpu.r[13] + n as u32 * 4, cpu.r[reg]);
    }
    let dtcm = mem.dtcm_base.expect("kesme geldi ama DTCM'in yeri belli değil");
    mem.read32(dtcm + 0x3FFC)
}

/// Returns the address to continue at.
fn leave_interrupt(cpu : &mut Cpu, mem : &mut Memory) -> u32 {
    for (n, reg) in [0, 1, 2, 3, 12, 14].into_iter().enumerate() {
        cpu.r[reg] = mem.read32(cpu.r[13] + n as u32 * 4);
    }
    cpu.r[13] += 24;
    let next = cpu.r[14] - 4;
    let old = *cpu.spsr();
    cpu.set_cpsr(old);
    next
}

/// Source: GBATEK, "ARM CP15 System Control Coprocessor".
#[unsafe(no_mangle)]
unsafe extern "C" fn cp15_read(mem : *mut Memory, crn : u32, crm : u32, op2 : u32) -> u32 {
    let mem = unsafe { &mut *mem };
    match (crn, crm, op2) {
        (0, 0, 0) => 0x4105_9461, // ARM946
        (1, 0, 0) => mem.cp15_control,
        (2 | 3 | 5 | 6, _, _) | (9, 1, 0 | 1) => mem.cp15_written.get(&(crn, crm, op2)).copied().unwrap_or(0),
        _ => panic!("bilinmeyen CP15 register'ı okundu: c{crn}, c{crm}, {op2}"),
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn cp15_write(cpu : *mut Cpu, mem : *mut Memory, crn : u32, crm : u32, op2 : u32, value : u32) {
    if let (7, 0, 4) | (7, 8, 2) = (crn, crm, op2) {
        return unsafe { halt(cpu, mem) };
    }
    let mem = unsafe { &mut *mem };
    mem.cp15_written.insert((crn, crm, op2), value);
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
unsafe extern "C" fn bios_call(cpu : *mut Cpu, mem : *mut Memory, number : u32) {
    let (cpu, mem) = unsafe { (&mut *cpu, &mut *mem) };
    match number {
        0x03 => wait_by_loop(cpu),
        0x0B => cpu_set(mem, cpu.r[0], cpu.r[1], cpu.r[2]),
        0x0E => cpu.r[0] = crc16(cpu.r[0], (0..cpu.r[2]).map(|n| mem.read8(cpu.r[1] + n))),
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

/// The checksum that the game keeps with each saved game.
fn crc16(start : u32, bytes : impl Iterator<Item = u8>) -> u32 {
    bytes.fold(start & 0xFFFF, |crc, byte| {
        (0..8).fold(crc ^ byte as u32, |crc, _| if crc & 1 == 1 { crc >> 1 ^ 0xA001 } else { crc >> 1 })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The value that this kind of CRC16 is known to have for this text, and
    /// in two parts the result is the same.
    #[test]
    fn crc16_of_a_known_text() {
        let text = b"123456789";
        assert_eq!(crc16(0xFFFF, text.iter().copied()), 0x4B37);
        let first = crc16(0xFFFF, text[..4].iter().copied());
        assert_eq!(crc16(first, text[4..].iter().copied()), 0x4B37);
    }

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
