//! Compiles the generated C code if it exists. It is derived from the ROM, so
//! it is never in the repository; without it `has_generated` stays unset.

use std::path::Path;

fn main() {
    let dir = Path::new("../../generated");
    let list = dir.join("files.txt");
    println!("cargo::rustc-check-cfg=cfg(has_generated)");
    println!("cargo::rerun-if-changed={}", list.display());
    println!("cargo::rerun-if-changed=include/hd_runtime.h");
    let Ok(names) = std::fs::read_to_string(&list) else {
        return;
    };
    let files: Vec<_> = names.lines().map(|name| dir.join(name)).collect();
    println!("cargo::rerun-if-changed={}", dir.join("functions.h").display());
    for file in &files {
        println!("cargo::rerun-if-changed={}", file.display());
    }
    cc::Build::new().files(&files).include("include").include(dir).opt_level(2).compile("hd_generated");
    println!("cargo::rustc-cfg=has_generated");
}
