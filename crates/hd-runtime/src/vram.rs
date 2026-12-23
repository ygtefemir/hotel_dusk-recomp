//! Video memory: nine banks that the game assigns to different uses. Source:
//! GBATEK, "DS Memory Control - VRAM".

/// Banks are assigned in units of this size.
const PAGE : usize = 0x4000;

/// Start and size of banks A-I in `Vram::bytes`, one after the other as in the
/// area where the CPU sees all of them.
const BANKS : [(usize, usize); 9] = [
    (0x0_0000, 0x2_0000),
    (0x2_0000, 0x2_0000),
    (0x4_0000, 0x2_0000),
    (0x6_0000, 0x2_0000),
    (0x8_0000, 0x1_0000),
    (0x9_0000, 0x4000),
    (0x9_4000, 0x4000),
    (0x9_8000, 0x8000),
    (0xA_0000, 0x4000),
];
const SIZE : usize = 0xA_4000;

/// What a bank can be used for. A and B are the two 2D engines.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Area {
    BackgroundA,
    BackgroundB,
    ObjectA,
    ObjectB,
    /// All banks at their own places, only for the CPU.
    Plain,
    BackgroundPaletteA,
    BackgroundPaletteB,
    ObjectPaletteA,
    ObjectPaletteB,
    Texture,
    TexturePalette,
}
use Area::*;

const AREAS : usize = 11;
/// The largest area, in pages.
const PAGES : usize = 0x10_0000 / PAGE;

pub struct Vram {
    bytes : Vec<u8>,
    /// Where each page of each area lies in `bytes`. Several banks can share
    /// a page: writes go to all of them, and reads combine their bits.
    pages : Vec<Vec<usize>>,
    /// The same for pages that are just one bank, which is the usual case and
    /// has to be fast; `NOT_ONE` for the others.
    only : Vec<usize>,
}

const NOT_ONE : usize = usize::MAX;

impl Default for Vram {
    fn default() -> Vram {
        Vram { bytes : vec![0; SIZE], pages : vec![Vec::new(); AREAS * PAGES], only : vec![NOT_ONE; AREAS * PAGES] }
    }
}

impl Vram {
    /// Applies the control registers of banks A-I.
    pub fn configure(&mut self, controls : [u8; 9]) {
        self.pages.iter_mut().for_each(Vec::clear);
        for (bank, control) in controls.into_iter().enumerate().filter(|(_, control)| control >> 7 == 1) {
            let (start, size) = BANKS[bank];
            let Some((area, offset)) = place(bank, control & 7, (control >> 3 & 3) as usize) else {
                continue;
            };
            for at in (0..size).step_by(PAGE) {
                self.pages[area as usize * PAGES + (offset + at) / PAGE].push(start + at);
            }
        }
        for (only, pages) in self.only.iter_mut().zip(&self.pages) {
            *only = if let [page] = pages[..] { page } else { NOT_ONE };
        }
    }

    /// `N` bytes of an area; `offset` must be aligned to `N`. Zero where no
    /// bank is.
    pub fn read<const N : usize>(&self, area : Area, offset : usize) -> [u8; N] {
        let number = area as usize * PAGES + offset / PAGE;
        let mut value = [0; N];
        if self.only[number] != NOT_ONE {
            let at = self.only[number] + offset % PAGE;
            value.copy_from_slice(&self.bytes[at..at + N]);
            return value;
        }
        for page in &self.pages[number] {
            let at = page + offset % PAGE;
            for (value, byte) in value.iter_mut().zip(&self.bytes[at..at + N]) {
                *value |= byte;
            }
        }
        value
    }

    /// Copies an area from its start on.
    pub fn copy(&self, area : Area, target : &mut [u8]) {
        for (number, target) in target.chunks_mut(PAGE).enumerate() {
            target.fill(0);
            for page in &self.pages[area as usize * PAGES + number] {
                target.iter_mut().zip(&self.bytes[*page..]).for_each(|(target, byte)| *target |= byte);
            }
        }
    }

    /// Where a place of an area is in `Plain`. None if there is no bank, or
    /// more than one.
    pub fn plain(&self, area : Area, offset : usize) -> Option<usize> {
        let page = self.only[area as usize * PAGES + offset / PAGE];
        (page != NOT_ONE).then_some(page + offset % PAGE)
    }

    pub fn write<const N : usize>(&mut self, area : Area, offset : usize, value : [u8; N]) {
        for page in &self.pages[area as usize * PAGES + offset / PAGE] {
            let at = page + offset % PAGE;
            self.bytes[at..at + N].copy_from_slice(&value);
        }
    }

    pub fn read16(&self, area : Area, offset : usize) -> u16 {
        u16::from_le_bytes(self.read(area, offset))
    }
}

