//! Compiles the generated C code if it exists. It is derived from the ROM, so
//! it is never in the repository; without it `has_generated` stays unset.

use std::path::Path;

fn main() {
    let source = Path::new("../../generated/functions.c");
    println!("cargo::rustc-check-cfg=cfg(has_generated)");
    println!("cargo::rerun-if-changed={}", source.display());
    println!("cargo::rerun-if-changed=include/hd_runtime.h");
    if source.exists() {
        cc::Build::new().file(source).include("include").opt_level(2).compile("hd_generated");
        println!("cargo::rustc-cfg=has_generated");
    }
}
