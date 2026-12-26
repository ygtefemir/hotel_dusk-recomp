use crate::arm7::Arm7;
use crate::dma::{self, Position};
use crate::io::{Io, VRAMCNT, VRAMCNT_END};
use crate::overlays::Overlays;
use crate::dialogue::Log;
use crate::puzzle::Puzzle;
use crate::threads::Threads;
use crate::video::Video;
use crate::vram::{Vram, cpu_area};
use std::collections::BTreeMap;
use std::sync::Arc;

const ITCM_SIZE : usize = 0x8000;
const DTCM_SIZE : usize = 0x4000;
const RAM_SIZE : usize = 0x40_0000;
const WRAM_SIZE : usize = 0x8000;
const PALETTE_SIZE : usize = 0x800;
const OAM_SIZE : usize = 0x800;

/// Memory as the ARM9 sees it. Source: GBATEK, "DS Memory Maps".
///
/// Access to anything else panics; when the access comes from generated code
/// this ends the program, after printing the address.
pub struct Memory {
    itcm : Vec<u8>,
    dtcm : Vec<u8>,
    /// The game chooses this address through CP15.
    pub dtcm_base : Option<u32>,
    /// CP15 control register, only remembered.
    pub cp15_control : u32,
    /// Other CP15 registers by (CRn, CRm, op2), as they were written.
    pub cp15_written : BTreeMap<(u32, u32, u32), u32>,
    ram : Vec<u8>,
    wram : Vec<u8>,
    pub(crate) palette : Vec<u8>,
    pub(crate) oam : Vec<u8>,
    pub(crate) vram : Vram,
    pub video : Video,
    pub io : Io,
    pub arm7 : Arm7,
    pub dma : [Position; 4],
    pub threads : Arc<Threads>,
    /// The overlays whose code is in memory right now.
    pub overlays : Overlays,
    pub puzzle : Puzzle,
    pub dialogue : Log,
}

impl Default for Memory {
    fn default() -> Memory {
        Memory {
            itcm : vec![0; ITCM_SIZE],
            dtcm : vec![0; DTCM_SIZE],
            dtcm_base : None,
            cp15_control : 0x78,
            cp15_written : BTreeMap::new(),
            ram : vec![0; RAM_SIZE],
            wram : vec![0; WRAM_SIZE],
            palette : vec![0; PALETTE_SIZE],
            oam : vec![0; OAM_SIZE],
            vram : Vram::default(),
            video : Video::default(),
            io : Io::default(),
            arm7 : Arm7::default(),
            dma : Default::default(),
            threads : Arc::default(),
            overlays : Overlays::new(),
            puzzle : Puzzle::default(),
            dialogue : Log::default(),
        }
    }
}

impl Memory {
    /// The `N` bytes at `addr`, which must be aligned to `N`. Areas repeat
    /// within their address range, hence the masks.
    fn at<const N : usize>(&mut self, addr : u32) -> &mut [u8; N] {
        let found = match addr >> 24 {
            0 | 1 => Some((&mut self.itcm, addr as usize % ITCM_SIZE)),
            _ if self.dtcm_base.is_some_and(|base| addr.wrapping_sub(base) < DTCM_SIZE as u32) => {
                Some((&mut self.dtcm, addr as usize % DTCM_SIZE))
            }
            2 => Some((&mut self.ram, addr as usize % RAM_SIZE)),
            3 => Some((&mut self.wram, addr as usize % WRAM_SIZE)),
            5 => Some((&mut self.palette, addr as usize % PALETTE_SIZE)),
            7 => Some((&mut self.oam, addr as usize % OAM_SIZE)),
            _ => None,
        };
        found
            .and_then(|(bytes, start)| bytes.get_mut(start..start + N)?.try_into().ok())
            .unwrap_or_else(|| panic!("{addr:#010x}: bu adreste bellek yok"))
    }

    pub fn read8(&mut self, addr : u32) -> u8 {
        match addr >> 24 {
            4 => self.io.read(addr, 1) as u8,
            8..=10 => self.gba_slot(addr).to_le_bytes()[addr as usize % 2],
            6 => self.read_vram::<1>(addr)[0],
            _ => self.at::<1>(addr)[0],
        }
    }

    pub fn read16(&mut self, addr : u32) -> u16 {
        match addr >> 24 {
            4 => self.io.read(addr, 2) as u16,
            8..=10 => self.gba_slot(addr),
            6 => u16::from_le_bytes(self.read_vram(addr)),
            _ => u16::from_le_bytes(*self.at(addr)),
        }
    }

    pub fn read32(&mut self, addr : u32) -> u32 {
        match addr >> 24 {
            4 => self.io.read(addr, 4),
            8..=10 => (self.gba_slot(addr + 2) as u32) << 16 | self.gba_slot(addr) as u32,
            6 => u32::from_le_bytes(self.read_vram(addr)),
            _ => u32::from_le_bytes(*self.at(addr)),
        }
    }

    pub fn write8(&mut self, addr : u32, value : u8) {
        match addr >> 24 {
            4 => self.write_io(addr, 1, value as u32),
            5..=7 => {}  // display memory ignores single bytes
            8..=10 => {} // nothing in the GBA slot
            _ => *self.at(addr) = [value],
        }
    }

