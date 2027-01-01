//! The two 2D engines, drawn line by line. Source: GBATEK, "DS Video" and the
//! "LCD" chapters of the GBA for what both have in common.

use crate::{Memory, arm7, legible};
use crate::artist::{self, Artist, Registers, Studio};
use crate::io::DISPCAPCNT;
use crate::letters::{self, SIZE, Shape};
use crate::origin::{Origin, Origins, Tone};
use crate::raster::{self, Pixel};
use crate::vram::{Area, Vram};
use std::ops::Range;

pub const WIDTH : usize = 256;
pub const HEIGHT : usize = 192;

/// So many times as fast as the console the game runs at most, while the player
/// wants it. Then only one of so many pictures is drawn.
pub const FAST : u32 = 3;

/// Where the player touches the lower screen, in pixels.
pub type Pen = Option<(u8, u8)>;

/// What the player does.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Input {
    pub pen : Pen,
    /// Something presses on the window, also beside the touch screen.
    pub touched : bool,
    /// A bit for each pressed button: in the order of KEYINPUT (GBATEK, "GBA
    /// Keypad Input"), then X and Y.
    pub buttons : u16,
    pub lid_closed : bool,
    /// Into the microphone.
    pub blowing : bool,
    /// The game shall run faster than the console.
    pub fast : bool,
    /// The game is slower than the console: the next picture need not be drawn.
    pub late : bool,
}

/// A pixel of a finished screen. `color` alone is the picture of the DS, unless
/// there is a letter: then it is without that. With `origin` it can be made
/// again from the large pictures and the shapes of the letters.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Shown {
    /// 0x00RRGGBB
    pub color : u32,
    pub origin : Origin,
}

/// Upper and lower screen.
pub type Screens = [Vec<Shown>; 2];

/// Gets every finished picture.
pub type Output = Box<dyn FnMut(&Screens) + Send>;

/// Says what the player does, once for each picture. It returns when the game
/// may go on.
pub type Player = Box<dyn FnMut() -> Input + Send>;

/// The part of the display that the game waits for. The rest is in artist.rs.
#[derive(Default)]
pub struct Video {
    /// Nothing is drawn without it.
    pub player : Option<Player>,
    pub input : Input,
    pub studio : Studio,
    /// DISPCAPCNT while the picture is being captured.
    pub capture : Option<u32>,
    /// Nobody will see this picture.
    pub skipped : bool,
    /// Pictures since the last one that was drawn.
    since_drawn : u32,
}

impl Video {
    pub fn set_output(&mut self, output : Output, player : Player) {
        self.studio.artist().output = Some(output);
        self.player = Some(player);
    }

    pub fn set_scene_started(&mut self, tell : Box<dyn FnMut() + Send>) {
        self.studio.artist().scene_started = Some(tell);
    }
}

const BASE : u32 = 0x0400_0000;
/// Distance between the registers of the two engines.
pub const ENGINE_B : u32 = 0x1000;
// Registers of an engine, by offset
const DISPCNT : u32 = 0x00;
const BG_CONTROL : u32 = 0x08; // 2 bytes for each background
const BG_SCROLL : u32 = 0x10; // 4 bytes
const BG_MATRIX : u32 = 0x00; // 16 bytes, so the first is that of background 2
const WIN_H : u32 = 0x40; // 2 bytes for each window
const WIN_V : u32 = 0x44;
const WININ : u32 = 0x48;
const WINOUT : u32 = 0x4A;
const MOSAIC : u32 = 0x4C;
const BLDCNT : u32 = 0x50;
const BLDALPHA : u32 = 0x52;
const BLDY : u32 = 0x54;
const MASTER_BRIGHT : u32 = 0x6C;

/// The 3D engine begins to draw here, a bit before the next picture. GBATEK,
/// "DS 3D Status".
const SCENE_START : usize = 214;

/// A new line begins. Shows the picture after the last one.
pub fn line_started(mem : &mut Memory, line : usize) {
    if line == 0 {
        let control = (mem.io.get(DISPCAPCNT + 2) as u32) << 16 | mem.io.get(DISPCAPCNT) as u32;
        mem.video.capture = Some(control).filter(|control| control >> 31 == 1);
        mem.io.reload_references();
    } else if line == HEIGHT && mem.video.capture.is_some() {
        mem.io.capture_done();
    }
    if mem.video.player.is_none() {
        return;
    }
    if line < HEIGHT {
        let video = &mut mem.video;
        if line == 0 {
            let Input { fast, late, .. } = video.input;
            video.skipped = fast && video.since_drawn + 1 < FAST || late && video.since_drawn == 0;
            video.since_drawn = if video.skipped { video.since_drawn + 1 } else { 0 };
            artist::begin_picture(mem);
        }
        artist::note_line(mem, line);
        mem.io.advance_references();
    } else if line == HEIGHT {
        artist::finish_picture(mem);
        mem.video.capture = None;
        let input = mem.video.player.as_mut().map(|player| player()).unwrap_or_default();
        mem.video.input = mem.tap.note(input, mem.io.frame);
        mem.io.show_buttons(mem.video.input.buttons);
        arm7::show_buttons(mem);
    } else if line == SCENE_START {
        raster::check(mem.io.rules.control, &mut mem.io.geometry);
        legible::darken_number(mem);
        artist::start_scene(mem);
    }
}

/// Whether each picture is mixed with all the ones before it: half of the new
/// one, and half of the bank that it goes to and that is on the screen, by the
/// upper half of DISPCNT. The game does so where the player walks. The camera
/// moves by half a pixel to and fro, so on the DS that makes edges smooth. The
/// graphics card smooths them itself, and `camera` stands still for it; then all
/// that is left would be a trail behind everything that moves.
fn mixes_scenes(control : u32, shown : u16) -> bool {
    let bits = |shift : u32, mask : u32| control >> shift & mask;
    let is_same_bank = shown & 3 == 2 && shown as u32 >> 2 & 3 == bits(16, 3) && bits(18, 3) == bits(26, 3);
    bits(29, 3) >= 2 && bits(25, 1) == 0 && is_same_bank && (bits(0, 0x1F), bits(8, 0x1F)) == (8, 8)
}

/// Whether both engines make their picture brighter or darker by the same
/// amount. The game shows one page live and the other from the picture stored
/// a frame before, and swaps them all the time. In a fade the stored one would
/// be darkened twice, so that both pages flicker. The DS probably does that
/// too: in GBATEK, "DS Video Display System Block Diagram", the capture comes
/// after the effects, and in its other fades the game counts on that: there
/// only engine A gets darker. Here a picture is stored without the fade if
/// engine B would repeat it.
pub fn fades_twice(registers : &Registers) -> bool {
    let [a, b] = [0, ENGINE_B].map(|engine| {
        let kind = registers.get(BASE + engine + BLDCNT) >> 6 & 3;
        (kind, registers.get(BASE + engine + BLDY) & 0x1F)
    });
    a == b && a.0 >= 2 && a.1 > 0
}

/// Where a line of a captured picture goes in `Plain`. None if it is not a part
/// of it.
pub fn capture_place(control : u32, line : usize) -> Option<Range<usize>> {
    let bits = |shift : u32| (control >> shift & 3) as usize;
    let (width, height) = [(128, 128), (256, 64), (256, 128), (256, 192)][bits(20)];
    let start = bits(16) * 0x2_0000 + ((bits(18) * 0x8000 + line * width * 2) & 0x1_FFFF);
    (line < height).then_some(start..start + width * 2)
}

