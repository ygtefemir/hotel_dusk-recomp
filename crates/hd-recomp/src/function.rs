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
        if instr.cond != Cond::Al || !ends_flow(&instr.op) || is_register_call(&found, addr) || is_loop_entry(&found, addr) {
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
    /// The index counts instructions; cases may be several of them apart.
    stride: u32,
}

impl JumpTable {
    /// Every index and the address of its instruction.
    pub fn cases(&self) -> impl Iterator<Item = (u32, u32)> + use<> {
        let (first, stride) = (self.first, self.stride);
        (0..self.len).map(move |n| (n * stride, first + n * stride * 4))
    }

    pub fn entries(&self) -> impl Iterator<Item = u32> + use<> {
        self.cases().map(|(_, entry)| entry)
    }
}

/// Recognizes the jump at `addr` if the code before it limits the index:
///
/// ```text
/// cmp rX, #N                  cmp rX, #N       (signed index)
/// addls pc, pc, rX, lsl #2    bgt default
///                             cmp rX, #0
///                             addge pc, pc, rX, lsl #2
///
/// cmp rY, #N                  mov rX, #N       (jump into an unrolled loop)
/// bgt default                 suble rX, rX, #K (any number of times)
/// subs rX, rY, #K             add rX, rX, rX, lsl #1
/// addpl pc, pc, rX, lsl #2    add pc, pc, rX, lsl #2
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
    // The limit when a `bgt` at `skip` leaves the code for larger values
    let limit_at = |reg: Reg, skip: u32| {
        let instr = function.get(&skip)?;
        let leaves = instr.cond == Cond::Gt && matches!(instr.op, Op::Branch { link: false, .. });
        if leaves { compared_with(function, reg, skip) } else { None }
    };
    let mut stride = 1;
    let (start, limit) = match instr.cond {
        Cond::Ls => compared_with(function, index, addr)?,
        Cond::Ge => match compared_with(function, index, addr)? {
            (zero, 0) => limit_at(index, zero - 4)?,
            _ => return None,
        },
        Cond::Pl => match function.get(&(addr - 4))? {
            Instr {
                cond: Cond::Al,
                op: Op::Alu { op: AluOp::Sub, set_flags: true, rd, rn, operand: Operand::Imm { value, .. } },
            } if *rd == index => {
                let (compare, limit) = limit_at(*rn, addr - 8)?;
                (compare, limit.checked_sub(*value)?)
            }
            _ => return None,
        },
        Cond::Al => {
            stride = 3;
            tripled_maximum(function, index, addr - 4)?
        }
        _ => return None,
    };
    // Code that jumps in between would skip the limit
    let bypassed = function.values().any(|instr| {
        matches!(instr.op, Op::Branch { link: false, target } if start < target && target <= addr)
    });
    // PC reads as addr + 8. A huge limit means this is not a real switch
    (!bypassed && limit < 0x1000).then_some(JumpTable { index, first: addr + 8, len: limit + 1, stride })
}

/// The other way into an unrolled loop: from its end, whose address is a
/// constant, back by as many steps as are needed.
///
/// ```text
/// ldr rX, [pc, #offset]
/// sub pc, rX, rY, lsl #n
/// ```
fn is_loop_entry(function: &Function, addr: u32) -> bool {
    let Some(Instr { cond: Cond::Al, op: Op::Alu { op: AluOp::Sub, set_flags: false, rd: Reg(15), rn, operand } }) =
        function.get(&addr)
    else {
        return false;
    };
    let Operand::Reg(count, Shift::Imm(ShiftKind::Lsl, _)) = *operand else {
        return false;
    };
    *rn != Reg(15) && count != Reg(15) && literal_target(function, addr, *rn).is_some()
}

/// Where the jump of `is_loop_entry` at `addr` can lead: to any instruction
/// after it, up to the one that ends the flow.
pub fn loop_entries(function: &Function, addr: u32) -> Option<Vec<u32>> {
    is_loop_entry(function, addr).then(|| {
        let mut entries = Vec::new();
        for (&at, instr) in function.range(addr + 4..) {
            entries.push(at);
            if ends_flow(&instr.op) && instr.cond == Cond::Al {
                break;
            }
        }
        entries
    })
}

