//! Runs the generated C code: CPU state, memory, hardware and calls by address.

mod arm7;
mod card;
mod cpu;
mod dispatch;
mod dma;
mod io;
mod memory;
mod overlays;
pub mod report;
mod system;
mod threads;

pub use arm7::save::Save;
pub use card::Card;
pub use cpu::Cpu;
pub use dispatch::call;
pub use memory::Memory;
