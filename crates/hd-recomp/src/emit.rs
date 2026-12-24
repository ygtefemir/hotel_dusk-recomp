//! Turns decoded functions into C source.
//!
//! Every instruction becomes its own block of C. Anything not handled here is
//! an error: a silently skipped instruction would be very hard to find later.

use crate::function::{Function, is_register_call, jump_table, loop_entries};
use hd_arm::*;
use std::collections::BTreeSet;
use std::fmt::Write;

const PC: Reg = Reg(15);
const LR: Reg = Reg(14);
const SP: Reg = Reg(13);

/// Emits `function`, which starts at `entry` (odd for Thumb), as a C function called `name`.
/// `callee` gives the C name of the function at an address. If it has none,
/// the function is looked up by address when the call is made. `watcher` gives
/// the name of a runtime function to call before the instruction at an address.
pub fn emit(
    name: &str,
    entry: u32,
    function: &Function,
    callee: impl Fn(u32) -> Option<String>,
    watcher: impl Fn(u32) -> Option<&'static str>,
) -> Result<String, String> {
    let mut targets: BTreeSet<u32> = function
        .values()
        .filter_map(|instr| match instr.op {
            Op::Branch { link: false, target } => Some(target),
            _ => None,
        })
        .chain(function.keys().filter_map(|&addr| jump_table(function, addr)).flat_map(|table| table.entries()))
        .chain(function.keys().filter_map(|&addr| loop_entries(function, addr)).flatten())
        .collect();

    let mut out = format!("void {name}(Cpu *cpu, Memory *mem) {{\n");
    let _ = writeln!(out, "    enter(cpu, mem, {entry:#x}u);");
    let entry = entry & !1;
    // Code is laid out by address, and a loop may lie before the entry
    if function.keys().next() != Some(&entry) {
        targets.insert(entry);
        let _ = writeln!(out, "    goto L_{entry:08x};");
    }
    for (&addr, instr) in function {
        if targets.contains(&addr) {
            let _ = writeln!(out, "L_{addr:08x}:");
        }
        let body = body(function, addr, &instr.op, &callee).map_err(|e| format!("{addr:#010x}  {instr}: {e}"))?;
        if let Some(runtime) = watcher(addr) {
            let _ = writeln!(out, "    {runtime}(cpu, mem);");
        }
        let _ = writeln!(out, "    /* {addr:08x}  {instr} */");
        let _ = match condition(instr.cond) {
            Some(cond) => writeln!(out, "    if ({cond}) {{ {body} }}"),
            None => writeln!(out, "    {{ {body} }}"),
        };
    }
    out.push_str("}\n");
    Ok(out)
}

/// Why the instruction at `addr` cannot be translated yet, if it cannot.
pub fn unsupported(function: &Function, addr: u32) -> Option<String> {
    body(function, addr, &function[&addr].op, &|_| Some(String::new())).err()
}

/// C expression for a condition; `None` means always.
fn condition(cond: Cond) -> Option<&'static str> {
    Some(match cond {
        Cond::Eq => "cpu->z",
        Cond::Ne => "!cpu->z",
        Cond::Cs => "cpu->c",
        Cond::Cc => "!cpu->c",
        Cond::Mi => "cpu->n",
        Cond::Pl => "!cpu->n",
        Cond::Vs => "cpu->v",
        Cond::Vc => "!cpu->v",
        Cond::Hi => "cpu->c && !cpu->z",
        Cond::Ls => "!cpu->c || cpu->z",
        Cond::Ge => "cpu->n == cpu->v",
        Cond::Lt => "cpu->n != cpu->v",
        Cond::Gt => "!cpu->z && cpu->n == cpu->v",
        Cond::Le => "cpu->z || cpu->n != cpu->v",
        Cond::Al => return None,
    })
}

/// Value of a register; reading PC gives the constant `pc`.
fn read(reg: Reg, pc: u32) -> String {
    if reg == PC { format!("{pc:#x}u") } else { format!("cpu->r[{}]", reg.0) }
}

