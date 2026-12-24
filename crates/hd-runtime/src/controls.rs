//! What the player can change in the menu: a key and a button of the gamepad
//! for each action, the picture, the sound and the language. Kept in a text file.

use gilrs::Button as Pad;
use hd_runtime::{language, say};
use std::path::Path;
use winit::keyboard::KeyCode;

/// What the player can do besides using the mouse.
#[derive(Clone, Copy)]
pub enum Action {
    /// A bit of the buttons.
    Button(u16),
    /// Keeps the console closed while the key is held. Some puzzles want that.
    Lid,
    /// The microphone hears somebody blow.
    Blow,
    /// Presses the pen down where the mouse is. The right stick of a gamepad
    /// moves it.
    Press,
    /// Presses a second finger down that stays there.
    Pin,
}

pub const ACTIONS : usize = 16;

/// The actions with their names in the file and in the Turkish menu, and the key and
/// the button of a gamepad they have at first. On an Xbox gamepad A, B, X and Y
/// are printed on the same buttons. Bits: GBATEK, "GBA Keypad Input"; X and Y come after those.
/// A button for a direction is the one that points there while the console is
/// held like a book, so the key "up" presses "right".
const LIST : [(&str, &str, Action, KeyCode, Pad); ACTIONS] = [
    ("A", "A", Action::Button(1 << 0), KeyCode::KeyF, Pad::South),
    ("B", "B", Action::Button(1 << 1), KeyCode::KeyZ, Pad::East),
    ("X", "X", Action::Button(1 << 10), KeyCode::KeyX, Pad::West),
    ("Y", "Y", Action::Button(1 << 11), KeyCode::KeyY, Pad::North),
    ("L", "L", Action::Button(1 << 9), KeyCode::KeyQ, Pad::LeftTrigger),
    ("R", "R", Action::Button(1 << 8), KeyCode::KeyE, Pad::RightTrigger),
    ("START", "START", Action::Button(1 << 3), KeyCode::Enter, Pad::Start),
    ("SELECT", "SELECT", Action::Button(1 << 2), KeyCode::ShiftLeft, Pad::Select),
    ("UP", "Yukarı", Action::Button(1 << 4), KeyCode::ArrowUp, Pad::DPadUp),
    ("DOWN", "Aşağı", Action::Button(1 << 5), KeyCode::ArrowDown, Pad::DPadDown),
    ("LEFT", "Sol", Action::Button(1 << 6), KeyCode::ArrowLeft, Pad::DPadLeft),
    ("RIGHT", "Sağ", Action::Button(1 << 7), KeyCode::ArrowRight, Pad::DPadRight),
    ("LID", "Kapağı kapat", Action::Lid, KeyCode::Space, Pad::LeftTrigger2),
    ("BLOW", "Mikrofon sesi", Action::Blow, KeyCode::KeyM, Pad::RightThumb),
    ("PEN", "Kalem", Action::Press, KeyCode::KeyC, Pad::RightTrigger2),
    ("FINGER", "İkinci parmak", Action::Pin, KeyCode::KeyV, Pad::LeftThumb),
];

/// These keys walk like the arrows, as long as the player does not choose them for
/// something else. The numbers are places in `LIST`.
const ALSO : [(KeyCode, usize); 4] = [(KeyCode::KeyW, 8), (KeyCode::KeyS, 9), (KeyCode::KeyA, 10), (KeyCode::KeyD, 11)];

/// The first keys up to version 0.1.2, where they were different. A file from
/// then has them all, also if the player never chose one.
const OLD_KEYS : [(usize, KeyCode); 4] = [(0, KeyCode::KeyX), (2, KeyCode::KeyS), (3, KeyCode::KeyA), (5, KeyCode::KeyW)];
/// This line in a file says that it is newer.
const LAYOUT : &str = "LAYOUT = 2\n";

