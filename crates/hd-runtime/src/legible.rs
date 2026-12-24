//! Makes things readable that only the screen of a DS shows well.

use crate::Memory;
use crate::vram::Area;

/// The overlay of the paper on the desk in the basement, in chapter 10.
const PAPER : u32 = 36;
/// The color of its number, which is nearly the white of the paper. It is
/// probably meant to be read by tilting the console.
const PALE_INK : u16 = 0x7BFF;
/// A brown that can be read, but is still the "weird ink" Kyle talks about.
const INK : u16 = 9 << 10 | 13 << 5 | 17;

/// Texture format with 32 colors and 8 steps of transparency.
const A3I5 : u32 = 1;

/// Darkens the number on the paper before a scene is drawn. The digits are a
/// texture of their own, whose 32 colors are all the pale one.
pub fn darken_number(mem : &mut Memory) {
    if !mem.overlays.contains_key(&PAPER) {
        return;
    }
    for polygon in mem.io.geometry.ready.polygons.iter().filter(|polygon| polygon.texture >> 26 & 7 == A3I5) {
        let colors = (0..32).map(|n| (polygon.palette as usize * 16 + n * 2) & 0x1_FFFF);
        if colors.clone().all(|at| mem.vram.read16(Area::TexturePalette, at) & 0x7FFF == PALE_INK) {
            colors.for_each(|at| mem.vram.write(Area::TexturePalette, at, INK.to_le_bytes()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Polygon;

    /// Two palettes in bank E: the number, and one with a single other color.
    /// Returns the first color of each after the change.
    fn colors(overlay : u32, format : u32) -> [u16; 2] {
        let mut mem = Memory::default();
        mem.write8(0x0400_0244, 0x80);
        (0..64).for_each(|n| mem.write16(0x0688_0000 + n * 2, PALE_INK));
        mem.write16(0x0688_007E, 0x7FFF);
        mem.write8(0x0400_0244, 0x83);
        mem.overlays.insert(overlay, 0..1);
        for palette in [0, 4] {
            mem.io.geometry.ready.polygons.push(Polygon { corners : Vec::new(), thin : false, attributes : 0, texture : format << 26, palette });
        }
        darken_number(&mut mem);
        [0, 64].map(|at| mem.vram.read16(Area::TexturePalette, at))
    }

    /// Only the number changes, and nothing outside of this puzzle.
    #[test]
    fn only_the_number_gets_darker() {
        assert_eq!(colors(PAPER, A3I5), [INK, PALE_INK]);
        assert_eq!(colors(PAPER + 1, A3I5), [PALE_INK; 2]);
        assert_eq!(colors(PAPER, 3), [PALE_INK; 2]);
    }
}
