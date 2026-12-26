//! Loads the translated code of the game if it is not part of the program but a
//! library, see `include/hd_library.c`. Source of the calls: docs.rs/libloading.

use crate::dispatch::{self, Function};
use crate::report;
use libloading::{Error, Library};
use std::path::Path;
use std::sync::atomic::AtomicU32;

type Import = unsafe extern "C" fn();

/// The functions that the generated code calls, with their names. They have
/// different arguments, but here only the address counts.
macro_rules! imports {
    ($($name:ident)*) => {
        unsafe extern "C" {
            $(fn $name();)*
        }
        const IMPORTS : &[(&str, Import)] = &[$((stringify!($name), $name)),*];
    };
}

imports! {
    mem_read8 mem_read16 mem_read32 mem_write8 mem_write16 mem_write32
    call_indirect bad_return bad_jump untranslated tick
    read_psr write_psr user_register save_context load_context
    overlay_started camera_placed process_made puzzle_opened process_ran box_filled cp15_read cp15_write bios_call
}

/// Has to come before the first call into the game. The library stays loaded
/// until the program ends.
pub fn load(path : &Path) -> Result<(), String> {
    // SAFETY: the library was compiled from our own header, so its names stand
    // for what is written here. Nothing in it runs before this is done.
    unsafe { connect(path) }.map_err(|e| crate::say!("{} yüklenemedi: {e}", "{} could not be loaded: {e}", path.display()))
}

unsafe fn connect(path : &Path) -> Result<(), Error> {
    unsafe {
        let library = Library::new(path)?;
        for (name, function) in IMPORTS {
            **library.get::<*mut Import>(name.as_bytes())? = *function;
        }
        **library.get::<*mut *const AtomicU32>(b"hd_trace")? = report::hd_trace.as_ptr();
        **library.get::<*mut *const AtomicU32>(b"hd_trace_count")? = &report::hd_trace_count;
        let first = **library.get::<*const *const Function>(b"hd_table")?;
        let count = ***library.get::<*const *const u32>(b"hd_table_size")?;
        dispatch::use_library(std::slice::from_raw_parts(first, count as usize));
        std::mem::forget(library);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The header lists the same functions, so that none stays unconnected.
    #[test]
    fn header_has_the_same_names() {
        let header = include_str!("../include/hd_runtime.h");
        let words = header.lines().filter_map(|line| line.strip_prefix("IMPORT(")?.split(", ").nth(1));
        let (mut left, mut right) = (words.collect::<Vec<_>>(), IMPORTS.iter().map(|(name, _)| *name).collect::<Vec<_>>());
        left.sort();
        right.sort();
        assert_eq!(left, right);
    }
}