/// The lines of the file for the other settings. Older versions had SMOOTH and
/// SHARP instead of the first three; these are not read, so that everybody begins
/// with the new defaults.
const SOFT : &str = "TEXTURES";
const SHARP : &str = "DRAWINGS";
const TEXT : &str = "TEXT";
const FULL : &str = "FULLSCREEN";
const GAP : &str = "GAP";
const VOLUME : &str = "VOLUME";
const LANGUAGE : &str = "LANGUAGE";
/// The width of the gap between the two pages at first, in pixels of the console:
/// a thin line.
pub const THIN_GAP : u8 = 4;
/// The game places a picture that covers both pages 256 pixels apart, not 192,
/// and never draws the part behind the hinge of the console. Such pictures line
/// up with this gap.
pub const HINGE : u8 = 64;
/// Begins the lines for the gamepad.
const PAD : &str = "PAD ";

/// The keys that can be chosen. Those with one character are labeled with what
/// they type on the keyboard of the player, the character here is only the one
/// on an English keyboard. F1, F11 and Escape have a meaning of their own.
#[rustfmt::skip]
const KEYS : &[(KeyCode, &str)] = {
    use KeyCode::*;
    &[
        (KeyA, "A"), (KeyB, "B"), (KeyC, "C"), (KeyD, "D"), (KeyE, "E"), (KeyF, "F"), (KeyG, "G"),
        (KeyH, "H"), (KeyI, "I"), (KeyJ, "J"), (KeyK, "K"), (KeyL, "L"), (KeyM, "M"), (KeyN, "N"),
        (KeyO, "O"), (KeyP, "P"), (KeyQ, "Q"), (KeyR, "R"), (KeyS, "S"), (KeyT, "T"), (KeyU, "U"),
        (KeyV, "V"), (KeyW, "W"), (KeyX, "X"), (KeyY, "Y"), (KeyZ, "Z"),
        (Digit0, "0"), (Digit1, "1"), (Digit2, "2"), (Digit3, "3"), (Digit4, "4"),
        (Digit5, "5"), (Digit6, "6"), (Digit7, "7"), (Digit8, "8"), (Digit9, "9"),
        (Backquote, "`"), (Minus, "-"), (Equal, "="), (BracketLeft, "["), (BracketRight, "]"), (Backslash, "\\"),
        (Semicolon, ";"), (Quote, "'"), (Comma, ","), (Period, "."), (Slash, "/"), (IntlBackslash, "<"),
        (Space, "Boşluk"), (Enter, "Enter"), (Tab, "Tab"), (Backspace, "Geri silme"),
        (ShiftLeft, "Sol Shift"), (ShiftRight, "Sağ Shift"), (ControlLeft, "Sol Ctrl"), (ControlRight, "Sağ Ctrl"),
        (ArrowUp, "Yukarı ok"), (ArrowDown, "Aşağı ok"), (ArrowLeft, "Sol ok"), (ArrowRight, "Sağ ok"),
        (Insert, "Insert"), (Delete, "Delete"), (Home, "Home"), (End, "End"),
        (PageUp, "Page Up"), (PageDown, "Page Down"),
        (Numpad0, "Num 0"), (Numpad1, "Num 1"), (Numpad2, "Num 2"), (Numpad3, "Num 3"), (Numpad4, "Num 4"),
        (Numpad5, "Num 5"), (Numpad6, "Num 6"), (Numpad7, "Num 7"), (Numpad8, "Num 8"), (Numpad9, "Num 9"),
        (NumpadAdd, "Num +"), (NumpadSubtract, "Num -"), (NumpadMultiply, "Num *"), (NumpadDivide, "Num /"),
        (NumpadDecimal, "Num ,"), (NumpadEnter, "Num Enter"),
        (F2, "F2"), (F3, "F3"), (F4, "F4"), (F5, "F5"), (F6, "F6"), (F7, "F7"), (F8, "F8"), (F9, "F9"),
        (F12, "F12"),
    ]
};

/// The buttons of a gamepad that can be chosen, with their names on the most
/// common ones.
pub const PADS : [(Pad, &str); 16] = [
    (Pad::South, "A / Çarpı"),
    (Pad::East, "B / Daire"),
    (Pad::West, "X / Kare"),
    (Pad::North, "Y / Üçgen"),
    (Pad::LeftTrigger, "LB / L1"),
    (Pad::RightTrigger, "RB / R1"),
    (Pad::LeftTrigger2, "LT / L2"),
    (Pad::RightTrigger2, "RT / R2"),
    (Pad::Select, "Select"),
    (Pad::Start, "Start"),
    (Pad::LeftThumb, "L3"),
    (Pad::RightThumb, "R3"),
    (Pad::DPadUp, "Yukarı yön"),
    (Pad::DPadDown, "Aşağı yön"),
    (Pad::DPadLeft, "Sol yön"),
    (Pad::DPadRight, "Sağ yön"),
];

