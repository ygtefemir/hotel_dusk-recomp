//! What the player can change in the menu: a key for each action, and whether
//! the pictures are made smooth. Kept in a text file next to the ROM.

use std::path::Path;
use winit::keyboard::KeyCode;

/// What the player can do besides using the pen.
#[derive(Clone, Copy)]
pub enum Action {
    /// A bit of the buttons.
    Button(u16),
    /// Keeps the console closed while the key is held. Some puzzles want that.
    Lid,
    /// Blows into the microphone.
    Blow,
}

pub const ACTIONS : usize = 14;

/// The actions with their names in the file and in the menu, and the key they
/// have at first. Bits: GBATEK, "GBA Keypad Input"; X and Y come after those.
/// A button for a direction is the one that points there while the console is
/// held like a book, so the key "up" presses "right".
const LIST : [(&str, &str, Action, KeyCode); ACTIONS] = [
    ("A", "A", Action::Button(1 << 0), KeyCode::KeyX),
    ("B", "B", Action::Button(1 << 1), KeyCode::KeyZ),
    ("X", "X", Action::Button(1 << 10), KeyCode::KeyS),
    ("Y", "Y", Action::Button(1 << 11), KeyCode::KeyA),
    ("L", "L", Action::Button(1 << 9), KeyCode::KeyQ),
    ("R", "R", Action::Button(1 << 8), KeyCode::KeyW),
    ("START", "START", Action::Button(1 << 3), KeyCode::Enter),
    ("SELECT", "SELECT", Action::Button(1 << 2), KeyCode::ShiftLeft),
    ("UP", "Yukarı", Action::Button(1 << 4), KeyCode::ArrowUp),
    ("DOWN", "Aşağı", Action::Button(1 << 5), KeyCode::ArrowDown),
    ("LEFT", "Sol", Action::Button(1 << 6), KeyCode::ArrowLeft),
    ("RIGHT", "Sağ", Action::Button(1 << 7), KeyCode::ArrowRight),
    ("LID", "Kapağı kapat", Action::Lid, KeyCode::Space),
    ("BLOW", "Mikrofona üfle", Action::Blow, KeyCode::KeyM),
];

/// The line of the file for `Settings::soft`.
const SOFT : &str = "SMOOTH";

/// The keys that can be chosen. Those with one character are labeled with what
/// they type on the keyboard of the player, the character here is only the one
/// on an English keyboard. F1 and Escape belong to the menu.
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
        (F11, "F11"), (F12, "F12"),
    ]
};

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
        Some(Key { code, letter : letter.map(upper) })
    }

    pub fn label(&self) -> String {
        let name = || KEYS.iter().find(|(key, _)| *key == self.code).map_or("?", |(_, label)| label).to_string();
        self.letter.map_or_else(name, String::from)
    }
}

/// The capital letter, as it is in Turkish.
fn upper(letter : char) -> char {
    match letter {
        'i' => 'İ',
        _ => Some(letter.to_uppercase()).filter(|all| all.len() == 1).and_then(|mut all| all.next()).unwrap_or(letter),
    }
}

/// The name of an action in the menu.
pub fn name(action : usize) -> &'static str {
    LIST[action].1
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    keys : [Key; ACTIONS],
    /// Whether pixels are mixed or stay squares.
    pub soft : bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { keys : LIST.map(|(.., code)| Key { code, letter : None }), soft : true }
    }
}

impl Settings {
    pub fn key(&self, action : usize) -> Key {
        self.keys[action]
    }

    /// Gives an action another key. An action that had this key gets the old
    /// one in return, so that no key does two things and none is missing.
    pub fn set_key(&mut self, action : usize, key : Key) {
        let old = std::mem::replace(&mut self.keys[action], key);
        let other = (0..ACTIONS).find(|&n| n != action && self.keys[n].code == key.code);
        other.into_iter().for_each(|n| self.keys[n] = old);
    }

