//! Lists decoded ARM instructions from the ARM9 binary or an overlay.

/// Prints `count` instructions of `code`, which is loaded at `base`.
pub fn disasm(code: &[u8], base: u32, addr: u32, count: usize) -> Result<(), String> {
    if addr % 4 != 0 {
        return Err(format!("{addr:#010x}: ARM komutları 4'ün katı adreste durur"));
    }
    let bytes = addr
        .checked_sub(base)
        .and_then(|start| code.get(start as usize..))
        .filter(|bytes| !bytes.is_empty())
        .ok_or_else(|| format!("{addr:#010x} bu kodun içinde değil"))?;

    for (word, at) in bytes.chunks_exact(4).zip((addr..).step_by(4)).take(count) {
        let word = u32::from_le_bytes([word[0], word[1], word[2], word[3]]);
        match hd_arm::decode(at, word) {
            Some(instr) => println!("{at:08x}  {word:08x}  {instr}"),
            None => println!("{at:08x}  {word:08x}  ??"),
        }
    }
    Ok(())
}