/// The names above in the language of the player.
fn translated(name : &'static str) -> &'static str {
    if language::is_english() { in_english(name) } else { name }
}

fn in_english(name : &'static str) -> &'static str {
    match name {
        "Yukarı" => "Up",
        "Aşağı" => "Down",
        "Sol" => "Left",
        "Sağ" => "Right",
        "Kapağı kapat" => "Close the lid",
        "Mikrofon sesi" => "Mic sound",
        "Kalem" => "Pen",
        "İkinci parmak" => "Second finger",
        "Boşluk" => "Space",
        "Geri silme" => "Backspace",
        "Sol Shift" => "Left Shift",
        "Sağ Shift" => "Right Shift",
        "Sol Ctrl" => "Left Ctrl",
        "Sağ Ctrl" => "Right Ctrl",
        "Yukarı ok" => "Up arrow",
        "Aşağı ok" => "Down arrow",
        "Sol ok" => "Left arrow",
        "Sağ ok" => "Right arrow",
        "A / Çarpı" => "A / Cross",
        "B / Daire" => "B / Circle",
        "X / Kare" => "X / Square",
        "Y / Üçgen" => "Y / Triangle",
        "Yukarı yön" => "D-pad up",
        "Aşağı yön" => "D-pad down",
        "Sol yön" => "D-pad left",
        "Sağ yön" => "D-pad right",
        _ => name,
    }
}

/// A key by its place on the keyboard, and what is printed on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Key {
    code : KeyCode,
    /// None: as in `KEYS`.
    letter : Option<char>,
}

impl Key {
    /// `typed` is the character that the key writes, if it writes one. None if
    /// the key cannot be chosen.
    pub fn new(code : KeyCode, typed : Option<char>) -> Option<Key> {
        let (_, label) = KEYS.iter().find(|(key, _)| *key == code)?;
        let letter = typed.filter(|c| label.chars().count() == 1 && !c.is_whitespace() && !c.is_control());
        Some(Key { code, letter : letter.map(|letter| upper(letter, code)) })
    }

    pub fn label(&self) -> String {
        let name = || KEYS.iter().find(|(key, _)| *key == self.code).map_or("?", |(_, label)| translated(label)).to_string();
        self.letter.map_or_else(name, String::from)
    }
}

/// The capital letter. On Turkish keyboards the i with a dot is not where it is
/// on the others, and it keeps the dot.
fn upper(letter : char, code : KeyCode) -> char {
    match letter {
        'i' if code != KeyCode::KeyI => 'İ',
        _ => Some(letter.to_uppercase()).filter(|all| all.len() == 1).and_then(|mut all| all.next()).unwrap_or(letter),
    }
}

/// The name of an action in the menu.
pub fn name(action : usize) -> &'static str {
    translated(LIST[action].1)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    keys : [Key; ACTIONS],
    pads : [Pad; ACTIONS],
    /// Whether the pixels of textures in 3D scenes are mixed or stay squares.
    pub soft : bool,
    /// Whether 2D pictures, like the people, have smooth lines or square pixels.
    pub sharp : bool,
    /// The same for letters.
    pub text : bool,
    /// Whether the window covers the whole monitor.
    pub full : bool,
    /// Between the pages, from 0 to `HINGE`.
    pub gap : u8,
    /// In percent.
    pub volume : u8,
    /// The language of the menu.
    pub english : bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            keys : LIST.map(|(.., code, _)| Key { code, letter : None }),
            pads : LIST.map(|(.., pad)| pad),
            soft : false,
            sharp : true,
            text : false,
            full : false,
            gap : THIN_GAP,
            volume : 100,
            english : language::is_english(),
        }
    }
}

