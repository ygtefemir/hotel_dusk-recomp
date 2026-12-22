/// ARM registers and flags. The fields up to `budget` must match `Cpu` in
/// `include/hd_runtime.h`; the generated code does not know about the others.
#[repr(C)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cpu {
    pub r : [u32; 16],
    pub n : u8,
    pub z : u8,
    pub c : u8,
    pub v : u8,
    pub q : u8,
    /// Instructions left until the hardware has to catch up.
    pub budget : i32,
    pub irq_disabled : bool,
    fiq_disabled : bool,
    mode : u32,
    /// R13, R14 and SPSR of the modes that are not active, by `bank`.
    banks : [[u32; 3]; 5],
}

const SYSTEM : u32 = 0x1F;

impl Default for Cpu {
    fn default() -> Cpu {
        Cpu {
            r : [0; 16],
            n : 0,
            z : 0,
            c : 0,
            v : 0,
            q : 0,
            budget : 0,
            irq_disabled : true,
            fiq_disabled : true,
            mode : SYSTEM,
            banks : [[0; 3]; 5],
        }
    }
}

/// Index of the registers a mode has for itself. Source: GBATEK, "ARM CPU
/// Flags & Condition Field". FIQ mode also has its own R8-R12, but the DS has
/// no FIQ source.
fn bank(mode : u32) -> usize {
    match mode {
        0x10 | SYSTEM => 0,
        0x12 => 1, // IRQ
        0x13 => 2, // supervisor
        0x17 => 3, // abort
        0x1B => 4, // undefined
        _ => panic!("desteklenmeyen CPU modu {mode:#04x}"),
    }
}

impl Cpu {
    pub fn cpsr(&self) -> u32 {
        let flags = [self.n, self.z, self.c, self.v, self.q];
        let flags = flags.iter().fold(0, |bits, &flag| bits << 1 | flag as u32) << 27;
        flags | (self.irq_disabled as u32) << 7 | (self.fiq_disabled as u32) << 6 | self.mode
    }

    pub fn set_cpsr(&mut self, value : u32) {
        let flag = |bit : u32| (value >> bit & 1) as u8;
        [self.n, self.z, self.c, self.v, self.q] = [31, 30, 29, 28, 27].map(flag);
        self.irq_disabled = flag(7) == 1;
        self.fiq_disabled = flag(6) == 1;

        let (old, new) = (bank(self.mode), bank(value & 0x1F));
        [self.banks[old][0], self.banks[old][1]] = [self.r[13], self.r[14]];
        [self.r[13], self.r[14]] = [self.banks[new][0], self.banks[new][1]];
        self.mode = value & 0x1F;
    }

    pub fn spsr(&mut self) -> &mut u32 {
        &mut self.banks[bank(self.mode)][2]
    }
}

// Entry points for the generated C code. SAFETY for all of them: `cpu` is the pointer
// that `call` passed in, which is not used elsewhere while C code runs.

#[unsafe(no_mangle)]
unsafe extern "C" fn read_psr(cpu : *mut Cpu, spsr : u32) -> u32 {
    let cpu = unsafe { &mut *cpu };
    if spsr == 1 { *cpu.spsr() } else { cpu.cpsr() }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn write_psr(cpu : *mut Cpu, spsr : u32, fields : u32, value : u32) {
    let cpu = unsafe { &mut *cpu };
    let mask = (0..4).filter(|n| fields >> n & 1 == 1).fold(0, |mask, n| mask | 0xFF << (n * 8));
    if spsr == 1 {
        let old = cpu.spsr();
        *old = *old & !mask | value & mask;
    } else {
        cpu.set_cpsr(cpu.cpsr() & !mask | value & mask);
    }
}

/// R13 or R14 of user mode, which are not in `r` while another mode is active.
#[unsafe(no_mangle)]
unsafe extern "C" fn user_register(cpu : *mut Cpu, n : u32) -> *mut u32 {
    let cpu = unsafe { &mut *cpu };
    match bank(cpu.mode) {
        0 => &mut cpu.r[n as usize],
        _ => &mut cpu.banks[0][n as usize - 13],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every mode keeps its own SP and LR; the other registers are shared.
    #[test]
    fn modes_have_their_own_stack() {
        let mut cpu = Cpu::default();
        cpu.r[0] = 1;
        cpu.r[13] = 100;
        cpu.set_cpsr(0x12);
        cpu.r[13] = 200;
        *cpu.spsr() = 0x1F;
        cpu.set_cpsr(0x8000_0093);
        assert_eq!((cpu.r[0], cpu.r[13], cpu.n, cpu.irq_disabled), (1, 0, 1, true));
        cpu.set_cpsr(0x12);
        assert_eq!((cpu.r[13], *cpu.spsr(), cpu.irq_disabled), (200, 0x1F, false));
        cpu.set_cpsr(0x1F);
        assert_eq!((cpu.r[13], cpu.cpsr()), (100, 0x1F));
    }

    /// The user registers are the same ones before and after a mode switch.
    #[test]
    fn user_registers_in_any_mode() {
        let mut cpu = Cpu::default();
        cpu.r[13] = 100;
        cpu.set_cpsr(0x12);
        cpu.r[13] = 200;
        unsafe {
            assert_eq!(*user_register(&mut cpu, 13), 100);
            *user_register(&mut cpu, 14) = 5;
        }
        cpu.set_cpsr(0x1F);
        assert_eq!((cpu.r[13], cpu.r[14]), (100, 5));
        assert_eq!(unsafe { *user_register(&mut cpu, 13) }, 100);
    }

    /// Only the selected bytes of a status register change.
    #[test]
    fn write_psr_respects_the_field_mask() {
        let mut cpu = Cpu::default();
        unsafe { write_psr(&mut cpu, 0, 8, 0xF800_0012) }; // cpsr_f
        assert_eq!(cpu.cpsr(), 0xF800_00DF);
        unsafe { write_psr(&mut cpu, 0, 1, 0x13) }; // cpsr_c
        assert_eq!(cpu.cpsr(), 0xF800_0013);
    }
}
