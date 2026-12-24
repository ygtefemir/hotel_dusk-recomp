//! Gets the game ready on the PC of the player: translates the code in their
//! ROM and makes a library of it with the small C compiler that lies next to
//! the program. Nothing of this may ever be given to others.

use hd_recomp::modules::Module;
use hd_runtime::say;
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use zip::ZipArchive;

/// The European version, the only one whose addresses the runtime knows.
const GAME : &[u8; 4] = b"AWIP";

/// Folder of the compiler, next to the program.
const COMPILER : &str = "tcc";

/// Parts of the runtime that are compiled together with the game.
const SOURCES : [(&str, &str); 2] = [
    ("hd_runtime.h", include_str!("../include/hd_runtime.h")),
    ("hd_library.c", include_str!("../include/hd_library.c")),
];

/// The code in the ROM and where it starts, or why the ROM cannot be used.
pub fn code(rom : &[u8]) -> Result<(Vec<Module>, u32), String> {
    is_known(rom)?;
    hd_recomp::code(rom).map_err(|e| {
        eprintln!("{e}");
        say!("ROM dosyası bozuk", "the ROM file is damaged")
    })
}

fn is_known(rom : &[u8]) -> Result<(), String> {
    match hd_rom::game_code(rom) {
        Some(code) if code == *GAME => Ok(()),
        Some(code) if code.starts_with(&GAME[..3]) => {
            Err(say!(
                "bu ROM oyunun başka bir bölge sürümü, Avrupa sürümü (AWIP) gerekiyor",
                "this ROM is the game for another region, the European version (AWIP) is needed"
            ))
        }
        _ => Err(say!("bu dosya Hotel Dusk: Room 215 ROM'u değil", "this file is not a ROM of Hotel Dusk: Room 215")),
    }
}

/// The library for the code of a ROM, in the folder `dir`. If it is not there
/// yet it is made, which takes some seconds; `progress` gets the part that is
/// done and what comes now.
pub fn library((modules, entry) : (Vec<Module>, u32), dir : &Path, progress : impl Fn(f32, &str)) -> Result<PathBuf, String> {
    let program = std::env::current_exe().map_err(|e| say!("programın yeri bilinmiyor: {e}", "the program does not know where it is: {e}"))?;
    // Copies of the saved games leave out what is in a folder with this name
    let dir = dir.join("cache");
    // RecompLauncher waits for a file whose name it knows, so what the library
    // belongs to is in a file of its own
    let (library, note) = (dir.join("game.dll"), dir.join("game.txt"));

    // Another program or other code needs another library. Texts and pictures
    // of the ROM may change
    let mut hasher = DefaultHasher::new();
    read(&program)?.hash(&mut hasher);
    modules.iter().for_each(|module| (module.overlay, module.base, &module.code).hash(&mut hasher));
    let key = format!("{:016x}", hasher.finish());
    if library.exists() && fs::read_to_string(&note).is_ok_and(|text| text == key) {
        progress(1.0, "Already built"); // words that RecompLauncher knows
        return Ok(library);
    }

    let work = dir.join("work");
    progress(0.1, &say!("Oyunun kodu çevriliyor", "Translating the game"));
    clear(&work)?;
    let done = hd_recomp::translate::translate(&modules, entry, &work)?;
    if done.missing > 1 {
        eprintln!("{} fonksiyon çevrilemedi", done.missing);
    }
    for (name, content) in SOURCES {
        hd_recomp::extract::write(&work.join(name), content.as_bytes())?;
    }
    progress(0.6, &say!("Çevrilen kod derleniyor", "Compiling the translated code"));
    copy(&program.with_file_name(COMPILER), &work)?;
    let made = compile(&work)?;

    // Only a complete library gets its name, and the note comes last. The old
    // library cannot be replaced while another window plays with it
    let error = |e| say!("{} yazılamadı: {e}", "{} could not be written: {e}", library.display());
    let _ = fs::remove_file(&note);
    fs::rename(&made, &library).and_then(|_| fs::write(&note, key)).map_err(error)?;
    let _ = fs::remove_dir_all(&work);
    progress(1.0, &say!("Hazır", "Ready"));
    Ok(library)
}

/// Runs the compiler in the folder `work`, which has a copy of it and all
/// files: it cannot cope with every letter in a path, but with short names.
fn compile(work : &Path) -> Result<PathBuf, String> {
    const LIBRARY : &str = "game.dll";
    let list = fs::read_to_string(work.join("files.txt")).map_err(|e| say!("files.txt okunamadı: {e}", "files.txt could not be read: {e}"))?;
    let mut command = Command::new(work.join("tcc.exe"));
    command.args(["-B.", "-Iinclude", "-Llib", "-I.", "-shared", "-DHD_LIBRARY", "-o", LIBRARY, "hd_library.c"]);
    command.args(list.lines()).current_dir(work).stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW : u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let output = command.output().map_err(|e| say!("derleyici çalıştırılamadı: {e}", "the compiler does not run: {e}"))?;
    if !output.status.success() {
        let text = String::from_utf8_lossy(&output.stderr);
        let text = text.lines().take(9).collect::<Vec<_>>().join("\n");
        return Err(say!("çevrilen kod derlenemedi:\n{text}", "the translated code could not be compiled:\n{text}"));
    }
    Ok(work.join(LIBRARY))
}

