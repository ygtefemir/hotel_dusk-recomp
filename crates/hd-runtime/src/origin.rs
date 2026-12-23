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
}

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
        self.parts[0].0 != 0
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
        let rest = pack(unpack(self.origin.rest).map(|c| c * factor / 16 + more));
        Tone { color, origin : Origin { parts, rest } }
    }

    /// The result is `color`, which was made from this one and `other`, each
    /// with its factor in 32nds.
    pub fn mixed(&self, factor : u32, other : &Tone, other_factor : u32, color : Rgb) -> Tone {
        if !self.origin.exists() && !other.origin.exists() {
            return color.into();
        }
        let (a, b) = (self.rest(), other.rest());
        let rest = pack(std::array::from_fn(|n| (a[n] * factor + b[n] * other_factor) / 32));
        let parts = |tone : &Tone, factor : u32| tone.origin.parts.map(|part| part.with(part.weight() * factor / 32));
        let parts = two_largest(parts(self, factor), parts(other, other_factor));
        Tone { color, origin : Origin { parts, rest } }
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
        Origin { parts : [part, Part(0)], rest : 0 }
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
        Tone { color : [40; 3], origin : Origin { parts : [Part::new(picture, 3, 4, FULL), Part(0)], rest : 0 } }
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
