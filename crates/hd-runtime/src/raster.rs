//! The second half of the 3D hardware: draws the polygons of a scene. Source:
//! GBATEK, "DS 3D Texture Attributes" and the chapters after it.
//!
//! Not there yet: fog, marked edges, smooth edges, toon colors, shadows and
//! pictures as background. The game is reported to use them by `check`.

use crate::geometry::{Corner, Geometry, Polygon, Scene};
use crate::io::Io;
use crate::video::{HEIGHT, WIDTH, rgb};
use crate::vram::{Area, Vram};

pub const DISP3DCNT : u32 = 0x0400_0060;
const ALPHA_TEST_REF : u32 = 0x0400_0340;
const CLEAR_COLOR : u32 = 0x0400_0350;
const CLEAR_DEPTH : u32 = 0x0400_0354;

/// Fully visible.
const SOLID : i64 = 31;

/// The registers that say how a whole scene is drawn. The hardware reads them
/// at the start of VBlank, together with the scene: the game then already
/// writes them for the next one. Source: melonDS, `GPU3D::VBlank` (GBATEK does
/// not say it).
#[derive(Clone, Copy, Default)]
pub struct Rules {
    pub control : u16,
    alpha_test : u16,
    clear_color : [u16; 2],
    clear_depth : u16,
}

impl Rules {
    pub fn new(io : &Io) -> Rules {
        Rules {
            control : io.get(DISP3DCNT),
            alpha_test : io.get(ALPHA_TEST_REF),
            clear_color : [CLEAR_COLOR, CLEAR_COLOR + 2].map(|addr| io.get(addr)),
            clear_depth : io.get(CLEAR_DEPTH),
        }
    }
}

/// A pixel of the finished picture: 6 bits for each color, 5 for alpha.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Pixel {
    pub color : [u32; 3],
    pub alpha : u32,
}

#[derive(Clone, Copy)]
pub struct Dot {
    pub color : [i64; 3],
    pub alpha : i64,
    pub depth : i64,
    /// Polygon ID of the last translucent polygon here.
    translucent : Option<u32>,
}

/// Tells about things the game switches on and this file does not have.
pub fn check(control : u16, geometry : &mut Geometry) {
    for (bit, what) in [(4, "kenar yumuşatma"), (5, "kenar çizgisi"), (7, "sis"), (14, "resimli arka plan")] {
        if control >> bit & 1 == 1 {
            geometry.note(what);
        }
    }
    for (mode, what) in [(2, "toon gölgelendirme"), (3, "gölge poligonu")] {
        if geometry.ready.polygons.iter().any(|polygon| polygon.attributes >> 4 & 3 == mode) {
            geometry.note(what);
        }
    }
}

/// What a pixel is before anything is drawn.
pub fn background(io : &Io) -> Dot {
    let depth = io.rules.clear_depth as i64 & 0x7FFF;
    let [color, alpha] = io.rules.clear_color;
    Dot {
        color : rgb(color).map(|value| value as i64),
        alpha : alpha as i64 & 0x1F,
        depth : depth * 0x200 + (depth + 1) / 0x8000 * 0x1FF,
        translucent : None,
    }
}

/// Only pixels with more alpha than this are drawn.
pub fn smallest_alpha(io : &Io) -> i64 {
    if io.rules.control >> 2 & 1 == 1 { io.rules.alpha_test as i64 & 0x1F } else { 0 }
}

/// The solid polygons and the translucent ones, in the order in which they
/// are drawn: whatever shines through comes after everything solid.
pub fn in_order(scene : &Scene) -> (Vec<&Polygon>, Vec<&Polygon>) {
    let shadow = |polygon : &&Polygon| polygon.attributes >> 4 & 3 == 3;
    let (mut translucent, solid) : (Vec<&Polygon>, Vec<&Polygon>) =
        scene.polygons.iter().filter(|polygon| !shadow(polygon)).partition(|polygon| is_translucent(polygon));
    if !scene.manual_order {
        translucent.sort_by_key(|polygon| {
            let lines = polygon.corners.iter().map(|corner| corner.y);
            (lines.clone().max(), lines.min())
        });
    }
    (solid, translucent)
}

