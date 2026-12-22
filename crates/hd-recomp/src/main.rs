mod extract;

use hd_rom::{Header, Overlay};
use std::ops::Range;
use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let Some(path) = args.next() else {
        eprintln!("kullanım: hd-recomp <rom.nds> [aranan dosya adı | --extract]");
        return ExitCode::FAILURE;
    };
    let query = args.next().map(|q| q.to_string_lossy().into_owned());

    let rom = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) => {
            eprintln!("{} okunamadı: {e}", path.display());
            return ExitCode::FAILURE;
        }
    };

    match run(&rom, query.as_deref()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

/// `--extract` writes the decompressed code, any other query lists matching
/// files, and no query prints the ROM summary.
fn run(rom: &[u8], query: Option<&str>) -> Result<(), String> {
    let header = hd_rom::init(rom).ok_or("dosya header için çok kısa")?;
    let files = hd_rom::files(rom, &header).ok_or("FAT okunamadı")?;
    let names = hd_rom::file_names(rom, &header).ok_or("FNT okunamadı")?;

    let overlays = hd_rom::overlays(rom, &header).ok_or("overlay tablosu okunamadı")?;

    match query {
        Some("--extract") => {
            return extract::extract(rom, &header, &overlays, &files, Path::new("extracted"));
        }
        Some(query) => {
            print_matches(&files, &names, query);
            return Ok(());
        }
        None => {}
    }

    print_header(&header);
    match hd_rom::arm9_compressed_end(rom, &header) {
        Some(0) => println!("ARM9 sıkıştırılmış hayır"),
        Some(end) => println!("ARM9 sıkıştırılmış evet, bitişi {end:#010x}"),
        None => println!("ARM9 sıkıştırılmış bilinmiyor (bilgi bloğu bulunamadı)"),
    }
    println!("\n{} dosya, {} tanesi adlı", files.len(), names.len());
    print_overlays(&overlays, &files);
    Ok(())
}

fn print_header(header: &Header) {
    println!("ARM9 rom_offset    {:#010x}", header.rom_offset);
    println!("ARM9 entry_address {:#010x}", header.entry_address);
    println!("ARM9 ram_address   {:#010x}", header.ram_address);
    println!("ARM9 size          {:#010x}", header.size);
    match header.file_offset(header.entry_address) {
        Some(offset) => println!("ARM9 entry in file {offset:#010x}"),
        None => println!("ARM9 entry in file (ARM9 ikilisinin dışında)"),
    }
}

fn print_overlays(overlays: &[Overlay], files: &[Range<usize>]) {
    println!("\n{} overlay", overlays.len());
    println!("  id  ram         ram_size    rom_size     file");
    for o in overlays {
        let rom_size = match files.get(o.file_id as usize) {
            Some(range) => format!("{:#010x}", range.len()),
            None => "yok".to_string(),
        };
        println!(
            "{:>4}  {:#010x}  {:#010x}  {rom_size:<10}  {:>5}",
            o.id, o.ram_address, o.ram_size, o.file_id
        );
    }
}

fn print_matches(files: &[Range<usize>], names: &[(u16, String)], query: &str) {
    for (id, name) in names.iter().filter(|(_, name)| name.contains(query)) {
        match files.get(*id as usize) {
            Some(r) => println!("{id:>5}  {:#010x}..{:#010x}  {name}", r.start, r.end),
            None => println!("{id:>5}  (FAT kaydı yok)  {name}"),
        }
    }
}
