//! The language of what the program itself says, Turkish or English. The texts
//! of the game come from the ROM, and what only helps to find errors in the
//! program stays Turkish.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

static ENGLISH : AtomicBool = AtomicBool::new(false);

pub fn set(english : bool) {
    ENGLISH.store(english, Relaxed);
}

pub fn is_english() -> bool {
    ENGLISH.load(Relaxed)
}

/// Takes the language of the PC. English for everybody who does not read
/// Turkish.
pub fn detect() {
    set(!sys_locale::get_locale().is_some_and(|name| is_turkish(&name)));
}

/// Names of languages are like `tr` or `tr-TR`.
fn is_turkish(name : &str) -> bool {
    name.split(['-', '_']).next().is_some_and(|language| language.eq_ignore_ascii_case("tr"))
}

/// The text in the language of the player: `say!("{n} dosya", "{n} files")`.
/// Both are at the same place, so that nobody changes only one of them.
#[macro_export]
macro_rules! say {
    ($turkish:literal, $english:literal $(, $argument:expr)* $(,)?) => {
        if $crate::language::is_english() {
            format!($english $(, $argument)*)
        } else {
            format!($turkish $(, $argument)*)
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_languages() {
        assert!(["tr", "tr-TR", "TR_cy.UTF-8"].into_iter().all(is_turkish));
        assert!(!["en-US", "trv", "", "de-TR"].into_iter().any(is_turkish));
        let n = 3;
        assert_eq!(say!("{n} dosya {}", "{n} files {}", 'x'), "3 dosya x");
    }
}
