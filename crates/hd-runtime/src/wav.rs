//! Writes the sound of a run to a file, to listen to it later.

use hd_runtime::{SAMPLE_RATE, SoundOutput};
use std::fs::File;
use std::io::{Result, Seek, SeekFrom, Write};

/// Bytes of one left and one right level.
const FRAME : u32 = 4;

/// Writes the sound to a file while it comes in. The file is complete at any
/// time, because nobody tells when the game is about to end.
pub fn save_sound(path : &str) -> Result<SoundOutput> {
    let mut file = File::create(path)?;
    file.write_all(&header(0))?;
    let path = path.to_string();
    let (mut size, mut failed) = (0, false);
    Ok(Box::new(move |samples| {
        if failed {
            return;
        }
        size += samples.len() as u32 * FRAME;
        if let Err(error) = append(&mut file, samples, size) {
            eprintln!("{path} yazılamadı: {error}");
            failed = true;
        }
    }))
}

/// Adds samples at the end, then corrects the size at the start.
fn append(file : &mut (impl Write + Seek), samples : &[[i16; 2]], size : u32) -> Result<()> {
    let bytes : Vec<u8> = samples.iter().flatten().flat_map(|level| level.to_le_bytes()).collect();
    file.seek(SeekFrom::End(0))?;
    file.write_all(&bytes)?;
    file.seek(SeekFrom::Start(0))?;
    file.write_all(&header(size))
}

/// The start of a WAV file with 16 bits per level, left and right, and `size`
/// bytes of sound.
fn header(size : u32) -> Vec<u8> {
    let words = |words : &[u32]| words.iter().flat_map(|word| word.to_le_bytes()).collect::<Vec<u8>>();
    let mut header = b"RIFF".to_vec();
    header.extend(words(&[36 + size]));
    header.extend(b"WAVEfmt ");
    // Size of this part, format 1 (plain) with 2 channels, rate, bytes per
    // second, then bytes per frame and bits per level
    header.extend(words(&[16, 2 << 16 | 1, SAMPLE_RATE, SAMPLE_RATE * FRAME, 16 << 16 | FRAME]));
    header.extend(b"data");
    header.extend(words(&[size]));
    header
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sizes in the header have to match the length of the file after
    /// every piece.
    #[test]
    fn file_is_complete_after_every_piece() {
        let mut file = std::io::Cursor::new(header(0));
        append(&mut file, &[[1, -1]], 4).unwrap();
        append(&mut file, &[[0x1234, 0]], 8).unwrap();
        let file = file.into_inner();
        let word = |at : usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap());
        assert_eq!((file.len(), word(4), word(40)), (44 + 8, 44, 8));
        assert_eq!(file[44..], [1, 0, 0xFF, 0xFF, 0x34, 0x12, 0, 0]);
    }
}
