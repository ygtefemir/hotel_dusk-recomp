//! Finds the functions of the game and reports what still blocks translation.

use crate::emit::unsupported;
use crate::function::{Function, Trace, instr_size, literal_target, trace};
use crate::modules::{Module, lookup};
use hd_arm::{Address, Cond, Index, Op, Reg, decode};
use std::collections::{BTreeMap, BTreeSet};

/// A function of the game and what is known about it.
pub struct Found {
    /// Index of the module that contains it.
    pub module: usize,
    /// Odd for Thumb code. Overlays share addresses, so only the module and
    /// the address together identify a function.
    pub addr: u32,
    pub function: Function,
    /// Address and description of everything that prevents its translation.
    pub problems: Vec<(u32, String)>,
}

/// Follows every direct call, starting at `entry` in the first module and at
/// every function whose address is stored somewhere. The game can reach a
/// function in other ways too; the runtime stops if it needs a missing one.
pub fn find_functions(modules: &[Module], entry: u32) -> Vec<Found> {
    let pointers = stored_addresses(modules);
    let mut seen: BTreeSet<_> =
        pointers.iter().copied().filter(|&(at, addr)| modules[at].word(addr).is_some_and(|w| saves_lr(addr, w))).collect();
    seen.insert((0, entry));
    let mut pending: Vec<_> = seen.iter().copied().collect();
    let mut leaves = pointers.into_iter();
    let mut inside = BTreeSet::new();
    let mut all = Vec::new();

    loop {
        // Functions that do not save LR are harder to tell from data, so they
        // come last, when the code around them is known
        let next = pending.pop().or_else(|| {
            leaves.find(|&(index, addr)| {
                !inside.contains(&(index, addr)) && !seen.contains(&(index, addr)) && {
                    let found = trace(&modules[index].code, modules[index].base, addr);
                    found.problems.is_empty() && found.function.keys().all(|&at| unsupported(&found.function, at).is_none())
                }
            })
        });
        let Some((index, addr)) = next else { break };
        seen.insert((index, addr));
        let module = &modules[index];
        let Trace { function, mut problems } = trace(&module.code, module.base, addr);
        for (&at, instr) in &function {
            problems.extend(unsupported(&function, at).map(|reason| (at, reason)));
            // `ldr lr, [pc, #offset]` before a `bx` names the code to run after it
            if let Op::BranchReg { rm, .. } = instr.op
                && rm != Reg(14)
                && let Some(next) = literal_target(&function, at, Reg(14)).and_then(|literal| module.word(literal))
                && let [only] = lookup(modules, index, next)[..]
                && seen.insert((only, next))
            {
                pending.push((only, next));
            }
            let target = match instr.op {
                Op::Branch { link: true, target } => target,
                Op::BranchThumb { target } => target | 1,
                Op::BranchReg { rm, .. } => match literal_target(&function, at, rm) {
                    Some(literal) => module.word(literal).unwrap_or(0),
                    None => continue, // only known at run time
                },
                _ => continue,
            };
            let callees = lookup(modules, index, target);
            if callees.is_empty() || target & 3 == 2 {
                problems.push((at, "kod olmayan adrese çağrı".to_string()));
            }
            for &callee in &callees {
                // Not every overlay at the address has a function there
                let real = callees.len() == 1 || modules[callee].word(target).is_some_and(|w| saves_lr(target, w));
                if real && seen.insert((callee, target)) {
                    pending.push((callee, target));
                }
            }
        }
        inside.extend(function.keys().map(|&at| (index, at)));
        all.push(Found { module: index, addr, function, problems });
    }
    all.sort_by_key(|found| (found.module, found.addr));
    all
}

/// A missing feature and what it blocks.
#[derive(Default)]
struct Blocker {
    functions: usize,
    /// Functions that need nothing else.
    only: usize,
    uses: usize,
    example: String,
}