/// The area and the place in it for a bank with these settings. None if the
/// ARM9 and the display cannot use it.
fn place(bank : usize, mode : u8, offset : usize) -> Option<(Area, usize)> {
    // F and G are too small to be placed next to each other everywhere
    let small = (offset & 1) * 0x4000 + (offset >> 1) * 0x1_0000;
    Some(match (bank, mode) {
        (0 | 1 | 7 | 8, mode) if mode & 3 == 0 => (Plain, BANKS[bank].0),
        (_, 0) => (Plain, BANKS[bank].0),
        (0 | 1, 1 | 5) | (2 | 3, 1) => (BackgroundA, offset * 0x2_0000),
        (0 | 1, 2 | 6) => (ObjectA, (offset & 1) * 0x2_0000),
        (0 | 1, _) | (2 | 3, 3) => (Texture, offset * 0x2_0000),
        (2, 4) => (BackgroundB, 0),
        (3, 4) => (ObjectB, 0),
        (4, 1) => (BackgroundA, 0),
        (4, 2) => (ObjectA, 0),
        (4, 3) => (TexturePalette, 0),
        (4, 4) => (BackgroundPaletteA, 0),
        (5 | 6, 1) => (BackgroundA, small),
        (5 | 6, 2) => (ObjectA, small),
        (5 | 6, 3) => (TexturePalette, small),
        (5 | 6, 4) => (BackgroundPaletteA, (offset & 1) * 0x4000),
        (5 | 6, 5) => (ObjectPaletteA, 0),
        (7, 1 | 5) => (BackgroundB, 0),
        (7, 2 | 6) => (BackgroundPaletteB, 0),
        (8, 1 | 5) => (BackgroundB, 0x8000),
        (8, 2 | 6) => (ObjectB, 0),
        (8, _) => (ObjectPaletteB, 0),
        _ => return None,
    })
}

/// What the CPU reaches at an address from 0x06000000 on. Areas repeat within
/// their address range.
pub fn cpu_area(addr : u32) -> (Area, usize) {
    let offset = addr as usize & 0xFF_FFFF;
    match offset >> 21 {
        0 => (BackgroundA, offset & 0x7_FFFF),
        1 => (BackgroundB, offset & 0x1_FFFF),
        2 => (ObjectA, offset & 0x3_FFFF),
        3 => (ObjectB, offset & 0x1_FFFF),
        _ => (Plain, offset & 0xF_FFFF),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Data stays in the bank when the bank moves: written through the CPU
    /// area, it is found where the display expects it.
    #[test]
    fn banks_move_with_their_data() {
        let mut vram = Vram::default();
        vram.configure([0x80, 0, 0, 0, 0x80, 0, 0x80, 0x80, 0]);
        for (at, value) in [(0x1_0000, 1), (0x8_2000, 2), (0x9_4000, 3), (0x9_C000, 4)] {
            vram.write(Plain, at, [value]);
        }
        // A: background of engine A at 0x40000, E: extended palette,
        // G: texture palette slot 5, H: background of engine B
        vram.configure([0x91, 0, 0, 0, 0x84, 0, 0x9B, 0x81, 0]);
        assert_eq!(vram.read(BackgroundA, 0x5_0000), [1]);
        assert_eq!(vram.read(BackgroundPaletteA, 0x2000), [2]);
        assert_eq!(vram.read(TexturePalette, 0x1_4000), [3]);
        assert_eq!(vram.read(BackgroundB, 0x4000), [4]);
        assert_eq!([0x5_0000, 0].map(|at| vram.plain(BackgroundA, at)), [Some(0x1_0000), None]);
        assert_eq!(vram.read(Plain, 0x1_0000), [0]);
    }

    /// Two banks at one place both get what is written; reads combine them.
    #[test]
    fn overlapping_banks() {
        let mut vram = Vram::default();
        vram.configure([0x80, 0x80, 0, 0, 0, 0, 0, 0, 0]);
        vram.write(Plain, 0, [1]);
        vram.write(Plain, 0x2_0000, [4]);
        vram.configure([0x81, 0x81, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(vram.read(BackgroundA, 0), [5]);
        let mut copy = [7; PAGE + 1];
        vram.copy(BackgroundA, &mut copy);
        assert_eq!([copy[0], copy[1], copy[PAGE]], [5, 0, 0]);
        vram.write(BackgroundA, 0, [8]);
        vram.configure([0x80, 0x80, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!([vram.read(Plain, 0), vram.read(Plain, 0x2_0000)], [[8], [8]]);
    }

    /// The end of every bank fits into its area with any setting.
    #[test]
    fn every_setting_is_valid() {
        for control in 0x80..=0xFF {
            Vram::default().configure([control; 9]);
        }
    }
}
