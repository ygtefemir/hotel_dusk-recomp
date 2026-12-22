/// Memory made of separate blocks at fixed addresses.
///
/// Access outside every block panics; when the access comes from generated
/// code this aborts the program, after printing the address.
#[derive(Default)]
pub struct Memory {
    blocks : Vec<(u32, Vec<u8>)>,
    /// Ids of the overlays whose code is in memory right now.
    pub overlays : Vec<u32>,
}

impl Memory {
    pub fn add(&mut self, base : u32, bytes : Vec<u8>) {
        self.blocks.push((base, bytes));
    }

    /// The `len` bytes at `addr`, which must lie within one block.
    pub fn slice(&mut self, addr : u32, len : usize) -> &mut [u8] {
        self.blocks
            .iter_mut()
            .find_map(|(base, bytes)| {
                let start = addr.checked_sub(*base)? as usize;
                bytes.get_mut(start..start.checked_add(len)?)
            })
            .unwrap_or_else(|| panic!("no memory at {addr:#010x} ({len} bytes)"))
    }

    fn read<const N : usize>(&mut self, addr : u32) -> [u8; N] {
        let mut bytes = [0; N];
        bytes.copy_from_slice(self.slice(addr, N));
        bytes
    }

    pub fn read8(&mut self, addr : u32) -> u8 {
        self.slice(addr, 1)[0]
    }

    pub fn read16(&mut self, addr : u32) -> u16 {
        u16::from_le_bytes(self.read(addr))
    }

    pub fn read32(&mut self, addr : u32) -> u32 {
        u32::from_le_bytes(self.read(addr))
    }

    pub fn write(&mut self, addr : u32, bytes : &[u8]) {
        self.slice(addr, bytes.len()).copy_from_slice(bytes);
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
    unsafe { &mut *mem }.write(addr, &[value as u8]);
}

#[unsafe(no_mangle)]
unsafe extern "C" fn mem_write16(mem : *mut Memory, addr : u32, value : u32) {
    unsafe { &mut *mem }.write(addr, &(value as u16).to_le_bytes());
}

#[unsafe(no_mangle)]
unsafe extern "C" fn mem_write32(mem : *mut Memory, addr : u32, value : u32) {
    unsafe { &mut *mem }.write(addr, &value.to_le_bytes());
}
