//! Runs the generated C code: CPU state, memory, hardware and calls by address.

mod arm7;
mod camera;
mod card;
mod cpu;
pub mod dialogue;
mod dispatch;
mod dma;
mod geometry;
pub mod gpu;
mod io;
pub mod language;
pub mod library;
mod legible;
pub mod letters;
mod math;
mod memory;
pub mod network;
pub mod origin;
mod overlays;
pub mod puzzle;
mod raster;
pub mod report;
pub mod settings;
mod system;
mod threads;
mod timers;
pub mod video;
mod vram;

pub use arm7::save::Save;
pub use arm7::{SAMPLE_RATE, SoundOutput};
pub use card::Card;
pub use cpu::Cpu;
pub use dispatch::call;
pub use memory::Memory;
