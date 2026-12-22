//! Runs the generated C code: CPU state, memory and calls by address.

mod dispatch;
mod memory;

pub use dispatch::call;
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
