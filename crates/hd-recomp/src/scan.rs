//! Walks the whole call graph and reports what still blocks translation.

use crate::emit::unsupported;
use crate::function::{instr_size, literal_target, trace};
use crate::modules::{Module, lookup};
use hd_arm::{Address, Cond, Index, Op, Reg, decode};
use std::collections::{BTreeMap, BTreeSet};

/// A missing feature and what it blocks.
#[derive(Default)]
struct Blocker {
    functions: usize,
    /// Functions that need nothing else.
    only: usize,
    uses: usize,
    example: String,
}

/// Follows every direct call, starting at `entry` in the first module and at
/// every function whose address is stored somewhere.
pub fn scan(modules: &[Module], entry: u32) {
    // Overlays share addresses, so a function is a module and an address,
    // which is odd for Thumb code
    let mut seen = function_pointers(modules);
    println!("{} fonksiyonun adresi kodda ya da veride geçiyor\n", seen.len());
    seen.insert((0, entry));
    let mut pending: Vec<_> = seen.iter().copied().collect();
    let mut blockers: BTreeMap<String, Blocker> = BTreeMap::new();
    let mut reached: Vec<BTreeSet<u32>> = vec![BTreeSet::new(); modules.len()];
    let mut count = vec![0; modules.len()];
    let mut ready = 0;

    while let Some((index, addr)) = pending.pop() {
        let module = &modules[index];
        let found = trace(&module.code, module.base, addr);
        count[index] += 1;
        // Counted in halfwords, the size of a Thumb instruction
        reached[index].extend(found.function.keys().flat_map(|&at| (at..at + instr_size(addr)).step_by(2)));

        let mut problems = found.problems;
        for (&at, instr) in &found.function {
            problems.extend(unsupported(&found.function, at).map(|reason| (at, reason)));
            let target = match instr.op {
                Op::Branch { link: true, target } => target,
                Op::BranchThumb { target } => target | 1,
                Op::BranchReg { rm, .. } => match literal_target(&found.function, at, rm) {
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

        let reasons: BTreeSet<&String> = problems.iter().map(|(_, reason)| reason).collect();
        ready += reasons.is_empty() as usize;
        for &reason in &reasons {
            let blocker = blockers.entry(reason.clone()).or_default();
            blocker.functions += 1;
            blocker.only += (reasons.len() == 1) as usize;
        }
        for (at, reason) in problems {
            let blocker = blockers.entry(reason).or_default();
            blocker.uses += 1;
            if blocker.example.is_empty() {
                blocker.example = format!("{} {at:#010x}", label(module));
            }
        }
    }

    println!("modül    fonksiyon  ulaşılan bayt / boyut");
    for (index, module) in modules.iter().enumerate().filter(|&(index, _)| count[index] > 0) {
        let bytes = reached[index].len() * 2;
        println!("{:<8} {:>9}  {bytes:#x} / {:#x}", label(module), count[index], module.code.len());
    }
    println!("\n{} fonksiyon bulundu, {ready} tanesinin bütün komutları destekleniyor\n", seen.len());

    let mut blockers: Vec<_> = blockers.into_iter().collect();
    blockers.sort_by_key(|(_, blocker)| std::cmp::Reverse(blocker.functions));
    println!("fonksiyon  tek engel   kez  eksik");
    for (reason, b) in blockers {
        println!("{:>9}  {:>9}  {:>4}  {reason}  (örnek: {})", b.functions, b.only, b.uses, b.example);
    }
}

/// Functions whose address appears as a word in code or data, such as vtable
/// entries. Any word could look like an address by chance, so only addresses
/// of code that saves LR count; functions that do not save it are missed.
fn function_pointers(modules: &[Module]) -> BTreeSet<(usize, u32)> {
    let mut found = BTreeSet::new();
    for (index, module) in modules.iter().enumerate() {
        for word in module.code.as_chunks().0 {
            let addr = u32::from_le_bytes(*word);
            if addr % 4 != 0 {
                continue;
            }
            for target in lookup(modules, index, addr) {
                if modules[target].word(addr).is_some_and(|word| saves_lr(addr, word)) {
                    found.insert((target, addr));
                }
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

    /// A stored address counts only if the code there saves LR.
    #[test]
    fn finds_stored_function_addresses() {
        let words: [u32; 6] = [
            0xE92D_4010, // 0x1000: push {r4, lr}
            0xE52D_E004, // 0x1004: push {lr}
            0xE92D_0010, // 0x1008: push {r4}
            0x0000_1000,
            0x0000_1004,
            0x0000_1008,
        ];
        let code = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        let modules = [Module { overlay: None, base: 0x1000, code }];
        assert_eq!(function_pointers(&modules), BTreeSet::from([(0, 0x1000), (0, 0x1004)]));
    }
}
