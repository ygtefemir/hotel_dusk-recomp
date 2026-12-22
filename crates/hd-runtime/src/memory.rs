use crate::io::Io;

const ITCM_SIZE : usize = 0x8000;
const DTCM_SIZE : usize = 0x4000;
const RAM_SIZE : usize = 0x40_0000;
const WRAM_SIZE : usize = 0x8000;
const PALETTE_SIZE : usize = 0x800;
const OAM_SIZE : usize = 0x800;
/// Up to the end of the "LCDC" area at 0x06800000.
const VRAM_SIZE : usize = 0x8A_4000;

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
    ram : Vec<u8>,
    wram : Vec<u8>,
    palette : Vec<u8>,
    oam : Vec<u8>,
    /// Plain memory for now: on the DS the areas share banks that the game
    /// assigns to them.
    vram : Vec<u8>,
    pub io : Io,
    /// Ids of the overlays whose code is in memory right now.
    pub overlays : Vec<u32>,
}

impl Default for Memory {
    fn default() -> Memory {
        Memory {
            itcm : vec![0; ITCM_SIZE],
            dtcm : vec![0; DTCM_SIZE],
            dtcm_base : None,
            cp15_control : 0x78,
            ram : vec![0; RAM_SIZE],
            wram : vec![0; WRAM_SIZE],
            palette : vec![0; PALETTE_SIZE],
            oam : vec![0; OAM_SIZE],
            vram : vec![0; VRAM_SIZE],
            io : Io::default(),
            overlays : Vec::new(),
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
            6 => Some((&mut self.vram, vram_offset(addr))),
            7 => Some((&mut self.oam, addr as usize % OAM_SIZE)),
            _ => None,
        };
        found
            .and_then(|(bytes, start)| bytes.get_mut(start..start + N)?.try_into().ok())
            .unwrap_or_else(|| panic!("{addr:#010x}: bu adreste bellek yok"))
    }

    pub fn read8(&mut self, addr : u32) -> u8 {
        if addr >> 24 == 4 { self.io.read(addr, 1) as u8 } else { self.at::<1>(addr)[0] }
    }

    pub fn read16(&mut self, addr : u32) -> u16 {
        if addr >> 24 == 4 { self.io.read(addr, 2) as u16 } else { u16::from_le_bytes(*self.at(addr)) }
    }

    pub fn read32(&mut self, addr : u32) -> u32 {
        if addr >> 24 == 4 { self.io.read(addr, 4) } else { u32::from_le_bytes(*self.at(addr)) }
    }

    pub fn write8(&mut self, addr : u32, value : u8) {
        if addr >> 24 == 4 { self.io.write(addr, 1, value as u32) } else { *self.at(addr) = [value] }
    }

    pub fn write16(&mut self, addr : u32, value : u16) {
        if addr >> 24 == 4 { self.io.write(addr, 2, value as u32) } else { *self.at(addr) = value.to_le_bytes() }
    }

    pub fn write32(&mut self, addr : u32, value : u32) {
        if addr >> 24 == 4 { self.io.write(addr, 4, value) } else { *self.at(addr) = value.to_le_bytes() }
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

/// Offset from 0x06000000 after removing repetitions within each area.
fn vram_offset(addr : u32) -> usize {
    let offset = addr as usize & 0xFF_FFFF;
    match offset >> 21 {
        0 => offset & 0x07_FFFF,             // engine A backgrounds, 512 KiB
        2 => offset & 0x43_FFFF,             // engine A objects, 256 KiB
        area @ (1 | 3) => area << 21 | offset & 0x01_FFFF, // engine B, 128 KiB each
        _ => offset,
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
        mem.write16(0x0600_0002, 3);
        assert_eq!((mem.read16(0x0608_0002), mem.read16(0x0620_0002)), (3, 0));
        mem.write8(0x0640_0001, 4);
        assert_eq!((mem.read8(0x0644_0001), mem.read8(0x0600_0001)), (4, 0));

        mem.write32(0x027E_0000, 5);
        mem.dtcm_base = Some(0x027E_0000);
        assert_eq!(mem.read32(0x027E_0000), 0);
        mem.write32(0x027E_0000, 6);
        mem.dtcm_base = None;
        assert_eq!(mem.read32(0x027E_0000), 5);
    }
}
