//! The game's `12 3d da` LZSS format.
//!
//! Mirrors the decompressor in overlay 0 (header check at 0x01ffc148, main
//! loop at 0x01ffc278), including its 64 KiB ring buffer.

const MAGIC : [u8; 3] = [0x12, 0x3D, 0xDA];
const HEADER_SIZE : usize = 16;
const MIN_COPY : usize = 4;
const WINDOW_SIZE : usize = 0x10000;
const WINDOW_START : u16 = 0xFEFD;

/// Output plus the ring buffer that copy commands read from.
struct Window {
    ring : Vec<u8>,
    pos : u16, // wraps at 64 KiB by itself
    out : Vec<u8>,
}

impl Window {
    fn push(&mut self, byte : u8){
        self.ring[self.pos as usize] = byte;
        self.pos = self.pos.wrapping_add(1);
        self.out.push(byte);
    }
}

/// Unpacks one archive entry. Returns `None` if it is not in this format, is
/// truncated, or does not produce the size stated in its header.
pub fn decompress(src : &[u8]) -> Option<Vec<u8>>{
    let (header, data) = src.split_first_chunk::<HEADER_SIZE>()?;
    if header[..3] != MAGIC {
        return None;
    }
    let size = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
    if header[3] == 0 {
        return data.get(..size).map(<[u8]>::to_vec); // stored uncompressed
    }
    let packed_size = u32::from_le_bytes([header[8], header[9], header[10], header[11]]) as usize;
    let out = unpack(data.get(..packed_size)?)?;
    (out.len() == size).then_some(out)
}

fn unpack(data : &[u8]) -> Option<Vec<u8>>{
    let mut window = Window { ring : vec![0; WINDOW_SIZE], pos : WINDOW_START, out : Vec::new() };
    let mut data = data.iter().copied();

    while let Some(flags) = data.next() {
        for bit in 0..8 {
            let Some(first) = data.next() else { break };
            if flags >> bit & 1 == 1 {
                window.push(first); // literal
                continue;
            }
            // Copy: absolute ring position (2 bytes), then length - 4
            let mut from = u16::from_le_bytes([first, data.next()?]);
            let len = data.next()? as usize + MIN_COPY;
            for _ in 0..len {
                window.push(window.ring[from as usize]);
                from = from.wrapping_add(1);
            }
        }
    }
    Some(window.out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(flag : u8, size : usize, data : &[u8]) -> Vec<u8> {
        let mut src = vec![0x12, 0x3D, 0xDA, flag];
        src.extend((size as u32).to_le_bytes());
        src.extend((data.len() as u32).to_le_bytes());
        src.extend([0; 4]);
        src.extend(data);
        src
    }

    #[test]
    fn stored_entry_is_returned_as_is() {
        assert_eq!(decompress(&entry(0, 3, b"abc")).unwrap(), b"abc");
    }

    #[test]
    fn copy_overlaps_its_own_output() {
        // 3 literals, then 6 bytes from where the output started
        let data = [0b0000_0111, b'a', b'b', b'c', 0xFD, 0xFE, 2];
        assert_eq!(decompress(&entry(1, 9, &data)).unwrap(), b"abcabcabc");
    }

    #[test]
    fn copy_may_start_just_before_the_output() {
        // 0xFEFC is still zero-filled, the next three bytes are real output
        let data = [0b0000_0111, 7, 8, 9, 0xFC, 0xFE, 0];
        assert_eq!(decompress(&entry(1, 7, &data)).unwrap(), [7, 8, 9, 0, 7, 8, 9]);
    }

    #[test]
    fn copy_after_three_window_laps_reads_recent_bytes() {
        let count = 200_000usize;
        let mut expected : Vec<u8> = (0..count as u32)
            .map(|i| (i.wrapping_mul(0x9E37_79B1) >> 24) as u8)
            .collect();
        let mut data = Vec::new();
        for chunk in expected.chunks(8) {
            data.push(0xFF);
            data.extend(chunk);
        }
        // Copy 4 bytes that were written 100 bytes ago
        let from = (WINDOW_START as usize + count - 100) as u16;
        data.push(0);
        data.extend(from.to_le_bytes());
        data.push(0);
        expected.extend_from_within(count - 100..count - 96);

        assert!(decompress(&entry(1, count + 4, &data)).unwrap() == expected);
    }

    #[test]
    fn rejects_malformed_entries() {
        let data = [0b0000_0001, b'a', 0xFD, 0xFE, 0]; // 1 literal + 4 copied
        let good = entry(1, 5, &data);
        assert!(decompress(&good).is_some());

        assert!(decompress(&good[..good.len() - 1]).is_none()); // truncated file
        assert!(decompress(&entry(1, 5, &data[..4])).is_none()); // truncated copy command
        assert!(decompress(&entry(1, 6, &data)).is_none()); // size mismatch
        assert!(decompress(&[0; 32]).is_none()); // wrong magic
        assert!(decompress(&[0x12, 0x3D, 0xDA]).is_none()); // shorter than the header
    }
}