    pub fn write16(&mut self, addr : u32, value : u16) {
        match addr >> 24 {
            4 => self.write_io(addr, 2, value as u32),
            6 => self.write_vram(addr, value.to_le_bytes()),
            8..=10 => {}
            _ => *self.at(addr) = value.to_le_bytes(),
        }
    }

    pub fn write32(&mut self, addr : u32, value : u32) {
        match addr >> 24 {
            4 => self.write_io(addr, 4, value),
            6 => self.write_vram(addr, value.to_le_bytes()),
            8..=10 => {}
            _ => *self.at(addr) = value.to_le_bytes(),
        }
    }

    fn write_io(&mut self, addr : u32, size : u32, value : u32) {
        self.io.write(addr, size, value);
        if addr < VRAMCNT_END && addr + size > VRAMCNT {
            self.vram.configure(self.io.vram_controls());
        }
        if let Some(channel) = self.io.dma_start.take() {
            dma::start(self, channel);
        }
        if self.io.card.has_data() {
            dma::card_ready(self);
        }
    }

    fn read_vram<const N : usize>(&self, addr : u32) -> [u8; N] {
        let (area, offset) = cpu_area(addr);
        self.vram.read(area, offset)
    }

    fn write_vram<const N : usize>(&mut self, addr : u32, value : [u8; N]) {
        let (area, offset) = cpu_area(addr);
        self.vram.write(area, offset, value);
    }

    /// The halfword at `addr` in the empty GBA slot: the ROM area shows the
    /// lower address bits, the RAM area only ones. The CPU that does not own
    /// the slot sees zeros. Source: GBATEK, "DS Memory Control - Cartridges
    /// and Main RAM".
    fn gba_slot(&self, addr : u32) -> u16 {
        match addr >> 24 {
            _ if self.io.gba_slot_is_arm7() => 0,
            10 => 0xFFFF,
            _ => (addr / 2) as u16,
        }
    }

    /// Copies `bytes` to `addr`, for loading code and data.
    pub fn load(&mut self, addr : u32, bytes : &[u8]) {
        for (at, &byte) in (addr..).zip(bytes) {
            self.write8(at, byte);
        }
    }

    /// Reads `len` bytes starting at `addr`.
    pub fn dump(&mut self, addr : u32, len : usize) -> Vec<u8> {
        (addr..).take(len).map(|at| self.read8(at)).collect()
    }
}

// Entry points for the generated C code, declared in include/hd_runtime.h.
// SAFETY for all of them: `mem` is the pointer that `call` passed in, which
// is valid and not used elsewhere while the generated code runs.

#[unsafe(no_mangle)]
unsafe extern "C" fn mem_read8(mem : *mut Memory, addr : u32) -> u32 {
    unsafe { &mut *mem }.read8(addr) as u32
}

#[unsafe(no_mangle)]
unsafe extern "C" fn mem_read16(mem : *mut Memory, addr : u32) -> u32 {
    unsafe { &mut *mem }.read16(addr) as u32
}

#[unsafe(no_mangle)]
unsafe extern "C" fn mem_read32(mem : *mut Memory, addr : u32) -> u32 {
    unsafe { &mut *mem }.read32(addr)
}

#[unsafe(no_mangle)]
unsafe extern "C" fn mem_write8(mem : *mut Memory, addr : u32, value : u32) {
    unsafe { &mut *mem }.write8(addr, value as u8);
}

#[unsafe(no_mangle)]
unsafe extern "C" fn mem_write16(mem : *mut Memory, addr : u32, value : u32) {
    unsafe { &mut *mem }.write16(addr, value as u16);
}

#[unsafe(no_mangle)]
unsafe extern "C" fn mem_write32(mem : *mut Memory, addr : u32, value : u32) {
    unsafe { &mut *mem }.write32(addr, value);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The same memory is visible at several addresses, and DTCM covers what
    /// lies below it.
    #[test]
    fn areas_repeat_and_dtcm_has_priority() {
        let mut mem = Memory::default();
        mem.write32(0x0200_0010, 1);
        assert_eq!(mem.read32(0x0240_0010), 1);
        mem.write32(0x01FF_8000, 2);
        assert_eq!(mem.read32(0x0000_0000), 2);
        mem.write8(0x0400_0240, 0x81); // bank A: backgrounds of engine A
        mem.write16(0x0600_0002, 3);
        mem.write8(0x0600_0002, 4); // ignored
        assert_eq!((mem.read16(0x0608_0002), mem.read16(0x0620_0002)), (3, 0));

        mem.write32(0x027E_0000, 5);
        mem.dtcm_base = Some(0x027E_0000);
        assert_eq!(mem.read32(0x027E_0000), 0);
        mem.write32(0x027E_0000, 6);
        mem.dtcm_base = None;
        assert_eq!(mem.read32(0x027E_0000), 5);
    }

    /// The empty GBA slot shows address bits, or zeros if the ARM7 owns it.
    #[test]
    fn empty_gba_slot() {
        let mut mem = Memory::default();
        mem.write16(0x0800_00B2, 7);
        assert_eq!((mem.read16(0x0800_00B2), mem.read32(0x0800_00B0)), (0x59, 0x0059_0058));
        assert_eq!((mem.read8(0x0800_0203), mem.read8(0x0A00_0000)), (1, 0xFF));
        mem.write16(0x0400_0204, 0x80);
        assert_eq!(mem.read32(0x0800_00B0), 0);
    }
}
