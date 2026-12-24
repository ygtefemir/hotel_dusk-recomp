//! Remembers which places of which 3D scenes the colors of pixels come from.
//!
//! The graphics card draws every scene a second time, in the size of the
//! window. All that happens to a pixel on its way to the screen is a sum:
//! parts of up to two scenes and a rest. With the same sum the window can show
//! the large picture instead. This also works for pictures that the game
//! stores in video memory and shows later.

use crate::video::Rgb;

/// How many large pictures there are.
pub const PICTURES : usize = 8;

/// How much of a scene is in a pixel, in one number because there are so many
/// of them. From the lowest bit on: 8 bits for x and for y, 3 for the number of
/// the large picture, then the weight. 0 for no part.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Part(pub u32);

/// All of a scene. The factors of the DS are 16ths and 32nds, so nothing is
/// lost when they are applied.
const FULL : u32 = 4096;
const WEIGHT : u32 = 19;

impl Part {
    fn new(picture : u8, x : usize, y : usize, weight : u32) -> Part {
        Part(x as u32 & 0xFF | (y as u32 & 0xFF) << 8 | (picture as u32) << 16 | weight << WEIGHT)
    }

    fn weight(self) -> u32 {
        self.0 >> WEIGHT
    }

    fn picture(self) -> usize {
        self.0 as usize >> 16 & 7
    }

    fn with(self, weight : u32) -> Part {
        if weight == 0 { Part(0) } else { Part(self.0 & ((1 << WEIGHT) - 1) | weight << WEIGHT) }
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Origin {
    /// The larger one first. Without a first one there is no large picture for
    /// this pixel.
    pub parts : [Part; 2],
    /// What is not from a scene: red, green and blue with 10 bits each, in
    /// 16ths of a color of the screen.
    pub rest : u32,
    /// Where this is in the smooth shape of a letter: 4 bits each for x and y,
    /// then the number of its slot plus 1, and `IS_SET`. 0 if there is no
    /// letter; else all of the above is only what lies below it.
    pub letter : u32,
    /// The color where the letter covers the pixel, like `rest`.
    pub ink : u32,
}

/// In `Origin::letter`: the letter of the DS has this pixel.
pub const IS_SET : u32 = 1 << 31;

/// The brightest color, in 16ths.
const WHITE : u32 = 63 * 16;

fn unpack(rest : u32) -> Rgb {
    [rest & 0x3FF, rest >> 10 & 0x3FF, rest >> 20]
}

fn pack(color : Rgb) -> u32 {
    let [red, green, blue] = color.map(|c| c.min(WHITE));
    red | green << 10 | blue << 20
}

impl Origin {
    pub fn exists(&self) -> bool {
        self.parts[0].0 != 0 || self.letter != 0
    }

    /// The colors below a letter and of the letter, for the screen. Below it
    /// only if no part of that is from a scene.
    pub fn letter_colors(&self) -> [Rgb; 2] {
        [self.rest, self.ink].map(|color| unpack(color).map(|c| c / 16))
    }
}

/// A color on its way to the screen.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Tone {
    pub color : Rgb,
    pub origin : Origin,
}

impl From<Rgb> for Tone {
    fn from(color : Rgb) -> Tone {
        Tone { color, origin : Origin::default() }
    }
}

impl Tone {
    fn rest(&self) -> Rgb {
        if self.origin.exists() { unpack(self.origin.rest) } else { self.color.map(|c| c * 16) }
    }

    /// The result is `color`, which was made from `factor` 16ths of this one
    /// plus `more` 16ths.
    pub fn changed(&self, factor : u32, more : u32, color : Rgb) -> Tone {
        if !self.origin.exists() {
            return color.into();
        }
        let parts = self.origin.parts.map(|part| part.with(part.weight() * factor / 16));
        let [rest, ink] = [self.origin.rest, self.origin.ink].map(|rest| pack(unpack(rest).map(|c| c * factor / 16 + more)));
        Tone { color, origin : Origin { parts, rest, ink, letter : self.origin.letter } }
    }

    /// The color with a letter over it: `ink` is what it would be if the letter
    /// covered the pixel, and `is_set` whether the one of the DS does.
    pub fn below(self, letter : u32, is_set : bool, ink : Rgb) -> Tone {
        let (color, letter) = if is_set { (ink, letter | IS_SET) } else { (self.color, letter) };
        // There is only room for one letter
        let below = if self.origin.letter == 0 { self } else { self.color.into() };
        Tone { color, origin : Origin { rest : pack(below.rest()), letter, ink : pack(ink.map(|c| c * 16)), ..below.origin } }
    }

