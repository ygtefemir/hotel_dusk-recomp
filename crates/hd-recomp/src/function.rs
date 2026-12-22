//! Finds the instructions that belong to one function.

use hd_arm::*;
use std::collections::{BTreeMap, BTreeSet};

/// Instructions of a function by address.
pub type Function = BTreeMap<u32, Instr>;

/// A function as far as it could be followed.
pub struct Trace {
    pub function: Function,
    /// Address and reason of every path that had to be abandoned.
    pub problems: Vec<(u32, String)>,
}

/// Follows the control flow from `entry` until every path returns. Constants
/// between the instructions are never reached, so they are never decoded.
/// As in `bx`, an odd `entry` means Thumb code at the address below it.
pub fn trace(code: &[u8], base: u32, entry: u32) -> Trace {
    let mut found = Function::new();
    let mut problems = Vec::new();
    let thumb = entry & 1 == 1;
    let mut pending = vec![entry & !1];
    let mut tables = BTreeSet::new();

    loop {
        let Some(addr) = pending.pop() else {
            // A table is only recognized once the code before it is known
            for &addr in found.keys() {
                if let Some(table) = jump_table(&found, addr)
                    && tables.insert(addr)
                {
                    pending.extend(table.entries());
                }
            }
            if pending.is_empty() {
                break;
            }
            continue;
        };
        if found.contains_key(&addr) {
            continue;
        }
        let bytes = addr.checked_sub(base).and_then(|start| code.get(start as usize..)).unwrap_or(&[]);
        let instr = if thumb {
            bytes.first_chunk().map(|half| decode_thumb(u16::from_le_bytes(*half)))
        } else {
            bytes.first_chunk().map(|word| decode(addr, u32::from_le_bytes(*word)))
        };
        let Some(instr) = instr else {
            problems.push((addr, "akış kodun dışına çıkıyor".to_string()));
            continue;
        };
        let Some(instr) = instr else {
            problems.push((addr, "tanınmayan komut".to_string()));
            continue;
        };

        if let Op::Branch { link: false, target } = instr.op {
            pending.push(target);
        }
        found.insert(addr, instr);
        if instr.cond != Cond::Al || !ends_flow(&instr.op) || is_register_call(&found, addr) {
            pending.push(addr + instr_size(entry));
        }
    }
    Trace { function: found, problems }
}

/// Bytes per instruction in the function at `entry`.
pub fn instr_size(entry: u32) -> u32 {
    if entry & 1 == 1 { 2 } else { 4 }
}

/// Compiled `switch`: `add pc, pc, index, lsl #2` jumps to one of the
/// instructions that follow it.
pub struct JumpTable {
    pub index: Reg,
    first: u32,
    len: u32,
}

impl JumpTable {
    /// Address of the instruction for every index, starting at 0.
    pub fn entries(&self) -> impl Iterator<Item = u32> + use<> {
        (self.first..).step_by(4).take(self.len as usize)
    }
}

/// Recognizes the jump at `addr` if the code before it limits the index:
///
/// ```text
/// cmp rX, #N                  cmp rX, #N       (signed index)
/// addls pc, pc, rX, lsl #2    bgt default
///                             cmp rX, #0
///                             addge pc, pc, rX, lsl #2
/// ```
pub fn jump_table(function: &Function, addr: u32) -> Option<JumpTable> {
    const PC: Reg = Reg(15);
    let instr = function.get(&addr)?;
    let Op::Alu { op: AluOp::Add, set_flags: false, rd: PC, rn: PC, operand } = instr.op else {
        return None;
    };
    let Operand::Reg(index, Shift::Imm(ShiftKind::Lsl, 2)) = operand else {
        return None;
    };
    let (compare, limit) = match (instr.cond, compared_with(function, index, addr)?) {
        (Cond::Ls, found) => found,
        (Cond::Ge, (zero, 0)) => {
            let skip = function.get(&(zero - 4))?;
            if skip.cond != Cond::Gt || !matches!(skip.op, Op::Branch { link: false, .. }) {
                return None;
            }
            compared_with(function, index, zero - 4)?
        }
        _ => return None,
    };
    // Code that jumps in between would skip the limit
    let bypassed = function.values().any(|instr| {
        matches!(instr.op, Op::Branch { link: false, target } if compare < target && target <= addr)
    });
    // PC reads as addr + 8. A huge limit means this is not a real switch
    (!bypassed && limit < 0x1000).then_some(JumpTable { index, first: addr + 8, len: limit + 1 })
}

