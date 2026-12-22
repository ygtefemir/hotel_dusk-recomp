//! Runs the game in a window, or without one for a number of frames.

mod window;

use hd_runtime::video::Output;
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
    let frames = args.get(1).map(|text| text.parse::<u32>()).transpose();
    let (Some(path), Ok(frames)) = (args.first().cloned(), frames) else {
        eprintln!("kullanım: hd-runtime <rom.nds> [kare sayısı] [son karenin resmi.bmp]");
        eprintln!("kare sayısı verilirse pencere açılmaz");
        return ExitCode::FAILURE;
    };
    let result = match frames {
        None => window::run(move |output| start(Path::new(&path), None, Some(output))),
        // The run stops when the last frame begins to be shown
        Some(frames) => {
            let output = args.get(2).map(|picture| window::save_picture(picture.clone(), frames.saturating_sub(1)));
            start(Path::new(&path), Some(frames), output)
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

/// The saved games are in a file next to the ROM, with the same name.
fn start(path : &Path, frames : Option<u32>, output : Option<Output>) -> Result<(), String> {
    let rom = std::fs::read(path).map_err(|e| format!("{} okunamadı: {e}", path.display()))?;
    boot(rom, Save::open(path.with_extension("sav"))?, frames, output)
}

/// Fills memory the way the console does before it starts a game, then runs
/// the game. GBATEK, "BIOS RAM Usage".
fn boot(rom : Vec<u8>, save : Save, frames : Option<u32>, output : Option<Output>) -> Result<(), String> {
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
    mem.io.frame_limit = frames;
    mem.video.output = output;

    let mut cpu = Cpu::default();
    report::install();
    call(header.entry_address, &mut cpu, &mut mem);
    Ok(())
}