    /// The result is `color`, which was made from this one and `other`, each
    /// with its factor in 32nds.
    pub fn mixed(&self, factor : u32, other : &Tone, other_factor : u32, color : Rgb) -> Tone {
        if !self.origin.exists() && !other.origin.exists() {
            return color.into();
        }
        // There is only room for one letter
        let keeps = |tone : &Tone, factor : u32, than : u32| tone.origin.letter != 0 && factor > 0 && factor >= than;
        let limit = |tone : &Tone, factor : u32| if tone.origin.letter == 0 { 0 } else { factor };
        let first = keeps(self, factor, limit(other, other_factor));
        let second = !first && keeps(other, other_factor, 0);
        if self.origin.letter != 0 && !first {
            return Tone::from(self.color).mixed(factor, other, other_factor, color);
        }
        if other.origin.letter != 0 && !second {
            return self.mixed(factor, &other.color.into(), other_factor, color);
        }
        let mix = |a : Rgb, b : Rgb| pack(std::array::from_fn(|n| (a[n] * factor + b[n] * other_factor) / 32));
        let (letter, ink) = match (first, second) {
            (true, _) => (self.origin.letter, mix(unpack(self.origin.ink), other.color.map(|c| c * 16))),
            (_, true) => (other.origin.letter, mix(self.color.map(|c| c * 16), unpack(other.origin.ink))),
            _ => (0, 0),
        };
        let rest = mix(self.rest(), other.rest());
        let parts = |tone : &Tone, factor : u32| tone.origin.parts.map(|part| part.with(part.weight() * factor / 32));
        let parts = two_largest(parts(self, factor), parts(other, other_factor));
        Tone { color, origin : Origin { parts, rest, letter, ink } }
    }
}

/// The game mixes each picture with the last one again and again, so there can
/// be any number of parts. The smaller ones are given to the second largest;
/// `a` is newer and comes first if they are equal.
fn two_largest(a : [Part; 2], b : [Part; 2]) -> [Part; 2] {
    let a_first = a[0].weight() >= b[0].weight();
    let (first, [c, d], e) = if a_first { (a[0], [b[0], a[1]], b[1]) } else { (b[0], [a[0], b[1]], a[1]) };
    let second = if c.weight() >= d.weight() { c } else { d };
    [first, second.with(c.weight() + d.weight() + e.weight())]
}

/// Bytes in a line of a stored picture.
const ROW : usize = 512;
/// Banks A-D, the only ones where pictures can be stored.
const STORED : usize = 0x8_0000;

/// The large pictures and where they are used.
pub struct Origins {
    /// When each picture was drawn, counted from 1; 0 for never.
    drawn : [u32; PICTURES],
    count : u32,
    /// The picture of the scene that is shown now, if there is one.
    current : Option<u8>,
    /// For each pixel in video memory: what was stored there, and its origin.
    /// Empty before the first one.
    stored : Vec<(u16, Origin)>,
    /// A bit for each picture that is used in a row of video memory.
    used : [u8; STORED / ROW],
}

impl Default for Origins {
    fn default() -> Origins {
        Origins { drawn : [0; PICTURES], count : 0, current : None, stored : Vec::new(), used : [0; STORED / ROW] }
    }
}

impl Origins {
    /// The picture that a new scene is drawn into. One that nobody needs, or
    /// else the oldest.
    pub fn new_picture(&mut self) -> usize {
        let used = self.used.iter().fold(0, |all, used| all | used);
        // The window may still show the last two
        let free = |n : &usize| used >> n & 1 == 0 && (self.drawn[*n] == 0 || self.drawn[*n] + 1 < self.count);
        let oldest = |n : &usize| self.drawn[*n];
        let found = (0..PICTURES).filter(free).min_by_key(oldest);
        let picture = found.or((0..PICTURES).min_by_key(oldest)).unwrap();
        if found.is_none() {
            self.forget(|part| part.0 != 0 && part.picture() == picture);
            self.used.iter_mut().for_each(|used| *used &= !(1 << picture));
        }
        self.count += 1;
        self.drawn[picture] = self.count;
        self.current = Some(picture as u8);
        picture
    }

    fn forget(&mut self, gone : impl Fn(&Part) -> bool) {
        for (_, origin) in self.stored.iter_mut().filter(|(_, origin)| origin.parts.iter().any(&gone)) {
            *origin = Origin::default();
        }
    }

    /// There is no large picture of the new scene.
    pub fn none(&mut self) {
        self.current = None;
    }

    /// All pictures are gone.
    pub fn clear(&mut self) {
        self.drawn = [0; PICTURES];
        self.current = None;
        self.used.fill(0);
        self.forget(|_| true);
    }

    /// Where the scene has the color of this place.
    pub fn scene(&self, x : usize, y : usize) -> Origin {
        let part = self.current.map_or(Part(0), |picture| Part::new(picture, x, y, FULL));
        Origin { parts : [part, Part(0)], ..Origin::default() }
    }

    /// The shape in this slot is another one now.
    pub fn forget_letter(&mut self, slot : usize) {
        for (_, origin) in self.stored.iter_mut().filter(|(_, origin)| (origin.letter & !IS_SET) >> 8 == slot as u32 + 1) {
            *origin = Origin::default();
        }
    }

    /// The game stores a pixel in video memory.
    pub fn store(&mut self, at : usize, value : u16, origin : Origin) {
        if self.stored.is_empty() {
            if !origin.exists() {
                return;
            }
            self.stored = vec![(0, Origin::default()); STORED / 2];
        }
        self.stored[at / 2] = (value, origin);
        let used = &mut self.used[at / ROW];
        if at.is_multiple_of(ROW) {
            *used = 0;
        }
        for part in origin.parts.iter().filter(|part| part.0 != 0) {
            *used |= 1 << part.picture();
        }
    }