fn body(
    function: &Function,
    addr: u32,
    op: &Op,
    callee: &impl Fn(u32) -> Option<String>,
) -> Result<String, String> {
    if let Some(table) = jump_table(function, addr) {
        let cases = table.cases().map(|(n, entry)| format!("case {n}: goto L_{entry:08x}; "));
        let index = read(table.index, addr + 8);
        return Ok(format!("switch ({index}) {{ {}default: bad_jump({addr:#x}u); }}", cases.collect::<String>()));
    }
    if let (Some(entries), Op::Alu { rn, operand: Operand::Reg(count, Shift::Imm(_, shift)), .. }) =
        (loop_entries(function, addr), *op)
    {
        let cases = entries.iter().map(|entry| format!("case {entry:#x}u: goto L_{entry:08x}; "));
        let target = format!("cpu->r[{}] - (cpu->r[{}] << {shift})", rn.0, count.0);
        return Ok(format!("switch ({target}) {{ {}default: bad_jump({addr:#x}u); }}", cases.collect::<String>()));
    }
    match *op {
        Op::Alu { op, set_flags, rd, rn, operand } => alu(addr, op, set_flags, rd, rn, operand),
        Op::Load { width, user: false, rd, addr: at } => load(addr, width, rd, at),
        Op::Store { width, user: false, rd, addr: at } => store(addr, width, rd, at),
        Op::Block { load, base, regs, add, before, writeback, user } => {
            block(load, base, regs, add, before, writeback, user)
        }
        Op::Mul { .. }
        | Op::MulLong { .. }
        | Op::MulHalf { .. }
        | Op::MulWordHalf { .. }
        | Op::MulHalfLong { .. } => multiply(op),
        // A loop takes time, which is what lets the game wait for something
        Op::Branch { link: false, target } if target <= addr => {
            Ok(format!("spend(cpu, mem, {}); goto L_{target:08x};", (addr - target) / 4 + 1))
        }
        Op::Branch { link: false, target } => Ok(format!("goto L_{target:08x};")),
        Op::Branch { link: true, target } => Ok(call(addr, target, callee)),
        Op::BranchThumb { target } => Ok(call(addr, target | 1, callee)),
        Op::BranchReg { rm: PC, .. } => Err("bx pc henüz desteklenmiyor".to_string()),
        Op::BranchReg { link: false, rm: LR } => Ok(RETURN.to_string()),
        Op::BranchReg { rm, .. } if is_register_call(function, addr) => {
            let next = addr + 4;
            Ok(format!(
                "uint32_t target = {}; cpu->r[14] = {next:#x}u; \
                 call_indirect(cpu, mem, target); check_return(cpu, {next:#x}u);",
                read(rm, 0)
            ))
        }
        // The target returns to the address in LR instead of our caller
        Op::BranchReg { link: false, rm } if replaces_lr(function, addr) => {
            Ok(format!("call_indirect(cpu, mem, {}); call_indirect(cpu, mem, cpu->r[15]); return;", read(rm, 0)))
        }
        // The last act of a function: whatever it jumps to returns for it
        Op::BranchReg { link: false, rm } => Ok(format!("call_indirect(cpu, mem, {}); return;", read(rm, 0))),
        Op::Clz { rd, rm } => Ok(format!("{} = clz({});", read(rd, 0), read(rm, 0))),
        Op::Swap { byte, rd, rm, rn } => {
            let (load, store) = if byte { ("mem_read8", "mem_write8") } else { ("load32", "store32") };
            Ok(format!(
                "uint32_t addr = {}; uint32_t value = {load}(mem, addr); {store}(mem, addr, {}); {} = value;",
                read(rn, 0),
                read(rm, 0),
                read(rd, 0)
            ))
        }
        Op::Mrs { spsr, rd } => Ok(format!("{} = read_psr(cpu, {});", read(rd, 0), spsr as u8)),
        Op::Msr { spsr, fields, source } => {
            let value = match source {
                MsrSource::Imm(value) => format!("{value:#x}u"),
                MsrSource::Reg(rm) => read(rm, 0),
            };
            Ok(format!("write_psr(cpu, {}, {fields}, {value});", spsr as u8))
        }
        // Registers of CP15 are named by three numbers: CRn, CRm, op2
        Op::Coproc { load, cp: 15, op1: 0, rd, crn, crm, op2 } if rd != PC => Ok(if load {
            format!("{} = cp15_read(mem, {crn}, {crm}, {op2});", read(rd, 0))
        } else {
            format!("cp15_write(cpu, mem, {crn}, {crm}, {op2}, {});", read(rd, 0))
        }),
        Op::Swi { comment } => {
            // ARM code has the function number in the top byte of the comment
            let number = if comment > 0xFF { comment >> 16 } else { comment };
            Ok(format!("bios_call(cpu, mem, {number});"))
        }
        _ => Err(format!("{} henüz desteklenmiyor", family(op))),
    }
}

/// A call from ARM code to a fixed address, odd for a Thumb function.
fn call(addr: u32, target: u32, callee: &impl Fn(u32) -> Option<String>) -> String {
    let call = match callee(target) {
        Some(name) => format!("{name}(cpu, mem);"),
        None => format!("call_indirect(cpu, mem, {target:#x}u);"),
    };
    let next = addr + 4;
    format!("cpu->r[14] = {next:#x}u; {call} check_return(cpu, {next:#x}u);")
}

