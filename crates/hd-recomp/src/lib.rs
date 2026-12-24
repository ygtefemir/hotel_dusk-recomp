//! Translates the code of the game to C. The program hd-recomp runs it from the
//! command line, and hd-runtime while it gets the game ready.

pub mod disasm;
mod emit;
pub mod extract;
mod function;
pub mod modules;
pub mod scan;
pub mod translate;

use modules::Module;

/// All code in the ROM, and the address where it starts.
pub fn code(rom: &[u8]) -> Result<(Vec<Module>, u32), String> {
    let header = hd_rom::init(rom).ok_or("dosya header için çok kısa")?;
    let files = hd_rom::files(rom, &header).ok_or("FAT okunamadı")?;
    let overlays = hd_rom::overlays(rom, &header).ok_or("overlay tablosu okunamadı")?;
    Ok((modules::load(rom, &header, &overlays, &files)?, header.entry_address))
}
