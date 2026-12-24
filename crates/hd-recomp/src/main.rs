use hd_recomp::{code, disasm, extract, scan, translate};
use hd_rom::{Header, Overlay};
use std::ops::Range;
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "kullanım:
  hd-recomp <rom.nds>                                     özet
  hd-recomp <rom.nds> <ad>                                dosya ara
  hd-recomp <rom.nds> --extract                           kodu çıkar
  hd-recomp <rom.nds> --scan                              fonksiyonları tara, eksikleri say
  hd-recomp <rom.nds> --translate                         bütün fonksiyonları C'ye çevir
  hd-recomp <rom.nds> --disasm <adres> [sayı] [overlay]   komutları listele";

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let Some(path) = args.next() else {
        eprintln!("{USAGE}");
        return ExitCode::FAILURE;
    };
    let args: Vec<String> = args.map(|a| a.to_string_lossy().into_owned()).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();

    let rom = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) => {
            eprintln!("{} okunamadı: {e}", path.display());
            return ExitCode::FAILURE;
        }
    };

    match run(&rom, &args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

/// Runs the command described in `USAGE`; `args` is everything after the ROM.
fn run(rom: &[u8], args: &[&str]) -> Result<(), String> {
    let header = hd_rom::init(rom).ok_or("dosya header için çok kısa")?;
    let files = hd_rom::files(rom, &header).ok_or("FAT okunamadı")?;
    let names = hd_rom::file_names(rom, &header).ok_or("FNT okunamadı")?;

    let overlays = hd_rom::overlays(rom, &header).ok_or("overlay tablosu okunamadı")?;

    match args {
        ["--extract"] => {
            return extract::extract(rom, &header, &overlays, &files, Path::new("extracted"));
        }
        ["--translate"] => {
            let (modules, entry) = code(rom)?;
            let dir = Path::new("generated");
            let done = translate::translate(&modules, entry, dir)?;
            println!("{} fonksiyon çevrildi, {} tanesi eksik komut yüzünden boş bırakıldı", done.functions, done.missing);
            println!("{}: {} dosya, {} tanesi değişti", dir.display(), done.files, done.changed);
            return Ok(());
        }
        ["--scan"] => {
            let (modules, entry) = code(rom)?;
            scan::report(&modules, &scan::find_functions(&modules, entry));
            return Ok(());
        }
        ["--disasm", addr, rest @ ..] if rest.len() <= 2 => {
            let addr = u32::from_str_radix(addr.trim_start_matches("0x"), 16)
                .map_err(|_| format!("geçersiz adres: {addr}"))?;
            let number = |text: &&str| text.parse().map_err(|_| format!("geçersiz sayı: {text}"));
            let count = rest.first().map(number).transpose()?.unwrap_or(16);
            let (code, base) = match rest.get(1).map(number).transpose()? {
                Some(id) => {
                    let overlay = overlays.get(id).ok_or_else(|| format!("overlay {id} yok"))?;
                    (extract::overlay_code(rom, overlay, &files)?, overlay.ram_address)
                }
                None => (extract::arm9_code(rom, &header)?, header.ram_address),
            };
            return disasm::disasm(&code, base, addr, count);
        }
        [query] if !query.starts_with("--") => {
            print_matches(&files, &names, query);
            return Ok(());
        }
        [] => {}
        _ => return Err(USAGE.to_string()),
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
