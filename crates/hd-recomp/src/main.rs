use std::process::ExitCode;

fn main() -> ExitCode {
    let Some(path) = std::env::args_os().nth(1) else {
        eprintln!("kullanım: hd-recomp <rom.nds>");
        return ExitCode::FAILURE;
    };

    let rom = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) => {
            eprintln!("{} okunamadı: {e}", path.display());
            return ExitCode::FAILURE;
        }
    };

    let Some(header) = hd_rom::init(&rom) else {
        eprintln!("dosya header için çok kısa: {} bayt", rom.len());
        return ExitCode::FAILURE;
    };

    println!("ARM9 rom_offset    {:#010x}", header.rom_offset);
    println!("ARM9 entry_address {:#010x}", header.entry_address);
    println!("ARM9 ram_address   {:#010x}", header.ram_address);
    println!("ARM9 size          {:#010x}", header.size);
    ExitCode::SUCCESS
}
