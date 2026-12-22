//! The game card. Source: GBATEK, "DS Cartridge Protocol".

use std::collections::VecDeque;

/// Reading below this address gives data from 0x8000-0x81FF.
const FIRST_READABLE : usize = 0x8000;

/// A read never leaves the block of this size it started in.
const BLOCK : usize = 0x1000;

#[derive(Default)]
pub struct Card {
    rom : Vec<u8>,
    /// The answer to the last command, as far as it was not read yet.
    data : VecDeque<u32>,
}

impl Card {
    pub fn new(rom : Vec<u8>) -> Card {
        Card { rom, data : VecDeque::new() }
    }

    /// Manufacturer (Macronix), size in megabytes minus 1, and flags. The size
    /// is that of the ROM; the rest is what GBATEK lists for other cards of
    /// 128 MB, the real value of this game was not checked.
    pub fn chip_id(&self) -> u32 {
        let megabytes = (self.rom.len() as u32).div_ceil(1 << 20).clamp(1, 0x80);
        0x8000_00C2 | (megabytes - 1) << 8
    }

    /// Runs a command. `block_size` is the field of ROMCTRL that tells how
    /// many bytes the game will read.
    pub fn command(&mut self, command : [u8; 8], block_size : u32) {
        let words = match block_size {
            0 => 0,
            7 => 1,
            n => 0x40 << n,
        };
        self.data = match command[0] {
            0xB7 => {
                let addr = u32::from_be_bytes([command[1], command[2], command[3], command[4]]);
                (0..words).map(|n| self.word(addr as usize, n * 4)).collect()
            }
            0xB8 => vec![self.chip_id(); words].into(),
            _ => panic!("kart komutu {command:02x?} henüz yok"),
        };
    }

    /// The word `offset` bytes after `addr`.
    fn word(&self, addr : usize, offset : usize) -> u32 {
        assert!(self.rom.len() > FIRST_READABLE + 0x200, "kartta ROM yok");
        u32::from_le_bytes(std::array::from_fn(|n| {
            let at = addr - addr % BLOCK + (addr + offset + n) % BLOCK;
            let at = at % self.rom.len();
            self.rom[if at < FIRST_READABLE { FIRST_READABLE + at % 0x200 } else { at }]
        }))
    }

    pub fn has_data(&self) -> bool {
        !self.data.is_empty()
    }

    pub fn next_word(&mut self) -> Option<u32> {
        self.data.pop_front()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(card : &mut Card, addr : u32, block_size : u32) -> Vec<u32> {
        let [a, b, c, d] = addr.to_be_bytes();
        card.command([0xB7, a, b, c, d, 0, 0, 0], block_size);
        std::iter::from_fn(|| card.next_word()).collect()
    }

    /// Reads stay within their block, repeat after the end of the ROM and
    /// cannot see its beginning.
    #[test]
    fn read_addresses() {
        // Every word holds its own address
        let mut card = Card::new((0..0x4000u32).flat_map(|n| (n * 4).to_le_bytes()).collect());
        assert_eq!(read(&mut card, 0x9000, 7), [0x9000]);
        let words = read(&mut card, 0x9F00, 1);
        assert_eq!((words.len(), words[0x3F], words[0x40]), (0x80, 0x9FFC, 0x9000));
        assert_eq!(read(&mut card, 0x1_9000, 7), [0x9000]);
        assert_eq!(read(&mut card, 0x1234, 7), [0x8034]);
        assert_eq!(read(&mut card, 0x9000, 0), []);
    }

    /// The identification contains the size, and is repeated.
    #[test]
    fn chip_id_of_128_megabytes() {
        let mut card = Card::new(vec![0; 128 << 20]);
        assert_eq!(card.chip_id(), 0x8000_7FC2);
        card.command([0xB8, 0, 0, 0, 0, 0, 0, 0], 7);
        assert_eq!((card.next_word(), card.next_word()), (Some(0x8000_7FC2), None));
    }
}
