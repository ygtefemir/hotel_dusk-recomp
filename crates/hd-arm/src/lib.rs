//! Decoder for the instructions of the DS main CPU (ARMv5TE).
//!
//! `decode` turns a 32-bit ARM word into an `Instr`, `decode_thumb` does the
//! same for a 16-bit Thumb instruction. An `Instr` only describes the
//! instruction; what it does to registers and memory is up to the caller.
//! Encodings: GBATEK, "ARM Binary Opcode Format".

mod decode;
mod display;
#[cfg(test)]
mod tests;
mod thumb;

pub use decode::decode;
pub use thumb::decode_thumb;

/// Register number, 0-15. R13 = SP, R14 = LR, R15 = PC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reg(pub u8);

/// Execution condition, in encoding order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cond { Eq, Ne, Cs, Cc, Mi, Pl, Vs, Vc, Hi, Ls, Ge, Lt, Gt, Le, Al }

/// Data processing operation, in encoding order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AluOp { And, Eor, Sub, Rsb, Add, Adc, Sbc, Rsc, Tst, Teq, Cmp, Cmn, Orr, Mov, Bic, Mvn }

impl AluOp {
    /// TST/TEQ/CMP/CMN only set flags and have no destination.
    pub fn is_compare(self) -> bool {
        matches!(self, AluOp::Tst | AluOp::Teq | AluOp::Cmp | AluOp::Cmn)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShiftKind { Lsl, Lsr, Asr, Ror }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shift {
    /// Fixed amount, 0-32. `Lsl` by 0 means no shift.
    Imm(ShiftKind, u8),
    /// Amount taken from the low byte of a register.
    Reg(ShiftKind, Reg),
    /// Rotate right by one through the carry flag.
    Rrx,
}

/// Second operand of a data processing instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operand {
    /// `value` is already rotated. A non-zero `rotate` also means that
    /// flag-setting logical operations copy bit 31 of `value` to carry.
    Imm { value : u32, rotate : u8 },
    Reg(Reg, Shift),
}

/// Memory address: `base` plus or minus `offset`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Address {
    pub base : Reg,
    pub offset : Offset,
    pub add : bool,
    pub index : Index,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Offset { Imm(u16), Reg(Reg, Shift) }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Index {
    /// `[base, offset]`: base unchanged.
    Offset,
    /// `[base, offset]!`: base updated before the access.
    Pre,
    /// `[base], offset`: base updated after the access.
    Post,
}

/// Size and sign extension of a single memory transfer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Width { Word, Byte, Half, SignedByte, SignedHalf, Double }

/// Which half of a register a 16-bit multiply uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Half { Bottom, Top }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SatOp { Add, Sub, DoubleAdd, DoubleSub }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MsrSource { Imm(u32), Reg(Reg) }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Instr {
    pub cond : Cond,
    pub op : Op,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    /// `rd` is unused by TST/TEQ/CMP/CMN, `rn` by MOV/MVN.
    Alu { op : AluOp, set_flags : bool, rd : Reg, rn : Reg, operand : Operand },
    /// MUL, or MLA when `acc` is present.
    Mul { set_flags : bool, rd : Reg, rm : Reg, rs : Reg, acc : Option<Reg> },
    /// UMULL/UMLAL/SMULL/SMLAL.
    MulLong { signed : bool, accumulate : bool, set_flags : bool, lo : Reg, hi : Reg, rm : Reg, rs : Reg },
    /// SMULxy, or SMLAxy when `acc` is present.
    MulHalf { rd : Reg, rm : Reg, x : Half, rs : Reg, y : Half, acc : Option<Reg> },
    /// SMULWy, or SMLAWy when `acc` is present.
    MulWordHalf { rd : Reg, rm : Reg, rs : Reg, y : Half, acc : Option<Reg> },
    /// SMLALxy.
    MulHalfLong { lo : Reg, hi : Reg, rm : Reg, x : Half, rs : Reg, y : Half },
    /// QADD/QSUB/QDADD/QDSUB.
    Saturating { op : SatOp, rd : Reg, rm : Reg, rn : Reg },
    Clz { rd : Reg, rm : Reg },
    /// `user` marks the LDRT/STRT forms.
    Load { width : Width, user : bool, rd : Reg, addr : Address },
    Store { width : Width, user : bool, rd : Reg, addr : Address },
    /// LDM/STM. Bit n of `regs` stands for register n; `user` is the `^` suffix.
    Block { load : bool, base : Reg, regs : u16, add : bool, before : bool, writeback : bool, user : bool },
    Swap { byte : bool, rd : Reg, rm : Reg, rn : Reg },
    Branch { link : bool, target : u32 },
    /// BLX with a fixed target; always switches to Thumb.
    BranchThumb { target : u32 },
    /// BX/BLX; bit 0 of the register selects Thumb.
    BranchReg { link : bool, rm : Reg },
    Mrs { spsr : bool, rd : Reg },
    /// Bits 0-3 of `fields`: control, extension, status, flags.
    Msr { spsr : bool, fields : u8, source : MsrSource },
    /// MRC when `load`, MCR otherwise.
    Coproc { load : bool, cp : u8, op1 : u8, rd : Reg, crn : u8, crm : u8, op2 : u8 },
    Preload { addr : Address },
    Swi { comment : u32 },
    Bkpt { comment : u16 },
}