/// Gives an action something else. An action that had it gets the old one in
/// return, so that nothing does two things and nothing is missing.
fn give<T : Copy>(all : &mut [T; ACTIONS], action : usize, new : T, same : impl Fn(T, T) -> bool) {
    let old = std::mem::replace(&mut all[action], new);
    let other = (0..ACTIONS).find(|&n| n != action && same(all[n], new));
    other.into_iter().for_each(|n| all[n] = old);
}

impl Settings {
    /// Back to the start, but the window keeps its size and the language.
    pub fn reset(&mut self) {
        *self = Settings { full : self.full, english : self.english, ..Settings::default() };
    }

    pub fn key(&self, action : usize) -> Key {
        self.keys[action]
    }

    pub fn set_key(&mut self, action : usize, key : Key) {
        give(&mut self.keys, action, key, |a, b| a.code == b.code);
    }

    /// The name of the button of an action.
    pub fn pad(&self, action : usize) -> &'static str {
        PADS.iter().find(|(pad, _)| *pad == self.pads[action]).map_or("?", |(_, label)| translated(label))
    }

    /// The button has to be one of `PADS`.
    pub fn set_pad(&mut self, action : usize, pad : Pad) {
        give(&mut self.pads, action, pad, |a, b| a == b);
    }

    /// What a button of the gamepad does.
    pub fn pad_action(&self, pad : Pad) -> Option<Action> {
        self.pads.iter().position(|other| *other == pad).map(|n| LIST[n].2)
    }

    /// What a key does.
    pub fn action(&self, code : KeyCode) -> Option<Action> {
        let chosen = self.keys.iter().position(|key| key.code == code);
        let also = || ALSO.iter().find(|(key, _)| *key == code).map(|(_, n)| *n);
        chosen.or_else(also).map(|n| LIST[n].2)
    }

    /// Reads the file. What is missing or wrong in it stays as it is at first.
    pub fn open(path : &Path) -> Settings {
        std::fs::read_to_string(path).map(|text| Settings::read(&text)).unwrap_or_default()
    }

    pub fn save(&self, path : &Path) -> Result<(), String> {
        std::fs::write(path, self.write()).map_err(|e| say!("{} yazılamadı: {e}", "{} could not be written: {e}", path.display()))
    }

    /// Lines like `A = KeyX X`: action, place of the key, letter on the key.
    /// And `PAD A = South` for the gamepad.
    fn read(text : &str) -> Settings {
        let mut settings = Settings::default();
        if !text.contains(LAYOUT.trim_end()) {
            OLD_KEYS.into_iter().for_each(|(n, code)| settings.keys[n] = Key { code, letter : None });
        }
        let old = settings.keys;
        for (name, value) in text.lines().filter_map(|line| line.split_once('=')) {
            let (name, mut words) = (name.trim(), value.split_whitespace());
            let word = words.next().unwrap_or_default();
            let number = |name : &str| LIST.iter().position(|(known, ..)| *known == name);
            match name {
                SOFT => settings.soft = word == "yes",
                SHARP => settings.sharp = word != "no",
                TEXT => settings.text = word == "yes",
                FULL => settings.full = word == "yes",
                GAP => settings.gap = word.parse().map_or(settings.gap, |gap : u8| gap.min(HINGE)),
                VOLUME => settings.volume = word.parse().map_or(settings.volume, |volume : u8| volume.min(100)),
                // Everything else is the language of the PC
                LANGUAGE if ["en", "tr"].contains(&word) => settings.english = word == "en",
                _ => {}
            }
            if let Some(name) = name.strip_prefix(PAD) {
                let pad = PADS.iter().find(|(pad, _)| format!("{pad:?}") == word);
                number(name).zip(pad).into_iter().for_each(|(action, (pad, _))| settings.set_pad(action, *pad));
                continue;
            }
            let action = number(name);
            let code = KEYS.iter().find(|(code, _)| format!("{code:?}") == word).map(|(code, _)| *code);
            let letter = words.next().and_then(|word| word.chars().next());
            if let (Some(action), Some(key)) = (action, code.and_then(|code| Key::new(code, letter))) {
                settings.set_key(action, key);
            }
        }
        if (0..ACTIONS).all(|n| settings.keys[n].code == old[n].code) {
            // Nobody has chosen a key, so the new ones are fine
            settings.keys = Settings::default().keys;
        }
        settings
    }

    fn write(&self) -> String {
        let keys = LIST.iter().zip(&self.keys).map(|((name, ..), key)| {
            let letter = key.letter.map(|letter| format!(" {letter}")).unwrap_or_default();
            format!("{name} = {:?}{letter}\n", key.code)
        });
        let pads = LIST.iter().zip(&self.pads).map(|((name, ..), pad)| format!("{PAD}{name} = {pad:?}\n"));
        let [soft, sharp, text, full] = [self.soft, self.sharp, self.text, self.full].map(|on| if on { "yes" } else { "no" });
        let language = if self.english { "en" } else { "tr" };
        let rest = format!("{SOFT} = {soft}\n{SHARP} = {sharp}\n{TEXT} = {text}\n{FULL} = {full}\n{GAP} = {}\n{VOLUME} = {}\n{LANGUAGE} = {language}\n", self.gap, self.volume);
        [LAYOUT.to_string()].into_iter().chain(keys).chain(pads).chain([rest]).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codes(settings : &Settings) -> Vec<KeyCode> {
        settings.keys.iter().map(|key| key.code).collect()
    }

    /// Every action has a key of its own at first, and that key can also be
    /// chosen in the menu.
    #[test]
    fn first_keys() {
        let settings = Settings::default();
        for (n, code) in codes(&settings).into_iter().enumerate() {
            assert!(Key::new(code, None).is_some());
            assert_eq!(codes(&settings).iter().position(|other| *other == code), Some(n));
        }
        assert!(matches!(settings.action(KeyCode::KeyF), Some(Action::Button(1))));
        assert!(matches!(settings.action(KeyCode::Space), Some(Action::Lid)));
        assert!(settings.action(KeyCode::KeyG).is_none());
    }

    /// W, A, S and D do the same as the arrows, but only while they are free.
    #[test]
    fn also_walk() {
        let mut settings = Settings::default();
        let button = |settings : &Settings, code| match settings.action(code) {
            Some(Action::Button(button)) => button,
            _ => 0,
        };
        let pairs = [(KeyCode::KeyW, KeyCode::ArrowUp), (KeyCode::KeyA, KeyCode::ArrowLeft), (KeyCode::KeyS, KeyCode::ArrowDown), (KeyCode::KeyD, KeyCode::ArrowRight)];
        assert!(pairs.iter().all(|&(key, arrow)| button(&settings, key) == button(&settings, arrow) && button(&settings, key) != 0));
        settings.set_key(0, Key::new(KeyCode::KeyW, None).unwrap());
        assert_eq!(button(&settings, KeyCode::KeyW), 1);
    }

    /// A file of version 0.1.2 gets the new keys if it has the first ones of
    /// then. If the player has changed one, all stay as they are.
    #[test]
    fn old_file() {
        let old = "A = KeyX X\nB = KeyZ\nX = KeyS\nY = KeyA\nL = KeyQ\nR = KeyW\nVOLUME = 35\n";
        assert_eq!(Settings::read(old), Settings { volume : 35, ..Settings::default() });
        let changed = Settings::read(&old.replace("KeyZ", "KeyG"));
        assert_eq!(codes(&changed)[..6], [KeyCode::KeyX, KeyCode::KeyG, KeyCode::KeyS, KeyCode::KeyA, KeyCode::KeyQ, KeyCode::KeyW]);
        // Whoever chooses the old keys in the new version keeps them
        let mut settings = Settings::default();
        OLD_KEYS.into_iter().for_each(|(n, code)| settings.set_key(n, Key::new(code, None).unwrap()));
        assert_eq!(Settings::read(&settings.write()), settings);
    }

    /// A key that is taken changes places with the old one.
    #[test]
    fn keys_change_places() {
        let mut settings = Settings::default();
        settings.set_key(0, Key::new(KeyCode::KeyG, None).unwrap());
        assert_eq!(codes(&settings)[..2], [KeyCode::KeyG, KeyCode::KeyZ]);
        settings.set_key(0, Key::new(KeyCode::KeyZ, None).unwrap());
        assert_eq!(codes(&settings)[..2], [KeyCode::KeyZ, KeyCode::KeyG]);
        settings.set_key(0, Key::new(KeyCode::KeyZ, Some('z')).unwrap());
        assert_eq!(codes(&settings)[..2], [KeyCode::KeyZ, KeyCode::KeyG]);
    }

    /// What is written is read back, also after keys have changed places.
    #[test]
    fn file() {
        let mut settings = Settings { soft : true, sharp : false, text : true, full : true, gap : 0, volume : 35, english : true, ..Settings::default() };
        settings.set_pad(0, Pad::RightThumb);
        settings.set_pad(3, Pad::East);
        settings.set_key(3, Key::new(KeyCode::Quote, Some('i')).unwrap());
        settings.set_key(0, Key::new(KeyCode::ArrowUp, None).unwrap());
        settings.set_key(12, Key::new(KeyCode::KeyX, Some('x')).unwrap());
        settings.set_key(5, Key::new(KeyCode::Equal, Some('=')).unwrap());
        assert_eq!(Settings::read(&settings.write()), settings);
        assert_eq!(Settings::read(""), Settings::default());
        // Old and unknown names, a key of the menu, and one key for two actions
        let odd = Settings::read("SMOOTH = yes\nSHARP = no\nC = KeyG\nA = F1\nB\nX = KeyG\r\nY = KeyG\n = \n");
        assert_eq!(codes(&odd)[..4], [KeyCode::KeyX, KeyCode::KeyZ, KeyCode::KeyA, KeyCode::KeyG]);
        assert!(!odd.soft && odd.sharp && !odd.text && !odd.full && odd.volume == 100);
        let odd = Settings::read("VOLUME = 101\nPAD A = Mode\nPAD C = South\nPAD B = South\n");
        assert_eq!((odd.volume, odd.pads[..2].to_vec()), (100, vec![Pad::East, Pad::South]));
        assert_eq!(Settings::read("VOLUME = -1\n").volume, 100);
        assert_eq!(["", "GAP = 65", "GAP = x"].map(|text| Settings::read(text).gap), [THIN_GAP, HINGE, THIN_GAP]);
        assert_eq!(["en", "tr", "auto"].map(|word| Settings::read(&format!("LANGUAGE = {word}")).english), [true, false, false]);
    }

    /// Every action has a button of its own at first, and that can also be
    /// chosen. A button that is taken changes places.
    #[test]
    fn gamepad() {
        let mut settings = Settings::default();
        for (n, pad) in settings.pads.into_iter().enumerate() {
            assert!(settings.pad(n) != "?");
            assert_eq!(settings.pads.iter().position(|other| *other == pad), Some(n));
        }
        assert!(matches!(settings.pad_action(Pad::South), Some(Action::Button(1))));
        assert!(settings.pad_action(Pad::Mode).is_none());
        settings.set_pad(0, Pad::East);
        assert_eq!([0, 1].map(|n| settings.pad(n)), ["B / Daire", "A / Çarpı"]);
    }

    /// Keys are labeled with what the keyboard of the player types.
    #[test]
    fn labels() {
        let label = |code, typed| Key::new(code, typed).map(|key| key.label());
        assert_eq!(label(KeyCode::Quote, Some('i')).as_deref(), Some("İ"));
        assert_eq!(label(KeyCode::KeyI, Some('ı')).as_deref(), Some("I"));
        assert_eq!(label(KeyCode::KeyI, Some('i')).as_deref(), Some("I"));
        assert_eq!(label(KeyCode::Semicolon, Some('ş')).as_deref(), Some("Ş"));
        assert_eq!(label(KeyCode::Semicolon, None).as_deref(), Some(";"));
        assert_eq!(label(KeyCode::Space, Some(' ')).as_deref(), Some("Boşluk"));
        assert_eq!(label(KeyCode::Numpad4, Some('4')).as_deref(), Some("Num 4"));
        let names = LIST.iter().map(|action| action.1).chain(KEYS.iter().map(|key| key.1)).chain(PADS.map(|pad| pad.1));
        names.for_each(|name| assert!(in_english(name).is_ascii(), "{name}"));
        assert_eq!([label(KeyCode::F1, None), label(KeyCode::Escape, None)], [None, None]);
    }
}
