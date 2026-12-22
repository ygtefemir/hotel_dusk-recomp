//! Runs the generated C code: CPU state and memory.

mod memory;

pub use memory::Memory;

/// ARM registers and flags. Must match `Cpu` in `include/hd_runtime.h`.
#[repr(C)]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cpu {
    pub r : [u32; 16],
    pub n : u8,
    pub z : u8,
    pub c : u8,
    pub v : u8,
    pub q : u8,
}

/// Signature shared by all generated functions.
pub type GeneratedFn = unsafe extern "C" fn(*mut Cpu, *mut Memory);

/// Calls a generated function the way `BL` would and checks that it returned.
pub fn call(function : GeneratedFn, cpu : &mut Cpu, mem : &mut Memory) {
    const RETURN_ADDRESS : u32 = 0xFFFF_FFF0;
    cpu.r[14] = RETURN_ADDRESS;
    // SAFETY: both pointers come from live, exclusive references, and the
    // generated code only uses them during the call.
    unsafe { function(cpu, mem) };
    assert_eq!(cpu.r[15], RETURN_ADDRESS, "function returned to the wrong address");
}

/// Functions produced by `hd-recomp --translate`.
#[cfg(has_generated)]
pub mod generated {
    use crate::{Cpu, Memory};

    // C only passes the Memory pointer back to Rust, so its layout is irrelevant
    #[allow(improper_ctypes)]
    unsafe extern "C" {
        /// LZ header check: R1 = data, returns the unpacked size or 0 in R0.
        pub fn ov00_01ffc148(cpu : *mut Cpu, mem : *mut Memory);
        /// LZ step: R0 = state, R1 = output, R2 = data, R3 = byte budget.
        /// Returns the number of input bytes left in R0.
        pub fn ov00_01ffc278(cpu : *mut Cpu, mem : *mut Memory);
    }
}