/// Stores a line of the picture in a bank of video memory. GBATEK, "DS Video
/// Capture and Main Memory Display Mode".
pub fn capture_line(artist : &mut Artist, control : u32, line : usize, picture : &[Tone; WIDTH]) {
    let bits = |shift : u32, mask : u32| (control >> shift & mask) as usize;
    let Some(target) = capture_place(control, line) else { return };
    let width = target.len() / 2;
    let bank_shown = artist.registers.get(BASE + DISPCNT + 2) as usize >> 2 & 3;
    let source = bank_shown * 0x2_0000 + ((bits(26, 3) * 0x8000 + line * width * 2) & 0x1_FFFF);
    let factors = (control & 0x1F, control >> 8 & 0x1F);
    if bits(29, 3) != 0 && bits(25, 1) == 1 {
        artist.note("ana bellekten resim yakalama");
    }
    let shown_bank = artist.registers.get(BASE + DISPCNT + 2);
    let kind = if artist.has_painter() && mixes_scenes(control, shown_bank) { 0 } else { bits(29, 3) };
    for (x, shown) in picture.iter().enumerate().take(width) {
        // The color, and whether the pixel is visible
        let first = || match (bits(24, 1), artist.scene.get(line * WIDTH + x)) {
            (0, _) => (*shown, true),
            (_, Some(pixel)) => {
                let origin = if pixel.alpha == 31 { artist.origins.scene(x, line) } else { Origin::default() };
                (Tone { color : pixel.color, origin }, pixel.alpha > 0)
            }
            _ => (Tone::default(), false),
        };
        let second = || {
            let at = source + x * 2;
            let value = artist.vram.read16(Area::Plain, at);
            (Tone { color : rgb(value), origin : artist.origins.find(at, value) }, value & OPAQUE != 0)
        };
        let (tone, visible) = match kind {
            0 => first(),
            1 => second(),
            _ => {
                let ((a, a_visible), (b, b_visible)) = (first(), second());
                let (part_a, part_b) = (factors.0.min(16) * a_visible as u32, factors.1.min(16) * b_visible as u32);
                let color = std::array::from_fn(|n| (((a.color[n] >> 1) * part_a + (b.color[n] >> 1) * part_b) / 16).min(31) * 2);
                (a.mixed(part_a * 2, &b, part_b * 2, color), part_a > 0 || part_b > 0)
            }
        };
        // 5 bits for each
        let [red, green, blue] = tone.color.map(|c| c >> 1);
        let value = (red | green << 5 | blue << 10 | (visible as u32) << 15) as u16;
        let at = target.start + x * 2;
        artist.vram.write(Area::Plain, at, value.to_le_bytes());
        artist.origins.store(at, value, tone.origin);
    }
}

/// Colors have 5 bits for red, green and blue, from the lowest bit on. In a
/// layer this bit means that there is something to see.
const OPAQUE : u16 = 0x8000;
type Layer = [u16; WIDTH];

/// The upper-most object at a pixel.
#[derive(Clone, Copy)]
struct Object {
    color : u16,
    /// Where it is in video memory, if it can be a stored picture.
    stored : Option<u32>,
    priority : u8,
    /// Blended with what is below, whatever BLDCNT says.
    translucent : bool,
    /// Own blending factor, 1-16; 0 to use the common one.
    alpha : u8,
}

/// An object that is shown as a smooth letter.
#[derive(Clone, Copy)]
pub struct Letter {
    slot : u32,
    color : u16,
    /// First and last column and row with a pixel. Letters are close to each
    /// other, so only this part of an object belongs to its own.
    columns : (usize, usize),
    rows : (usize, usize),
}

impl Letter {
    pub fn new(slot : usize, shape : &Shape, color : u16) -> Letter {
        let columns = shape.iter().fold(0, |all, row| all | row);
        let has_pixel = |row : &usize| shape[*row] != 0;
        Letter {
            slot : slot as u32,
            color,
            columns : (columns.trailing_zeros() as usize, 15 - columns.leading_zeros() as usize),
            rows : ((0..SIZE).find(has_pixel).unwrap_or(0), (0..SIZE).rfind(has_pixel).unwrap_or(0)),
        }
    }

    /// `Origin::letter` for this place in the object.
    fn at(&self, x : usize, y : usize) -> Option<u32> {
        let inside = |(first, last) : (usize, usize), at : usize| (first..=last).contains(&at);
        (inside(self.columns, x) && inside(self.rows, y)).then_some((self.slot + 1) << 8 | (y << 4 | x) as u32)
    }
}

/// A smooth letter at a pixel.
#[derive(Clone, Copy)]
struct Ink {
    /// As in `Origin`.
    letter : u32,
    /// Whether the letter of the DS has this pixel.
    is_set : bool,
    object : Object,
}

/// Bits of layers in BLDCNT and the window registers. 0-3 are backgrounds.
const OBJECTS : usize = 4;
const BACKDROP : usize = 5;
const EFFECTS : usize = 5;

pub struct Engine<'a> {
    registers : &'a Registers,
    vram : &'a Vram,
    /// Colors of backgrounds, then of objects, 512 bytes each.
    palette : &'a [u8],
    oam : &'a [u8],
    /// The picture of the 3D engine.
    scene : &'a [Pixel],
    origins : &'a Origins,
    /// By the number of the object. Empty without smooth letters.
    letters : &'a [Option<Letter>],
    b : bool,
    line : usize,
    control : u32,
}

pub(crate) fn view(artist : &Artist, engine : usize, line : usize) -> Engine<'_> {
    let mut view = Engine {
        registers : &artist.registers,
        vram : &artist.vram,
        palette : &artist.palette[engine * 0x400..][..0x400],
        oam : &artist.oam[engine * 0x400..][..0x400],
        scene : &artist.scene,
        origins : &artist.origins,
        letters : &artist.letters[engine],
        b : engine == 1,
        line,
        control : 0,
    };
    view.control = view.register32(DISPCNT);
    view
}

/// Red, green and blue with 6 bits, the depth of the screens.
pub type Rgb = [u32; 3];

/// GBATEK gives this formula for the 3D engine (COLOR command in "DS 3D
/// Polygon Attributes"); we use it for 2D as well, so that white is the brightest
/// value of the screen.
pub fn rgb(color : u16) -> Rgb {
    [0, 5, 10].map(|shift| {
        let c = color as u32 >> shift & 0x1F;
        c * 2 + c.div_ceil(32)
    })
}

/// The registers BLDCNT, BLDALPHA and BLDY.
struct Effects {
    control : u16,
    factors : u32,
    brightness : u32,
}

impl Effects {
    /// Whether there is anything to do except for translucent pixels.
    fn any(&self) -> bool {
        match self.control >> 6 & 3 {
            0 => false,
            1 => self.control & 0x3F != 0,
            _ => self.brightness != 0 && self.control & 0x3F != 0,
        }
    }

    /// `below` is None if nothing there can be blended with. A translucent
    /// pixel is always blended, with its own factors if it has some (in 32nds).
    fn apply(&self, upper : usize, tone : Tone, below : Option<Tone>, translucent : bool, own : Option<(u32, u32)>) -> Tone {
        let selected = self.control >> upper & 1 == 1;
        let kind = self.control >> 6 & 3;
        if let Some(below) = below && (translucent || selected && kind == 1) {
            let common = ((self.factors & 0x1F).min(16) * 2, (self.factors >> 8 & 0x1F).min(16) * 2);
            let (first, second) = own.unwrap_or(common);
            let color = std::array::from_fn(|n| ((tone.color[n] * first + below.color[n] * second) / 32).min(63));
            return tone.mixed(first, &below, second, color);
        }
        match kind {
            2 if selected => brighter(tone, self.brightness),
            3 if selected => darker(tone, self.brightness),
            _ => tone,
        }
    }
}

/// `factor` 16 makes everything white, or black.
fn brighter(tone : Tone, factor : u32) -> Tone {
    tone.changed(16 - factor, 63 * factor, tone.color.map(|c| c + (63 - c) * factor / 16))
}

fn darker(tone : Tone, factor : u32) -> Tone {
    tone.changed(16 - factor, 0, tone.color.map(|c| c - c * factor / 16))
}

/// A line of everything that `Engine::compose` puts together.
struct Layers {
    /// Number, priority and colors; the upper-most first.
    backgrounds : Vec<(usize, u16, Layer)>,
    objects : Objects,
    windows : [u8; WIDTH],
    backdrop : u16,
    /// The line of the 3D engine, and how far it is scrolled.
    scene : Option<[Pixel; WIDTH]>,
    scroll : usize,
    /// For backgrounds 2 and 3.
    stored : [Option<StoredLine>; 2],
    effects : Effects,
}

/// The two upper-most layers at each pixel of a line and their colors.
struct Tops {
    layers : [[u8; WIDTH]; 2],
    colors : [Layer; 2],
}

/// A line of objects.
struct Objects {
    /// The upper-most at each pixel, without letters.
    upper : [Option<Object>; WIDTH],
    /// Empty if the picture has none.
    letters : Vec<Option<Ink>>,
    /// Whether there is any in `upper` with this priority.
    priorities : [bool; 4],
    /// Whether any of them is blended.
    translucent : bool,
    /// Where the object window is.
    window : [bool; WIDTH],
}

/// A line of video memory that a background shows.
#[derive(Clone, Copy)]
struct StoredLine {
    start : usize,
    /// The first visible pixel.
    left : usize,
    width : usize,
}

fn shown(tone : &Tone) -> Shown {
    let color = if tone.origin.letter == 0 { tone.color } else { tone.origin.letter_colors()[0] };
    let [red, green, blue] = color.map(|c| c << 2 | c >> 4);
    Shown { color : red << 16 | green << 8 | blue, origin : tone.origin }
}

