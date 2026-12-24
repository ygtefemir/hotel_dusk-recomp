//! What players need who start the program with a double click: a folder for
//! its files, a way to choose the ROM, and messages. Source of the calls:
//! docs.rs/rfd.

use crate::prepare;
use rfd::{FileDialog, MessageDialog, MessageLevel};
use std::fs;
use std::path::PathBuf;

const TITLE : &str = "Hotel Dusk";

/// Where all files of the program go. RecompLauncher chooses the folder, so
/// that it can keep the saved games; otherwise it is next to the program.
pub fn folder() -> Result<PathBuf, String> {
    let folder = match std::env::var_os("RECOMPLAUNCHER_DATA") {
        Some(folder) => PathBuf::from(folder),
        None => std::env::current_exe().map_err(|e| format!("programın yeri bilinmiyor: {e}"))?.with_file_name("data"),
    };
    fs::create_dir_all(&folder).map_err(|e| format!("{} oluşturulamadı: {e}", folder.display()))?;
    Ok(folder)
}

/// The ROM that was played last, or one that the player chooses now. None if
/// they close the dialog.
pub fn choose_rom() -> Result<Option<PathBuf>, String> {
    let memo = folder()?.join("rom.txt");
    if let Some(last) = fs::read_to_string(&memo).ok().map(PathBuf::from).filter(|path| path.is_file()) {
        return Ok(Some(last));
    }
    let title = "Hotel Dusk: Room 215 ROM'unu seç (Avrupa sürümü)";
    let Some(path) = FileDialog::new().set_title(title).add_filter("Nintendo DS ROM", &["nds"]).pick_file() else {
        return Ok(None);
    };
    prepare::code(&prepare::read(&path)?)?;
    // Without the memo the dialog only comes again next time
    if let Some(text) = path.to_str() {
        let _ = fs::write(memo, text);
    }
    Ok(Some(path))
}

/// Shows an error and waits until it is closed. Also keeps it in a file, which
/// can be sent to somebody who knows the program.
pub fn show(message : &str) {
    let file = folder().map(|folder| folder.join("hata.log"));
    let kept = file.is_ok_and(|file| fs::write(file, message).is_ok());
    // A program that installs games reads the message, nobody closes a dialog
    if std::env::var_os("RECOMPLAUNCHER_DATA").is_some() {
        return;
    }
    let hint = if kept { "\n\nBu mesaj data klasöründeki hata.log dosyasında da var." } else { "" };
    MessageDialog::new().set_level(MessageLevel::Error).set_title(TITLE).set_description(format!("{message}{hint}")).show();
}