/// Prints how much code was found and what still blocks translation.
pub fn report(modules: &[Module], all: &[Found]) {
    println!("modül    fonksiyon  ulaşılan bayt / boyut");
    for functions in all.chunk_by(|a, b| a.module == b.module) {
        let module = &modules[functions[0].module];
        // Counted in halfwords, the size of a Thumb instruction
        let reached: BTreeSet<u32> = functions
            .iter()
            .flat_map(|f| f.function.keys().flat_map(|&at| (at..at + instr_size(f.addr)).step_by(2)))
            .collect();
        let (count, bytes) = (functions.len(), reached.len() * 2);
        println!("{:<8} {count:>9}  {bytes:#x} / {:#x}", label(module), module.code.len());
    }
    let ready = all.iter().filter(|f| f.problems.is_empty()).count();
    println!("\n{} fonksiyon bulundu, {ready} tanesinin bütün komutları destekleniyor\n", all.len());

    let mut blockers: BTreeMap<&str, Blocker> = BTreeMap::new();
    for found in all {
        let reasons: BTreeSet<&str> = found.problems.iter().map(|(_, reason)| reason.as_str()).collect();
        for reason in &reasons {
            let blocker = blockers.entry(reason).or_default();
            blocker.functions += 1;
            blocker.only += (reasons.len() == 1) as usize;
        }
        for (at, reason) in &found.problems {
            let blocker = blockers.entry(reason).or_default();
            blocker.uses += 1;
            if blocker.example.is_empty() {
                blocker.example = format!("{} {at:#010x}", label(&modules[found.module]));
            }
        }
    }
    let mut blockers: Vec<_> = blockers.into_iter().collect();
    blockers.sort_by_key(|(_, blocker)| std::cmp::Reverse(blocker.functions));
    println!("fonksiyon  tek engel   kez  eksik");
    for (reason, b) in blockers {
        println!("{:>9}  {:>9}  {:>4}  {reason}  (örnek: {})", b.functions, b.only, b.uses, b.example);
    }
}

/// Every word in code or data that could be the address of ARM code, such as
/// a vtable entry, with the modules it can mean.
fn stored_addresses(modules: &[Module]) -> BTreeSet<(usize, u32)> {
    let mut found = BTreeSet::new();
    for (index, module) in modules.iter().enumerate() {
        for word in module.code.as_chunks().0 {
            let addr = u32::from_le_bytes(*word);
            if addr % 4 == 0 {
                found.extend(lookup(modules, index, addr).into_iter().map(|target| (target, addr)));
            }
        }
    }
    found
}

/// `push {.., lr}`, which is either STMDB or a single store.
fn saves_lr(addr: u32, word: u32) -> bool {
    const SP: Reg = Reg(13);
    const LR: Reg = Reg(14);
    let Some(instr) = decode(addr, word) else {
        return false;
    };
    instr.cond == Cond::Al
        && match instr.op {
            Op::Block { load: false, base: SP, regs, add: false, before: true, writeback: true, .. } => {
                regs >> LR.0 & 1 == 1
            }
            Op::Store { rd: LR, addr: Address { base: SP, add: false, index: Index::Pre, .. }, .. } => true,
            _ => false,
        }
}

fn label(module: &Module) -> String {
    match module.overlay {
        Some(id) => format!("ov{id:02}"),
        None if module.base >> 24 == 2 => "arm9".to_string(),
        None => format!("{:#x}", module.base),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Stored addresses lead to functions, with or without `push {lr}`, but
    /// not to data or into the middle of a known function.
    #[test]
    fn finds_stored_function_addresses() {
        let words: [u32; 9] = [
            0xE12F_FF1E, // 0x1000: bx lr, the entry
            0xE92D_4010, // 0x1004: push {r4, lr}
            0xE8BD_8010, // 0x1008: pop {r4, pc}
            0xE12F_FF1E, // 0x100c: bx lr
            0xFFFF_FFFF, // 0x1010: data
            0x0000_1004,
            0x0000_1008,
            0x0000_100C,
            0x0000_1010,
        ];
        let code = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        let modules = [Module { overlay: None, base: 0x1000, code }];
        let found: Vec<u32> = find_functions(&modules, 0x1000).iter().map(|f| f.addr).collect();
        assert_eq!(found, [0x1000, 0x1004, 0x100C]);
    }
}