impl Layers {
    /// Goes through the layers from the lowest to the upper-most. Without
    /// branches, so that the processor can do many pixels at once.
    fn tops(&self) -> Tops {
        let mut tops = Tops { layers : [[BACKDROP as u8; WIDTH]; 2], colors : [[self.backdrop; WIDTH]; 2] };
        let mut put = |number : usize, colors : &Layer| {
            let Tops { layers : [upper, lower], colors : [upper_colors, lower_colors] } = &mut tops;
            for x in 0..WIDTH {
                let is_there = colors[x] & OPAQUE != 0 && self.windows[x] >> number & 1 == 1;
                (lower[x], lower_colors[x]) = if is_there { (upper[x], upper_colors[x]) } else { (lower[x], lower_colors[x]) };
                (upper[x], upper_colors[x]) = if is_there { (number as u8, colors[x]) } else { (upper[x], upper_colors[x]) };
            }
        };
        for priority in (0..4).rev() {
            for (bg, _, layer) in self.backgrounds.iter().rev().filter(|(_, own, _)| *own == priority) {
                put(*bg, layer);
            }
            // An object lies on top of the backgrounds with its priority
            if self.objects.priorities[priority as usize] {
                put(OBJECTS, &self.objects.upper.map(|object| object.filter(|object| object.priority as u16 == priority).map_or(0, |object| object.color)));
            }
        }
        tops
    }

    /// The two upper-most layers at `x` if this object were there.
    fn with_object(&self, x : usize, object : Object) -> [(usize, u16); 2] {
        let visible = |layer : usize| self.windows[x] >> layer & 1 == 1;
        let backgrounds = |above : bool| {
            let there = move |(bg, priority, layer) : &&(usize, u16, Layer)| {
                (*priority < object.priority as u16) == above && layer[x] & OPAQUE != 0 && visible(*bg)
            };
            self.backgrounds.iter().filter(there).map(|(bg, _, layer)| (*bg, layer[x]))
        };
        let own = visible(OBJECTS).then_some((OBJECTS, object.color));
        let mut all = backgrounds(true).chain(own).chain(backgrounds(false));
        std::array::from_fn(|_| all.next().unwrap_or((BACKDROP, self.backdrop)))
    }
}