/// Whether the code right before the jump at `addr` gives LR a new value, so
/// that the target will not return to the caller of this function.
fn replaces_lr(function: &Function, addr: u32) -> bool {
    (1..=4).map_while(|n| function.get(&(addr - n * 4))).any(|instr| match instr.op {
        Op::Alu { op, rd, .. } => rd == LR && !op.is_compare(),
        Op::Load { rd, addr: from, .. } => rd == LR && from.base != SP,
        Op::Branch { link, .. } | Op::BranchReg { link, .. } => link,
        _ => false,
    })
}

/// Groups instructions that need the same feature, for error messages.
fn family(op: &Op) -> &'static str {
    match op {
        Op::Saturating { .. } => "doygun toplama",
        Op::Coproc { .. } => "coprocessor (mcr/mrc)",
        Op::Preload { .. } => "pld",
        Op::Bkpt { .. } => "bkpt",
        _ => "kullanıcı modu erişimi",
    }
}

/// R15 keeps the return address so that callers can check it.
const RETURN: &str = "cpu->r[15] = cpu->r[14]; return;";

/// Value of a register after a fixed shift, and the carry it produces.
fn shifted(rm: &str, shift: Shift) -> Result<(String, String), String> {
    let carry = |bit: u8| format!("{rm} >> {bit} & 1");
    Ok(match shift {
        Shift::Imm(ShiftKind::Lsl, 0) => (rm.to_string(), "cpu->c".to_string()),
        Shift::Imm(ShiftKind::Lsl, n) => (format!("{rm} << {n}"), carry(32 - n)),
        Shift::Imm(ShiftKind::Lsr, 32) => ("0".to_string(), carry(31)),
        Shift::Imm(ShiftKind::Lsr, n) => (format!("{rm} >> {n}"), carry(n - 1)),
        Shift::Imm(ShiftKind::Asr, n) => (format!("asr({rm}, {n})"), carry(n - 1)),
        Shift::Imm(ShiftKind::Ror, n) => (format!("ror({rm}, {n})"), carry(n - 1)),
        Shift::Rrx => (format!("(uint32_t)cpu->c << 31 | {rm} >> 1"), carry(0)),
        Shift::Reg(..) => return Err("adreste register'la kaydırma olamaz".to_string()),
    })
}

fn alu(addr: u32, op: AluOp, set_flags: bool, rd: Reg, rn: Reg, operand: Operand) -> Result<String, String> {
    if rd == PC && !op.is_compare() {
        let lr = Operand::Reg(LR, Shift::Imm(ShiftKind::Lsl, 0));
        return if op == AluOp::Mov && !set_flags && operand == lr {
            Ok(RETURN.to_string())
        } else if op == AluOp::Add && rn == PC {
            Err("jump table (add pc, pc) kalıba uymuyor".to_string())
        } else {
            Err("hesaplanan atlama henüz desteklenmiyor".to_string())
        };
    }
    // PC reads 4 bytes further ahead when a register supplies the shift amount
    let by_reg = matches!(operand, Operand::Reg(_, Shift::Reg(..)));
    let pc = addr + if by_reg { 12 } else { 8 };

    // Subtraction is addition of the inverted operand plus carry
    let (result, arithmetic) = match op {
        AluOp::And | AluOp::Tst => ("a & b", None),
        AluOp::Eor | AluOp::Teq => ("a ^ b", None),
        AluOp::Orr => ("a | b", None),
        AluOp::Bic => ("a & ~b", None),
        AluOp::Mov => ("b", None),
        AluOp::Mvn => ("~b", None),
        AluOp::Add | AluOp::Cmn => ("a + b", Some("a, b, 0")),
        AluOp::Adc => ("a + b + cpu->c", Some("a, b, cpu->c")),
        AluOp::Sub | AluOp::Cmp => ("a - b", Some("a, ~b, 1")),
        AluOp::Sbc => ("a - b - !cpu->c", Some("a, ~b, cpu->c")),
        AluOp::Rsb => ("b - a", Some("b, ~a, 1")),
        AluOp::Rsc => ("b - a - !cpu->c", Some("b, ~a, cpu->c")),
    };
    // Only logical operations take the carry flag from the shifter
    let logical_flags = set_flags && arithmetic.is_none();

    let mut c = String::new();
    if !matches!(op, AluOp::Mov | AluOp::Mvn) {
        let _ = write!(c, "uint32_t a = {}; ", read(rn, pc));
    }
    match operand {
        Operand::Imm { value, rotate } => {
            let _ = write!(c, "uint32_t b = {value:#x}u; ");
            if logical_flags {
                let carry = if rotate == 0 { "cpu->c".to_string() } else { (value >> 31).to_string() };
                let _ = write!(c, "uint8_t shift_c = {carry}; ");
            }
        }
        Operand::Reg(rm, Shift::Reg(kind, rs)) => {
            let kind = format!("{kind:?}").to_lowercase();
            let _ = write!(
                c,
                "uint8_t shift_c = cpu->c; uint32_t b = {kind}_reg({}, {} & 0xff, &shift_c); ",
                read(rm, pc),
                read(rs, pc)
            );
        }
        Operand::Reg(rm, shift) => {
            let (value, carry) = shifted(&read(rm, pc), shift)?;
            let _ = write!(c, "uint32_t b = {value}; ");
            if logical_flags {
                let _ = write!(c, "uint8_t shift_c = {carry}; ");
            }
        }
    }

    match (set_flags, arithmetic) {
        (true, Some(args)) => {
            let _ = write!(c, "uint32_t res = add_flags(cpu, {args}); ");
        }
        (true, None) => {
            let _ = write!(c, "uint32_t res = {result}; set_nz(cpu, res); cpu->c = shift_c; ");
        }
        (false, _) => {
            let _ = write!(c, "uint32_t res = {result}; ");
        }
    }
    if op.is_compare() {
        c.push_str("(void)res;");
    } else {
        let _ = write!(c, "cpu->r[{}] = res;", rd.0);
    }
    Ok(c)
}

