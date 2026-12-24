//! NDS ROM reader: locates the parts of a ROM without interpreting their contents.

pub mod lzrev;

use std::ops::Range;

pub struct Header {
    pub rom_offset : u32,
    pub entry_address : u32,
    pub ram_address : u32,
    pub size : u32,
    pub fnt_offset : u32,
    pub fnt_size : u32,
    pub fat_offset : u32,
    pub fat_size : u32,
    pub overlay_offset : u32,
    pub overlay_size : u32,
}

impl Header {
    /// Maps a RAM address inside the ARM9 binary to its offset in the ROM file.
    pub fn file_offset(&self, addr : u32) -> Option<usize>{
        let distance = addr.checked_sub(self.ram_address)?;
        if distance >= self.size {
            return None;
        }
        Some(self.rom_offset as usize + distance as usize)
    }
}

/// One entry of the ARM9 overlay table.
pub struct Overlay {
    pub id : u32,
    pub ram_address : u32,
    pub ram_size : u32,
    pub file_id : u32,
}

const OVERLAY_ENTRY_SIZE : usize = 0x20;
const AUTOLOAD_ENTRY_SIZE : usize = 12;
const FAT_ENTRY_SIZE : usize = 8;

/// Marker the DS SDK places in the ARM9 footer and in the build info block.
const NITROCODE : u32 = 0xDEC00621;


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
        fnt_offset : getter(0x40,rom)?,
        fnt_size : getter(0x44,rom)?,
        fat_offset : getter(0x48,rom)?,
        fat_size : getter(0x4C,rom)?,
        overlay_offset : getter(0x50,rom)?,
        overlay_size : getter(0x54,rom)?,
    })
}

/// Tells games and their versions for different regions apart. GBATEK, "DS
/// Cartridge Header", 00Ch.
pub fn game_code(rom : &[u8]) -> Option<[u8; 4]>{
    rom.get(0x0C..0x10)?.try_into().ok()
}

fn getter_u16(index : usize, from : &[u8]) -> Option<u16>{
    Some(u16::from_le_bytes([*from.get(index)?, *from.get(index+1)?]))
}

fn table(rom : &[u8], offset : u32, size : u32) -> Option<&[u8]>{
    rom.get(offset as usize..)?.get(..size as usize)
}

/// Reads the FAT. The index in the returned list is the file ID.
/// Returns `None` if the table is malformed or a file lies outside the ROM.
pub fn files(rom : &[u8], header : &Header) -> Option<Vec<Range<usize>>>{
    let fat = table(rom, header.fat_offset, header.fat_size)?;
    if fat.len() % FAT_ENTRY_SIZE != 0 {
        return None;
    }
    fat.chunks_exact(FAT_ENTRY_SIZE)
        .map(|entry| {
            let range = getter(0,entry)? as usize..getter(4,entry)? as usize;
            rom.get(range.clone())?; // rejects start > end and end > rom.len()
            Some(range)
        })
        .collect()
}

/// Walks the FNT directory tree and returns (file ID, full path), sorted by ID.
/// Returns `None` if the table is malformed.
pub fn file_names(rom : &[u8], header : &Header) -> Option<Vec<(u16, String)>>{
    let fnt = table(rom, header.fnt_offset, header.fnt_size)?;
    let dir_count = getter_u16(6,fnt)? as usize;
    let mut visited = vec![false; dir_count];
    let mut pending = vec![(0usize, String::new())]; // (directory index, path prefix)
    let mut names = Vec::new();

    while let Some((dir, prefix)) = pending.pop() {
        // A directory reached twice means the tree has a cycle
        if std::mem::replace(visited.get_mut(dir)?, true) {
            return None;
        }
        let mut pos = getter(dir*8,fnt)? as usize;
        let mut file_id = getter_u16(dir*8+4,fnt)?;
        loop {
            let kind = *fnt.get(pos)?;
            if kind == 0 {
                break;
            }
            // Bit 7 marks a sub-directory, the low 7 bits are the name length
            let len = (kind & 0x7F) as usize;
            let name = String::from_utf8_lossy(fnt.get(pos+1..pos+1+len)?);
            pos += 1 + len;
            if kind & 0x80 != 0 {
                let dir_id = getter_u16(pos,fnt)?;
                pending.push(((dir_id & 0xFFF) as usize, format!("{prefix}{name}/")));
                pos += 2;
            } else {
                names.push((file_id, format!("{prefix}{name}")));
                file_id = file_id.checked_add(1)?;
            }
        }
    }
    names.sort();
    Some(names)
}

