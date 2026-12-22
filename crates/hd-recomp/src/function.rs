//! Finds the instructions that belong to one function.

use hd_arm::{Cond, Instr, Op, Reg, decode};
use std::collections::BTreeMap;

/// Instructions of a function by address.
pub type Function = BTreeMap<u32, Instr>;

/// Follows the control flow from `entry` until every path returns. Constants
/// between the instructions are never reached, so they are never decoded.
pub fn discover(code: &[u8], base: u32, entry: u32) -> Result<Function, String> {
    let mut found = Function::new();
    let mut pending = vec![entry];

    while let Some(addr) = pending.pop() {
        if found.contains_key(&addr) {
            continue;
        }
        let word = addr
            .checked_sub(base)
            .and_then(|start| code.get(start as usize..)?.first_chunk())
            .ok_or_else(|| format!("{addr:#010x}: akış kodun dışına çıkıyor"))?;
        let instr = decode(addr, u32::from_le_bytes(*word))
            .ok_or_else(|| format!("{addr:#010x}: tanınmayan komut"))?;

        if let Op::Branch { link: false, target } = instr.op {
            pending.push(target);
        }
        if instr.cond != Cond::Al || !ends_flow(&instr.op) {
            pending.push(addr + 4);
        }
        found.insert(addr, instr);
    }
    Ok(found)
}

/// Whether execution never continues at the next instruction.
fn ends_flow(op: &Op) -> bool {
    match *op {
        Op::Branch { link, .. } | Op::BranchReg { link, .. } => !link,
        Op::Alu { op, rd, .. } => rd == Reg(15) && !op.is_compare(),
        Op::Load { rd, .. } => rd == Reg(15),
        Op::Block { load, regs, .. } => load && regs >> 15 == 1,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::emit::emit;

    const BASE: u32 = 0x1000;

    fn code(words: &[u32]) -> Vec<u8> {
        words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    /// Both sides of a conditional branch are followed; the constant between
    /// them is not decoded.
    #[test]
    fn skips_constants() {
        let code = code(&[
            0x0A00_0001, // beq 0x100c
            0xE12F_FF1E, // bx lr
            0xFFFF_FFFF, // constant
            0xE12F_FF1E, // bx lr
        ]);
        let found = discover(&code, BASE, BASE).unwrap();
        assert_eq!(found.into_keys().collect::<Vec<_>>(), [0x1000, 0x1004, 0x100C]);
    }

    /// Execution starts at the entry even if a loop lies before it.
    #[test]
    fn starts_at_the_entry() {
        let code = code(&[
            0xE12F_FF1E, // bx lr
            0xEAFF_FFFD, // b 0x1000
        ]);
        let found = discover(&code, BASE, BASE + 4).unwrap();
        let c = emit("f", BASE + 4, &found, |_| None).unwrap();
        assert!(c.contains("(void)mem;\n    goto L_00001004;\n"), "{c}");
    }

    /// Unknown words, leaving the code and unsupported instructions are errors
    /// that name the address.
    #[test]
    fn reports_problems() {
        let unknown = discover(&code(&[0xFFFF_FFFF]), BASE, BASE).unwrap_err();
        assert!(unknown.contains("0x00001000"), "{unknown}");
        let outside = discover(&code(&[0xE1A0_0000]), BASE, BASE).unwrap_err();
        assert!(outside.contains("0x00001004"), "{outside}");

        // swi 0; bx lr
        let found = discover(&code(&[0xEF00_0000, 0xE12F_FF1E]), BASE, BASE).unwrap();
        let unsupported = emit("f", BASE, &found, |_| None).unwrap_err();
        assert!(unsupported.contains("0x00001000"), "{unsupported}");
    }
}
