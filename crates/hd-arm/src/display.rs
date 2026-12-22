//! Prints instructions in standard ARM assembly syntax.

use crate::*;
use std::fmt::{Display, Formatter, Result};

impl Display for Reg {
    fn fmt(&self, f : &mut Formatter) -> Result {
        match self.0 {
            13 => f.write_str("sp"),
            14 => f.write_str("lr"),
            15 => f.write_str("pc"),
            n => write!(f, "r{n}"),
        }
    }
}

impl Display for Shift {
    /// Written after a register, so it starts with a comma.
    fn fmt(&self, f : &mut Formatter) -> Result {
        match self {
            Shift::Imm(ShiftKind::Lsl, 0) => Ok(()),
            Shift::Imm(kind, amount) => write!(f, ", {} #{amount}", lower(kind)),
            Shift::Reg(kind, rs) => write!(f, ", {} {rs}", lower(kind)),
            Shift::Rrx => f.write_str(", rrx"),
        }
    }
}

impl Display for Operand {
    fn fmt(&self, f : &mut Formatter) -> Result {
        match self {
            Operand::Imm { value, .. } => write!(f, "#{value:#x}"),
            Operand::Reg(rm, shift) => write!(f, "{rm}{shift}"),
        }
    }
}

impl Display for Address {
    fn fmt(&self, f : &mut Formatter) -> Result {
        let sign = if self.add { "" } else { "-" };
        let offset = match self.offset {
            Offset::Imm(0) if self.add && self.index == Index::Offset => String::new(),
            Offset::Imm(value) => format!(", #{sign}{value:#x}"),
            Offset::Reg(rm, shift) => format!(", {sign}{rm}{shift}"),
        };
        let base = self.base;
        match self.index {
            Index::Offset => write!(f, "[{base}{offset}]"),
            Index::Pre => write!(f, "[{base}{offset}]!"),
            Index::Post => write!(f, "[{base}]{offset}"),
        }
    }
}

fn lower(value : &impl std::fmt::Debug) -> String {
    format!("{value:?}").to_lowercase()
}

fn suffix(on : bool, text : &str) -> &str {
    if on { text } else { "" }
}

fn half(h : Half) -> char {
    if h == Half::Top { 't' } else { 'b' }
}

fn reg_list(regs : u16) -> String {
    let names : Vec<_> = (0..16).filter(|n| regs >> n & 1 == 1).map(|n| Reg(n).to_string()).collect();
    names.join(", ")
}

