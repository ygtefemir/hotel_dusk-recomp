//! Applies the patches of the player to the ROM in memory; the file stays as it
//! is. So a translation can be used without making a new ROM.
//!
//! Sources: `bps_spec.md` in github.com/Alcaro/Flips for BPS, and
//! zerosoft.zophar.net/ips.php for IPS.

use crate::prepare::read;
use hd_runtime::say;
use std::path::{Path, PathBuf};

/// The largest cards of the console.
const MAX_ROM : usize = 512 << 20;

/// Applies all patches in the folder in the order of their names. Without the
/// folder there are none.
pub fn apply_all(mut rom : Vec<u8>, folder : &Path) -> Result<Vec<u8>, String> {
    for path in patches(folder) {
        let patch = read(&path)?;
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        rom = apply(rom, &patch).map_err(|reason| say!("{name} yaması uygulanamadı: {reason}", "the patch {name} could not be applied: {reason}"))?;
        eprintln!("{}", say!("yama uygulandı: {name}", "patch applied: {name}"));
    }
    Ok(rom)
}

fn patches(folder : &Path) -> Vec<PathBuf> {
    let is_patch = |path : &PathBuf| path.extension().is_some_and(|end| ["bps", "ips"].iter().any(|known| end.eq_ignore_ascii_case(known)));
    let files = std::fs::read_dir(folder).into_iter().flatten().filter_map(|entry| Some(entry.ok()?.path()));
    let mut files : Vec<_> = files.filter(is_patch).collect();
    files.sort();
    files
}

/// The first bytes say which kind it is.
fn apply(rom : Vec<u8>, patch : &[u8]) -> Result<Vec<u8>, String> {
    let damaged = || say!("dosya bozuk", "the file is damaged");
    if patch.starts_with(b"BPS1") {
        bps(&rom, patch)
    } else if let Some(records) = patch.strip_prefix(b"PATCH") {
        ips(rom, records).ok_or_else(damaged)
    } else {
        Err(say!("BPS ya da IPS dosyası değil", "it is not a BPS or IPS file"))
    }
}

/// A BPS file knows which ROM it is for.
fn bps(rom : &[u8], patch : &[u8]) -> Result<Vec<u8>, String> {
    let damaged = || say!("dosya bozuk", "the file is damaged");
    const SUMS : usize = 12;
    let (content, sums) = patch.split_at_checked(patch.len().wrapping_sub(SUMS)).ok_or_else(damaged)?;
    let sum = |n : usize| u32::from_le_bytes(sums[n * 4..][..4].try_into().unwrap());
    if crc32fast::hash(&patch[..patch.len() - 4]) != sum(2) {
        return Err(damaged());
    }
    if crc32fast::hash(rom) != sum(0) {
        return Err(say!(
            "başka bir ROM için yapılmış (ya da ROM'da bu değişiklik zaten var)",
            "it was made for another ROM (or the ROM already has these changes)"
        ));
    }
    let result = steps(rom, &content[4..]).ok_or_else(damaged)?;
    if crc32fast::hash(&result) == sum(1) { Ok(result) } else { Err(damaged()) }
}

/// Makes the new file as the steps say it. None if one of them leads outside.
fn steps(source : &[u8], mut patch : &[u8]) -> Option<Vec<u8>> {
    let source_size = number(&mut patch)?;
    let size = number(&mut patch).filter(|size| *size <= MAX_ROM)?;
    let about = number(&mut patch)?;
    patch = patch.get(about..)?;
    let mut target = Vec::with_capacity(size);
    let (mut in_source, mut in_target) = (0_usize, 0_usize);
    while !patch.is_empty() {
        let step = number(&mut patch)?;
        let length = (step >> 2) + 1;
        if source_size != source.len() || length > size - target.len() {
            return None;
        }
        match step & 3 {
            0 => target.extend(source.get(target.len()..)?.get(..length)?),
            1 => target.extend(patch.split_off(..length)?),
            2 => {
                in_source = moved(in_source, number(&mut patch)?)?;
                target.extend(source.get(in_source..)?.get(..length)?);
                in_source += length;
            }
            _ => {
                in_target = moved(in_target, number(&mut patch)?)?;
                // It may go on into what it has just written
                for _ in 0..length {
                    target.push(*target.get(in_target)?);
                    in_target += 1;
                }
            }
        }
    }
    (target.len() == size).then_some(target)
}

/// The lowest bit of `way` is set if it goes back.
fn moved(from : usize, way : usize) -> Option<usize> {
    if way & 1 == 0 { from.checked_add(way >> 1) } else { from.checked_sub(way >> 1) }
}

fn number(patch : &mut &[u8]) -> Option<usize> {
    let (mut value, mut shift) = (0_usize, 1_usize);
    loop {
        let byte = *patch.split_off_first()? as usize;
        value = value.checked_add((byte & 0x7F).checked_mul(shift)?)?;
        if byte & 0x80 != 0 {
            return Some(value);
        }
        shift = shift.checked_mul(0x80)?;
        value = value.checked_add(shift)?;
    }
}

