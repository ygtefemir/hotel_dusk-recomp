use crate::*;

const LR : Reg = Reg(14);

/// Decodes a 16-bit Thumb instruction. The game has very little Thumb code,
/// so only the formats that occur in it are known; `None` for all others.
/// None of them depends on the address of the instruction.
///
/// Format numbers: GBATEK, "THUMB Binary Opcode Format".
pub fn decode_thumb(half : u16) -> Option<Instr> {
    let low = |n : u32| Reg((half >> n & 7) as u8);
    let bit = |n : u32| half >> n & 1 == 1;
    let imm8 = half & 0xFF;
    let (rd, rs) = (low(0), low(3));
    let value = |value : u16| Operand::Imm { value : value as u32, rotate : 0 };
    // Without a high register, all of these set the flags
    let alu = |op, rd, rn, operand| Op::Alu { op, set_flags : true, rd, rn, operand };

    let op = match half >> 11 {
        // 1: move shifted register; LSR and ASR by 0 mean 32
        kind @ 0..=2 => {
            let shift = match (kind, (half >> 6 & 0x1F) as u8) {
                (0, amount) => Shift::Imm(ShiftKind::Lsl, amount),
                (1, 0) => Shift::Imm(ShiftKind::Lsr, 32),
                (1, amount) => Shift::Imm(ShiftKind::Lsr, amount),
                (_, 0) => Shift::Imm(ShiftKind::Asr, 32),
                (_, amount) => Shift::Imm(ShiftKind::Asr, amount),
            };
            alu(AluOp::Mov, rd, Reg(0), Operand::Reg(rs, shift))
        }
        // 2: add/subtract a register or 3-bit value
        3 => {
            let operand = if bit(10) {
                value(half >> 6 & 7)
            } else {
                Operand::Reg(low(6), Shift::Imm(ShiftKind::Lsl, 0))
            };
            alu(if bit(9) { AluOp::Sub } else { AluOp::Add }, rd, rs, operand)
        }
        // 3: operations with an 8-bit value
        4 => alu(AluOp::Mov, low(8), Reg(0), value(imm8)),
        5 => alu(AluOp::Cmp, Reg(0), low(8), value(imm8)),
        6 => alu(AluOp::Add, low(8), low(8), value(imm8)),
        7 => alu(AluOp::Sub, low(8), low(8), value(imm8)),
        // 4: only NEG
        8 if half >> 6 == 0x109 => alu(AluOp::Rsb, rd, rs, value(0)),
        // 5: only BX LR
        8 if half == 0x4770 => Op::BranchReg { link : false, rm : LR },
        // 9: word and byte transfers; word offsets count words
        12..=15 => {
            let (width, scale) = if bit(12) { (Width::Byte, 1) } else { (Width::Word, 4) };
            let offset = Offset::Imm((half >> 6 & 0x1F) * scale);
            let addr = Address { base : rs, offset, add : true, index : Index::Offset };
            if bit(11) {
                Op::Load { width, user : false, rd, addr }
            } else {
                Op::Store { width, user : false, rd, addr }
            }
        }
        // 15: STMIA/LDMIA; a loaded base is not written back
        24 | 25 if imm8 != 0 => {
            let (load, base) = (bit(11), low(8));
            let writeback = !(load && imm8 >> base.0 & 1 == 1);
            Op::Block { load, base, regs : imm8, add : true, before : false, writeback, user : false }
        }
        // 17
        27 if half >> 8 == 0xDF => Op::Swi { comment : imm8 as u32 },
        _ => return None,
    };
    Some(Instr { cond : Cond::Al, op })
}
