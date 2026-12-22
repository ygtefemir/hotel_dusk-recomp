//! Lists decoded instructions from the ARM9 binary or an overlay.

use crate::function::instr_size;

/// Prints `count` instructions of `code`, which is loaded at `base`. An odd
/// `addr` means Thumb code at the address below it.
pub fn disasm(code: &[u8], base: u32, addr: u32, count: usize) -> Result<(), String> {
    if addr % 4 == 2 {
        return Err(format!("{addr:#010x}: ARM komutları 4'ün katı adreste durur, Thumb için adrese 1 ekle"));
    }
    let (size, addr) = (instr_size(addr) as usize, addr & !1);
    let bytes = addr
        .checked_sub(base)
        .and_then(|start| code.get(start as usize..))
        .filter(|bytes| !bytes.is_empty())
        .ok_or_else(|| format!("{addr:#010x} bu kodun içinde değil"))?;

    for (bytes, at) in bytes.chunks_exact(size).zip((addr..).step_by(size)).take(count) {
        let (word, instr) = match *bytes {
            [a, b] => (u16::from_le_bytes([a, b]) as u32, hd_arm::decode_thumb(u16::from_le_bytes([a, b]))),
            [a, b, c, d] => {
                let word = u32::from_le_bytes([a, b, c, d]);
                (word, hd_arm::decode(at, word))
            }
            _ => unreachable!("an instruction has 2 or 4 bytes"),
        };
        let text = instr.map_or("??".to_string(), |instr| instr.to_string());
        println!("{at:08x}  {word:0width$x}  {text}", width = size * 2);
    }
    Ok(())
}
