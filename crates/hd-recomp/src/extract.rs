//! Writes the decompressed ARM9 binary and overlays to disk.

use hd_rom::{Header, Overlay, lzrev};
use std::fs;
use std::ops::Range;
use std::path::Path;

pub fn extract(
    rom: &[u8],
    header: &Header,
    overlays: &[Overlay],
    files: &[Range<usize>],
    dir: &Path,
) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("{} oluşturulamadı: {e}", dir.display()))?;

    for overlay in overlays {
        let code = overlay_code(rom, overlay, files)?;
        write(&dir.join(format!("overlay_{:02}.bin", overlay.id)), &code)?;
    }
    println!("{} overlay açıldı, boyutlar tabloyla aynı", overlays.len());

    let arm9 = arm9_code(rom, header)?;
    write(&dir.join("arm9.bin"), &arm9)?;
    println!("arm9.bin: {:#x} bayt (ROM'da {:#x})", arm9.len(), header.size);
    Ok(())
}

/// The overlay as it appears in RAM; its size must match the overlay table.
pub fn overlay_code(rom: &[u8], overlay: &Overlay, files: &[Range<usize>]) -> Result<Vec<u8>, String> {
    let id = overlay.id;
    let stored = files
        .get(overlay.file_id as usize)
        .and_then(|range| rom.get(range.clone()))
        .ok_or_else(|| format!("overlay {id}: dosyası bulunamadı"))?;
    let ram_size = overlay.ram_size as usize;
    if stored.len() == ram_size {
        return Ok(stored.to_vec());
    }
    let code = lzrev::decompress(stored).ok_or_else(|| format!("overlay {id}: LZrev açılamadı"))?;
    if code.len() != ram_size {
        return Err(format!(
            "overlay {id}: {:#x} bayt çıktı, tabloda {ram_size:#x}",
            code.len()
        ));
    }
    Ok(code)
}

pub fn arm9_code(rom: &[u8], header: &Header) -> Result<Vec<u8>, String> {
    let stored = hd_rom::arm9(rom, header).ok_or("ARM9 ROM'un dışına taşıyor")?;
    let end = hd_rom::arm9_compressed_end(rom, header)
        .ok_or("ARM9: bilgi bloğu yok, sıkıştırma durumu bilinmiyor")?;
    if end == 0 {
        return Ok(stored.to_vec());
    }
    // Anything after the compressed part would need separate handling
    if end.checked_sub(header.ram_address) != Some(header.size) {
        return Err(format!("ARM9: sıkıştırılmış kısmın bitişi beklenmedik: {end:#010x}"));
    }
    lzrev::decompress(stored).ok_or_else(|| "ARM9: LZrev açılamadı".to_string())
}

pub fn write(path: &Path, data: &[u8]) -> Result<(), String> {
    fs::write(path, data).map_err(|e| format!("{} yazılamadı: {e}", path.display()))
}