/// The ARM9 binary exactly as stored in the ROM, possibly compressed.
pub fn arm9<'a>(rom : &'a [u8], header : &Header) -> Option<&'a [u8]>{
    table(rom, header.rom_offset, header.size)
}

/// RAM address where the compressed ARM9 code ends, 0 if it is not compressed.
/// Returns `None` if the build info block cannot be found.
///
/// Layout from ds-rom: `raw/arm9_footer.rs` and `raw/build_info.rs`.
pub fn arm9_compressed_end(rom : &[u8], header : &Header) -> Option<u32>{
    getter(0x14, build_info(rom, header, arm9(rom, header)?)?)
}

/// The build info block inside `code`, the ARM9 binary.
fn build_info<'a>(rom : &[u8], header : &Header, code : &'a [u8]) -> Option<&'a [u8]>{
    // The footer sits right after the binary and is not counted in its size
    let footer = rom.get(header.rom_offset as usize + header.size as usize..)?;
    if getter(0,footer)? != NITROCODE {
        return None;
    }
    let info = code.get(getter(4,footer)? as usize..)?;
    (getter(0x1C,info)? == NITROCODE).then_some(info)
}

/// Part of the ARM9 binary that startup code copies elsewhere, such as ITCM.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Autoload {
    pub ram_address : u32,
    /// Position in the decompressed ARM9 binary.
    pub range : Range<usize>,
}

/// Reads the autoload table from `code`, the decompressed ARM9 binary.
///
/// Layout from ds-rom: `raw/build_info.rs` and `raw/autoload_info.rs`.
pub fn autoloads(rom : &[u8], header : &Header, code : &[u8]) -> Option<Vec<Autoload>>{
    let info = build_info(rom, header, code)?;
    let offset = |field| Some(getter(field,info)?.checked_sub(header.ram_address)? as usize);
    let table = code.get(offset(0x00)?..offset(0x04)?)?;
    if table.len() % AUTOLOAD_ENTRY_SIZE != 0 {
        return None;
    }
    // The parts are stored back to back
    let mut start = offset(0x08)?;
    table
        .chunks_exact(AUTOLOAD_ENTRY_SIZE)
        .map(|entry| {
            let range = start..start.checked_add(getter(0x04,entry)? as usize)?;
            code.get(range.clone())?;
            start = range.end;
            Some(Autoload { ram_address : getter(0x00,entry)?, range })
        })
        .collect()
}