impl Display for Instr {
    fn fmt(&self, f : &mut Formatter) -> Result {
        let c = if self.cond == Cond::Al { String::new() } else { lower(&self.cond) };
        match self.op {
            Op::Alu { op, set_flags, rd, rn, operand } => {
                let name = lower(&op);
                let s = suffix(set_flags, "s");
                match op {
                    AluOp::Mov | AluOp::Mvn => write!(f, "{name}{s}{c} {rd}, {operand}"),
                    AluOp::Tst | AluOp::Teq | AluOp::Cmp | AluOp::Cmn => {
                        write!(f, "{name}{c} {rn}, {operand}")
                    }
                    _ => write!(f, "{name}{s}{c} {rd}, {rn}, {operand}"),
                }
            }
            Op::Mul { set_flags, rd, rm, rs, acc } => {
                let s = suffix(set_flags, "s");
                match acc {
                    Some(rn) => write!(f, "mla{s}{c} {rd}, {rm}, {rs}, {rn}"),
                    None => write!(f, "mul{s}{c} {rd}, {rm}, {rs}"),
                }
            }
            Op::MulLong { signed, accumulate, set_flags, lo, hi, rm, rs } => {
                let sign = if signed { 's' } else { 'u' };
                let kind = if accumulate { "mlal" } else { "mull" };
                write!(f, "{sign}{kind}{}{c} {lo}, {hi}, {rm}, {rs}", suffix(set_flags, "s"))
            }
            Op::MulHalf { rd, rm, x, rs, y, acc } => {
                let (x, y) = (half(x), half(y));
                match acc {
                    Some(rn) => write!(f, "smla{x}{y}{c} {rd}, {rm}, {rs}, {rn}"),
                    None => write!(f, "smul{x}{y}{c} {rd}, {rm}, {rs}"),
                }
            }
            Op::MulWordHalf { rd, rm, rs, y, acc } => {
                let y = half(y);
                match acc {
                    Some(rn) => write!(f, "smlaw{y}{c} {rd}, {rm}, {rs}, {rn}"),
                    None => write!(f, "smulw{y}{c} {rd}, {rm}, {rs}"),
                }
            }
            Op::MulHalfLong { lo, hi, rm, x, rs, y } => {
                write!(f, "smlal{}{}{c} {lo}, {hi}, {rm}, {rs}", half(x), half(y))
            }
            Op::Saturating { op, rd, rm, rn } => {
                let name = match op {
                    SatOp::Add => "qadd",
                    SatOp::Sub => "qsub",
                    SatOp::DoubleAdd => "qdadd",
                    SatOp::DoubleSub => "qdsub",
                };
                write!(f, "{name}{c} {rd}, {rm}, {rn}")
            }
            Op::Clz { rd, rm } => write!(f, "clz{c} {rd}, {rm}"),
            Op::Load { width, user, rd, addr } => transfer(f, "ldr", width, user, &c, rd, addr),
            Op::Store { width, user, rd, addr } => transfer(f, "str", width, user, &c, rd, addr),
            Op::Block { load, base, regs, add, before, writeback, user } => {
                let name = if load { "ldm" } else { "stm" };
                let mode = [["da", "db"], ["ia", "ib"]][add as usize][before as usize];
                let (w, u) = (suffix(writeback, "!"), suffix(user, " ^"));
                write!(f, "{name}{mode}{c} {base}{w}, {{{}}}{u}", reg_list(regs))
            }
            Op::Swap { byte, rd, rm, rn } => {
                write!(f, "swp{}{c} {rd}, {rm}, [{rn}]", suffix(byte, "b"))
            }
            Op::Branch { link, target } => write!(f, "b{}{c} #{target:#x}", suffix(link, "l")),
            Op::BranchThumb { target } => write!(f, "blx #{target:#x}"),
            Op::BranchReg { link, rm } => write!(f, "b{}x{c} {rm}", suffix(link, "l")),
            Op::Mrs { spsr, rd } => write!(f, "mrs{c} {rd}, {}", if spsr { "spsr" } else { "cpsr" }),
            Op::Msr { spsr, fields, source } => {
                let name = if spsr { "spsr" } else { "cpsr" };
                let mask : String =
                    "fsxc".chars().zip((0..4).rev()).filter(|(_, n)| fields >> n & 1 == 1).map(|(ch, _)| ch).collect();
                match source {
                    MsrSource::Imm(value) => write!(f, "msr{c} {name}_{mask}, #{value:#x}"),
                    MsrSource::Reg(rm) => write!(f, "msr{c} {name}_{mask}, {rm}"),
                }
            }
            Op::Coproc { load, cp, op1, rd, crn, crm, op2 } => {
                let name = if load { "mrc" } else { "mcr" };
                write!(f, "{name}{c} p{cp}, #{op1}, {rd}, c{crn}, c{crm}, #{op2}")
            }
            Op::Preload { addr } => write!(f, "pld {addr}"),
            Op::Swi { comment } => write!(f, "svc{c} #{comment:#x}"),
            Op::Bkpt { comment } => write!(f, "bkpt #{comment:#x}"),
        }
    }
}

fn transfer(f : &mut Formatter, name : &str, width : Width, user : bool, c : &str, rd : Reg, addr : Address) -> Result {
    let size = match width {
        Width::Word => "",
        Width::Byte => "b",
        Width::Half => "h",
        Width::SignedByte => "sb",
        Width::SignedHalf => "sh",
        Width::Double => "d",
    };
    write!(f, "{name}{size}{}{c} {rd}", suffix(user, "t"))?;
    if width == Width::Double {
        write!(f, ", {}", Reg(rd.0 + 1))?;
    }
    write!(f, ", {addr}")
}