    /// The origin of a pixel in video memory. Empty if something else has been
    /// written there since it was stored.
    pub fn find(&self, at : usize, value : u16) -> Origin {
        self.stored.get(at / 2).filter(|(stored, _)| *stored == value).map_or(Origin::default(), |(_, origin)| *origin)
    }

    /// Whether `find` can have an answer at all.
    pub fn any_stored(&self) -> bool {
        !self.stored.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene(picture : u8) -> Tone {
        Tone { color : [40; 3], origin : Origin { parts : [Part::new(picture, 3, 4, FULL), Part(0)], ..Origin::default() } }
    }

    /// The sum stays right when a pixel gets darker and is mixed with a plain
    /// color.
    #[test]
    fn sums() {
        let dark = scene(1).changed(8, 10 * 16, [30; 3]);
        let mixed = dark.mixed(16, &Tone::from([20, 0, 8]), 8, [20, 15, 17]);
        assert_eq!((mixed.color, unpack(mixed.origin.rest)), ([20, 15, 17], [10 * 16, 5 * 16, 7 * 16]));
        assert_eq!(mixed.origin.parts, [Part::new(1, 3, 4, FULL / 4), Part(0)]);
        assert_eq!(Tone::from([1; 3]).mixed(16, &Tone::from([3; 3]), 16, [2; 3]), Tone::from([2; 3]));
        assert!(!scene(1).changed(0, WHITE, [63; 3]).origin.exists());
    }

    /// A letter goes through the same changes as what is below it, and stays
    /// when it is mixed with something else.
    #[test]
    fn letters() {
        let tone = |is_set : bool| Tone::from([10; 3]).below(0x123, is_set, [50, 40, 0]);
        assert_eq!([true, false].map(|is_set| tone(is_set).color), [[50, 40, 0], [10; 3]]);
        let dark = tone(true).changed(8, 0, [25, 20, 0]);
        assert_eq!((dark.origin.letter, dark.origin.letter_colors()), (0x123 | IS_SET, [[5; 3], [25, 20, 0]]));
        let plain = Tone::from([20; 3]);
        for mixed in [tone(false).mixed(16, &plain, 16, [15; 3]), plain.mixed(16, &tone(false), 16, [15; 3])] {
            assert_eq!((mixed.color, mixed.origin.letter, mixed.origin.letter_colors()), ([15; 3], 0x123, [[15; 3], [35, 30, 10]]));
        }
        // Of two letters the one that can be seen better stays
        let other = Tone::from([0; 3]).below(0x456, true, [60; 3]);
        assert_eq!(tone(true).mixed(8, &other, 24, [57; 3]).origin.letter, 0x456 | IS_SET);
        assert_eq!(tone(true).mixed(24, &other, 8, [52; 3]).origin.letter, 0x123 | IS_SET);
        // Over a scene both are known
        let over = scene(1).below(0x123, false, [63; 3]);
        assert_eq!((over.origin.parts, over.origin.letter), (scene(1).origin.parts, 0x123));
        let mut origins = Origins::default();
        origins.store(1024, 7, over.origin);
        assert_eq!(origins.find(1024, 7), over.origin);
        origins.forget_letter(1);
        assert_eq!(origins.find(1024, 7), over.origin);
        origins.forget_letter(0);
        assert!(!origins.find(1024, 7).exists());
        origins.store(1024, 7, tone(true).origin);
        origins.forget_letter(0);
        assert!(!origins.find(1024, 7).exists());
    }

    /// When every picture is mixed with the last one, the two newest are left,
    /// with nothing lost.
    #[test]
    fn mixed_again_and_again() {
        let last = (1..8).fold(scene(0), |old, n| scene(n).mixed(16, &old, 16, [0; 3]));
        assert_eq!(last.origin.parts, [7, 6].map(|n| Part::new(n, 3, 4, FULL / 2)));
    }

    /// A picture is not used again while video memory or the window needs it,
    /// and what the game overwrites has no origin any more.
    #[test]
    fn pictures_that_are_needed() {
        let mut origins = Origins::default();
        let kept = origins.new_picture();
        origins.store(1024, 7, origins.scene(5, 6));
        let mut last = [kept; 2];
        for _ in 0..50 {
            let picture = origins.new_picture();
            assert!(!last.contains(&picture) && picture != kept);
            last = [last[1], picture];
        }
        assert_eq!(origins.find(1024, 7).parts[0], Part::new(kept as u8, 5, 6, FULL));
        assert!(!origins.find(1024, 8).exists() && !origins.find(1026, 7).exists());
        origins.store(1024, 7, Origin::default());
        assert!((0..PICTURES).any(|_| origins.new_picture() == kept));
        // Without a free one the oldest is given away
        for row in 0..PICTURES {
            origins.new_picture();
            origins.store(row * ROW, 1, origins.scene(0, 0));
        }
        origins.new_picture();
        assert_eq!([origins.find(0, 1), origins.find(ROW, 1)].map(|origin| origin.exists()), [false, true]);
    }
}