impl Engine<'_> {
    fn register(&self, offset : u32) -> u16 {
        self.registers.get(BASE + offset + if self.b { ENGINE_B } else { 0 })
    }

    fn register32(&self, offset : u32) -> u32 {
        (self.register(offset + 2) as u32) << 16 | self.register(offset) as u32
    }

    fn standard_color(&self, index : usize) -> u16 {
        u16::from_le_bytes([self.palette[index * 2], self.palette[index * 2 + 1]]) | OPAQUE
    }

    fn area(&self, a : Area, b : Area) -> Area {
        if self.b { b } else { a }
    }

    /// Mosaic size in pixels: horizontal, vertical.
    fn mosaic(&self, on : bool, shift : u32) -> (usize, usize) {
        let value = if on { self.register(MOSAIC) as usize >> shift } else { 0 };
        ((value & 0xF) + 1, (value >> 4 & 0xF) + 1)
    }

    /// What the screen shows of the line that `compose` made: something else,
    /// depending on the display mode, and brighter or darker.
    pub fn show(&self, picture : &[Tone; WIDTH], screen : &mut [Shown]) {
        let bright = self.register(MASTER_BRIGHT);
        let factor = (bright & 0x1F).min(16) as u32;
        let kind = if factor == 0 { 0 } else { bright >> 14 };
        if self.control >> 16 & 3 == 1 && self.control >> 7 & 1 == 0 && kind != 1 && kind != 2 {
            // Most lines are shown as they are
            screen.iter_mut().zip(picture).for_each(|(end, tone)| *end = shown(tone));
            return;
        }
        let end = |tone : Tone| {
            shown(&match kind {
                1 => brighter(tone, factor),
                2 => darker(tone, factor),
                _ => tone,
            })
        };
        match self.control >> 16 & 3 {
            _ if self.control >> 7 & 1 == 1 => screen.fill(end([63; 3].into())),
            0 => screen.fill(end([63; 3].into())),
            2 if !self.b => (0..).zip(screen).for_each(|(x, shown)| *shown = end(self.bank_pixel(x))),
            // TODO: a picture sent from main memory by DMA
            3 if !self.b => screen.fill(end(Tone::default())),
            _ => screen.iter_mut().zip(picture).for_each(|(shown, tone)| *shown = end(*tone)),
        }
    }

    /// Whether background 0 is the picture of the 3D engine.
    fn has_scene(&self) -> bool {
        self.control >> 3 & 1 == 1 && !self.b
    }

    /// The line of the 3D engine. It can only be scrolled sideways, with 256
    /// empty columns behind it. GBATEK, "DS 3D Final 2D Output".
    fn scene_line(&self) -> [Pixel; WIDTH] {
        let scroll = self.register(BG_SCROLL) as usize;
        let line = self.scene.get(self.line * WIDTH..).unwrap_or_default();
        std::array::from_fn(|x| {
            let x = (x + scroll) & 0x1FF;
            line.get(x).filter(|_| x < WIDTH).copied().unwrap_or_default()
        })
    }

    /// Display mode 2: a bank as it is, selected in DISPCNT.
    fn bank_pixel(&self, x : usize) -> Tone {
        let at = (self.control >> 18 & 3) as usize * 0x2_0000 + (self.line * WIDTH + x) * 2;
        let value = self.vram.read16(Area::Plain, at);
        Tone { color : rgb(value), origin : self.origins.find(at, value) }
    }

    /// Display mode 1: puts the layers on top of each other. `fade` is false to
    /// leave out what BLDY does.
    pub fn compose(&self, fade : bool) -> [Tone; WIDTH] {
        let scene = self.has_scene().then(|| self.scene_line());
        let mut backgrounds : Vec<(usize, u16, Layer)> = (0..4)
            .filter(|bg| self.control >> (8 + bg) & 1 == 1)
            .filter_map(|bg| Some((bg, self.register(BG_CONTROL + 2 * bg as u32) & 3, self.background(bg, &scene)?)))
            .collect();
        backgrounds.sort_by_key(|(bg, priority, _)| (*priority, *bg));
        let objects = self.objects();
        let layers = Layers {
            backgrounds,
            windows : self.windows(&objects.window),
            objects,
            backdrop : self.standard_color(0),
            scene,
            scroll : self.register(BG_SCROLL) as usize,
            stored : [2, 3].map(|bg| self.stored_line(bg)),
            effects : Effects {
                control : self.register(BLDCNT),
                factors : self.register(BLDALPHA) as u32,
                brightness : if fade { (self.register(BLDY) as u32 & 0x1F).min(16) } else { 0 },
            },
        };
        // Most lines have nothing to do with a scene, and are done faster
        let origins = layers.scene.is_some() && self.origins.scene(0, 0).exists()
            || layers.stored.iter().any(Option::is_some)
            || layers.objects.upper.iter().flatten().any(|object| object.stored.is_some());
        if origins {
            self.line::<true>(&layers)
        } else {
            self.line::<false>(&layers)
        }
    }

    /// `ORIGINS` is false to leave out where the colors come from.
    fn line<const ORIGINS : bool>(&self, layers : &Layers) -> [Tone; WIDTH] {
        let Tops { layers : [upper, lower], colors : [upper_colors, lower_colors] } = layers.tops();
        let objects = &layers.objects.upper;
        let has_effects = layers.effects.any();
        // The game leaves fades on that change nothing, so most pixels only have
        // the color of the upper-most layer
        let is_plain = |x : usize| match upper[x] as usize {
            0 => layers.scene.as_ref().is_none_or(|scene| scene[x].alpha == 31),
            OBJECTS => objects[x].is_none_or(|object| !object.translucent),
            _ => true,
        };
        let mut line : [Tone; WIDTH] = if !has_effects && !ORIGINS && layers.scene.is_none() && !layers.objects.translucent {
            upper_colors.map(|color| rgb(color).into())
        } else {
            std::array::from_fn(|x| {
                let first = (upper[x] as usize, upper_colors[x]);
                if !has_effects && is_plain(x) {
                    return self.tone::<ORIGINS>(layers, x, first, objects[x]);
                }
                self.pixel::<ORIGINS>(layers, x, [first, (lower[x] as usize, lower_colors[x])], objects[x])
            })
        };
        // Smooth letters lie over it
        for (x, ink) in layers.objects.letters.iter().enumerate() {
            if let Some(Ink { letter, is_set, object }) = *ink && layers.windows[x] >> OBJECTS & 1 == 1 {
                line[x] = line[x].below(letter, is_set, self.pixel::<ORIGINS>(layers, x, layers.with_object(x, object), Some(object)).color);
            }
        }
        line
    }

    /// The color of a pixel from the two upper-most layers there. `object` is the
    /// one that can be one of them.
    fn pixel<const ORIGINS : bool>(&self, layers : &Layers, x : usize, found : [(usize, u16); 2], object : Option<Object>) -> Tone {
        let visible = |layer : usize| layers.windows[x] >> layer & 1 == 1;
        let [upper, lower] = found;
        // The backdrop itself has nothing below it
        let blends = upper.0 != BACKDROP && layers.effects.control >> (8 + lower.0) & 1 == 1;
        let scene = layers.scene.as_ref().map(|scene| scene[x]);
        let tone = |found| self.tone::<ORIGINS>(layers, x, found, object);
        let own_alpha = match (upper.0, scene, object) {
            (0, Some(pixel), _) if pixel.alpha < 31 => Some((pixel.alpha + 1, 31 - pixel.alpha)),
            (OBJECTS, _, Some(object)) if object.translucent && object.alpha > 0 => {
                Some((object.alpha as u32 * 2, 32 - object.alpha as u32 * 2))
            }
            _ => None,
        };
        let translucent = own_alpha.is_some() || upper.0 == OBJECTS && object.is_some_and(|object| object.translucent);
        if !visible(EFFECTS) {
            return tone(upper);
        }
        layers.effects.apply(upper.0, tone(upper), blends.then(|| tone(lower)), translucent, own_alpha)
    }

    /// The color that a layer has at a pixel.
    fn tone<const ORIGINS : bool>(&self, layers : &Layers, x : usize, (layer, color) : (usize, u16), object : Option<Object>) -> Tone {
        let scene = layers.scene.as_ref().filter(|_| layer == 0).map(|scene| scene[x]);
        let origin = || match layer {
            0 if scene.is_some_and(|pixel| pixel.alpha == 31) => Some(self.origins.scene(x + layers.scroll, self.line)),
            2 | 3 => self.stored_origin(layers.stored[layer - 2]?, x, color),
            OBJECTS => Some(self.origins.find(object?.stored? as usize, color)),
            _ => None,
        };
        Tone {
            // The 3D engine has more colors than fit into a layer
            color : scene.map_or_else(|| rgb(color), |pixel| pixel.color),
            origin : if ORIGINS { origin().unwrap_or_default() } else { Origin::default() },
        }
    }

    /// What may be seen at each pixel: a bit for each layer and for effects.
    fn windows(&self, object_window : &[bool; WIDTH]) -> [u8; WIDTH] {
        let on = self.control >> 13 & 7;
        if on == 0 {
            return [0x3F; WIDTH];
        }
        let (inside, outside) = (self.register(WININ), self.register(WINOUT));
        let mut result = [outside as u8; WIDTH];
        if on >> 2 == 1 {
            for (result, _) in result.iter_mut().zip(object_window).filter(|(_, object)| **object) {
                *result = (outside >> 8) as u8;
            }
        }
        // Window 0 is more important, so it comes last
        for window in [1, 0].into_iter().filter(|window| on >> window & 1 == 1) {
            let range = |offset, size : usize| {
                let value = self.register(offset + 2 * window as u32) as usize;
                let (start, end) = (value >> 8, value & 0xFF);
                start..if end < start || (end == 0 && start > 0) { size } else { end }
            };
            if range(WIN_V, HEIGHT).contains(&self.line) {
                let range = range(WIN_H, WIDTH);
                result[range].fill((inside >> (8 * window)) as u8);
            }
        }
        result
    }

    /// None if the background mode has no such layer.
    fn background(&self, bg : usize, scene : &Option<[Pixel; WIDTH]>) -> Option<Layer> {
        let mode = self.control & 7;
        if let (0, Some(scene)) = (bg, scene) {
            // Only where it is; `compose` gets the colors itself
            return Some(scene.map(|pixel| if pixel.alpha > 0 { OPAQUE } else { 0 }));
        }
        Some(match (bg, mode) {
            (0 | 1, 0..=5) => self.text(bg),
            (2, 0 | 1 | 3) | (3, 0) => self.text(bg),
            (2, 2 | 4) | (3, 1 | 2) => self.affine(bg),
            (2, 5) | (3, 3..=5) => self.extended(bg),
            (2, 6) if !self.b => {
                let tall = self.register(BG_CONTROL + 4) >> 14 & 1 == 0;
                let size = if tall { (512, 1024) } else { (1024, 512) };
                self.transformed(bg, size, |x, y| self.indexed(self.background_byte(y * size.0 + x)))
            }
            _ => return None,
        })
    }

    /// Where this line of a background is in video memory, if it is a bitmap in
    /// its own size, which can be a stored picture.
    fn stored_line(&self, bg : usize) -> Option<StoredLine> {
        let control = self.register(BG_CONTROL + 2 * bg as u32);
        // 16-bit colors without mosaic
        let bitmap = matches!((bg, self.control & 7), (2, 5) | (3, 3..=5)) && control & 0xC4 == 0x84;
        let matrix = || [0, 2, 4, 6].map(|n| self.register(BG_MATRIX + 16 * bg as u32 + n));
        if !bitmap || !self.origins.any_stored() || matrix() != [256, 0, 0, 256] {
            return None;
        }
        let (start, (width, height)) = bitmap_place(control);
        let [x, y] = self.registers.references[self.b as usize][bg - 2].map(|at| (at >> 8) as usize);
        Some(StoredLine { start : start + (y & (height - 1)) * width * 2, left : x, width })
    }

    /// The origin of a pixel that such a line shows.
    fn stored_origin(&self, line : StoredLine, x : usize, color : u16) -> Option<Origin> {
        let at = line.start + (line.left.wrapping_add(x) & (line.width - 1)) * 2;
        let at = self.vram.plain(self.area(Area::BackgroundA, Area::BackgroundB), at & self.background_mask())?;
        Some(self.origins.find(at, color))
    }

    fn background_byte(&self, at : usize) -> u8 {
        let area = self.area(Area::BackgroundA, Area::BackgroundB);
        self.vram.read::<1>(area, at & self.background_mask())[0]
    }

    fn background_half(&self, at : usize) -> u16 {
        self.vram.read16(self.area(Area::BackgroundA, Area::BackgroundB), at & self.background_mask())
    }

    fn background_mask(&self) -> usize {
        if self.b { 0x1_FFFF } else { 0x7_FFFF }
    }

    /// Start of the tiles and of the map.
    fn tile_bases(&self, bg_control : u16) -> (usize, usize) {
        let (mut tiles, mut map) = ((bg_control >> 2 & 0xF) as usize * 0x4000, (bg_control >> 8 & 0x1F) as usize * 0x800);
        if !self.b {
            tiles += (self.control >> 24 & 7) as usize * 0x1_0000;
            map += (self.control >> 27 & 7) as usize * 0x1_0000;
        }
        (tiles, map)
    }

    /// Color 0 of a palette is transparent.
    fn indexed(&self, index : u8) -> u16 {
        if index == 0 { 0 } else { self.standard_color(index as usize) }
    }

    /// A pixel of a tile with 256 colors, for a map entry of 16 bits. `slot` is
    /// the part of the extended palettes to use when they are switched on.
    fn large_tile(&self, tiles : usize, entry : u16, slot : usize, x : usize, y : usize) -> u16 {
        let (x, y) = flip(entry, x, y);
        let index = self.background_byte(tiles + (entry & 0x3FF) as usize * 64 + y * 8 + x);
        if index == 0 || self.control >> 30 & 1 == 0 {
            return self.indexed(index);
        }
        let area = self.area(Area::BackgroundPaletteA, Area::BackgroundPaletteB);
        let at = slot * 0x2000 + (entry >> 12) as usize * 512 + index as usize * 2;
        self.vram.read16(area, at) | OPAQUE
    }

    fn text(&self, bg : usize) -> Layer {
        let control = self.register(BG_CONTROL + 2 * bg as u32);
        let scroll = BG_SCROLL + 4 * bg as u32;
        let (scroll_x, scroll_y) = (self.register(scroll) as usize, self.register(scroll + 2) as usize);
        let (tiles, map) = self.tile_bases(control);
        let (wide, tall) = (control as usize >> 14 & 1, control as usize >> 15);
        let slot = if bg < 2 { bg + 2 * (control as usize >> 13 & 1) } else { bg };
        let (step_x, step_y) = self.mosaic(control >> 6 & 1 == 1, 0);

        let y = (self.line - self.line % step_y + scroll_y) & (tall * 256 + 255);
        if step_x == 1 && control >> 7 & 1 == 0 {
            return self.small_tiles((tiles, map), (wide, scroll_x), y);
        }
        std::array::from_fn(|x| {
            let x = (snap(x, step_x) + scroll_x) & (wide * 256 + 255);
            // Up to four maps of 32x32 tiles
            let part = x / 256 + y / 256 * (1 + wide);
            let entry = self.background_half(map + part * 0x800 + (y / 8 % 32 * 32 + x / 8 % 32) * 2);
            if control >> 7 & 1 == 1 {
                return self.large_tile(tiles, entry, slot, x % 8, y % 8);
            }
            let (x, y) = flip(entry, x % 8, y % 8);
            let pair = self.background_byte(tiles + (entry & 0x3FF) as usize * 32 + y * 4 + x / 2);
            match pair >> (x % 2 * 4) & 0xF {
                0 => 0,
                index => self.standard_color((entry >> 12) as usize * 16 + index as usize),
            }
        })
    }

    /// The same as `text` for tiles with 16 colors and without mosaic, which most
    /// lines are made of: goes from tile to tile instead of from pixel to pixel.
    fn small_tiles(&self, (tiles, map) : (usize, usize), (wide, scroll_x) : (usize, usize), y : usize) -> Layer {
        let area = self.area(Area::BackgroundA, Area::BackgroundB);
        let mut line = [0; WIDTH];
        let mut start = 0;
        while start < WIDTH {
            let x = (start + scroll_x) & (wide * 256 + 255);
            let count = (8 - x % 8).min(WIDTH - start);
            let part = x / 256 + y / 256 * (1 + wide);
            let entry = self.background_half(map + part * 0x800 + (y / 8 % 32 * 32 + x / 8 % 32) * 2);
            let (_, row) = flip(entry, 0, y % 8);
            let at = tiles + (entry & 0x3FF) as usize * 32 + row * 4;
            // 4 bits for each pixel, the lowest are on the left
            let pixels = u32::from_le_bytes(self.vram.read(area, at & self.background_mask()));
            if pixels != 0 {
                for (n, color) in line[start..start + count].iter_mut().enumerate() {
                    let (column, _) = flip(entry, x % 8 + n, 0);
                    let index = pixels >> (column * 4) & 0xF;
                    if index != 0 {
                        *color = self.standard_color((entry >> 12) as usize * 16 + index as usize);
                    }
                }
            }
            start += count;
        }
        line
    }

    /// Calls `pixel` with a position in a picture of this size for every pixel
    /// of the line, following the matrix of the background.
    fn transformed(&self, bg : usize, (width, height) : (usize, usize), pixel : impl Fn(usize, usize) -> u16) -> Layer {
        let control = self.register(BG_CONTROL + 2 * bg as u32);
        let wrap = control >> 13 & 1 == 1;
        let (step_x, step_y) = self.mosaic(control >> 6 & 1 == 1, 0);
        let [dx, down_x, dy, down_y] =
            [0, 2, 4, 6].map(|n| self.register(BG_MATRIX + 16 * bg as u32 + n) as i16 as i32);
        let back = (self.line % step_y) as i32;
        let [start_x, start_y] = self.registers.references[self.b as usize][bg - 2];
        let (start_x, start_y) = (start_x - back * down_x, start_y - back * down_y);
        std::array::from_fn(|x| {
            let x = (snap(x, step_x)) as i32;
            let (x, y) = ((start_x + x * dx) >> 8, (start_y + x * dy) >> 8);
            let inside = (0..width as i32).contains(&x) && (0..height as i32).contains(&y);
            if inside || wrap { pixel(x as usize & (width - 1), y as usize & (height - 1)) } else { 0 }
        })
    }

    fn affine(&self, bg : usize) -> Layer {
        let control = self.register(BG_CONTROL + 2 * bg as u32);
        let (tiles, map) = self.tile_bases(control);
        let size = 128 << (control >> 14);
        self.transformed(bg, (size, size), |x, y| {
            let tile = self.background_byte(map + y / 8 * (size / 8) + x / 8) as usize;
            self.indexed(self.background_byte(tiles + tile * 64 + y % 8 * 8 + x % 8))
        })
    }

    fn extended(&self, bg : usize) -> Layer {
        let control = self.register(BG_CONTROL + 2 * bg as u32);
        if control >> 7 & 1 == 0 {
            let (tiles, map) = self.tile_bases(control);
            let size = 128 << (control >> 14);
            return self.transformed(bg, (size, size), |x, y| {
                let entry = self.background_half(map + (y / 8 * (size / 8) + x / 8) * 2);
                self.large_tile(tiles, entry, bg, x % 8, y % 8)
            });
        }
        let (start, size) = bitmap_place(control);
        if control >> 2 & 1 == 0 {
            self.transformed(bg, size, |x, y| self.indexed(self.background_byte(start + y * size.0 + x)))
        } else {
            // The top bit already tells whether there is something to see
            self.transformed(bg, size, |x, y| self.background_half(start + (y * size.0 + x) * 2))
        }
    }

    fn objects(&self) -> Objects {
        let mut result = Objects {
            upper : [None; WIDTH],
            letters : if self.letters.iter().any(Option::is_some) { vec![None; WIDTH] } else { Vec::new() },
            priorities : [false; 4],
            translucent : false,
            window : [false; WIDTH],
        };
        if self.control >> 12 & 1 == 1 {
            for n in 0..128 {
                self.object(n, &mut result);
            }
        }
        result
    }

    /// The shapes and colors of all objects that can be letters: 16x16 pixels of one color
    /// out of 16, neither turned nor mirrored.
    pub fn letter_shapes(&self) -> Vec<Option<(Shape, u16)>> {
        let shape = |n : usize| {
            let [first, second, third] = [0, 2, 4].map(|at| self.oam_half(n * 8 + at));
            let is_plain = first & 0xF300 == 0 && first >> 10 & 3 < 2 && second & 0xF000 == 0x4000;
            if self.control >> 12 & 1 == 0 || !is_plain {
                return None;
            }
            let mut color = 0;
            let mut shape = [0; SIZE];
            for (y, x) in (0..SIZE).flat_map(|y| (0..SIZE).map(move |x| (y, x))) {
                let pixel = self.object_pixel(first, third, SIZE, x, y);
                if pixel & OPAQUE != 0 {
                    if color != 0 && pixel != color {
                        return None;
                    }
                    color = pixel;
                    shape[y] |= 1 << x;
                }
            }
            letters::is_letter(&shape).then_some((shape, color))
        };
        (0..128).map(shape).collect()
    }

    fn oam_half(&self, at : usize) -> u16 {
        u16::from_le_bytes([self.oam[at], self.oam[at + 1]])
    }

    fn object(&self, n : usize, result : &mut Objects) {
        let [first, second, third] = [0, 2, 4].map(|at| self.oam_half(n * 8 + at));
        let (affine, double) = (first >> 8 & 1 == 1, first >> 9 & 1 == 1);
        let shape = first as usize >> 14;
        if !affine && double || shape == 3 {
            return; // not displayed
        }
        let (width, height) : (usize, usize) = [
            [(8, 8), (16, 16), (32, 32), (64, 64)],
            [(16, 8), (32, 8), (32, 16), (64, 32)],
            [(8, 16), (8, 32), (16, 32), (32, 64)],
        ][shape][second as usize >> 14];
        let (area_width, area_height) = if affine && double { (width * 2, height * 2) } else { (width, height) };
        let row = self.line.wrapping_sub(first as usize & 0xFF) & 0xFF;
        if row >= area_height {
            return;
        }
        let left = (second as i32 & 0x1FF ^ 0x100) - 0x100;

        let matrix = if affine {
            let group = (second as usize >> 9 & 0x1F) * 32;
            [0, 1, 2, 3].map(|n| self.oam_half(group + 6 + 8 * n) as i16 as i32)
        } else {
            let direction = |flipped| if flipped { -256 } else { 256 };
            [direction(second >> 12 & 1 == 1), 0, 0, direction(second >> 13 & 1 == 1)]
        };
        let (mosaic_x, mosaic_y) = self.mosaic(first >> 12 & 1 == 1, 8);
        // Only a bitmap in its own size can be a stored picture
        let stored = first >> 10 & 3 == 3 && matrix == [256, 0, 0, 256] && (mosaic_x, mosaic_y) == (1, 1) && self.origins.any_stored();
        let row = row.saturating_sub(self.line % mosaic_y);
        let kind = first >> 10 & 3;
        let priority = (third >> 10 & 3) as u8;
        let alpha = if kind == 3 { (third >> 12) as u8 } else { 0 };
        if kind == 3 && alpha == 0 {
            return;
        }

        let letter = self.letters.get(n).copied().flatten();
        for column in 0..area_width {
            let x = left + column as i32;
            if !(0..WIDTH as i32).contains(&x) {
                continue;
            }
            let column = column.saturating_sub(x as usize - snap(x as usize, mosaic_x));
            // Twice the distance from the center, which lies between pixels
            let (across, down) = ((2 * column + 1) as i32 - area_width as i32, (2 * row + 1) as i32 - area_height as i32);
            let source = |a : i32, b : i32, size : usize| {
                // The hardware takes the center to be a whole pixel
                let at = ((a * (across - 1) / 2 + b * (down - 1) / 2) >> 8) + size as i32 / 2;
                Some(at as usize).filter(|_| (0..size as i32).contains(&at))
            };
            let [a, b, c, d] = matrix;
            let (from_x, from_y) = if affine {
                let (Some(from_x), Some(from_y)) = (source(a, b, width), source(c, d, height)) else {
                    continue;
                };
                (from_x, from_y)
            } else {
                (if a < 0 { width - 1 - column } else { column }, if d < 0 { height - 1 - row } else { row })
            };
            let color = self.object_pixel(first, third, width, from_x, from_y);
            let x = x as usize;
            let is_above = |other : Option<Object>| other.is_none_or(|other| priority < other.priority);
            let other_letter = result.letters.get(x).copied().flatten();
            let above_letter = is_above(other_letter.map(|ink| ink.object));
            if let Some(letter) = letter {
                let is_set = color & OPAQUE != 0;
                // Pixels of letters are more important than what is around others
                let wins = other_letter.is_none_or(|other| if other.is_set == is_set { above_letter } else { is_set });
                if let Some(at) = letter.at(from_x, from_y) && wins && is_above(result.upper[x]) {
                    let object = Object { color : letter.color, stored : None, priority, translucent : kind != 0, alpha : 0 };
                    result.letters[x] = Some(Ink { letter : at, is_set, object });
                }
                continue;
            }
            if color & OPAQUE == 0 {
                continue;
            }
            if kind == 2 {
                result.window[x] = true;
            } else if is_above(result.upper[x]) {
                if other_letter.is_some() && above_letter {
                    result.letters[x] = None;
                }
                let alpha = if kind == 3 { alpha + 1 } else { 0 };
                let place = || self.vram.plain(self.area(Area::ObjectA, Area::ObjectB), self.object_bitmap(third, width, from_x, from_y));
                let stored = stored.then(place).flatten().map(|at| at as u32);
                result.priorities[priority as usize] = true;
                result.translucent |= kind != 0;
                result.upper[x] = Some(Object { color, stored, priority, translucent : kind != 0, alpha });
            }
        }
    }

    /// The place in memory of a pixel of an object that is a bitmap.
    fn object_bitmap(&self, third : u16, width : usize, x : usize, y : usize) -> usize {
        let number = third as usize & 0x3FF;
        let setting = |bit : u32| (self.control >> bit & 1) as usize;
        let at = if setting(6) == 1 {
            number * (128 << setting(22)) + (y * width + x) * 2
        } else {
            let columns = 0x10 << setting(5);
            (number & (columns - 1)) * 0x10 + (number & !(columns - 1)) * 0x80 + (y * columns * 8 + x) * 2
        };
        at & self.object_mask()
    }

    fn object_mask(&self) -> usize {
        if self.b { 0x1_FFFF } else { 0x3_FFFF }
    }

    /// The color at a position inside of an object.
    fn object_pixel(&self, first : u16, third : u16, width : usize, x : usize, y : usize) -> u16 {
        let area = self.area(Area::ObjectA, Area::ObjectB);
        let mask = self.object_mask();
        let number = third as usize & 0x3FF;
        let setting = |bit : u32| (self.control >> bit & 1) as usize;

        if first >> 10 & 3 == 3 {
            return self.vram.read16(area, self.object_bitmap(third, width, x, y));
        }

        let large = first >> 13 & 1 == 1; // 256 colors
        let tile_size = if large { 64 } else { 32 };
        let tile = if setting(4) == 1 {
            number * (32 << (self.control >> 20 & 3)) + y / 8 * (width / 8) * tile_size
        } else {
            (if large { number & !1 } else { number }) * 32 + y / 8 * 0x400
        } + x / 8 * tile_size;
        let byte = |at : usize| self.vram.read::<1>(area, (tile + at) & mask)[0];
        let palette = third as usize >> 12;
        if !large {
            return match byte(y % 8 * 4 + x % 8 / 2) >> (x % 2 * 4) & 0xF {
                0 => 0,
                index => self.standard_color(256 + palette * 16 + index as usize),
            };
        }
        match byte(y % 8 * 8 + x % 8) as usize {
            0 => 0,
            index if setting(31) == 1 => {
                let area = self.area(Area::ObjectPaletteA, Area::ObjectPaletteB);
                self.vram.read16(area, palette * 512 + index * 2) | OPAQUE
            }
            index => self.standard_color(256 + index),
        }
    }
}

