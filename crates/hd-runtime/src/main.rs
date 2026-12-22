//! Starts the game from its entry point and reports how far it gets.

use hd_runtime::{Card, Cpu, Memory, Save, call, report, settings};
use std::path::Path;
use std::process::ExitCode;

/// Size of the ROM header in RAM. GBATEK, "DS Cartridge Header".
const HEADER_SIZE : usize = 0x170;

fn main() -> ExitCode {
    if cfg!(not(has_generated)) {
        eprintln!("oyunun çevrilmiş kodu yok, önce: cargo run -p hd-recomp -- <rom.nds> --translate");
        return ExitCode::FAILURE;
    }
    let args : Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let frames = args.get(1).map_or(Ok(600), |text| text.parse());
    let (Some(path), Ok(frames)) = (args.first(), frames) else {
        eprintln!("kullanım: hd-runtime <rom.nds> [en fazla kare sayısı]");
        return ExitCode::FAILURE;
    };
    match start(Path::new(path), frames) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

/// The saved games are in a file next to the ROM, with the same name.
fn start(path : &Path, frames : u32) -> Result<(), String> {
    let rom = std::fs::read(path).map_err(|e| format!("{} okunamadı: {e}", path.display()))?;
    boot(rom, Save::open(path.with_extension("sav"))?, frames)
}

/// Fills memory the way the console does before it starts a game, then runs
/// the game. GBATEK, "BIOS RAM Usage".
fn boot(rom : Vec<u8>, save : Save, frames : u32) -> Result<(), String> {
    let header = hd_rom::init(&rom).ok_or("dosya header için çok kısa")?;
    // Possibly compressed; the game unpacks itself
    let arm9 = hd_rom::arm9(&rom, &header).ok_or("ARM9 ROM'un dışına taşıyor")?;

    let mut mem = Memory::default();
    mem.load(header.ram_address, arm9);
    mem.load(0x027F_FE00, rom.get(..HEADER_SIZE).ok_or("dosya header için çok kısa")?);
    mem.write16(0x027F_FC40, 1); // started from a cartridge
    settings::write(&mut mem);
    mem.io.card = Card::new(rom);
    mem.arm7.save = save;
    // The game compares this with what the card answers later
    for addr in [0x027F_F800, 0x027F_FC00] {
        mem.write32(addr, mem.io.card.chip_id());
    }
    mem.io.verbose = true;
    mem.io.frame_limit = Some(frames);

    let mut cpu = Cpu::default();
    report::install();
    call(header.entry_address, &mut cpu, &mut mem);
    Ok(())
}