    /// What a key does.
    pub fn action(&self, code : KeyCode) -> Option<Action> {
        self.keys.iter().position(|key| key.code == code).map(|n| LIST[n].2)
    }

    /// Reads the file. What is missing or wrong in it stays as it is at first.
    pub fn open(path : &Path) -> Settings {
        std::fs::read_to_string(path).map(|text| Settings::read(&text)).unwrap_or_default()
    }

    pub fn save(&self, path : &Path) -> Result<(), String> {
        std::fs::write(path, self.write()).map_err(|e| format!("{} yazılamadı: {e}", path.display()))
    }

    /// Lines like `A = KeyX X`: action, place of the key, letter on the key.
    fn read(text : &str) -> Settings {
        let mut settings = Settings::default();
        for (name, value) in text.lines().filter_map(|line| line.split_once('=')) {
            let (name, mut words) = (name.trim(), value.split_whitespace());
            let word = words.next().unwrap_or_default();
            if name == SOFT {
                settings.soft = word != "no";
                continue;
            }
            let action = LIST.iter().position(|(known, ..)| *known == name);
            let code = KEYS.iter().find(|(code, _)| format!("{code:?}") == word).map(|(code, _)| *code);
            let letter = words.next().and_then(|word| word.chars().next());
            if let (Some(action), Some(key)) = (action, code.and_then(|code| Key::new(code, letter))) {
                settings.set_key(action, key);
            }
        }
        settings
    }

    fn write(&self) -> String {
        let keys = LIST.iter().zip(&self.keys).map(|((name, ..), key)| {
            let letter = key.letter.map(|letter| format!(" {letter}")).unwrap_or_default();
            format!("{name} = {:?}{letter}\n", key.code)
        });
        keys.chain([format!("{SOFT} = {}\n", if self.soft { "yes" } else { "no" })]).collect()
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
        assert!(matches!(settings.action(KeyCode::KeyX), Some(Action::Button(1))));
        assert!(matches!(settings.action(KeyCode::Space), Some(Action::Lid)));
        assert!(settings.action(KeyCode::KeyG).is_none());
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
        let mut settings = Settings { soft : false, ..Settings::default() };
        settings.set_key(3, Key::new(KeyCode::Quote, Some('i')).unwrap());
        settings.set_key(0, Key::new(KeyCode::ArrowUp, None).unwrap());
        settings.set_key(12, Key::new(KeyCode::KeyX, Some('x')).unwrap());
        settings.set_key(5, Key::new(KeyCode::Equal, Some('=')).unwrap());
        assert_eq!(Settings::read(&settings.write()), settings);
        assert_eq!(Settings::read(""), Settings::default());
        // Unknown names, a key of the menu, and one key for two actions
        let odd = Settings::read("C = KeyG\nA = F1\nB\nX = KeyG\r\nY = KeyG\n = \n");
        assert_eq!(codes(&odd)[..4], [KeyCode::KeyX, KeyCode::KeyZ, KeyCode::KeyA, KeyCode::KeyG]);
        assert!(odd.soft);
    }

    /// Keys are labeled with what the keyboard of the player types.
    #[test]
    fn labels() {
        let label = |code, typed| Key::new(code, typed).map(|key| key.label());
        assert_eq!(label(KeyCode::Quote, Some('i')).as_deref(), Some("İ"));
        assert_eq!(label(KeyCode::KeyI, Some('ı')).as_deref(), Some("I"));
        assert_eq!(label(KeyCode::Semicolon, Some('ş')).as_deref(), Some("Ş"));
        assert_eq!(label(KeyCode::Semicolon, None).as_deref(), Some(";"));
        assert_eq!(label(KeyCode::Space, Some(' ')).as_deref(), Some("Boşluk"));
        assert_eq!(label(KeyCode::Numpad4, Some('4')).as_deref(), Some("Num 4"));
        assert_eq!([label(KeyCode::F1, None), label(KeyCode::Escape, None)], [None, None]);
    }
}