/// `gpu` does the same with the graphics card.
pub fn draw(io : &Io, vram : &Vram, scene : &Scene) -> Vec<Pixel> {
    let control = io.rules.control;
    let mut target = Target {
        dots : vec![background(io); WIDTH * HEIGHT],
        vram,
        depth_is_w : scene.depth_is_w,
        textures : control & 1 == 1,
        blending : control >> 3 & 1 == 1,
        smallest_alpha : smallest_alpha(io),
    };
    let (solid, translucent) = in_order(scene);
    solid.into_iter().chain(translucent).for_each(|polygon| target.polygon(polygon));
    let pixel = |dot : Dot| Pixel { color : dot.color.map(|value| value as u32), alpha : dot.alpha as u32 };
    target.dots.into_iter().map(pixel).collect()
}

pub fn is_translucent(polygon : &Polygon) -> bool {
    (1..31).contains(&(polygon.attributes >> 16 & 0x1F)) || matches!(polygon.texture >> 26 & 7, 1 | 6)
}

fn edges(polygon : &Polygon) -> impl Iterator<Item = (&Corner, &Corner)> {
    let corners = &polygon.corners;
    (0..corners.len()).map(|n| (&corners[n], &corners[(n + 1) % corners.len()]))
}

/// The upper and the lower end of the line that is left of a polygon seen from
/// its edge.
pub fn thin_line(polygon : &Polygon) -> Option<(&Corner, &Corner)> {
    let key = |corner : &&Corner| (corner.y, corner.x);
    let ends = || (polygon.corners.iter().min_by_key(key).unwrap(), polygon.corners.iter().max_by_key(key).unwrap());
    polygon.thin.then(ends)
}

/// The edges of a wire-frame, each from its upper to its lower end.
pub fn frame_lines(polygon : &Polygon) -> impl Iterator<Item = (&Corner, &Corner)> {
    edges(polygon).map(|(a, b)| if (a.y, a.x) <= (b.y, b.x) { (a, b) } else { (b, a) })
}

/// While a polygon is drawn, the x of its corners has 6 more bits, which count
/// 64ths of a pixel. Without them the texture would start at a slightly wrong
/// place in every row, and straight lines in it would look like dots.
pub const PART_BITS : u32 = 6;

/// The whole numbers `a + (b - a) * at / length`, rounded down, for every
/// 64th `at`, but never beyond `a` and `b`.
struct Steps {
    value : i64,
    limits : (i64, i64),
    /// What is missing to the exact value, in parts of `length`.
    rest : i64,
    step : (i64, i64),
    length : i64,
}

impl Steps {
    fn new(a : i64, b : i64, at : i64, length : i64) -> Steps {
        let split = |sum : i64| (sum.div_euclid(length), sum.rem_euclid(length));
        let (value, rest) = split((b - a) * at);
        Steps { value : a + value, limits : (a.min(b), a.max(b)), rest, step : split((b - a) << PART_BITS), length }
    }

    fn next(&mut self) -> i64 {
        let value = self.value.clamp(self.limits.0, self.limits.1);
        self.value += self.step.0;
        self.rest += self.step.1;
        if self.rest >= self.length {
            self.rest -= self.length;
            self.value += 1;
        }
        value
    }
}

struct Target<'a> {
    dots : Vec<Dot>,
    vram : &'a Vram,
    depth_is_w : bool,
    textures : bool,
    blending : bool,
    /// Only pixels with more alpha than this are drawn.
    smallest_alpha : i64,
}

