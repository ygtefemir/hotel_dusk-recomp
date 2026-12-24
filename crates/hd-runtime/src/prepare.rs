//! Gets the game ready on the PC of the player: translates the code in their
//! ROM and makes a library of it with the small C compiler that lies next to
//! the program. Nothing of this may ever be given to others.

use hd_recomp::modules::Module;
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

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
    hd_recomp::code(rom).map_err(|e| format!("ROM dosyası bozuk: {e}"))
}

fn is_known(rom : &[u8]) -> Result<(), String> {
    match hd_rom::game_code(rom) {
        Some(code) if code == *GAME => Ok(()),
        Some(code) if code.starts_with(&GAME[..3]) => {
            Err("bu ROM oyunun başka bir bölge sürümü, Avrupa sürümü (AWIP) gerekiyor".into())
        }
        _ => Err("bu dosya Hotel Dusk: Room 215 ROM'u değil".into()),
    }
}

/// The library for the code of a ROM in the folder `dir`. If it is not there yet it is
/// made, which takes some seconds; `progress` gets the part that is done and
/// what comes now.
pub fn library((modules, entry) : (Vec<Module>, u32), dir : &Path, progress : impl Fn(f32, &str)) -> Result<PathBuf, String> {
    let program = std::env::current_exe().map_err(|e| format!("programın yeri bilinmiyor: {e}"))?;

    // Another program or other code needs another library. Texts and pictures
    // of the ROM may change
    let mut hasher = DefaultHasher::new();
    read(&program)?.hash(&mut hasher);
    modules.iter().for_each(|module| (module.overlay, module.base, &module.code).hash(&mut hasher));
    let library = dir.join(format!("game-{:016x}.{}", hasher.finish(), std::env::consts::DLL_EXTENSION));
    if library.exists() {
        return Ok(library);
    }

    let work = dir.join("work");
    progress(0.1, "Oyunun kodu çevriliyor");
    clear(&work)?;
    let done = hd_recomp::translate::translate(&modules, entry, &work)?;
    if done.missing > 1 {
        eprintln!("{} fonksiyon çevrilemedi", done.missing);
    }
    for (name, content) in SOURCES {
        hd_recomp::extract::write(&work.join(name), content.as_bytes())?;
    }
    progress(0.6, "Çevrilen kod derleniyor");
    copy(&program.with_file_name(COMPILER), &work)?;
    let made = compile(&work)?;

    old_libraries(dir).for_each(|old| _ = fs::remove_file(old));
    // Only a complete library gets its name
    fs::rename(&made, &library).map_err(|e| format!("{} oluşturulamadı: {e}", library.display()))?;
    let _ = fs::remove_dir_all(&work);
    Ok(library)
}

/// Runs the compiler in the folder `work`, which has a copy of it and all
/// files: it cannot cope with every letter in a path, but with short names.
fn compile(work : &Path) -> Result<PathBuf, String> {
    const LIBRARY : &str = "game.dll";
    let list = fs::read_to_string(work.join("files.txt")).map_err(|e| format!("files.txt okunamadı: {e}"))?;
    let mut command = Command::new(work.join("tcc.exe"));
    command.args(["-B.", "-Iinclude", "-Llib", "-I.", "-shared", "-DHD_LIBRARY", "-o", LIBRARY, "hd_library.c"]);
    command.args(list.lines()).current_dir(work).stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW : u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let output = command.output().map_err(|e| format!("derleyici çalıştırılamadı: {e}"))?;
    if !output.status.success() {
        let text = String::from_utf8_lossy(&output.stderr);
        return Err(format!("çevrilen kod derlenemedi:\n{}", text.lines().take(10).collect::<Vec<_>>().join("\n")));
    }
    Ok(work.join(LIBRARY))
}

/// Libraries that an older program or another ROM left. One that is in use
/// cannot be removed, and stays.
fn old_libraries(dir : &Path) -> impl Iterator<Item = PathBuf> {
    let files = fs::read_dir(dir).into_iter().flatten().flatten().map(|entry| entry.path());
    files.filter(|path| {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        name.starts_with("game-") && path.extension().is_some_and(|end| end == std::env::consts::DLL_EXTENSION)
    })
}

pub fn read(path : &Path) -> Result<Vec<u8>, String> {
    fs::read(path).map_err(|e| format!("{} okunamadı: {e}", path.display()))
}

/// An empty folder with this name.
fn clear(dir : &Path) -> Result<(), String> {
    let result = if dir.exists() { fs::remove_dir_all(dir) } else { Ok(()) };
    result.and_then(|_| fs::create_dir_all(dir)).map_err(|e| format!("{} hazırlanamadı: {e}", dir.display()))
}

/// Copies what is in the folder `from`, also in folders inside of it.
fn copy(from : &Path, to : &Path) -> Result<(), String> {
    let error = |e| format!("{} kopyalanamadı: {e}", from.display());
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

    /// Only libraries of the game are old ones, nothing else in the folder.
    #[test]
    fn finds_old_libraries() {
        let dir = std::env::temp_dir().join(format!("hd-prepare-{}", std::process::id()));
        clear(&dir).unwrap();
        let old = format!("game-12.{}", std::env::consts::DLL_EXTENSION);
        for name in [&old, "game-12.sav", "rom.sav"] {
            fs::write(dir.join(name), "").unwrap();
        }
        assert_eq!(old_libraries(&dir).collect::<Vec<_>>(), [dir.join(&old)]);
        copy(&dir, &dir.with_extension("copy")).unwrap();
        assert!(dir.with_extension("copy").join("rom.sav").exists());
        clear(&dir).unwrap();
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        [dir.with_extension("copy"), dir].iter().for_each(|dir| fs::remove_dir_all(dir).unwrap());
    }
}
