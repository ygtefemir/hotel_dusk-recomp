//! The pieces of code the game loads, and which of them an address refers to.

use crate::extract;
use hd_rom::{Header, Overlay};
use std::ops::Range;

/// One block of code at its RAM address. `overlay` is `None` for code that is
/// always loaded: the ARM9 binary and the parts it copies to ITCM and DTCM.
pub struct Module {
    pub overlay: Option<u32>,
    pub base: u32,
    pub code: Vec<u8>,
}

impl Module {
    pub fn contains(&self, addr: u32) -> bool {
        addr.checked_sub(self.base).is_some_and(|offset| (offset as usize) < self.code.len())
    }

    /// The 32-bit word at `addr`.
    pub fn word(&self, addr: u32) -> Option<u32> {
        let offset = addr.checked_sub(self.base)? as usize;
        self.code.get(offset..)?.first_chunk().map(|bytes| u32::from_le_bytes(*bytes))
    }

    fn overlaps(&self, other: &Module) -> bool {
        self.contains(other.base) || other.contains(self.base)
    }
}

/// Outcome of looking up an address used by some module.
#[derive(Debug, PartialEq, Eq)]
pub enum Lookup {
    /// Index of the only module it can be in.
    Module(usize),
    /// Several overlays share the address; the loaded one is known at run time.
    Ambiguous,
    NoCode,
}

pub fn load(
    rom: &[u8],
    header: &Header,
    overlays: &[Overlay],
    files: &[Range<usize>],
) -> Result<Vec<Module>, String> {
    let mut arm9 = extract::arm9_code(rom, header)?;
    let autoloads = hd_rom::autoloads(rom, header, &arm9).ok_or("ARM9: autoload tablosu okunamadı")?;

    let mut modules = Vec::new();
    for part in &autoloads {
        let code = arm9[part.range.clone()].to_vec();
        modules.push(Module { overlay: None, base: part.ram_address, code });
    }
    // The copied parts are stored at the end; that RAM is reused afterwards
    if let Some(first) = autoloads.first() {
        arm9.truncate(first.range.start);
    }
    modules.insert(0, Module { overlay: None, base: header.ram_address, code: arm9 });

    for overlay in overlays {
        let code = extract::overlay_code(rom, overlay, files)?;
        modules.push(Module { overlay: Some(overlay.id), base: overlay.ram_address, code });
    }
    Ok(modules)
}

/// Finds the module that `addr` means in code of module `from`. Modules that
/// overlap `from` cannot be loaded at the same time, so they are left out.
pub fn lookup(modules: &[Module], from: usize, addr: u32) -> Lookup {
    if modules[from].contains(addr) {
        return Lookup::Module(from);
    }
    let mut candidates = modules
        .iter()
        .enumerate()
        .filter(|(_, module)| module.contains(addr) && !module.overlaps(&modules[from]))
        .map(|(index, _)| index);
    match (candidates.next(), candidates.next()) {
        (Some(only), None) => Lookup::Module(only),
        (Some(_), Some(_)) => Lookup::Ambiguous,
        (None, _) => Lookup::NoCode,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Shared overlay addresses are only ambiguous from outside the overlays.
    #[test]
    fn lookup_respects_overlays() {
        let module = |overlay, base, size| Module { overlay, base, code: vec![0; size] };
        let modules = [
            module(None, 0x1000, 0x100),
            module(Some(1), 0x2000, 0x100),
            module(Some(2), 0x2000, 0x200),
        ];
        assert_eq!(lookup(&modules, 0, 0x10FC), Lookup::Module(0));
        assert_eq!(lookup(&modules, 0, 0x1100), Lookup::NoCode);
        assert_eq!(lookup(&modules, 0, 0x2000), Lookup::Ambiguous);
        assert_eq!(lookup(&modules, 0, 0x2100), Lookup::Module(2)); // past the end of 1
        assert_eq!(lookup(&modules, 1, 0x2000), Lookup::Module(1));
        assert_eq!(lookup(&modules, 1, 0x2100), Lookup::NoCode); // 2 replaces 1
        assert_eq!(lookup(&modules, 2, 0x1000), Lookup::Module(0));
    }
}
