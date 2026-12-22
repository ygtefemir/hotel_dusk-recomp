use crate::*;

const CONDS : [Cond; 15] = {
    use Cond::*;
    [Eq, Ne, Cs, Cc, Mi, Pl, Vs, Vc, Hi, Ls, Ge, Lt, Gt, Le, Al]
};
const ALU_OPS : [AluOp; 16] = {
    use AluOp::*;
    [And, Eor, Sub, Rsb, Add, Adc, Sbc, Rsc, Tst, Teq, Cmp, Cmn, Orr, Mov, Bic, Mvn]
};
const SHIFTS : [ShiftKind; 4] = [ShiftKind::Lsl, ShiftKind::Lsr, ShiftKind::Asr, ShiftKind::Ror];

fn bit(word : u32, n : u32) -> bool {
    word >> n & 1 == 1
}

/// Four-bit field starting at bit `n`.
fn nibble(word : u32, n : u32) -> u8 {
    (word >> n & 0xF) as u8
}

fn reg(word : u32, n : u32) -> Reg {
    Reg(nibble(word, n))
}

fn half(word : u32, n : u32) -> Half {
    if bit(word, n) { Half::Top } else { Half::Bottom }
}

/// Decodes the ARM instruction `word` located at `addr`. Returns `None` for
/// anything that is not a valid ARMv5TE instruction the DS can execute.
pub fn decode(addr : u32, word : u32) -> Option<Instr> {
    let Some(&cond) = CONDS.get(nibble(word, 28) as usize) else {
        return unconditional(addr, word);
    };
    let op = match word >> 25 & 7 {
        0 if word & 0x90 == 0x90 => multiply_or_half_transfer(word),
        // Compare operations without the S bit are a separate group
        0 if word & 0x0190_0000 == 0x0100_0000 => misc(word),
        1 if word & 0x0190_0000 == 0x0100_0000 => msr_imm(word),
        0 | 1 => alu(word),
        2 => transfer(word),
        3 if !bit(word, 4) => transfer(word),
        4 => block(word),
        5 => Some(Op::Branch { link : bit(word, 24), target : branch_target(addr, word) }),
        7 if bit(word, 24) => Some(Op::Swi { comment : word & 0x00FF_FFFF }),
        7 if bit(word, 4) => Some(Op::Coproc {
            load : bit(word, 20),
            cp : nibble(word, 8),
            op1 : (word >> 21 & 7) as u8,
            rd : reg(word, 12),
            crn : nibble(word, 16),
            crm : nibble(word, 0),
            op2 : (word >> 5 & 7) as u8,
        }),
        _ => None,
    }?;
    // BKPT only exists without a condition
    if matches!(op, Op::Bkpt { .. }) && cond != Cond::Al {
        return None;
    }
    Some(Instr { cond, op })
}

/// The condition value 0xF holds instructions that always execute.
fn unconditional(addr : u32, word : u32) -> Option<Instr> {
    let op = if word >> 25 & 7 == 5 {
        let half = (bit(word, 24) as u32) << 1;
        Op::BranchThumb { target : branch_target(addr, word).wrapping_add(half) }
    } else if word & 0x0D70_F000 == 0x0550_F000 && !(bit(word, 25) && bit(word, 4)) {
        Op::Preload { addr : address(word) }
    } else {
        return None;
    };
    Some(Instr { cond : Cond::Al, op })
}

/// Signed 24-bit word offset, relative to the instruction address plus 8.
fn branch_target(addr : u32, word : u32) -> u32 {
    let offset = ((word << 8) as i32 >> 6) as u32;
    addr.wrapping_add(8).wrapping_add(offset)
}

fn rotated_imm(word : u32) -> (u32, u8) {
    let rotate = nibble(word, 8) * 2;
    ((word & 0xFF).rotate_right(rotate as u32), rotate)
}

