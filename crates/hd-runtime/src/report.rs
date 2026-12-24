//! Explains where the game stopped.

use crate::say;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

const TRACE_SIZE : usize = 32;

/// Ring buffer of the functions entered most recently. The generated code
/// writes to it, see `enter` in `include/hd_runtime.h`.
#[unsafe(no_mangle)]
pub static hd_trace : [AtomicU32; TRACE_SIZE] = [const { AtomicU32::new(0) }; TRACE_SIZE];
#[unsafe(no_mangle)]
pub static hd_trace_count : AtomicU32 = AtomicU32::new(0);

/// Recently entered functions, newest first.
fn recent() -> impl Iterator<Item = u32> {
    let count = hd_trace_count.load(Relaxed);
    (1..=count.min(TRACE_SIZE as u32)).map(move |back| hd_trace[(count - back) as usize % TRACE_SIZE].load(Relaxed))
}

/// The function entered last. Its caller may be running again by now.
pub fn current_function() -> u32 {
    recent().next().unwrap_or(0)
}

/// Makes every panic print a short report, give it to `show` and end the
/// program. Panics cannot pass through the generated C code, so there is
/// nothing to unwind to.
pub fn install(show : fn(&str)) {
    std::panic::set_hook(Box::new(move |info| {
        let message = info.payload_as_str().unwrap_or("bilinmeyen hata");
        let mut text = say!(
            "DURDU: {message}\nson girilen fonksiyonlar, en yenisi önce:\n",
            "STOPPED: {message}\nthe functions that ran last, newest first:\n"
        );
        let functions : Vec<u32> = recent().collect();
        for group in functions.chunk_by(|a, b| a == b) {
            let times = if group.len() > 1 { say!("  ({} kez)", "  ({} times)", group.len()) } else { String::new() };
            text += &format!("  {:#010x}{times}\n", group[0]);
        }
        eprint!("\n{text}");
        show(&text);
        std::process::exit(1);
    }));
}