/// Address and value of the `cmp reg, #value` whose flags and register are
/// still unchanged when execution reaches `end`.
fn compared_with(function: &Function, reg: Reg, end: u32) -> Option<(u32, u32)> {
    let mut addr = end;
    loop {
        addr = addr.checked_sub(4)?;
        let instr = function.get(&addr)?;
        let moves_reg = |at: Address| at.base == reg && at.index != Index::Offset;
        match instr.op {
            Op::Alu { op: AluOp::Cmp, rn, operand: Operand::Imm { value, .. }, .. } => {
                return (rn == reg && instr.cond == Cond::Al).then_some((addr, value));
            }
            Op::Alu { set_flags: false, rd, .. } if rd != reg && rd != Reg(15) => {}
            Op::Load { rd, addr: at, .. } if rd != reg && rd != Reg(15) && !moves_reg(at) => {}
            Op::Store { addr: at, .. } if !moves_reg(at) => {}
            _ => return None,
        }
    }
}

/// Address of the constant that `ldr reg, [pc, #offset]` loaded for the jump
/// at `addr`, if nothing else wrote `reg` in between.
pub fn literal_target(function: &Function, addr: u32, reg: Reg) -> Option<u32> {
    let mut at = addr;
    loop {
        at = at.checked_sub(4)?;
        match function.get(&at)?.op {
            Op::Load { width: Width::Word, rd, addr: from, .. } if rd == reg => {
                return match from {
                    Address { base: Reg(15), offset: Offset::Imm(offset), add: true, index: Index::Offset } => {
                        Some(at + 8 + offset as u32)
                    }
                    _ => None,
                };
            }
            Op::Alu { op, rd, .. } if op.is_compare() || (rd != reg && rd != Reg(15)) => {}
            Op::Load { rd, .. } if rd != Reg(15) => {}
            Op::Store { .. } | Op::Mul { .. } => {}
            Op::Block { load, regs, .. } if !load || regs >> reg.0 & 1 == 0 => {}
            _ => return None,
        }
    }
}

