//! The chip on the card that keeps saved games, kept in a file on the PC.
//!
//! The game asks for 256 KB of FLASH (type 0x1202 at 0x02066fb0). Its requests
//! were read from the functions at 0x020cd3f8-0x020ce534. The file has the
//! bytes of the chip and nothing else.

use super::Reply;
use crate::Memory;
use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind, Seek, SeekFrom, Write};
use std::path::PathBuf;

pub const CHANNEL : u32 = 11;

const TYPE : u32 = 0x1202;
const SIZE : usize = 1 << 18;
/// What the chip contains before anything is written to it. GBATEK says this
/// about the chips in "GBA Cart Backup Flash ROM"; assumed to be the same here.
const ERASED : u8 = 0xFF;

// The request block, by offset
const RESULT : u32 = 0;
const CHIP_TYPE : u32 = 4;
const SOURCE : u32 = 12;
const TARGET : u32 = 16;
const LENGTH : u32 = 20;

// Commands. The game uses no others.
const SET_BLOCK : u32 = 0;
const IDENTIFY : u32 = 2;
const READ : u32 = 6;
const WRITE : u32 = 7;
const VERIFY : u32 = 9;

const DONE : u32 = 0;
/// The game tries again after this result (0x020ce4b4), and gives up after a
/// number of times.
const FAILED : u32 = 4;

pub struct Save {
    data : Vec<u8>,
    /// Without a file the data is lost at the end.
    path : Option<PathBuf>,
    /// The next message is the address of the request block.
    block_follows : bool,
    /// The game describes its requests here.
    block : Option<u32>,
}

impl Default for Save {
    fn default() -> Save {
        Save { data : vec![ERASED; SIZE], path : None, block_follows : false, block : None }
    }
}

impl Save {
    /// Uses the file at `path`. It is only created when the game saves.
    pub fn open(path : PathBuf) -> Result<Save, String> {
        let mut save = Save::default();
        match fs::read(&path) {
            Ok(data) if data.len() == SIZE => save.data = data,
            Ok(data) => return Err(crate::say!(
                    "{}: kayıt {SIZE} bayt olmalı, bu {} bayt",
                    "{}: a save has {SIZE} bytes, this has {}", path.display(), data.len())),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(crate::say!("{} okunamadı: {e}", "{} could not be read: {e}", path.display())),
        }
        save.path = Some(path);
        Ok(save)
    }

    /// Changes the chip and the file. If the file fails, so that nothing would
    /// be saved, the chip stays as it was.
    fn write(&mut self, at : usize, bytes : &[u8]) -> io::Result<()> {
        let mut new = self.data.clone();
        new[at..at + bytes.len()].copy_from_slice(bytes);
        if let Some(path) = &self.path {
            let mut file = OpenOptions::new().write(true).create(true).truncate(false).open(path)?;
            if file.metadata()?.len() == SIZE as u64 {
                file.seek(SeekFrom::Start(at as u64))?;
                file.write_all(bytes)?;
            } else {
                file.write_all(&new)?;
            }
        }
        self.data = new;
        Ok(())
    }
}

/// Carries out a request and leaves the result in the request block.
pub(super) fn answer(mem : &mut Memory, data : u32) -> Reply {
    if std::mem::take(&mut mem.arm7.save.block_follows) {
        mem.arm7.save.block = Some(data);
        mem.write32(data + RESULT, DONE);
        return Reply::Send(SET_BLOCK);
    }
    if data == SET_BLOCK {
        mem.arm7.save.block_follows = true;
        return Reply::Nothing;
    }
    let Some(block) = mem.arm7.save.block else { return Reply::Unknown };
    let [source, target, length] = [SOURCE, TARGET, LENGTH].map(|field| mem.read32(block + field));
    let result = match data {
        IDENTIFY if mem.read32(block + CHIP_TYPE) == TYPE => DONE,
        READ => {
            for n in 0..length {
                let byte = mem.arm7.save.data[range(source, length).start + n as usize];
                mem.write8(target + n, byte);
            }
            DONE
        }
        WRITE => {
            let bytes = bytes(mem, source, length);
            match mem.arm7.save.write(range(target, length).start, &bytes) {
                Ok(()) => DONE,
                Err(e) => {
                    eprintln!("arm7  oyun kaydedilemedi: {e}");
                    FAILED
                }
            }
        }
        VERIFY if bytes(mem, source, length) == mem.arm7.save.data[range(target, length)] => DONE,
        VERIFY => FAILED,
        _ => return Reply::Unknown,
    };
    mem.write32(block + RESULT, result);
    Reply::Send(data)
}

