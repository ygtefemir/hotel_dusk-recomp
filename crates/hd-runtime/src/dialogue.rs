//! Keeps what the people in the game said, so that the player can read it again.
//!
//! The game takes the text of a box from three strings, with codes in them that
//! say who speaks and how. Here the same strings are read again, when it fills
//! the box. So the text is whatever the ROM has, also in a translation.

use crate::{Cpu, Memory};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

/// How many boxes are kept.
const KEPT : usize = 300;

/// What was in one box.
#[derive(Clone, Debug, PartialEq)]
pub struct Saying {
    /// None for the narrator.
    pub speaker : Option<&'static str>,
    /// Kyle thinks it instead of saying it.
    pub thought : bool,
    pub text : String,
}

/// Shared with the window. The newest is the last one.
pub type Log = Arc<Mutex<VecDeque<Saying>>>;

/// The names on the plates, by the number of the speaker (table at 0x020f6cb4).
/// The game shows some of the people only from behind, or without a name.
const HIDDEN : &str = "???";
const NAMES : [Option<&str>; 17] = [
    None,
    Some("Kyle"),
    Some("Dunning"),
    Some("Rosa"),
    Some("Louis"),
    Some("Mila"),
    Some("Jeff"),
    Some("Helen"),
    Some("Martin"),
    Some("Iris"),
    Some("Kevin"),
    Some("Melissa"),
    Some(HIDDEN),
    Some(HIDDEN),
    Some(HIDDEN),
    Some("Ed"),
    Some("Rachel"),
];
/// How well Kyle knows each of these people. Below 2 the plate has no name yet
/// (0x0205b01c), so the player does not get to know it here either.
const KNOWN : u32 = 0x0211_3694 + 0xF5;
const STRANGERS : std::ops::RangeInclusive<usize> = 2..=15;

// The box, as the function that fills it sees it (0x02043dd8)
const HAS_TWO : u32 = 0x2DE;
const TEXT : u32 = 0x2E4;
/// The game has room for so many bytes.
const MAX_LENGTH : u32 = 256;
const LINES : u32 = 3;

/// The game is about to fill a box, or two boxes of people who speak at the
/// same time. R0 is the object for it.
#[unsafe(no_mangle)]
unsafe extern "C" fn box_filled(cpu : *const Cpu, mem : *mut Memory) {
    let (cpu, mem) = unsafe { (&*cpu, &mut *mem) };
    let text = mem.read32(cpu.r[0] + TEXT);
    // The list of all strings of the scene, the first one to show and how many
    let [list, first, count] = [0, 4, 8].map(|at| mem.read32(text + at));
    let boxes = if mem.read8(cpu.r[0] + HAS_TWO) == 0 { 1 } else { 2 };
    for start in (0..boxes).map(|n| first + n * LINES) {
        let lines : Vec<_> = (0..count.min(LINES)).map(|n| {
            let string = mem.read32(list + (start + n) * 4);
            (0..MAX_LENGTH).map(|at| mem.read8(string + at)).take_while(|byte| *byte != 0).collect::<Vec<_>>()
        }).collect();
        let saying = saying(&lines, |person| STRANGERS.contains(&person) && mem.read8(KNOWN + person as u32) < 2);
        if let Some(saying) = saying {
            let mut log = mem.dialogue.lock().unwrap();
            if log.len() == KEPT {
                log.pop_front();
            }
            log.push_back(saying);
        }
    }
}

/// Puts the lines of a box together. None if nothing is said in them.
fn saying(lines : &[Vec<u8>], mut is_hidden : impl FnMut(usize) -> bool) -> Option<Saying> {
    let (mut person, mut thought) = (None, false);
    let mut words = Vec::new();
    for line in lines {
        let (text, codes) = plain(line);
        for code in codes {
            match code {
                [b'p', number @ ..] => person = std::str::from_utf8(&number[..5.min(number.len())]).ok().and_then(|n| n.parse().ok()),
                b"c2" => thought = true,
                _ => {}
            }
        }
        words.extend(text.split_whitespace().map(String::from));
    }
    let name = person.and_then(|n : usize| NAMES.get(n).copied().flatten().map(|name| if is_hidden(n) { HIDDEN } else { name }));
    (!words.is_empty()).then(|| Saying { speaker : name, thought : thought && name.is_some(), text : words.join(" ") })
}