/// Register operand with a fixed shift; amount 0 is special except for LSL.
fn shifted_reg(word : u32) -> (Reg, Shift) {
    let kind = SHIFTS[(word >> 5 & 3) as usize];
    let shift = match (kind, (word >> 7 & 0x1F) as u8) {
        (ShiftKind::Ror, 0) => Shift::Rrx,
        (ShiftKind::Lsr | ShiftKind::Asr, 0) => Shift::Imm(kind, 32),
        (_, amount) => Shift::Imm(kind, amount),
    };
    (reg(word, 0), shift)
}

fn alu(word : u32) -> Option<Op> {
    let op = ALU_OPS[nibble(word, 21) as usize];
    let (rn, rd) = (reg(word, 16), reg(word, 12));
    let unused = match op {
        AluOp::Mov | AluOp::Mvn => rn,
        AluOp::Tst | AluOp::Teq | AluOp::Cmp | AluOp::Cmn => rd,
        _ => Reg(0),
    };
    if unused != Reg(0) {
        return None; // field must be zero
    }
    let operand = if bit(word, 25) {
        let (value, rotate) = rotated_imm(word);
        Operand::Imm { value, rotate }
    } else if bit(word, 4) {
        let kind = SHIFTS[(word >> 5 & 3) as usize];
        Operand::Reg(reg(word, 0), Shift::Reg(kind, reg(word, 8)))
    } else {
        let (rm, shift) = shifted_reg(word);
        Operand::Reg(rm, shift)
    };
    Some(Op::Alu { op, set_flags : bit(word, 20), rd, rn, operand })
}

/// Bits 4 and 7 set: multiplies, SWP and the halfword/signed/double transfers.
fn multiply_or_half_transfer(word : u32) -> Option<Op> {
    let set_flags = bit(word, 20);
    let (rm, rs) = (reg(word, 0), reg(word, 8));
    if word >> 5 & 3 != 0 {
        return half_transfer(word);
    }
    match word >> 20 & 0x1F {
        0..=1 if nibble(word, 12) == 0 => {
            Some(Op::Mul { set_flags, rd : reg(word, 16), rm, rs, acc : None })
        }
        2..=3 => {
            Some(Op::Mul { set_flags, rd : reg(word, 16), rm, rs, acc : Some(reg(word, 12)) })
        }
        8..=15 => Some(Op::MulLong {
            signed : bit(word, 22),
            accumulate : bit(word, 21),
            set_flags,
            lo : reg(word, 12),
            hi : reg(word, 16),
            rm,
            rs,
        }),
        16 | 20 if nibble(word, 8) == 0 => {
            Some(Op::Swap { byte : bit(word, 22), rd : reg(word, 12), rm, rn : reg(word, 16) })
        }
        _ => None,
    }
}

fn index(word : u32) -> Index {
    match (bit(word, 24), bit(word, 21)) {
        (true, false) => Index::Offset,
        (true, true) => Index::Pre,
        (false, _) => Index::Post,
    }
}

fn half_transfer(word : u32) -> Option<Op> {
    let imm = bit(word, 22);
    // Post-indexing already writes back, so W must be clear there
    if (!bit(word, 24) && bit(word, 21)) || (!imm && nibble(word, 8) != 0) {
        return None;
    }
    let offset = if imm {
        Offset::Imm((nibble(word, 8) << 4 | nibble(word, 0)) as u16)
    } else {
        Offset::Reg(reg(word, 0), Shift::Imm(ShiftKind::Lsl, 0))
    };
    let addr = Address { base : reg(word, 16), offset, add : bit(word, 23), index : index(word) };
    let rd = reg(word, 12);
    let load = |width| Op::Load { width, user : false, rd, addr };
    let store = |width| Op::Store { width, user : false, rd, addr };
    let op = match (bit(word, 20), word >> 5 & 3) {
        (true, 1) => load(Width::Half),
        (true, 2) => load(Width::SignedByte),
        (true, _) => load(Width::SignedHalf),
        (false, 1) => store(Width::Half),
        // Doubleword transfers use the pair rd, rd+1
        (false, _) if rd.0 % 2 == 1 => return None,
        (false, 2) => load(Width::Double),
        (false, _) => store(Width::Double),
    };
    Some(op)
}