/// Whether the instruction at `addr` is a call to the address in a register:
/// `blx`, or the older `mov lr, pc` followed by `bx`.
pub fn is_register_call(function: &Function, addr: u32) -> bool {
    let (pc, lr) = (Reg(15), Reg(14));
    let Some(Instr { cond, op: Op::BranchReg { link, .. } }) = function.get(&addr) else {
        return false;
    };
    let operand = Operand::Reg(pc, Shift::Imm(ShiftKind::Lsl, 0));
    let save = Op::Alu { op: AluOp::Mov, set_flags: false, rd: lr, rn: Reg(0), operand };
    *link || function.get(&(addr - 4)) == Some(&Instr { cond: *cond, op: save })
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

    /// The complete function, or the first problem.
    fn discover(code: &[u8], base: u32, entry: u32) -> Result<Function, String> {
        let found = trace(code, base, entry);
        match found.problems.first() {
            Some((addr, problem)) => Err(format!("{addr:#010x}: {problem}")),
            None => Ok(found.function),
        }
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
        assert!(c.contains("enter(cpu, mem, 0x1004u);\n    goto L_00001004;\n"), "{c}");
    }

    /// Both forms of the bounds check give the number of cases; anything that
    /// makes the limit unreliable is not treated as a table.
    #[test]
    fn recognizes_jump_tables() {
        const RET: u32 = 0xE12F_FF1E; // bx lr
        let table = |words: &[u32], addr| {
            let found = trace(&code(words), BASE, BASE).function;
            jump_table(&found, addr).map(|t| t.entries().collect::<Vec<_>>())
        };
        // cmp r0, #1; mov r1, #0; addls pc, pc, r0, lsl #2; default; 2 cases
        let unsigned = [0xE350_0001, 0xE3A0_1000, 0x908F_F100, RET, RET, RET];
        assert_eq!(table(&unsigned, 0x1008), Some(vec![0x1010, 0x1014]));

        // cmp r0, #1; bgt default; cmp r0, #0; addge pc, pc, r0, lsl #2; ...
        let signed = [0xE350_0001, 0xCA00_0001, 0xE350_0000, 0xA08F_F100, RET, RET, RET];
        assert_eq!(table(&signed, 0x100C), Some(vec![0x1014, 0x1018]));

        let mut changed = unsigned;
        changed[1] = 0xE3A0_0005; // mov r0, #5
        assert_eq!(table(&changed, 0x1008), None);
        let mut other = unsigned;
        other[0] = 0xE351_0001; // cmp r1, #1
        assert_eq!(table(&other, 0x1008), None);
        let mut bypassed = unsigned;
        bypassed[4] = 0xEAFF_FFFC; // case 0: b 0x1008
        assert_eq!(table(&bypassed, 0x1008), None);
    }

    /// `bx` through a constant is a known jump, unless the register changes.
    #[test]
    fn finds_constant_jump_targets() {
        let target = |words: &[u32], addr| {
            literal_target(&trace(&code(words), BASE, BASE).function, addr, Reg(12))
        };
        // ldr r12, [pc]; mov r0, #0; bx r12
        let mut words = [0xE59F_C000, 0xE3A0_0000, 0xE12F_FF1C, 0x1234];
        assert_eq!(target(&words, 0x1008), Some(0x1008));
        words[1] = 0xE3A0_C000; // mov r12, #0
        assert_eq!(target(&words, 0x1008), None);
        words[1] = 0xE590_C000; // ldr r12, [r0]
        assert_eq!(target(&words, 0x1008), None);
    }

    /// Calls check where they return to, a final `bx` returns for its caller,
    /// and a `bx` with a new LR continues at that address.
    #[test]
    fn translates_register_jumps() {
        let c = |words: &[u32]| emit("f", BASE, &trace(&code(words), BASE, BASE).function, |_| None);
        let call = c(&[0xE12F_FF33, 0xE12F_FF1E]).unwrap(); // blx r3; bx lr
        assert!(call.contains("target = cpu->r[3]; cpu->r[14] = 0x1004u; call_indirect(cpu, mem, target); check_return(cpu, 0x1004u);"), "{call}");
        let jump = c(&[0xE12F_FF13]).unwrap(); // bx r3
        assert!(jump.contains("{ call_indirect(cpu, mem, cpu->r[3]); return; }"), "{jump}");
        let old_call = c(&[0xE1A0_E00F, 0xE12F_FF13, 0xE12F_FF1E]).unwrap(); // mov lr, pc; bx r3; bx lr
        assert!(old_call.contains("check_return(cpu, 0x1008u);"), "{old_call}");
        let detour = c(&[0xE59F_E000, 0xE12F_FF13]).unwrap(); // ldr lr, [pc]; bx r3
        assert!(detour.contains("cpu->r[3]); call_indirect(cpu, mem, cpu->r[15]); return;"), "{detour}");
    }

    /// An odd entry is Thumb code, and calls to it use the odd address.
    #[test]
    fn follows_thumb_code() {
        let code = code(&[
            0x4770_2001, // movs r0, #1; bx lr
            0xFAFF_FFFD, // blx 0x1000
            0xE12F_FF1E, // bx lr
        ]);
        let thumb = discover(&code, BASE, BASE + 1).unwrap();
        assert_eq!(thumb.into_keys().collect::<Vec<_>>(), [0x1000, 0x1002]);

        let caller = discover(&code, BASE, BASE + 4).unwrap();
        let c = emit("f", BASE + 4, &caller, |target| (target == BASE + 1).then(|| "g".to_string())).unwrap();
        assert!(c.contains("cpu->r[14] = 0x1008u; g(cpu, mem);"), "{c}");
    }

    /// Unknown words, leaving the code and unsupported instructions are errors
    /// that name the address.
    #[test]
    fn reports_problems() {
        let unknown = discover(&code(&[0xFFFF_FFFF]), BASE, BASE).unwrap_err();
        assert!(unknown.contains("0x00001000"), "{unknown}");
        let outside = discover(&code(&[0xE1A0_0000]), BASE, BASE).unwrap_err();
        assert!(outside.contains("0x00001004"), "{outside}");

        // bkpt; bx lr
        let found = discover(&code(&[0xE120_0070, 0xE12F_FF1E]), BASE, BASE).unwrap();
        let unsupported = emit("f", BASE, &found, |_| None).unwrap_err();
        assert!(unsupported.contains("0x00001000"), "{unsupported}");
    }
}