/// Part of the chip. The game checks the end of the chip itself (0x02066fdc).
fn range(start : u32, length : u32) -> std::ops::Range<usize> {
    let (start, end) = (start as usize, start as usize + length as usize);
    assert!(end <= SIZE, "kayıt çipinde {start:#x}-{end:#x} yok");
    start..end
}

fn bytes(mem : &mut Memory, addr : u32, length : u32) -> Vec<u8> {
    (0..length).map(|n| mem.read8(addr + n)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLOCK : u32 = 0x0200_0000;
    const BUFFER : u32 = 0x0200_1000;

    fn memory(save : Save) -> Memory {
        let mut mem = Memory::default();
        mem.arm7.save = save;
        assert_eq!(answer(&mut mem, SET_BLOCK), Reply::Nothing);
        assert_eq!(answer(&mut mem, BLOCK), Reply::Send(SET_BLOCK));
        mem
    }

    /// Sends a request about 4 bytes and returns the result.
    fn request(mem : &mut Memory, command : u32, source : u32, target : u32) -> u32 {
        for (field, value) in [(RESULT, 99), (SOURCE, source), (TARGET, target), (LENGTH, 4)] {
            mem.write32(BLOCK + field, value);
        }
        assert_eq!(answer(mem, command), Reply::Send(command));
        mem.read32(BLOCK + RESULT)
    }

    /// An own file for each test, removed at the start and by the test itself.
    fn file(name : &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("hd-runtime-{}-{name}.sav", std::process::id()));
        let _ = fs::remove_file(&path);
        path
    }

    /// Only the chip of this game is recognized, and unknown commands are not
    /// answered.
    #[test]
    fn identifies_the_chip() {
        let mut mem = memory(Save::default());
        mem.write32(BLOCK + CHIP_TYPE, TYPE);
        assert_eq!(request(&mut mem, IDENTIFY, 0, 0), DONE);
        mem.write32(BLOCK + CHIP_TYPE, 0x1001);
        assert_eq!(answer(&mut mem, IDENTIFY), Reply::Unknown);
        assert_eq!(answer(&mut mem, 8), Reply::Unknown);
    }

    /// Reading does not create the file. What was written is there when the
    /// file is opened again, and its neighbours are still erased.
    #[test]
    fn written_data_survives_a_restart() {
        let path = file("restart");
        let mut mem = memory(Save::open(path.clone()).unwrap());
        assert_eq!(request(&mut mem, READ, 0x100, BUFFER), DONE);
        assert_eq!(mem.read32(BUFFER), 0xFFFF_FFFF);
        assert!(!path.exists());

        // The first write creates the file, the second changes a part of it
        for (at, value) in [(0x100, 0x1234_5678), (0x3_FFFC, 0xCAFE_F00D)] {
            mem.write32(BUFFER, value);
            assert_eq!(request(&mut mem, WRITE, BUFFER, at), DONE);
        }

        let mut mem = memory(Save::open(path.clone()).unwrap());
        let mut read = |at| {
            assert_eq!(request(&mut mem, READ, at, BUFFER), DONE);
            mem.read32(BUFFER)
        };
        assert_eq!([0xFC, 0x100, 0x104, 0x3_FFFC].map(&mut read), [u32::MAX, 0x1234_5678, u32::MAX, 0xCAFE_F00D]);
        assert_eq!(fs::metadata(&path).unwrap().len(), SIZE as u64);
        fs::remove_file(path).unwrap();
    }

    /// The game compares after writing; a difference must be noticed.
    #[test]
    fn verify_finds_differences() {
        let mut mem = memory(Save::default());
        mem.write32(BUFFER, 7);
        assert_eq!(request(&mut mem, VERIFY, BUFFER, 0), FAILED);
        assert_eq!(request(&mut mem, WRITE, BUFFER, 0), DONE);
        assert_eq!(request(&mut mem, VERIFY, BUFFER, 0), DONE);
    }

    /// If the file cannot be written the game hears about it.
    #[test]
    fn failed_write_is_reported_to_the_game() {
        let path = file("missing").join("no such directory");
        let mut mem = memory(Save::open(path).unwrap());
        assert_eq!(request(&mut mem, WRITE, BUFFER, 0), FAILED);
        assert_eq!(request(&mut mem, VERIFY, BUFFER, 0), FAILED);
    }

    /// A file of another size may be something else, so it is not touched.
    #[test]
    fn file_of_another_size_is_refused() {
        let path = file("size");
        fs::write(&path, "something else").unwrap();
        assert!(Save::open(path.clone()).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"something else");
        fs::remove_file(path).unwrap();
    }
}