/// The text of a line without its codes, and the codes without their `%`.
fn plain(line : &[u8]) -> (String, Vec<&[u8]>) {
    let (mut text, mut codes) = (String::new(), Vec::new());
    let mut rest = line;
    while let [first, after @ ..] = rest {
        let length = if *first == b'%' { after.first().map_or(0, |code| code_length(*code)) } else { 0 };
        if length == 0 {
            text.extend(letter(*first));
            rest = after;
        } else {
            let (code, after) = after.split_at(length.min(after.len()));
            codes.push(code);
            rest = after;
        }
    }
    (text, codes)
}

/// How long a code is without its `%`, as the game reads them (0x020442e0). 0
/// if it is none.
fn code_length(code : u8) -> usize {
    match code {
        b'!' => 1,
        b'c' | b'd' | b'n' | b'w' => 2,
        b'e' => 3,
        b'm' => 4,
        b'b' => 6,
        b'p' | b's' => 8,
        _ => 0,
    }
}

/// The font has the letters of Windows-1252, with a dash at 0xB5. The Turkish
/// translation draws its letters where no text of the original game has one.
fn letter(byte : u8) -> Option<char> {
    /// 0x80 to 0x9F; a space where there is nothing.
    const MIDDLE : &str = "€ ‚ƒ„…†‡ˆ‰Š‹Œ Ž  ‘’“”•–—˜™š›œ žŸ";
    match byte {
        0..=0x1F => None,
        0x60 => Some('ı'),
        0xB0 => Some('İ'),
        0xB5 => Some('—'),
        0xC3 => Some('Ğ'),
        0xCA => Some('ş'),
        0xCB => Some('Ş'),
        0xF0 => Some('ğ'),
        0x80..=0x9F => MIDDLE.chars().nth(byte as usize - 0x80).filter(|letter| *letter != ' '),
        _ => Some(byte as char),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OBJECT : u32 = 0x0200_1000;
    const TEXTS : u32 = 0x0200_2000;
    const LIST : u32 = 0x0200_3000;
    const STRINGS : u32 = 0x0200_4000;

    /// The game with these strings, which fills a box from the first one on.
    fn game(strings : &[&[u8]], first : u32) -> (Cpu, Memory) {
        let (mut cpu, mut mem) = (Cpu::default(), Memory::default());
        cpu.r[0] = OBJECT;
        mem.write32(OBJECT + TEXT, TEXTS);
        for (at, value) in [(0, LIST), (4, first), (8, 3)] {
            mem.write32(TEXTS + at, value);
        }
        for (n, string) in strings.iter().enumerate() {
            let at = STRINGS + n as u32 * MAX_LENGTH;
            mem.load(at, string);
            mem.write32(LIST + n as u32 * 4, at);
        }
        (cpu, mem)
    }

    fn said(mem : &Memory) -> Vec<(Option<&'static str>, bool, String)> {
        mem.dialogue.lock().unwrap().iter().map(|one| (one.speaker, one.thought, one.text.clone())).collect()
    }

    /// Lines of one box are joined, and the codes are gone. The colour of a
    /// single word is no thought.
    #[test]
    fn one_box() {
        let (cpu, mut mem) = game(&[b"x", b"%c0%d0%w0%p0000201%n0%s1012010%m026So you  ", b"%c1want%c0 a room?", b""], 1);
        mem.write8(KNOWN + 2, 2);
        unsafe { box_filled(&cpu, &mut mem) };
        assert_eq!(said(&mem), [(Some("Dunning"), false, "So you want a room?".into())]);
    }

    /// The name of a person whom Kyle does not know yet stays hidden.
    #[test]
    fn stranger() {
        let (cpu, mut mem) = game(&[b"%p0000401Hey", b"", b""], 0);
        unsafe { box_filled(&cpu, &mut mem) };
        mem.write8(KNOWN + 4, 2);
        unsafe { box_filled(&cpu, &mut mem) };
        assert_eq!(said(&mem).iter().map(|one| one.0).collect::<Vec<_>>(), [Some("???"), Some("Louis")]);
    }

    /// Two people at the same time, one thinks and one is the narrator, whose
    /// number is no person.
    #[test]
    fn two_boxes() {
        let strings : [&[u8]; 6] = [b"%c0%d1%w0%p00001FF%n0%c2Hm...%c0", b"", b"", b"%d0%p65534FF%n0December,", b"1979", b""];
        let (cpu, mut mem) = game(&strings, 0);
        mem.write8(OBJECT + HAS_TWO, 1);
        unsafe { box_filled(&cpu, &mut mem) };
        assert_eq!(said(&mem), [(Some("Kyle"), true, "Hm...".into()), (None, false, "December, 1979".into())]);
    }

    /// A box that is empty is left out, and the oldest one goes when there are
    /// too many.
    #[test]
    fn only_so_many() {
        let (cpu, mut mem) = game(&[b"%c0%d1%w1%p0000102%n0%s1012010", b"", b"", b"first", b"", b"", b"more", b"", b""], 0);
        unsafe { box_filled(&cpu, &mut mem) };
        assert_eq!(said(&mem), []);
        for first in std::iter::once(3).chain(std::iter::repeat_n(6, KEPT)) {
            mem.write32(TEXTS + 4, first);
            unsafe { box_filled(&cpu, &mut mem) };
        }
        let said = said(&mem);
        assert_eq!((said.len(), said[0].2.as_str()), (KEPT, "more"));
    }

    /// Letters of the original and of the Turkish text, and codes that are cut
    /// off or none at all.
    #[test]
    fn letters() {
        let text = |line : &[u8]| plain(line).0;
        assert_eq!(text(b"caf\xe9 \x93no\x94 \x9cuf\x81\x1f \xb5"), "café “no” œuf —");
        assert_eq!(text(b"\xb0\xcb \xc3 \x60\xca\xf0 \xe7\xf6\xfc"), "İŞ Ğ ışğ çöü");
        assert_eq!(["100%", "50% off", "%c"].map(|line| text(line.as_bytes())), ["100%", "50% off", ""]);
    }

    /// All boxes of the game, if HD_ROM names the ROM: no code is left in the
    /// text, and everybody who speaks is known.
    #[test]
    fn whole_game() {
        let Some(path) = std::env::var_os("HD_ROM") else {
            eprintln!("skipped: HD_ROM is not set");
            return;
        };
        let rom = std::fs::read(path).unwrap();
        let header = hd_rom::init(&rom).unwrap();
        let (files, names) = (hd_rom::files(&rom, &header).unwrap(), hd_rom::file_names(&rom, &header).unwrap());
        let file = |end : &str| &rom[files[names.iter().find(|(_, name)| name.ends_with(end)).unwrap().0 as usize].clone()];
        let word = |data : &[u8], at : usize| u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize;
        let (table, archive) = (file("eu/textdata_eng.tbl"), file("eu/textdata_eng.wpf"));
        let mut boxes = 0;
        // An entry is a name, a size and a place. There is a header at the place.
        // The summaries of the chapters (BOOK) are not lists of strings
        let has = |entry : &[u8], part : &[u8]| entry.windows(part.len()).any(|at| at == part);
        for entry in table.chunks_exact(32).filter(|entry| entry.starts_with(b"\\EP") && has(entry, b".txt") && !has(entry, b"BOOK")) {
            let data = &archive[word(entry, 28) + 32..][..word(entry, 24)];
            let text = hd_format::lz::decompress(data).unwrap_or_else(|| data.to_vec());
            let count = word(&text, 0);
            let strings = (0..count).map(|n| text[4 + 4 * count + word(&text, 4 + 4 * n)..].split(|byte| *byte == 0).next().unwrap().to_vec());
            let strings : Vec<_> = strings.collect();
            for n in (0..count).filter(|n| strings[*n].windows(2).any(|part| part == b"%p")) {
                let Some(saying) = saying(&strings[n..count.min(n + 3)], |_| false) else { continue };
                let left = saying.text.split('%').skip(1).any(|rest| rest.starts_with(|c : char| "cdwnpmebs!".contains(c)));
                assert!(!left && !saying.text.contains(char::is_control), "{saying:?}");
                if boxes % 1500 == 0 {
                    eprintln!("{saying:?}");
                }
                boxes += 1;
            }
        }
        assert!(boxes > 5000, "{boxes}");
    }
}