/// Reads the ARM9 overlay table. Returns `None` if it is truncated or malformed.
pub fn overlays(rom : &[u8], header : &Header) -> Option<Vec<Overlay>>{
    let table = table(rom, header.overlay_offset, header.overlay_size)?;
    if table.len() % OVERLAY_ENTRY_SIZE != 0 {
        return None;
    }
    table
        .chunks_exact(OVERLAY_ENTRY_SIZE)
        .map(|entry| {
            Some(Overlay {
                id : getter(0x00,entry)?,
                ram_address : getter(0x04,entry)?,
                ram_size : getter(0x08,entry)?,
                file_id : getter(0x18,entry)?,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_alanlari_dogru_okunur() {
        // Arrange: fake ROM with only the four fields filled in
        let mut rom = vec![0u8; 0x58];
        rom[0x20..0x24].copy_from_slice(&[0x78, 0x56, 0x34, 0x12]);
        rom[0x24..0x28].copy_from_slice(&[0x01, 0x02, 0x03, 0x04]);
        rom[0x28..0x2C].copy_from_slice(&[0x11, 0x22, 0x33, 0x44]);
        rom[0x2C..0x30].copy_from_slice(&[0xAA, 0xBB, 0xCC, 0xDD]);
        rom[0x40..0x44].copy_from_slice(&[0x12, 0x13, 0x14, 0x15]);
        rom[0x44..0x48].copy_from_slice(&[0x23, 0x24, 0x25, 0x26]);
        rom[0x48..0x4C].copy_from_slice(&[0x34, 0x35, 0x36, 0x37]);
        rom[0x4C..0x50].copy_from_slice(&[0x45, 0x46, 0x47, 0x48]);
        rom[0x50..0x54].copy_from_slice(&[0x21, 0x43, 0x65, 0x87]);
        rom[0x54..0x58].copy_from_slice(&[0x0A, 0x0B, 0x0C, 0x0D]);

        // Act
        let header = init(&rom).unwrap();

        // Assert
        assert_eq!(header.rom_offset, 0x12345678);
        assert_eq!(header.entry_address, 0x04030201);
        assert_eq!(header.ram_address, 0x44332211);
        assert_eq!(header.size, 0xDDCCBBAA);
        assert_eq!(header.fnt_offset, 0x15141312);
        assert_eq!(header.fnt_size, 0x26252423);
        assert_eq!(header.fat_offset, 0x37363534);
        assert_eq!(header.fat_size, 0x48474645);
        assert_eq!(header.overlay_offset, 0x87654321);
        assert_eq!(header.overlay_size, 0x0D0C0B0A);
    }

    #[test]
    fn game_code_is_after_the_title() {
        let mut rom = *b"HOTEL DUSK\0\0AWIP01";
        assert_eq!(game_code(&rom), Some(*b"AWIP"));
        rom[0x0F] = b'E';
        assert_eq!(game_code(&rom), Some(*b"AWIE"));
        assert_eq!(game_code(&rom[..0x0F]), None);
    }

    #[test]
    fn kisa_dosya_none_doner() {
        // One byte short of the end of the last field (0x54..0x58)
        let rom = vec![0u8; 0x57];

        assert!(init(&rom).is_none());
    }

    fn sample_header() -> Header {
        Header {
            rom_offset : 0x4000,
            entry_address : 0x02001800,
            ram_address : 0x02001000,
            size : 0x500,
            fnt_offset : 0,
            fnt_size : 0,
            fat_offset : 0,
            fat_size : 0,
            overlay_offset : 0x10,
            overlay_size : 0x40,
        }
    }

    #[test]
    fn file_offset_maps_only_addresses_inside_arm9() {
        let header = sample_header();

        assert_eq!(header.file_offset(0x02001000), Some(0x4000)); // first byte
        assert_eq!(header.file_offset(0x020014FF), Some(0x44FF)); // last byte
        assert_eq!(header.file_offset(0x02001500), None); // one past the end
        assert_eq!(header.file_offset(0x02000FFF), None); // one before the start
    }

    #[test]
    fn arm9_compressed_end_needs_both_markers() {
        let mut header = sample_header();
        header.rom_offset = 0x10;
        header.size = 0x40;
        let mut rom = vec![0u8; 0x60];
        rom[0x50..0x54].copy_from_slice(&NITROCODE.to_le_bytes()); // footer marker
        rom[0x54] = 0x08; // build info at ARM9 + 0x08
        rom[0x2C..0x30].copy_from_slice(&[0x40, 0x10, 0x00, 0x02]);
        rom[0x34..0x38].copy_from_slice(&NITROCODE.to_le_bytes()); // build info marker
        assert_eq!(arm9_compressed_end(&rom, &header), Some(0x02001040));

        for marker in [0x50, 0x34] {
            let mut broken = rom.clone();
            broken[marker] = 0;
            assert_eq!(arm9_compressed_end(&broken, &header), None);
        }
    }

    #[test]
    fn autoloads_reads_every_part() {
        let mut header = sample_header();
        (header.rom_offset, header.size) = (0, 0x50);
        let base = header.ram_address;
        let mut rom = vec![0u8; 0x58];
        let mut put = |at : usize, value : u32| rom[at..at + 4].copy_from_slice(&value.to_le_bytes());
        put(0x50, NITROCODE); // footer: build info at ARM9 + 0
        put(0x1C, NITROCODE);
        put(0x00, base + 0x38); // table start, table end, first part
        put(0x04, base + 0x50);
        put(0x08, base + 0x20);
        put(0x38, 0x01FF_8000); // address, size, bss size
        put(0x3C, 0x10);
        put(0x44, 0x027E_0000);
        put(0x48, 0x08);

        let list = autoloads(&rom, &header, &rom[..0x50]).unwrap();
        assert_eq!(list, [
            Autoload { ram_address : 0x01FF_8000, range : 0x20..0x30 },
            Autoload { ram_address : 0x027E_0000, range : 0x30..0x38 },
        ]);

        rom[0x48] = 0x21; // second part runs past the end
        assert!(autoloads(&rom, &header, &rom[..0x50]).is_none());
    }

    #[test]
    fn overlays_reads_every_entry() {
        let mut rom = vec![0u8; 0x50];
        for (entry, base) in [(0x10, 0x10u8), (0x30, 0x50u8)] {
            rom[entry] = base; // id
            rom[entry + 0x04] = base + 1; // ram_address
            rom[entry + 0x08] = base + 2; // ram_size
            rom[entry + 0x18] = base + 3; // file_id
        }

        let list = overlays(&rom, &sample_header()).unwrap();

        let fields : Vec<_> = list
            .iter()
            .map(|o| (o.id, o.ram_address, o.ram_size, o.file_id))
            .collect();
        assert_eq!(fields, [(0x10, 0x11, 0x12, 0x13), (0x50, 0x51, 0x52, 0x53)]);
    }

    #[test]
    fn overlays_rejects_truncated_or_partial_table() {
        // File ends one byte before the table does
        assert!(overlays(&[0u8; 0x4F], &sample_header()).is_none());

        // Table size is not a whole number of entries
        let mut header = sample_header();
        header.overlay_size = 0x3F;
        assert!(overlays(&[0u8; 0x50], &header).is_none());
    }

    #[test]
    fn files_reads_ranges_and_rejects_bad_ones() {
        let mut header = sample_header();
        header.fat_size = 16;
        let mut rom = vec![0u8; 0x40];
        rom[0] = 0x20; // file 0: 0x20..0x30
        rom[4] = 0x30;
        rom[8] = 0x30; // file 1: 0x30..0x40, ends exactly at the end of the ROM
        rom[12] = 0x40;
        assert_eq!(files(&rom, &header), Some(vec![0x20..0x30, 0x30..0x40]));

        rom[12] = 0x41; // one byte past the ROM
        assert_eq!(files(&rom, &header), None);

        rom[12] = 0x2F; // end before start
        assert_eq!(files(&rom, &header), None);

        header.fat_size = 15; // not a whole number of entries
        assert_eq!(files(&rom, &header), None);
    }

    /// Root holds "a" (ID 5) and directory "d"; "d" holds "bc" (ID 6).
    fn sample_fnt() -> Vec<u8> {
        let mut fnt = Vec::new();
        fnt.extend([16, 0, 0, 0, 5, 0, 2, 0]); // root: names at 16, first ID 5, 2 dirs
        fnt.extend([23, 0, 0, 0, 6, 0, 0x00, 0xF0]); // d: names at 23, first ID 6
        fnt.extend([0x01, b'a', 0x81, b'd', 0x01, 0xF0, 0]);
        fnt.extend([0x02, b'b', b'c', 0]);
        fnt
    }

    #[test]
    fn file_names_builds_full_paths() {
        let fnt = sample_fnt();
        let mut header = sample_header();
        header.fnt_size = fnt.len() as u32;

        let names = file_names(&fnt, &header).unwrap();

        assert_eq!(names, [(5, "a".to_string()), (6, "d/bc".to_string())]);
    }

    #[test]
    fn file_names_rejects_cycles_and_truncation() {
        let mut fnt = sample_fnt();
        let mut header = sample_header();
        header.fnt_size = fnt.len() as u32 - 1; // final terminator cut off
        assert!(file_names(&fnt, &header).is_none());

        header.fnt_size = fnt.len() as u32;
        fnt[20] = 0x00; // "d" now points back to the root directory
        assert!(file_names(&fnt, &header).is_none());
    }
}