/// An IPS file cannot tell whether the ROM is the right one, and reaches only the
/// first 16 MB. None if it ends too early.
fn ips(mut rom : Vec<u8>, mut patch : &[u8]) -> Option<Vec<u8>> {
    let mut take = |count : usize| patch.split_off(..count).map(|bytes| bytes.iter().fold(0, |all, byte| all << 8 | *byte as usize));
    const END : usize = 0x45_4F46; // "EOF"
    loop {
        let at = take(3)?;
        if at == END {
            break;
        }
        let length = take(2)?;
        // Without a length it is one byte that is repeated
        let (length, repeated) = if length == 0 { (take(2)?, Some(take(1)? as u8)) } else { (length, None) };
        if rom.len() < at + length {
            rom.resize(at + length, 0);
        }
        for place in &mut rom[at..at + length] {
            *place = match repeated {
                Some(byte) => byte,
                None => take(1)? as u8,
            };
        }
    }
    // Some files end with the size of the result
    if let Some(size) = take(3) {
        rom.truncate(size);
    }
    Some(rom)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encoded(mut value : usize) -> Vec<u8> {
        let mut bytes = Vec::new();
        loop {
            let low = value as u8 & 0x7F;
            value >>= 7;
            if value == 0 {
                bytes.push(0x80 | low);
                return bytes;
            }
            bytes.push(low);
            value -= 1;
        }
    }

    /// A BPS file with these steps; a step is its kind, its length and what follows.
    fn file(source : &[u8], target : &[u8], steps : &[(usize, usize, Vec<u8>)]) -> Vec<u8> {
        let mut patch = [b"BPS1".to_vec(), encoded(source.len()), encoded(target.len()), encoded(2), b"xx".to_vec()].concat();
        for (kind, length, rest) in steps {
            patch.extend(encoded((length - 1) << 2 | kind));
            patch.extend(rest);
        }
        patch.extend(crc32fast::hash(source).to_le_bytes());
        patch.extend(crc32fast::hash(target).to_le_bytes());
        patch.extend(crc32fast::hash(&patch).to_le_bytes());
        patch
    }

    /// Large numbers need several bytes, and there is only one way to write each.
    #[test]
    fn numbers() {
        for value in [0, 1, 127, 128, 129, 16511, 16512, 1 << 27] {
            assert_eq!(number(&mut &encoded(value)[..]), Some(value));
        }
        assert_eq!([number(&mut &[1, 2][..]), number(&mut &[0x7F; 20][..])], [None, None]);
    }

    /// All four kinds of steps, back and forth, also a copy of what it writes.
    #[test]
    fn every_step() {
        let (source, target) = (b"Hotel Dusk", b"HotDuskotelababab!");
        let steps = [
            (0, 3, vec![]),
            (2, 4, encoded(6 << 1)),
            (2, 4, encoded(9 << 1 | 1)),
            (1, 2, b"ab".to_vec()),
            (3, 4, encoded(11 << 1)),
            (1, 1, b"!".to_vec()),
        ];
        let patch = file(source, target, &steps);
        assert_eq!(apply(source.to_vec(), &patch).unwrap(), target);
        // Another ROM, a changed patch, and one that is cut off
        assert!(apply(target.to_vec(), &patch).unwrap_err().contains("başka bir ROM"));
        let mut changed = patch.clone();
        changed[12] ^= 1;
        assert!(apply(source.to_vec(), &changed).unwrap_err().contains("bozuk"));
        assert!((0..patch.len()).all(|end| apply(source.to_vec(), &patch[..end]).is_err()));
    }

    /// Steps that lead outside of the files are an error and no crash.
    #[test]
    fn steps_that_go_outside() {
        let bad = [
            (0, 11, vec![]),
            (2, 1, encoded(10 << 1)),
            (2, 1, encoded(1 << 1 | 1)),
            (3, 1, encoded(0)),
            (1, 9, b"short".to_vec()),
            (0, 3, vec![]),
        ];
        for step in bad {
            let patch = file(b"Hotel Dusk", &[b'x'; 20], &[step]);
            assert!(apply(b"Hotel Dusk".to_vec(), &patch).unwrap_err().contains("bozuk"));
        }
    }

    /// Bytes, a repeated byte, one behind the end, and the size at the end.
    #[test]
    fn ips_file() {
        let patch = b"PATCH\0\0\x01\0\x02op\0\0\x04\0\0\0\x02-\0\0\x07\0\x01!EOF";
        assert_eq!(apply(b"Hotel".to_vec(), patch).unwrap(), b"Hope--\0!");
        assert_eq!(apply(b"Hotel".to_vec(), &[&patch[..], b"\0\0\x04"].concat()).unwrap(), b"Hope");
        assert!((0..patch.len()).all(|end| apply(b"Hotel".to_vec(), &patch[..end]).is_err()));
    }

    /// Only patches are used, one after the other by their names, and a
    /// message says which one is wrong.
    #[test]
    fn folder() {
        let folder = std::env::temp_dir().join(format!("hd-patches-{}", std::process::id()));
        assert_eq!(apply_all(b"Hotel".to_vec(), &folder).unwrap(), b"Hotel");
        std::fs::create_dir_all(&folder).unwrap();
        for (name, content) in [("2.ips", &b"PATCH\0\0\0\0\x01NEOF"[..]), ("1.IPS", b"PATCH\0\0\0\0\x02MoEOF"), ("read.me", b"")] {
            std::fs::write(folder.join(name), content).unwrap();
        }
        assert_eq!(apply_all(b"Hotel".to_vec(), &folder).unwrap(), b"Notel");
        std::fs::write(folder.join("3.bps"), "").unwrap();
        assert!(apply_all(b"Hotel".to_vec(), &folder).unwrap_err().contains("3.bps"));
        std::fs::remove_dir_all(folder).unwrap();
    }
}
