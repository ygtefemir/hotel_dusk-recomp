//! Runs the generated C code: CPU state, memory, hardware and calls by address.

mod arm7;
mod cpu;
mod dispatch;
mod io;
mod memory;
pub mod report;
mod system;
mod threads;

pub use cpu::Cpu;
pub use dispatch::call;
pub use memory::Memory;
