//! NDS ROM reader: locates the parts of a ROM without interpreting their contents.

pub struct Header {
    pub rom_offset : u32,
    pub entry_address : u32,
    pub ram_address : u32,
    pub size : u32,
}


fn getter(index : usize, from : &[u8]) -> Option<u32>{
    // from[index], from[index+1], from[index+2], from[index+3] , Little endian
    Some((*from.get(index+3)? as u32) << 24 | (*from.get(index+2)?as u32) <<16 | (*from.get(index+1)?as u32) <<8 | (*from.get(index)?as u32))
}

pub fn init(rom : &[u8]) -> Option<Header>{
    Some(Header {
        rom_offset : getter(32,rom)?,
        entry_address : getter(36,rom)?,
        ram_address : getter(40,rom)?,
        size : getter(44,rom)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_alanlari_dogru_okunur() {
        // Arrange: fake ROM with only the four fields filled in
        let mut rom = vec![0u8; 0x30];
        rom[0x20..0x24].copy_from_slice(&[0x78, 0x56, 0x34, 0x12]);
        rom[0x24..0x28].copy_from_slice(&[0x01, 0x02, 0x03, 0x04]);
        rom[0x28..0x2C].copy_from_slice(&[0x11, 0x22, 0x33, 0x44]);
        rom[0x2C..0x30].copy_from_slice(&[0xAA, 0xBB, 0xCC, 0xDD]);

        // Act
        let header = init(&rom).unwrap();

        // Assert
        assert_eq!(header.rom_offset, 0x12345678);
        assert_eq!(header.entry_address, 0x04030201);
        assert_eq!(header.ram_address, 0x44332211);
        assert_eq!(header.size, 0xDDCCBBAA);
    }

    #[test]
    fn kisa_dosya_none_doner() {
        // One byte short of the end of the last field (0x2C..0x30)
        let rom = vec![0u8; 0x2F];

        assert!(init(&rom).is_none());
    }
}