/// Start and size of a background that is a bitmap.
fn bitmap_place(control : u16) -> (usize, (usize, usize)) {
    let size = [(128, 128), (256, 256), (512, 256), (512, 512)][control as usize >> 14];
    ((control >> 8 & 0x1F) as usize * 0x4000, size)
}

/// Start of the group of `size` pixels that `at` is in. Most of the time there
/// is no mosaic, and a division for each pixel would take long.
fn snap(at : usize, size : usize) -> usize {
    if size == 1 { at } else { at - at % size }
}

/// Mirrors a position in a tile as its map entry says.
fn flip(entry : u16, x : usize, y : usize) -> (usize, usize) {
    (if entry >> 10 & 1 == 1 { 7 - x } else { x }, if entry >> 11 & 1 == 1 { 7 - y } else { y })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::artist::look;
    use crate::io::POWCNT1;
    use crate::raster::Pixel;
    use std::sync::{Arc, Mutex};

    fn draw_line(mem : &mut Memory, engine : usize, line : usize) -> [u32; WIDTH] {
        let artist = look(mem);
        let view = view(&artist, engine, line);
        let mut screen = [Shown::default(); WIDTH];
        view.show(&view.compose(true), &mut screen);
        screen.map(|shown| shown.color)
    }

    const RED : u16 = 0x1F;
    const GREEN : u16 = 0x1F << 5;
    const BLUE : u16 = 0x1F << 10;
    const OBJECT_COLORS : u32 = 0x0500_0200;
    const OAM : u32 = 0x0700_0000;
    const OBJECT_TILES : u32 = 0x0640_0000;

    /// Engine A with these bits in DISPCNT, a blue backdrop, bank A for
    /// backgrounds and bank B for objects, which are all switched off.
    fn memory(control : u32) -> Memory {
        let mut mem = Memory::default();
        mem.write16(POWCNT1, 1);
        mem.write32(BASE + DISPCNT, 1 << 16 | control);
        mem.write16(0x0400_0240, 0x8281);
        mem.write16(0x0500_0000, BLUE);
        (0..128).for_each(|n| mem.write16(OAM + n * 8, 0x200));
        mem
    }

    /// The first pixels of a line of engine A, as letters.
    fn line(mem : &mut Memory, line : usize, count : usize) -> String {
        let letter = |color : &u32| match color {
            0xFF0000 => 'R',
            0x00FF00 => 'G',
            0x0000FF => '.',
            _ => '?',
        };
        draw_line(mem, 0, line)[..count].iter().map(letter).collect()
    }

    fn write_object(mem : &mut Memory, n : u32, attributes : [u16; 3]) {
        (0..).zip(attributes).for_each(|(at, value)| mem.write16(OAM + n * 8 + at * 2, value));
    }

    /// Tiles come from the map with their palette, mirrored and scrolled.
    #[test]
    fn text_background() {
        let mut mem = memory(0x100);
        mem.write16(BASE + 0x08, 0x0100); // map at 0x800
        mem.write16(0x0500_0042, RED);
        mem.write16(0x0500_0044, GREEN);
        mem.write32(0x0600_0020, 0x0000_0221); // first line of tile 1: 1, 2, 2
        mem.write16(0x0600_0800, 0x2001); // palette 2
        mem.write16(0x0600_0802, 0x2C01); // mirrored in both directions
        assert_eq!((line(&mut mem, 0, 16), line(&mut mem, 7, 16)), ("RGG.............".into(), ".............GGR".into()));
        mem.write16(BASE + 0x10, 0x1FF); // everything moves right by one
        mem.write16(BASE + 0x12, 7);
        assert_eq!((line(&mut mem, 0, 10), line(&mut mem, 1, 6)), ("..........".into(), "......".into()));
        assert_eq!(draw_line(&mut mem, 0, 0)[14..17], [0x00FF00, 0x00FF00, 0xFF0000]);
        assert_eq!(line(&mut mem, 249, 6), ".RGG..");
    }

    /// Lower priority numbers win, then lower background numbers; blending
    /// takes the two upper-most layers.
    #[test]
    fn priority_and_blending() {
        let mut mem = memory(0x300);
        mem.write16(0x0500_0002, RED);
        mem.write16(0x0500_0004, GREEN);
        mem.write32(0x0600_0020, 0x11); // tile 1 of background 0: two pixels
        mem.write32(0x0600_4020, 0x220); // tile 1 of background 1
        (0..2).for_each(|bg| mem.write16(0x0600_0800 + bg * 0x800, 1));
        mem.write32(BASE + 0x08, 0x0204_0100);
        assert_eq!(line(&mut mem, 0, 4), "RRG.");
        mem.write16(BASE + 0x08, 0x0101);
        assert_eq!(line(&mut mem, 0, 4), "RGG.");

        mem.write16(BASE + BLDCNT, 0x0142); // background 1 over background 0
        mem.write16(BASE + BLDALPHA, 0x0808);
        let half = 31 << 2 | 31 >> 4;
        assert_eq!(draw_line(&mut mem, 0, 0)[..3], [0xFF0000, half << 16 | half << 8, 0x00FF00]);
        mem.write16(BASE + BLDCNT, 0x00C2); // background 1 gets darker
        mem.write16(BASE + BLDY, 16);
        assert_eq!(draw_line(&mut mem, 0, 0)[..3], [0xFF0000, 0, 0]);
        mem.write16(BASE + MASTER_BRIGHT, 0x4010);
        assert_eq!(draw_line(&mut mem, 0, 0)[..4], [0xFFFFFF; 4]);
    }

    /// Objects are clipped at the edge, mirrored, turned and enlarged.
    #[test]
    fn objects() {
        let mut mem = memory(0x1010);
        mem.write16(OBJECT_COLORS + 2, RED);
        mem.write16(OBJECT_COLORS + 4, GREEN);
        mem.write32(OBJECT_TILES + 0x20, 0x2000_0011); // R R . . . . . G
        write_object(&mut mem, 0, [10, 2, 1]);
        assert_eq!((line(&mut mem, 10, 11), line(&mut mem, 11, 11)), ("..RR.....G.".into(), "...........".into()));
        write_object(&mut mem, 0, [10, 0x1FF, 1]); // x = -1
        assert_eq!(line(&mut mem, 10, 8), "R.....G.");
        write_object(&mut mem, 0, [10, 0x3002, 1]); // mirrored in both directions
        assert_eq!((line(&mut mem, 10, 11), line(&mut mem, 17, 11)), ("...........".into(), "..G.....RR.".into()));

        // The same by matrix, then twice as large in the doubled area
        let matrix = |mem : &mut Memory, values : [i16; 4]| {
            (0..).zip(values).for_each(|(n, value)| mem.write16(OAM + 6 + 8 * n, value as u16));
        };
        matrix(&mut mem, [256, 0, 0, 256]);
        write_object(&mut mem, 0, [0x100 | 10, 2, 1]);
        assert_eq!(line(&mut mem, 10, 11), "..RR.....G.");
        matrix(&mut mem, [128, 0, 0, 128]);
        write_object(&mut mem, 0, [0x300 | 10, 2, 1]);
        assert_eq!([10, 11, 12].map(|n| line(&mut mem, n, 19)), ["..RRRR..........GG.", "..RRRR..........GG.", "..................."]);
        matrix(&mut mem, [0, 256, 256, 0]); // rows and columns swapped
        write_object(&mut mem, 0, [0x100 | 10, 2, 1]);
        assert_eq!([10, 11, 12, 17].map(|n| line(&mut mem, n, 4)), ["..R.", "..R.", "....", "..G."]);
    }

    /// Smooth letters do not change the picture of the DS: other objects lie
    /// over and below them as before, and blending takes the same colors.
    #[test]
    fn letters_keep_the_picture() {
        let mut mem = memory(0x1010);
        mem.write16(BASE + BLDCNT, 0x3F10);
        mem.write16(BASE + BLDALPHA, 0x0808);
        (1..256).for_each(|n| mem.write16(OBJECT_COLORS + n * 2, (n * 1234) as u16));
        // Tiles 1 and 2 are two parts of a letter, tile 3 is filled
        for (tile, rows) in [(1, [0x1001, 0x0011, 0x0101, 0x1001]), (2, [0x0111, 0x1000, 0x0100, 0x1111]), (3, [0x1111_1111; 4])] {
            (0..).zip(rows).for_each(|(row, pixels)| mem.write32(OBJECT_TILES + tile * 0x20 + row * 8, pixels));
        }
        let mut random = 1u32;
        let mut next = |most : u32| {
            random = random.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (random >> 16) % most
        };
        let mut found = 0;
        for _ in 0..200 {
            for n in 0..12 {
                // Half of them are 16x16 pixels, with tiles that are not filled
                let (size, tile) = if n % 2 == 0 { (0x4000, 1 + next(2)) } else { (0, 1 + next(3)) };
                let attributes = [next(12) | next(2) << 10, size | next(24), tile | next(4) << 10 | next(16) << 12];
                write_object(&mut mem, n, attributes.map(|value| value as u16));
            }
            for line in 0..28 {
                let mut artist = look(&mut mem);
                artist.letters = Default::default();
                let plain = view(&artist, 0, line).compose(true).map(|tone| tone.color);
                let shapes = view(&artist, 0, 0).letter_shapes();
                artist.letters[0] = shapes.iter().map(|shape| shape.map(|(shape, color)| Letter::new(7, &shape, color))).collect();
                let smooth = view(&artist, 0, line).compose(true);
                assert_eq!(smooth.map(|tone| tone.color), plain, "line {line}");
                found += smooth.iter().filter(|tone| tone.origin.letter != 0).count();
            }
        }
        assert!(found > 10_000, "{found}");
    }

    /// Below a letter is what the picture has without it. The place in the
    /// letter is known for all pixels between its first and last ones.
    #[test]
    fn below_a_letter() {
        let mut mem = memory(0x1010);
        mem.write16(OBJECT_COLORS + 2, RED);
        mem.write16(OBJECT_COLORS + 4, GREEN);
        mem.write32(OBJECT_TILES + 0x20 + 4, 0x0101_0000); // second line: pixels 4 and 6
        write_object(&mut mem, 0, [10, 0x4000 | 20, 1]);
        let mut artist = look(&mut mem);
        let shapes = view(&artist, 0, 0).letter_shapes();
        assert_eq!(shapes.iter().flatten().count(), 1);
        assert_eq!(shapes[0].unwrap(), (std::array::from_fn(|row| if row == 1 { 0x50 } else { 0 }), RED | OPAQUE));
        artist.letters[0] = vec![Some(Letter::new(2, &shapes[0].unwrap().0, RED | OPAQUE))];
        let mut screen = [Shown::default(); WIDTH];
        let view = view(&artist, 0, 11);
        view.show(&view.compose(true), &mut screen);
        use crate::origin::IS_SET;
        assert_eq!([23, 24, 25, 26, 27].map(|x| screen[x].origin.letter & !IS_SET), [0, 0x314, 0x315, 0x316, 0]);
        assert_eq!((screen[24].color, screen[24].origin.letter_colors()[1], screen[25].color), (0x0000FF, [63, 0, 0], 0x0000FF));
        drop(artist);
        // Two colors, or turned: not a letter
        mem.write32(OBJECT_TILES + 0x20 + 4, 0x0201_0000);
        assert_eq!(super::view(&look(&mut mem), 0, 0).letter_shapes().iter().flatten().count(), 0);
    }

    /// The object window and window 0 choose which layers are visible.
    #[test]
    fn windows() {
        let mut mem = memory(0xB010); // window 0, object window, objects
        mem.write16(OBJECT_COLORS + 2, RED);
        (0..8).for_each(|n| mem.write32(OBJECT_TILES + 0x20 + n * 4, 0x1111_1111));
        write_object(&mut mem, 0, [0, 0, 1]);
        write_object(&mut mem, 1, [0x4000, 8, 1]); // 16x8: tile 1, then an empty one
        write_object(&mut mem, 2, [0x800, 10, 1]); // window
        mem.write32(BASE + WIN_H, 0x0205);
        mem.write32(BASE + WIN_V, 0x0004);
        mem.write32(BASE + WININ, 0x1000_0010); // objects in both, nothing outside
        assert_eq!((line(&mut mem, 0, 18), line(&mut mem, 4, 18)), ("..RRR.....RRRRRR..".into(), "..........RRRRRR..".into()));
    }

    /// A bitmap of engine B, turned by 90 degrees: the position moves on from
    /// line to line. Engine A is upper only if the game says so. Without power
    /// both screens are black.
    #[test]
    fn turned_bitmap_and_output() {
        let mut mem = Memory::default();
        mem.write8(0x0400_0242, 0x84); // bank C: backgrounds of engine B
        mem.write32(BASE + ENGINE_B, 0x1_0405);
        mem.write16(BASE + ENGINE_B + 0x0C, 0x4084);
        for (n, value) in [0u16, 256, -256i16 as u16, 0].into_iter().enumerate() {
            mem.write16(BASE + ENGINE_B + 0x20 + n as u32 * 2, value);
        }
        mem.write32(BASE + ENGINE_B + 0x2C, 255 << 8); // starts at the bottom left
        mem.write16(0x0620_0000 + (3 * 256 + 5) * 2, 0x8000 | RED);

        let seen = Arc::new(Mutex::new(Vec::new()));
        let copy = seen.clone();
        let input = Input { pen : Some((1, 2)), buttons : 0x401, ..Input::default() };
        let output : Output = Box::new(move |screens| {
            copy.lock().unwrap().push([0, 1].map(|n| screens[n].iter().position(|shown| shown.color == 0xFF0000)));
        });
        mem.video.set_output(output, Box::new(move || input));
        for power in [0x8001, 1, 0] {
            mem.write16(POWCNT1, power);
            (0..263).for_each(|line| line_started(&mut mem, line));
        }
        let place = Some(5 * WIDTH + 252);
        assert_eq!(*seen.lock().unwrap(), [[None, place], [place, None], [None, None]]);
        assert_eq!(mem.video.input.pen, Some((1, 2)));
        // A in the register, X where the ARM7 leaves it
        assert_eq!((mem.read16(0x0400_0130), mem.read16(0x027F_FFA8)), (0x3FE, 0x2800));
    }

    /// The 3D picture is background 0, mixed by its own alpha, and scrolls
    /// into nothing. The capture stores the result in a bank and switches
    /// itself off.
    #[test]
    fn scene_and_capture() {
        let mut mem = memory(0x108);
        mem.write16(BASE + BLDCNT, 0x2000); // the backdrop can be blended with
        let pixel = |alpha| Pixel { color : [63, 0, 0], alpha };
        let mut scene = vec![pixel(0); WIDTH * HEIGHT];
        scene[..3].copy_from_slice(&[pixel(31), pixel(15), pixel(0)]);
        look(&mut mem).scene = scene;
        mem.write8(0x0400_0242, 0x80);
        mem.write32(DISPCAPCNT, 0x8032_0010);
        mem.video.player = Some(Box::new(Input::default));
        line_started(&mut mem, 0);
        let half = 31 << 2 | 31 >> 4;
        assert_eq!([0, 1, 2].map(|x| look(&mut mem).screens[1][x].color), [0xFF0000, half << 16 | half, 0x0000FF]);
        assert_eq!([0, 2, 4].map(|at| mem.read16(0x0684_0000 + at)), [0x801F, 0xBC0F, 0xFC00]);
        assert_eq!(mem.read32(DISPCAPCNT) >> 31, 1);
        line_started(&mut mem, HEIGHT);
        assert_eq!(mem.read32(DISPCAPCNT), 0x0032_0010);
        mem.write16(BASE + BG_SCROLL, 0x1FF);
        assert_eq!(line(&mut mem, 0, 2), ".R");
    }

    /// While the player walks the game mixes each picture with the one before. With
    /// the graphics card only the new one is stored. Other mixtures stay.
    #[test]
    fn no_trail_with_the_graphics_card() {
        let mut painter = crate::gpu::tests::painter();
        for has_card in [false, painter.is_some()] {
            let mut mem = memory(0);
            mem.video.studio.set_painter(if has_card { painter.take() } else { None });
            mem.write8(0x0400_0242, 0x80);
            mem.write32(BASE + DISPCNT, 2 << 16 | 2 << 18);
            mem.write16(0x0500_0000, 0x1F);
            mem.video.player = Some(Box::new(Input::default));
            let mut stored = |factors : u32| {
                mem.write16(0x0684_0000, 0xFC00);
                mem.write32(DISPCAPCNT, 0xC032_0000 | factors);
                line_started(&mut mem, 0);
                mem.read16(0x0684_0000)
            };
            assert_eq!(stored(0x0808), if has_card { 0x801F } else { 0xBC0F });
            assert_eq!(stored(0x0C04), 0xDC07);
            if has_card {
                *painter = mem.video.studio.take_painter();
            }
        }
    }

    /// While the game is fast the player sees one picture of `FAST`, but the
    /// game gets every picture that it captures.
    #[test]
    fn skipped_pictures() {
        let new = drawn_pictures(Input { fast : true, ..Input::default() });
        assert_eq!(new, [false, false, true, false, false, true]);
    }

    /// A game that is too slow draws every second picture.
    #[test]
    fn late_pictures() {
        let new = drawn_pictures(Input { late : true, ..Input::default() });
        assert_eq!(new, [false, true, false, true, false, true]);
    }

    /// Which pictures after the first one are drawn. All of them are captured.
    fn drawn_pictures(input : Input) -> Vec<bool> {
        let mut mem = memory(0);
        mem.write8(0x0400_0242, 0x80);
        mem.video.player = Some(Box::new(move || input));
        let mut seen = Vec::new();
        for color in 1..=7 {
            mem.write16(0x0500_0000, color);
            mem.write32(DISPCAPCNT, 0x8032_0010);
            (0..263).for_each(|line| line_started(&mut mem, line));
            assert_eq!([0, 191].map(|line| mem.read16(0x0684_0000 + line * 512)), [OPAQUE | color; 2]);
            seen.push([0, 191].map(|line| look(&mut mem).screens[1][line * WIDTH].color));
        }
        assert!(seen.iter().all(|[first, last]| first == last));
        seen.windows(2).map(|two| two[0] != two[1]).collect()
    }

    /// A stored picture still knows its place in the scene when engine B shows
    /// it as a background or as an object, until something else is written.
    #[test]
    fn origin_of_a_stored_picture() {
        for object in [false, true] {
            let mut mem = memory(0x108);
            look(&mut mem).scene = vec![Pixel { color : [63, 0, 0], alpha : 31 }; WIDTH * HEIGHT];
            let wanted = {
                let mut artist = look(&mut mem);
                artist.origins.new_picture();
                artist.origins.scene(5, 0)
            };
            // Bank C, or D for objects
            let (bank, control) = if object { (3, 0x1_1040) } else { (2, 0x1_0405) };
            mem.write8(0x0400_0240 + bank, 0x80);
            mem.write32(DISPCAPCNT, 0x8030_0010 | bank << 16);
            mem.video.player = Some(Box::new(Input::default));
            line_started(&mut mem, 0);
            assert_eq!(look(&mut mem).screens[1][5].origin, wanted);

            mem.write8(0x0400_0240 + bank, 0x84);
            mem.write32(BASE + ENGINE_B, control);
            mem.write16(BASE + ENGINE_B + 0x0C, 0x4084);
            [0x20, 0x26].into_iter().for_each(|at| mem.write16(BASE + ENGINE_B + at, 256));
            (0..128).for_each(|n| mem.write16(OAM + 0x400 + n * 8, 0x200));
            let shape = [0x0C00, 0, 0xF000]; // a bitmap of 8x8 pixels, all visible
            (0..).zip(shape).for_each(|(at, value)| mem.write16(OAM + 0x400 + at * 2, value));
            let shown = |mem : &mut Memory| view(&look(mem), 1, 0).compose(true)[5];
            // An object of 8x8 pixels has the first 8 of each line one after
            // the other; this is still line 0
            assert_eq!(shown(&mut mem), Tone { color : [63, 0, 0], origin : wanted });
            mem.write16(if object { 0x0660_000A } else { 0x0620_000A }, OPAQUE | GREEN);
            assert_eq!(shown(&mut mem), Tone::from([0, 63, 0]));
        }
    }

    /// In a fade of both engines the picture is stored as it was before; a fade
    /// of only one of them is stored with it.
    #[test]
    fn capture_without_the_fade() {
        for (other, stored) in [(8, 0x801F), (0, 0x8010)] {
            let mut mem = memory(0x108);
            look(&mut mem).scene = vec![Pixel { color : [63, 0, 0], alpha : 31 }; WIDTH * HEIGHT];
            for (engine, amount) in [(0, 8), (ENGINE_B, other)] {
                mem.write16(BASE + engine + BLDCNT, 0x00FF); // everything gets darker
                mem.write16(BASE + engine + BLDY, amount);
            }
            mem.write8(0x0400_0242, 0x80);
            mem.write32(DISPCAPCNT, 0x8032_0010);
            mem.video.player = Some(Box::new(Input::default));
            line_started(&mut mem, 0);
            assert_eq!(look(&mut mem).screens[1][0].color >> 16, 32 << 2 | 32 >> 4);
            assert_eq!(mem.read16(0x0684_0000), stored);
        }
    }
}