/// For `reg` tripled at `end`: where it got its first value, and that value.
/// In between it only becomes smaller, but not negative.
fn tripled_maximum(function: &Function, reg: Reg, end: u32) -> Option<(u32, u32)> {
    let tripled = Operand::Reg(reg, Shift::Imm(ShiftKind::Lsl, 1));
    match *function.get(&end)? {
        Instr { cond: Cond::Al, op: Op::Alu { op: AluOp::Add, rd, rn, operand, .. } }
            if rd == reg && rn == reg && operand == tripled => {}
        _ => return None,
    }
    let mut addr = end;
    let mut subtracted = 0;
    loop {
        addr = addr.checked_sub(4)?;
        match *function.get(&addr)? {
            Instr { cond: Cond::Al, op: Op::Alu { op: AluOp::Mov, rd, operand: Operand::Imm { value, .. }, .. } }
                if rd == reg =>
            {
                return (subtracted <= value).then_some((addr, value));
            }
            Instr { op: Op::Alu { op: AluOp::Sub, rd, rn, operand: Operand::Imm { value, .. }, .. }, .. }
                if rd == reg && rn == reg =>
            {
                subtracted += value;
            }
            Instr { op: Op::Alu { op, rd, .. }, .. } if op.is_compare() || (rd != reg && rd != Reg(15)) => {}
            _ => return None,
        }
    }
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
        let c = emit("f", BASE + 4, &found, |_| None, |_| None).unwrap();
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

        // cmp r1, #3; bgt default; subs r0, r1, #2; addpl pc, pc, r0, lsl #2; ...
        let shifted = [0xE351_0003, 0xCA00_0001, 0xE251_0002, 0x508F_F100, RET, RET, RET];
        assert_eq!(table(&shifted, 0x100C), Some(vec![0x1014, 0x1018]));
        let mut unlimited = shifted;
        unlimited[1] = 0xDA00_0001; // ble
        assert_eq!(table(&unlimited, 0x100C), None);

        // mov r2, #1; suble r2, r2, #1; add r2, r2, r2, lsl #1; add pc, pc, r2, lsl #2; ...
        let mut unrolled = [RET; 9];
        unrolled[..4].copy_from_slice(&[0xE3A0_2001, 0xD242_2001, 0xE082_2082, 0xE08F_F102]);
        assert_eq!(table(&unrolled, 0x100C), Some(vec![0x1014, 0x1020]));
        unrolled[1] = 0xD242_2002; // suble r2, r2, #2 could make it negative
        assert_eq!(table(&unrolled, 0x100C), None);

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

    /// A jump back from the end of an unrolled loop can reach each of its
    /// instructions and nothing else, and needs a constant as the end.
    #[test]
    fn enters_loops_from_the_end() {
        // ldr r3, [pc, #16]; sub pc, r3, r2, lsl #2; strh r1, [r0], #2 (twice); bx lr
        let mut words = [0xE59F_3010, 0xE043_F102, 0xE0C0_10B2, 0xE0C0_10B2, 0xE12F_FF1E];
        let found = discover(&code(&words), BASE, BASE).unwrap();
        assert_eq!(loop_entries(&found, 0x1004), Some(vec![0x1008, 0x100C, 0x1010]));
        let c = emit("f", BASE, &found, |_| None, |_| None).unwrap();
        assert!(c.contains("switch (cpu->r[3] - (cpu->r[2] << 2)) { case 0x1008u: goto L_00001008; "), "{c}");
        assert!(c.contains("case 0x1010u: goto L_00001010; default: bad_jump(0x1004u); }"), "{c}");
        words[0] = 0xE1A0_3004; // mov r3, r4
        let found = trace(&code(&words), BASE, BASE).function;
        assert_eq!(loop_entries(&found, 0x1004), None);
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
        let c = |words: &[u32]| emit("f", BASE, &trace(&code(words), BASE, BASE).function, |_| None, |_| None);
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
        let c = emit("f", BASE + 4, &caller, |target| (target == BASE + 1).then(|| "g".to_string()), |_| None).unwrap();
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
        let unsupported = emit("f", BASE, &found, |_| None, |_| None).unwrap_err();
        assert!(unsupported.contains("0x00001000"), "{unsupported}");
    }
}