/// All multiplies. PC is not allowed as an operand (ARM ARM, A4.1), and C and
/// V keep their value.
fn multiply(op: &Op) -> Result<String, String> {
    let r = |reg: Reg| format!("cpu->r[{}]", reg.0);
    let half = |reg: Reg, half: Half| match half {
        Half::Bottom => format!("bottom(cpu->r[{}])", reg.0),
        Half::Top => format!("top(cpu->r[{}])", reg.0),
    };
    // Accumulating overflow is recorded in Q, but the result still wraps
    let accumulate = |rd: Reg, product: String, acc: Option<Reg>| match acc {
        Some(rn) => format!("{} = add_q(cpu, {product}, {});", r(rd), r(rn)),
        None => format!("{} = {product};", r(rd)),
    };
    let pair = |lo: Reg, hi: Reg| format!("((uint64_t){} << 32 | {})", r(hi), r(lo));
    let split = |lo: Reg, hi: Reg| format!("{} = (uint32_t)res; {} = (uint32_t)(res >> 32);", r(lo), r(hi));

    let c = match *op {
        Op::Mul { set_flags, rd, rm, rs, acc } => {
            let acc = acc.map_or(String::new(), |rn| format!(" + {}", r(rn)));
            let flags = if set_flags { "set_nz(cpu, res); " } else { "" };
            format!("uint32_t res = {} * {}{acc}; {flags}{} = res;", r(rm), r(rs), r(rd))
        }
        Op::MulLong { signed, accumulate, set_flags, lo, hi, rm, rs } => {
            let product = if signed { "mul_signed" } else { "mul_unsigned" };
            let acc = if accumulate { format!(" + {}", pair(lo, hi)) } else { String::new() };
            let flags = if set_flags { "cpu->n = (uint8_t)(res >> 63); cpu->z = res == 0; " } else { "" };
            format!("uint64_t res = {product}({}, {}){acc}; {flags}{}", r(rm), r(rs), split(lo, hi))
        }
        Op::MulHalf { rd, rm, x, rs, y, acc } => {
            accumulate(rd, format!("(uint32_t)({} * {})", half(rm, x), half(rs, y)), acc)
        }
        Op::MulWordHalf { rd, rm, rs, y, acc } => {
            accumulate(rd, format!("(uint32_t)((int64_t)(int32_t){} * {} >> 16)", r(rm), half(rs, y)), acc)
        }
        Op::MulHalfLong { lo, hi, rm, x, rs, y } => {
            let product = format!("(uint64_t)(int64_t)({} * {})", half(rm, x), half(rs, y));
            format!("uint64_t res = {product} + {}; {}", pair(lo, hi), split(lo, hi))
        }
        _ => return Err("çarpma değil".to_string()),
    };
    if c.contains(&r(PC)) {
        return Err("çarpmada PC kullanımı tanımsız".to_string());
    }
    Ok(c)
}