impl Target<'_> {
    /// Lines and columns belong to a polygon from its first edge up to, but
    /// without, its last one, so neighbours do not overlap.
    fn polygon(&mut self, polygon : &Polygon) {
        let corners = polygon.corners.iter().map(|corner| Corner { x : corner.x << PART_BITS, ..*corner }).collect();
        let polygon = &Polygon { corners, ..*polygon };
        if let Some((a, b)) = thin_line(polygon) {
            return self.line(polygon, a, b);
        }
        if polygon.attributes >> 16 & 0x1F == 0 {
            return frame_lines(polygon).for_each(|(a, b)| self.line(polygon, a, b));
        }
        // Edges from top to bottom
        let edges : Vec<_> = edges(polygon).filter(|(a, b)| a.y != b.y).map(|(a, b)| if a.y < b.y { (a, b) } else { (b, a) }).collect();
        let top = edges.iter().map(|(a, _)| a.y).min().unwrap().max(0);
        let bottom = edges.iter().map(|(_, b)| b.y).max().unwrap().min(HEIGHT as i64);
        for y in top..bottom {
            let crossed = edges.iter().filter(|(a, b)| (a.y..b.y).contains(&y));
            let mut points = crossed.map(|(a, b)| self.between(a, b, y - a.y, b.y - a.y));
            let Some(first) = points.next() else { continue };
            let (mut left, mut right) = (first, first);
            for point in points {
                if point.x < left.x {
                    left = point;
                } else if point.x >= right.x {
                    right = point;
                }
            }
            self.span(polygon, y, &left, &right, 0);
        }
    }

    /// A line of at least one pixel in every row, from the upper to the lower
    /// end.
    fn line(&mut self, polygon : &Polygon, a : &Corner, b : &Corner) {
        let height = b.y - a.y;
        if height == 0 {
            return self.span(polygon, a.y, a, b, 1);
        }
        for y in a.y.max(0)..b.y {
            let mut ends = [y, y + 1].map(|y| self.between(a, b, y - a.y, height));
            ends.sort_by_key(|end| end.x);
            self.span(polygon, y, &ends[0], &ends[1], 1);
        }
    }

    /// The point after `at` of `length` steps on the way from `a` to `b`.
    ///
    /// What is far away changes faster on the screen. Colors and texture
    /// positions follow that with the help of w; places and the z depth are
    /// already as they look.
    fn between(&self, a : &Corner, b : &Corner, at : i64, length : i64) -> Corner {
        let (part, whole) = (at * a.w, at * a.w + (length - at) * b.w);
        let mix = |a : i64, b : i64, part : i64, whole : i64| {
            if a == b { a } else { a + ((b - a) * part).div_euclid(whole) }
        };
        let depth = if self.depth_is_w { mix(a.depth, b.depth, part, whole) } else { mix(a.depth, b.depth, at, length) };
        Corner {
            x : mix(a.x, b.x, at, length),
            y : mix(a.y, b.y, at, length),
            exact : a.exact, // only for large pictures
            depth,
            w : mix(a.w, b.w, part, whole),
            values : std::array::from_fn(|n| mix(a.values[n], b.values[n], part, whole)),
        }
    }

    /// Draws the pixels of a row from `left` up to, but without, `right`; at
    /// least `least` of them.
    fn span(&mut self, polygon : &Polygon, y : i64, left : &Corner, right : &Corner, least : i64) {
        if !(0..HEIGHT as i64).contains(&y) {
            return;
        }
        let length = (right.x - left.x).max(1);
        let (start, end) = (left.x >> PART_BITS, right.x >> PART_BITS);
        let first = start.max(0);
        let columns = first..end.max(start + least).min(WIDTH as i64);
        // The first pixel begins a little before the edge
        let inside = |x : i64| (x << PART_BITS) - left.x;
        let at = |x : i64| y as usize * WIDTH + x as usize;
        if left.w != right.w {
            for x in columns {
                let point = self.between(left, right, inside(x).max(0), length);
                self.pixel(polygon, at(x), &point);
            }
            return;
        }
        // Everything at the same distance: the same results in even steps,
        // without a division for each pixel
        let steps = |a : i64, b : i64| Steps::new(a, b, inside(first), length);
        let mut depth = steps(left.depth, right.depth);
        let mut values : [Steps; 5] = std::array::from_fn(|n| steps(left.values[n], right.values[n]));
        for x in columns {
            let values = values.each_mut().map(Steps::next);
            self.pixel(polygon, at(x), &Corner { x, y, depth : depth.next(), values, ..*left });
        }
    }

    fn pixel(&mut self, polygon : &Polygon, at : usize, point : &Corner) {
        let old = self.dots[at];
        let visible = match polygon.attributes >> 14 & 1 {
            0 => point.depth < old.depth,
            _ => (point.depth - old.depth).abs() <= 0x200,
        };
        if !visible {
            return;
        }
        let (color, alpha) = self.color(polygon, point);
        if alpha <= self.smallest_alpha {
            return;
        }
        if alpha == SOLID {
            self.dots[at] = Dot { color, alpha, depth : point.depth, translucent : None };
            return;
        }
        // Polygons with the same ID shine through only once
        let id = Some(polygon.attributes >> 24 & 0x3F);
        if old.translucent == id {
            return;
        }
        let mixes = self.blending && old.alpha > 0;
        let mix = |n : usize| (color[n] * (alpha + 1) + old.color[n] * (31 - alpha)) / 32;
        self.dots[at] = Dot {
            color : if mixes { std::array::from_fn(mix) } else { color },
            alpha : if mixes { alpha.max(old.alpha) } else { alpha },
            depth : if polygon.attributes >> 11 & 1 == 1 { point.depth } else { old.depth },
            translucent : id,
        };
    }

    /// Puts the colors of the corners and of the texture together. GBATEK, "DS
    /// 3D Texture Blending"; its alpha has 6 bits there, here 5.
    fn color(&self, polygon : &Polygon, point : &Corner) -> ([i64; 3], i64) {
        let [red, green, blue, s, t] = point.values;
        let vertex = [red, green, blue];
        let alpha = match polygon.attributes as i64 >> 16 & 0x1F {
            0 => SOLID, // the lines of a wire-frame
            alpha => alpha,
        };
        if !self.textures || polygon.texture >> 26 & 7 == 0 {
            return (vertex, alpha);
        }
        let (texel, texel_alpha) = self.texel(polygon, s >> 4, t >> 4);
        let texel = rgb(texel).map(|value| value as i64);
        if polygon.attributes >> 4 & 3 == 1 {
            let mix = |n : usize| match texel_alpha {
                0 => vertex[n],
                SOLID => texel[n],
                part => (texel[n] * part + vertex[n] * (31 - part)) / 32,
            };
            return (std::array::from_fn(mix), alpha);
        }
        let color = std::array::from_fn(|n| ((texel[n] + 1) * (vertex[n] + 1) - 1) / 64);
        (color, ((texel_alpha + 1) * (alpha + 1) - 1) / 32)
    }

    /// Color and alpha at a position of the texture.
    fn texel(&self, polygon : &Polygon, s : i64, t : i64) -> (u16, i64) {
        let texture = polygon.texture;
        let size = |shift : u32| 8_i64 << (texture >> shift & 7);
        let (width, height) = (size(20), size(23));
        let place = |at : i64, size : i64, repeat : u32| {
            let inside = at & (size - 1);
            match (texture >> repeat & 1, texture >> (repeat + 2) & 1) {
                (0, _) => at.clamp(0, size - 1),
                (_, 1) if at & size != 0 => size - 1 - inside,
                _ => inside,
            }
        };
        let (s, t) = (place(s, width, 16) as usize, place(t, height, 17) as usize);
        let start = (texture as usize & 0xFFFF) * 8;
        let at = t * width as usize + s;
        let format = texture >> 26 & 7;
        let byte = |at : usize| self.vram.read::<1>(Area::Texture, (start + at) & 0x7_FFFF)[0] as usize;
        // Color 0 of a palette may be a hole
        let indexed = |index : usize, unit : usize| {
            let alpha = if index == 0 && texture >> 29 & 1 == 1 { 0 } else { SOLID };
            (self.palette(polygon.palette as usize * unit + index * 2), alpha)
        };
        match format {
            1 => {
                let alpha = byte(at) as i64 >> 5;
                (self.palette(polygon.palette as usize * 16 + (byte(at) & 0x1F) * 2), alpha * 4 + alpha / 2)
            }
            2 => indexed(byte(at / 4) >> (at % 4 * 2) & 3, 8),
            3 => indexed(byte(at / 2) >> (at % 2 * 4) & 0xF, 16),
            4 => indexed(byte(at), 16),
            5 => self.compressed(polygon, start, width as usize, s, t),
            6 => (self.palette(polygon.palette as usize * 16 + (byte(at) & 7) * 2), byte(at) as i64 >> 3),
            _ => {
                let color = self.vram.read16(Area::Texture, (start + at * 2) & 0x7_FFFF);
                (color, if color >> 15 == 1 { SOLID } else { 0 })
            }
        }
    }

    fn palette(&self, at : usize) -> u16 {
        self.vram.read16(Area::TexturePalette, at & 0x1_FFFF)
    }

    /// Blocks of 4x4 pixels with a few colors each; which ones is written in
    /// texture slot 1.
    fn compressed(&self, polygon : &Polygon, start : usize, width : usize, s : usize, t : usize) -> (u16, i64) {
        let block = (start + (t / 4 * (width / 4) + s / 4) * 4) & 0x7_FFFF;
        let row = self.vram.read::<1>(Area::Texture, block + t % 4)[0];
        let index = row as usize >> (s % 4 * 2) & 3;
        let info = 0x2_0000 + (block & 0x1_FFFF) / 2 + if block >= 0x4_0000 { 0x1_0000 } else { 0 };
        let info = self.vram.read16(Area::Texture, info) as usize;
        let color = |n : usize| self.palette(polygon.palette as usize * 16 + (info & 0x3FFF) * 4 + n * 2);
        // Weighted mean of the first two colors
        let mix = |first : u16, second : u16| {
            let part = |shift : u32| {
                let of = |n : usize| color(n) >> shift & 0x1F;
                ((of(0) * first + of(1) * second) / (first + second)) << shift
            };
            part(0) | part(5) | part(10)
        };
        match (info >> 14, index) {
            (0 | 1, 3) => (0, 0),
            (1, 2) => (mix(1, 1), SOLID),
            (3, 2) => (mix(5, 3), SOLID),
            (3, 3) => (mix(3, 5), SOLID),
            _ => (color(index), SOLID),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Memory;
    use crate::gpu;

    const RED : u32 = 0x001F;
    const WHITE : u32 = 0x7FFF;
    const SOLID_POLYGON : u32 = 31 << 16 | 0xC0;
    const POLYGON_ATTR : u32 = 0x0400_04A4;
    const COLOR : u32 = 0x0400_0480;
    const TEXTURE_PLACE : u32 = 0x0400_0488;
    const TEXTURE : u32 = 0x0400_04A8;
    const PALETTE : u32 = 0x0400_04AC;
    const BEGIN : u32 = 0x0400_0500;
    const VERTEX : u32 = 0x0400_048C;

    /// A camera that sees -1 to 1 in both directions, on an empty background.
    fn memory() -> Memory {
        let mut mem = Memory::default();
        mem.write32(CLEAR_DEPTH, 0x7FFF);
        mem.write16(DISP3DCNT, 9); // textures and blending
        mem
    }

    /// x, y and z in 16ths, and the place in the texture in pixels.
    fn vertex(mem : &mut Memory, [x, y, z] : [i32; 3], [s, t] : [i32; 2]) {
        let pair = |a : i32, b : i32| a as u16 as u32 | (b as u32) << 16;
        mem.write32(TEXTURE_PLACE, pair(s * 16, t * 16));
        mem.write32(VERTEX, pair(x * 256, y * 256));
        mem.write32(VERTEX, (z * 256) as u16 as u32);
    }

    /// A rectangle from the left bottom to the right top corner, which shows
    /// a texture of 8x8 pixels.
    fn rectangle(mem : &mut Memory, attributes : u32, color : u32, [left, bottom, right, top] : [i32; 4], z : i32) {
        mem.write32(POLYGON_ATTR, attributes);
        mem.write32(COLOR, color);
        mem.write32(BEGIN, 1);
        for (x, y, place) in [(left, top, [0, 0]), (left, bottom, [0, 8]), (right, bottom, [8, 8]), (right, top, [8, 0])] {
            vertex(mem, [x, y, z], place);
        }
    }

    fn picture(mem : &mut Memory) -> Vec<Pixel> {
        mem.write32(0x0400_0540, 0);
        mem.io.take_scene();
        same_with_gpu(mem);
        draw(&mem.io, &mem.vram, &mem.io.geometry.ready)
    }

    /// Every scene of these tests also has to look the same when the graphics
    /// card draws it. It needs a background.
    fn same_with_gpu(mem : &mut Memory) {
        let mut painter = gpu::tests::painter();
        let Some(painter) = painter.as_mut() else { return };
        mem.write32(CLEAR_COLOR, 31 << 16 | 0x2108);
        mem.io.take_scene(); // the same scene again
        let scene = &mem.io.geometry.ready;
        assert_eq!(gpu::missing(&mem.io, scene), None);
        let (left, right) = (draw(&mem.io, &mem.vram, scene), painter.draw(mem, scene, &mut Default::default()));
        for (at, (left, right)) in left.iter().zip(&right).enumerate() {
            assert_eq!(left, right, "x {} y {}", at % WIDTH, at / WIDTH);
        }
        mem.write32(CLEAR_COLOR, 0);
        mem.io.take_scene();
    }

    /// What the game writes after the start of VBlank is for the next scene.
    #[test]
    fn registers_belong_to_a_scene() {
        let mut mem = memory();
        rectangle(&mut mem, 31 << 16 | 0xC0, 0x1F, [-16, -16, 16, 16], 0);
        rectangle(&mut mem, 15 << 16 | 0xC0, 0x7C00, [-16, -16, 16, 16], -8);
        let mixed = picture(&mut mem);
        mem.write16(DISP3DCNT, 1); // no blending
        mem.write32(CLEAR_DEPTH, 0);
        let draw = |mem : &Memory| super::draw(&mem.io, &mem.vram, &mem.io.geometry.ready);
        assert!(draw(&mem) == mixed);
        mem.io.take_scene();
        assert!(draw(&mem) != mixed);
    }

    fn at(picture : &[Pixel], x : usize, y : usize) -> ([u32; 3], u32) {
        let pixel = picture[y * WIDTH + x];
        (pixel.color, pixel.alpha)
    }

    /// Steps give what a division gives, for rising and falling values, and
    /// begin at the first value when the first pixel is before the edge.
    #[test]
    fn steps_are_exact() {
        for (a, b, length) in [(0, 100, 450), (100, -33, 577), (5, 5, 192), (-1, 1, 1 << 14), (0xFFFFFF, 0, 16321)] {
            for start in [-63, 0, 130] {
                let mut steps = Steps::new(a, b, start, length);
                let exact = |at : i64| a + ((b - a) * at.max(0)).div_euclid(length);
                assert!((start..length).step_by(64).all(|at| steps.next() == exact(at)));
            }
        }
    }

    /// Upright stripes in a texture stay straight next to a slanted edge.
    #[test]
    fn slanted_edges() {
        let mut mem = memory();
        mem.write32(0x0400_0240, 0x0000_0080);
        // 8x8 pixels: the left half is red, the right half white
        (0..8).for_each(|line| mem.write32(0x0680_0000 + line * 4, 0x2222_1111));
        mem.write8(0x0400_0240, 0x83);
        mem.write8(0x0400_0244, 0x80);
        mem.write16(0x0688_0002, RED as u16);
        mem.write16(0x0688_0004, WHITE as u16);
        mem.write8(0x0400_0244, 0x83);
        mem.write32(TEXTURE, 3 << 26 | 1 << 16);
        mem.write32(PALETTE, 0);
        mem.write32(POLYGON_ATTR, SOLID_POLYGON);
        mem.write32(COLOR, WHITE);
        mem.write32(BEGIN, 1);
        // The left edge leans by 7 pixels in 12 rows. The texture is magnified
        // 4 times and moved by half a pixel, so that no pixel is on a border
        for (x, y, column) in [(-16_i32, 16_i32, 0), (-2, -16, 112), (16, -16, 256), (16, 16, 256)] {
            mem.write32(TEXTURE_PLACE, column * 4 + 2);
            let pair = (x * 256) as u16 as u32 | ((y * 256) as u32) << 16;
            mem.write32(VERTEX, pair);
            mem.write32(VERTEX, 0);
        }
        let seen = picture(&mut mem);
        // The first pixel of a row has the color of the edge
        for (y, row) in seen.chunks(WIDTH).enumerate() {
            let first = row.iter().position(|pixel| pixel.alpha > 0).unwrap();
            assert!((first + 1..WIDTH).all(|x| (row[x].color[1] == 0) == (x / 16 % 2 == 0)), "row {y}");
        }
    }

    /// The edges are where the viewport puts them, y counts from the bottom
    /// for the game, and neighbours share no pixels.
    #[test]
    fn places_and_sides() {
        let mut mem = memory();
        rectangle(&mut mem, SOLID_POLYGON, RED, [-8, 0, 0, 8], 0);
        rectangle(&mut mem, SOLID_POLYGON, WHITE, [0, 0, 8, 8], 0);
        let seen = picture(&mut mem);
        assert_eq!([at(&seen, 63, 48).1, at(&seen, 64, 47).1, at(&seen, 64, 96).1, at(&seen, 192, 60).1], [0; 4]);
        assert_eq!([at(&seen, 64, 48), at(&seen, 127, 95)], [([63, 0, 0], 31); 2]);
        assert_eq!([at(&seen, 128, 48), at(&seen, 191, 95)], [([63; 3], 31); 2]);

        // Only the back: these corners go around anti-clockwise
        rectangle(&mut mem, SOLID_POLYGON & !0x80, RED, [-8, 0, 0, 8], 0);
        assert_eq!(at(&picture(&mut mem), 100, 60).1, 0);
        rectangle(&mut mem, SOLID_POLYGON & !0x40, RED, [-8, 0, 0, 8], 0);
        assert_eq!(at(&picture(&mut mem), 100, 60).1, 31);
        // What reaches beyond the view is cut off
        rectangle(&mut mem, SOLID_POLYGON, RED, [-90, -90, 90, 90], 0);
        assert!(picture(&mut mem).iter().all(|pixel| pixel.alpha == 31));
    }

    /// What is closer wins in any order; translucent polygons mix with what
    /// is behind them, once for each ID.
    #[test]
    fn depth_and_translucency() {
        let mut mem = memory();
        let all = [-16, -16, 16, 16];
        rectangle(&mut mem, 15 << 16 | 0xC0, WHITE, all, -8);
        rectangle(&mut mem, 15 << 16 | 0xC0, WHITE, all, -9);
        rectangle(&mut mem, SOLID_POLYGON, RED, all, 0);
        rectangle(&mut mem, SOLID_POLYGON, WHITE, all, 4);
        assert_eq!(at(&picture(&mut mem), 9, 9), ([63, 31, 31], 31));
        // Nothing to mix with
        rectangle(&mut mem, 15 << 16 | 0xC0, RED, all, 0);
        assert_eq!(at(&picture(&mut mem), 9, 9), ([63, 0, 0], 15));
    }

    /// Every pixel of a 16-color texture lands where it belongs, holes stay
    /// empty, and the color of the corners changes it.
    #[test]
    fn textures() {
        let mut mem = memory();
        mem.write32(0x0400_0240, 0x0000_0080);
        // Line 2 of the texture: colors 1, 0, 2 and so on
        mem.write32(0x0680_0008, 0x0000_0201);
        mem.write8(0x0400_0240, 0x83);
        mem.write8(0x0400_0244, 0x80); // bank E
        mem.write32(0x0688_0010, 0x001F_7FFF);
        mem.write16(0x0688_0012, 0x001F); // color 1 of palette 1
        mem.write16(0x0688_0014, 0x7FFF);
        mem.write8(0x0400_0244, 0x83);
        mem.write32(TEXTURE, 3 << 26 | 1 << 29);
        mem.write32(PALETTE, 1);
        rectangle(&mut mem, SOLID_POLYGON, WHITE, [-16, -16, 16, 16], 0);
        let seen = picture(&mut mem);
        // 32 pixels wide and 24 high on the screen
        assert_eq!([at(&seen, 0, 48), at(&seen, 31, 71)], [([63, 0, 0], 31); 2]);
        assert_eq!([at(&seen, 32, 48).1, at(&seen, 0, 47).1, at(&seen, 0, 72).1], [0; 3]);
        assert_eq!([at(&seen, 64, 48), at(&seen, 95, 71)], [([63; 3], 31); 2]);
        rectangle(&mut mem, SOLID_POLYGON, RED, [-16, -16, 16, 16], 0);
        assert_eq!(at(&picture(&mut mem), 64, 48), ([63, 0, 0], 31));
    }

    /// With a camera, the far half of a floor takes less room on the screen
    /// than the near half, and the texture follows.
    #[test]
    fn perspective() {
        let mut mem = memory();
        mem.write32(0x0400_0440, 0);
        // w = -z; z from 1 to 3 lies inside of the view
        for value in [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, -2.0, -1.0, 0.0, 0.0, -3.0, 0.0] {
            mem.write32(0x0400_0458, (value * 4096.0) as i32 as u32);
        }
        mem.write32(0x0400_0440, 1);
        mem.write32(POLYGON_ATTR, SOLID_POLYGON);
        mem.write32(BEGIN, 1);
        // One unit below the camera, from 1 to 3 units away; red to white
        for (color, corner) in [(RED, [-16, -16, -48]), (WHITE, [-16, -16, -16]), (WHITE, [16, -16, -16]), (RED, [16, -16, -48])] {
            mem.write32(COLOR, color);
            vertex(&mut mem, corner, [0, 0]);
        }
        let seen = picture(&mut mem);
        // At distance 1, 2 and 3 it is 1, 1/2 and 1/3 of the screen below the
        // middle: lines 192, 144 and 128
        assert_eq!([at(&seen, 128, 127).1, at(&seen, 128, 128).1, at(&seen, 128, 191).1], [0, 31, 31]);
        assert_eq!([at(&seen, 84, 128).1, at(&seen, 86, 128).1, at(&seen, 171, 128).1], [0, 31, 0]);
        let green = at(&seen, 128, 144).0[1];
        assert!((31..=32).contains(&green), "{green}");
    }
}