/// The files that can hold the game.
pub const ROMS : [&str; 2] = ["nds", "zip"];

/// Reads a ROM, also out of a zip: the first file in there that is one.
pub fn read_rom(path : &Path) -> Result<Vec<u8>, String> {
    let data = read(path)?;
    if !data.starts_with(b"PK") {
        return Ok(data);
    }
    unpack(&data).map_err(|e| say!("{} açılamadı: {e}", "{} could not be unpacked: {e}", path.display()))
}

/// Source of the calls: docs.rs/zip.
fn unpack(data : &[u8]) -> Result<Vec<u8>, String> {
    // The largest cards of the console; the size in the zip may be a lie
    const MAX_ROM : u64 = 512 << 20;
    let mut archive = ZipArchive::new(Cursor::new(data)).map_err(|e| e.to_string())?;
    for number in 0..archive.len() {
        let file = archive.by_index(number).map_err(|e| e.to_string())?;
        if !file.name().is_ok_and(|name| name.to_lowercase().ends_with(".nds")) {
            continue;
        }
        let mut rom = Vec::new();
        file.take(MAX_ROM).read_to_end(&mut rom).map_err(|e| e.to_string())?;
        return Ok(rom);
    }
    Err(say!("içinde .nds dosyası yok", "there is no .nds file in it"))
}

pub fn read(path : &Path) -> Result<Vec<u8>, String> {
    fs::read(path).map_err(|e| say!("{} okunamadı: {e}", "{} could not be read: {e}", path.display()))
}

/// An empty folder with this name.
fn clear(dir : &Path) -> Result<(), String> {
    let result = if dir.exists() { fs::remove_dir_all(dir) } else { Ok(()) };
    result.and_then(|_| fs::create_dir_all(dir)).map_err(|e| say!("{} hazırlanamadı: {e}", "{} could not be made: {e}", dir.display()))
}

/// Copies what is in the folder `from`, also in folders inside of it.
fn copy(from : &Path, to : &Path) -> Result<(), String> {
    let error = |e| say!("{} kopyalanamadı: {e}", "{} could not be copied: {e}", from.display());
    fs::create_dir_all(to).map_err(error)?;
    for entry in fs::read_dir(from).map_err(error)? {
        let entry = entry.map_err(error)?;
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target).map_err(error)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// Another game and another region get an explanation of their own.
    #[test]
    fn only_the_known_rom() {
        let rom = |code : &[u8]| [&[0; 12], code, &[0; 16]].concat();
        assert_eq!(is_known(&rom(b"AWIP")), Ok(()));
        assert!(is_known(&rom(b"AWIE")).unwrap_err().contains("bölge"));
        assert!(is_known(&rom(b"ABCP")).unwrap_err().contains("değil"));
        assert!(is_known(&[0; 5]).is_err());
        // Right game, but the rest of the file is missing
        assert!(code(&rom(b"AWIP")).is_err_and(|e| e.contains("bozuk")));
    }

    /// The ROM is found in a zip behind another file, and only there.
    #[test]
    fn rom_in_a_zip() {
        let zip = |names : [&str; 2]| {
            let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
            for name in names {
                writer.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
                writer.write_all(name.repeat(100).as_bytes()).unwrap();
            }
            writer.finish().unwrap().into_inner()
        };
        assert_eq!(unpack(&zip(["read.me", "x/Game.NDS"])), Ok("x/Game.NDS".repeat(100).into_bytes()));
        assert!(unpack(&zip(["read.me", "nds"])).is_err_and(|e| e.contains(".nds")));
        assert!(unpack(b"PK").is_err());
    }

    /// Folders are copied with what is in them, and emptied.
    #[test]
    fn folders() {
        let dir = std::env::temp_dir().join(format!("hd-prepare-{}", std::process::id()));
        clear(&dir.join("from/inside")).unwrap();
        fs::write(dir.join("from/inside/file"), "x").unwrap();
        copy(&dir.join("from"), &dir.join("to")).unwrap();
        assert_eq!(fs::read_to_string(dir.join("to/inside/file")).unwrap(), "x");
        clear(&dir).unwrap();
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        fs::remove_dir_all(dir).unwrap();
    }
}