/// Declares `addr`, the address to access, and returns the base update.
fn address(at: u32, address: Address) -> Result<(String, String), String> {
    let pc = at + 8;
    let base = read(address.base, pc);
    let offset = match address.offset {
        Offset::Imm(value) => format!("{value:#x}u"),
        Offset::Reg(rm, shift) => shifted(&read(rm, pc), shift)?.0,
    };
    let sign = if address.add { '+' } else { '-' };
    let moved = format!("uint32_t moved = {base} {sign} ({offset}); ");
    if address.index != Index::Offset && address.base == PC {
        return Err("PC üzerine geri yazma".to_string());
    }
    let update = format!("cpu->r[{}] = moved; ", address.base.0);
    Ok(match address.index {
        Index::Offset => (format!("{moved}uint32_t addr = moved; "), String::new()),
        Index::Pre => (format!("{moved}uint32_t addr = moved; "), update),
        Index::Post => (format!("{moved}uint32_t addr = {base}; "), update),
    })
}

fn load(at: u32, width: Width, rd: Reg, from: Address) -> Result<String, String> {
    let pop = Address { base: SP, offset: Offset::Imm(4), add: true, index: Index::Post };
    if rd == PC && from == pop && width == Width::Word {
        return Ok("uint32_t sp = cpu->r[13]; cpu->r[15] = load32(mem, sp); cpu->r[13] = sp + 4; return;".to_string());
    }
    if rd == PC {
        let what = match from.base {
            SP => "ldr pc ile dönüş",
            PC => "ldr pc ile sabit adrese atlama",
            _ => "bellekten atlama",
        };
        return Err(format!("{what} henüz desteklenmiyor"));
    }
    let value = match width {
        Width::Word => "load32(mem, addr)",
        Width::Byte => "mem_read8(mem, addr)",
        Width::Half => "load16(mem, addr)",
        Width::SignedByte => "(uint32_t)(int8_t)mem_read8(mem, addr)",
        Width::SignedHalf => "(uint32_t)(int16_t)load16(mem, addr)",
        Width::Double => return Err("LDRD henüz desteklenmiyor".to_string()),
    };
    let (setup, update) = address(at, from)?;
    // The loaded value wins if rd is also the base
    Ok(format!("{setup}uint32_t value = {value}; {update}cpu->r[{}] = value;", rd.0))
}

fn store(at: u32, width: Width, rd: Reg, to: Address) -> Result<String, String> {
    if rd == PC {
        return Err("PC'yi belleğe yazma henüz desteklenmiyor".to_string());
    }
    let name = match width {
        Width::Word => "store32",
        Width::Byte => "mem_write8",
        Width::Half => "store16",
        _ => return Err("STRD henüz desteklenmiyor".to_string()),
    };
    let (setup, update) = address(at, to)?;
    Ok(format!("{setup}{name}(mem, addr, cpu->r[{}]); {update}", rd.0).trim_end().to_string())
}

/// LDM and STM. With `user` they access R13 and R14 of user mode, whatever the
/// current mode is.
fn block(
    load: bool,
    base: Reg,
    regs: u16,
    add: bool,
    before: bool,
    writeback: bool,
    user: bool,
) -> Result<String, String> {
    let has = |reg: Reg| regs >> reg.0 & 1 == 1;
    // The interrupt handler loads its base together with a whole thread; the
    // loaded value is the one that thread expects
    let writeback = writeback && !(user && load && has(base));
    if base == PC || (user && has(PC)) || (writeback && has(base)) || (!load && has(PC)) || (load && has(PC) && base != SP) {
        return Err("bu register listesi henüz desteklenmiyor".to_string());
    }
    let size = regs.count_ones() * 4;
    // The lowest register always goes to the lowest address
    let start = match (add, before) {
        (true, false) => "base".to_string(),
        (true, true) => "base + 4".to_string(),
        (false, false) => format!("base - {}", size - 4),
        (false, true) => format!("base - {size}"),
    };
    let mut c = format!("uint32_t base = cpu->r[{}]; uint32_t addr = {start}; ", base.0);
    for (slot, reg) in (0..16).filter(|&n| has(Reg(n))).enumerate() {
        let at = slot * 4;
        let reg = if user && reg >= 13 { format!("*user_register(cpu, {reg})") } else { format!("cpu->r[{reg}]") };
        let _ = if load {
            write!(c, "{reg} = mem_read32(mem, (addr + {at}) & ~3u); ")
        } else {
            write!(c, "mem_write32(mem, (addr + {at}) & ~3u, {reg}); ")
        };
    }
    if writeback {
        let _ = write!(c, "cpu->r[{}] = base {} {size}; ", base.0, if add { '+' } else { '-' });
    }
    if load && has(PC) {
        c.push_str("return;");
    }
    Ok(c.trim_end().to_string())
}
