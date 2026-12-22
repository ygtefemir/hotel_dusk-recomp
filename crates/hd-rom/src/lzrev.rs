//! LZrev: the backwards LZSS variant used to pack DS code.
//! See GBATEK, "LZrev - Reverse Decompression".

const FOOTER_SIZE : usize = 8;

/// Decompresses `src`. Returns `None` if the footer or the data is malformed.
///
/// The input is `[plain prefix][compressed data][footer]`. Both reading and
/// writing go from the end towards the start.
pub fn decompress(src : &[u8]) -> Option<Vec<u8>>{
    let footer = src.last_chunk::<FOOTER_SIZE>()?;
    let compressed_size = u32::from_le_bytes([footer[0], footer[1], footer[2], 0]) as usize;
    let footer_size = footer[3] as usize; // includes padding
    let extra = u32::from_le_bytes([footer[4], footer[5], footer[6], footer[7]]) as usize;

    // One flag bit plus two bytes yield at most 18 bytes, so output is < 9x input.
    // The limit keeps a corrupt footer from requesting a huge allocation.
    if footer_size < FOOTER_SIZE || footer_size > compressed_size || extra > src.len() * 8 {
        return None;
    }
    let prefix_end = src.len().checked_sub(compressed_size)?;
    let mut data = src[prefix_end..src.len() - footer_size].iter().rev().copied();

    let mut out = vec![0u8; src.len() + extra];
    out[..prefix_end].copy_from_slice(&src[..prefix_end]);
    let mut pos = out.len(); // everything from `pos` on is already written

    while let Some(flags) = data.next() {
        for bit in (0..8).rev() {
            let Some(first) = data.next() else { break };
            if flags >> bit & 1 == 0 {
                pos = pos.checked_sub(1)?;
                out[pos] = first;
                continue;
            }
            let second = data.next()?;
            let len = (first >> 4) as usize + 3;
            let distance = ((first & 0x0F) as usize) << 8 | second as usize;
            // Byte by byte: source and destination may overlap
            for _ in 0..len {
                pos = pos.checked_sub(1)?;
                out[pos] = *out.get(pos + distance + 3)?;
            }
        }
    }
    // The decompressed part must end exactly where the plain prefix does
    (pos == prefix_end).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// "AB" stored plainly, then "abc" repeated 7 times: three literals and
    /// one 18-byte copy at distance 3.
    fn sample() -> Vec<u8> {
        let mut src = b"AB".to_vec();
        src.extend([0x00, 0xF0, b'a', b'b', b'c', 0b0001_0000]);
        src.extend([14, 0, 0, 8, 7, 0, 0, 0]); // compressed size, footer size, extra
        src
    }

    #[test]
    fn expands_literals_and_overlapping_copy() {
        assert_eq!(decompress(&sample()).unwrap(), b"ABabcabcabcabcabcabcabc");
    }

    #[test]
    fn rejects_corrupt_input() {
        assert_eq!(decompress(&[0; 7]), None); // shorter than the footer

        // (byte to change, new value)
        let cases = [
            (3, 0xF7),   // copy source past the end of the output
            (8, 17),     // compressed size larger than the input
            (11, 7),     // footer smaller than its fixed part
            (12, 6),     // output too small for the data
            (12, 8),     // data ends before the output is full
            (15, 0xFF),  // absurd output size
        ];
        for (index, value) in cases {
            let mut src = sample();
            src[index] = value;
            assert_eq!(decompress(&src), None, "byte {index} = {value}");
        }
    }
}