fn address(word : u32) -> Address {
    let offset = if bit(word, 25) {
        let (rm, shift) = shifted_reg(word);
        Offset::Reg(rm, shift)
    } else {
        Offset::Imm((word & 0xFFF) as u16)
    };
    Address { base : reg(word, 16), offset, add : bit(word, 23), index : index(word) }
}

fn transfer(word : u32) -> Option<Op> {
    let width = if bit(word, 22) { Width::Byte } else { Width::Word };
    let user = !bit(word, 24) && bit(word, 21);
    let (rd, addr) = (reg(word, 12), address(word));
    Some(if bit(word, 20) {
        Op::Load { width, user, rd, addr }
    } else {
        Op::Store { width, user, rd, addr }
    })
}

fn block(word : u32) -> Option<Op> {
    let regs = word as u16;
    (regs != 0).then_some(Op::Block {
        load : bit(word, 20),
        base : reg(word, 16),
        regs,
        add : bit(word, 23),
        before : bit(word, 24),
        writeback : bit(word, 21),
        user : bit(word, 22),
    })
}

fn msr_imm(word : u32) -> Option<Op> {
    let source = MsrSource::Imm(rotated_imm(word).0);
    (word & 0x0FB0_F000 == 0x0320_F000)
        .then_some(Op::Msr { spsr : bit(word, 22), fields : nibble(word, 16), source })
}

/// Status register access, BX/BLX, CLZ, saturating and 16-bit multiplies.
fn misc(word : u32) -> Option<Op> {
    let kind = word >> 21 & 3;
    let rm = reg(word, 0);
    let op = match (nibble(word, 4), kind) {
        (0, 0 | 2) if word & 0x000F_0F0F == 0x000F_0000 => {
            Op::Mrs { spsr : bit(word, 22), rd : reg(word, 12) }
        }
        (0, 1 | 3) if word & 0xFF00 == 0xF000 => {
            Op::Msr { spsr : bit(word, 22), fields : nibble(word, 16), source : MsrSource::Reg(rm) }
        }
        (1 | 3, 1) if word & 0x000F_FF00 == 0x000F_FF00 => {
            Op::BranchReg { link : bit(word, 5), rm }
        }
        (1, 3) if word & 0x000F_0F00 == 0x000F_0F00 => Op::Clz { rd : reg(word, 12), rm },
        (5, _) if nibble(word, 8) == 0 => {
            let op = [SatOp::Add, SatOp::Sub, SatOp::DoubleAdd, SatOp::DoubleSub][kind as usize];
            Op::Saturating { op, rd : reg(word, 12), rm, rn : reg(word, 16) }
        }
        (7, 1) => Op::Bkpt { comment : (word >> 4 & 0xFFF0 | word & 0xF) as u16 },
        (8 | 10 | 12 | 14, _) => return half_multiply(word, kind),
        _ => return None,
    };
    Some(op)
}

fn half_multiply(word : u32, kind : u32) -> Option<Op> {
    let (rd, ra) = (reg(word, 16), reg(word, 12));
    let (rm, rs) = (reg(word, 0), reg(word, 8));
    let (x, y) = (half(word, 5), half(word, 6));
    match kind {
        0 => Some(Op::MulHalf { rd, rm, x, rs, y, acc : Some(ra) }),
        // For the word-by-half forms bit 5 tells SMULW from SMLAW
        1 if x == Half::Bottom => Some(Op::MulWordHalf { rd, rm, rs, y, acc : Some(ra) }),
        1 if ra == Reg(0) => Some(Op::MulWordHalf { rd, rm, rs, y, acc : None }),
        2 => Some(Op::MulHalfLong { lo : ra, hi : rd, rm, x, rs, y }),
        3 if ra == Reg(0) => Some(Op::MulHalf { rd, rm, x, rs, y, acc : None }),
        _ => None,
    }
}
