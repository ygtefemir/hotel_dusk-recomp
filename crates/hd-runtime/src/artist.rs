//! Draws the pictures while the game goes on.
//!
//! What a picture looks like depends on when the game writes to the registers
//! and to the memory of the display. So the game's side only notes that down,
//! line by line, and the artist does the same things later in the same order,
//! with a copy of that memory. Pictures that the game captures are then only
//! in the copy, until somebody asks for them.

use crate::Memory;
use crate::geometry::Scene;
use crate::gpu::{self, Painter};
use crate::io::{ENGINE_REGISTERS, Io, POWCNT1};
use crate::letters::Shape;
use crate::origin::Origins;
use crate::raster::{self, Pixel, Rules};
use crate::video::{ENGINE_B, HEIGHT, Letter, Output, Screens, Shown, Video, WIDTH, capture_line, capture_place, fades_twice, view};
use crate::vram::Vram;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// The registers that say how a line is drawn.
#[derive(Clone)]
pub struct Registers {
    engines : [[u8; ENGINE_REGISTERS]; 2],
    power : u16,
    pub references : [[[i32; 2]; 2]; 2],
    /// Whether the light behind the upper and the lower screen is on.
    is_lit : [bool; 2],
}

impl Default for Registers {
    fn default() -> Registers {
        Registers { engines : [[0; ENGINE_REGISTERS]; 2], power : 0, references : Default::default(), is_lit : [false; 2] }
    }
}

impl Registers {
    fn new(io : &Io, is_lit : [bool; 2]) -> Registers {
        Registers { engines : [0, ENGINE_B].map(|engine| io.engine(engine)), power : io.get(POWCNT1), references : io.references, is_lit }
    }

    /// One of the 2D engines, by its address.
    pub fn get(&self, addr : u32) -> u16 {
        let bytes = &self.engines[(addr & ENGINE_B) as usize / ENGINE_B as usize];
        let at = (addr % ENGINE_B) as usize;
        u16::from_le_bytes([bytes[at], bytes[at + 1]])
    }
}

/// Something for the artist to do.
enum Order {
    /// The settings of the banks of video memory.
    Banks([u8; 9]),
    Vram(usize, Vec<u8>),
    Colors { palette : Vec<u8>, oam : Vec<u8> },
    /// A picture begins, and what is captured of it. Nobody sees it if it is `skipped`.
    Picture { capture : Option<u32>, skipped : bool },
    Line(usize, Registers),
    /// The picture is finished.
    Show,
    Scene { scene : Scene, rules : Rules, skipped : bool },
}

/// All that is needed for the pictures.
pub struct Artist {
    pub vram : Vram,
    pub palette : Vec<u8>,
    pub oam : Vec<u8>,
    pub registers : Registers,
    /// The picture of the 3D engine; empty before the first one.
    pub scene : Vec<Pixel>,
    pub origins : Origins,
    /// The objects of both engines that are smooth letters in this picture.
    pub letters : [Vec<Option<Letter>>; 2],
    pub screens : Screens,
    pub output : Option<Output>,
    /// Called for a new picture when the graphics card has begun with the next
    /// scene. It does one thing after the other, so the window should not get
    /// in the way before.
    pub scene_started : Option<Box<dyn FnMut() + Send>>,
    /// Draws the 3D scenes; without it the processor does.
    painter : Option<Painter>,
    has_painter : Arc<AtomicBool>,
    /// The painter is still at work on the next one.
    painting : bool,
    /// DISPCAPCNT while the picture is being captured.
    capture : Option<u32>,
    /// `screens` keeps the last picture.
    skipped : bool,
    notes : BTreeSet<&'static str>,
}

impl Default for Artist {
    fn default() -> Artist {
        Artist {
            vram : Vram::default(),
            palette : Vec::new(),
            oam : Vec::new(),
            registers : Registers::default(),
            scene : Vec::new(),
            origins : Origins::default(),
            letters : Default::default(),
            screens : [0; 2].map(|_| vec![Shown::default(); WIDTH * HEIGHT]),
            output : None,
            scene_started : None,
            painter : None,
            has_painter : Arc::default(),
            painting : false,
            capture : None,
            skipped : false,
            notes : BTreeSet::new(),
        }
    }
}

impl Artist {
    fn follow(&mut self, order : Order) {
        match order {
            Order::Banks(controls) => self.vram.configure(controls),
            Order::Vram(at, bytes) => self.vram.change(at, &bytes),
            Order::Colors { palette, oam } => (self.palette, self.oam) = (palette, oam),
            Order::Picture { capture, skipped } => {
                (self.capture, self.skipped) = (capture, skipped);
                self.finish_scene();
            }
            Order::Line(line, registers) => {
                self.registers = registers;
                if line == 0 {
                    self.find_letters();
                }
                self.draw_line(line);
            }
            Order::Show => self.output.iter_mut().for_each(|output| output(&self.screens)),
            Order::Scene { scene, rules, skipped } => {
                self.start_scene(&scene, &rules);
                if !skipped {
                    self.scene_started.iter_mut().for_each(|tell| tell());
                }
            }
        }
    }

    /// Whether the graphics card draws the 3D scenes.
    pub fn has_painter(&self) -> bool {
        self.painter.is_some()
    }

    fn draw_line(&mut self, line : usize) {
        let a_is_upper = self.registers.power >> 15 == 1;
        let has_power = self.registers.power & 1 == 1;
        let mut screens = std::mem::take(&mut self.screens);
        for engine in 0..2 {
            // What the game captures it also needs in a skipped picture
            if self.skipped && (engine == 1 || self.capture.is_none()) {
                continue;
            }
            let view = view(self, engine, line);
            let picture = view.compose(true);
            if !self.skipped {
                let screen = if (engine == 0) == a_is_upper { 0 } else { 1 };
                let shown = &mut screens[screen][line * WIDTH..][..WIDTH];
                if has_power && self.registers.is_lit[screen] {
                    view.show(&picture, shown);
                } else {
                    shown.fill(Shown::default());
                }
            }
            if engine == 0 && let Some(control) = self.capture {
                let stored = if fades_twice(&self.registers) { view.compose(false) } else { picture };
                capture_line(self, control, line, &stored);
            }
        }
        self.screens = screens;
    }

    /// Finds the objects that are letters and gives them smooth shapes. Only at the
    /// start of a picture: the game does not change its objects while they are drawn.
    fn find_letters(&mut self) {
        let shapes = [0, 1].map(|engine| view(self, engine, 0).letter_shapes());
        let Artist { painter, origins, letters : found, .. } = self;
        *found = Default::default();
        let Some(painter) = painter else { return };
        painter.with_letters(|letters| {
            let slot = |shape : &Option<(Shape, u16)>, letters : &mut crate::letters::Letters| shape.map(|(shape, color)| Letter::new(letters.slot(&shape), &shape, color));
            *found = shapes.each_ref().map(|shapes| shapes.iter().map(|shape| slot(shape, letters)).collect());
            std::mem::take(&mut letters.reused).into_iter().for_each(|slot| origins.forget_letter(slot));
        });
    }

    /// The graphics card draws while everything else goes on.
    fn start_scene(&mut self, scene : &Scene, rules : &Rules) {
        self.finish_scene();
        self.origins.none();
        if let Some(painter) = &mut self.painter {
            match gpu::missing(rules, scene) {
                Some(what) => self.note(what),
                None => {
                    painter.start(rules, &self.vram, scene, &mut self.origins);
                    if painter.draws_small() {
                        self.painting = true;
                        return;
                    }
                }
            }
        }
        self.scene = raster::draw(rules, &self.vram, scene);
    }

    /// Waits for the picture, which is needed now.
    fn finish_scene(&mut self) {
        if !std::mem::take(&mut self.painting) {
            return;
        }
        if let Some(Err(error)) = self.painter.as_mut().map(|painter| painter.finish(&mut self.scene)) {
            eprintln!("ekran kartı 3D çizemedi, işlemci devam ediyor: {error}");
            self.set_painter(None);
        }
    }

    fn set_painter(&mut self, painter : Option<Painter>) {
        self.has_painter.store(painter.is_some(), Relaxed);
        self.painter = painter;
    }

    /// Says once that the game uses something we do not have.
    pub fn note(&mut self, what : &'static str) {
        if self.notes.insert(what) {
            eprintln!("video: {what} henüz yok");
        }
    }
}

/// The game's side: collects the orders and passes them on.
#[derive(Default)]
pub struct Studio {
    artist : Arc<Mutex<Artist>>,
    has_painter : Arc<AtomicBool>,
    orders : Vec<Order>,
    /// Settings of the banks that the artist knows.
    banks : [u8; 9],
    helper : Option<Helper>,
}

/// A thread for the artist.
struct Helper {
    orders : Sender<Vec<Order>>,
    done : Receiver<()>,
    /// How many bundles of orders are not done yet.
    waiting : usize,
}

/// The game goes on while this many bundles of orders are not done. There are
/// two for each picture: a longer way would only make it later.
const MOST_WAITING : usize = 2;

impl Studio {
    /// From now on a thread of its own draws.
    pub fn work_apart(&mut self) {
        let (orders, received) = channel::<Vec<Order>>();
        let (tell, done) = channel();
        let artist = self.artist.clone();
        std::thread::spawn(move || {
            for orders in received {
                let mut artist = artist.lock().unwrap();
                orders.into_iter().for_each(|order| artist.follow(order));
                drop(artist);
                if tell.send(()).is_err() {
                    return;
                }
            }
        });
        self.helper = Some(Helper { orders, done, waiting : 0 });
    }

    /// Whether the graphics card draws the 3D scenes.
    pub fn has_painter(&self) -> bool {
        self.has_painter.load(Relaxed)
    }

    pub fn set_painter(&mut self, painter : Option<Painter>) {
        let shared = self.has_painter.clone();
        let mut artist = self.artist();
        artist.has_painter = shared;
        artist.set_painter(painter);
    }

    #[cfg(test)]
    pub fn take_painter(&mut self) -> Option<Painter> {
        let mut artist = self.artist();
        let painter = artist.painter.take();
        artist.set_painter(None);
        painter
    }

    /// Passes the orders on, or follows them if there is no other thread.
    fn send(&mut self) {
        let orders = std::mem::take(&mut self.orders);
        match &mut self.helper {
            Some(helper) => {
                helper.orders.send(orders).expect("çizen thread durdu");
                helper.waiting += 1;
                helper.wait(MOST_WAITING);
            }
            None => {
                let mut artist = self.artist.lock().unwrap_or_else(PoisonError::into_inner);
                orders.into_iter().for_each(|order| artist.follow(order));
            }
        }
    }

    /// The artist, with everything done.
    pub fn artist(&mut self) -> MutexGuard<'_, Artist> {
        if !self.orders.is_empty() {
            self.send();
        }
        self.helper.iter_mut().for_each(|helper| helper.wait(0));
        self.artist.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Helper {
    /// Until only `most` bundles are left.
    fn wait(&mut self, most : usize) {
        while self.waiting > most {
            self.done.recv().expect("çizen thread durdu");
            self.waiting -= 1;
        }
    }
}

/// Notes down what changed in the memory of the display.
fn note_memory(mem : &mut Memory) {
    let studio = &mut mem.video.studio;
    if studio.banks != mem.vram.controls {
        studio.banks = mem.vram.controls;
        studio.orders.push(Order::Banks(studio.banks));
    }
    studio.orders.extend(mem.vram.changes().into_iter().map(|(at, bytes)| Order::Vram(at, bytes)));
    if std::mem::take(&mut mem.colors_used) {
        studio.orders.push(Order::Colors { palette : mem.palette.clone(), oam : mem.oam.clone() });
    }
}

pub fn begin_picture(mem : &mut Memory) {
    let Video { capture, skipped, .. } = mem.video;
    mem.video.studio.orders.push(Order::Picture { capture, skipped });
}

/// The line is drawn with everything as it is now.
pub fn note_line(mem : &mut Memory, line : usize) {
    // What the game captures it also needs in a skipped picture
    if mem.video.skipped && mem.video.capture.is_none() {
        return;
    }
    note_memory(mem);
    let is_lit = [0, 1].map(|screen| mem.arm7.power.is_lit(screen));
    mem.video.studio.orders.push(Order::Line(line, Registers::new(&mem.io, is_lit)));
    let place = mem.video.capture.and_then(|control| capture_place(control, line));
    place.into_iter().for_each(|place| mem.vram.lend(place));
}

pub fn finish_picture(mem : &mut Memory) {
    if !mem.video.skipped {
        mem.video.studio.orders.push(Order::Show);
    }
    mem.video.studio.send();
}

pub fn start_scene(mem : &mut Memory) {
    note_memory(mem);
    let (scene, rules) = (mem.io.geometry.ready.clone(), mem.io.rules);
    let skipped = mem.video.skipped;
    mem.video.studio.orders.push(Order::Scene { scene, rules, skipped });
    mem.video.studio.send();
}

/// The artist with everything as it is now, but without drawing a line.
#[cfg(test)]
pub fn look(mem : &mut Memory) -> MutexGuard<'_, Artist> {
    note_memory(mem);
    let registers = Registers::new(&mem.io, [true; 2]);
    let mut artist = mem.video.studio.artist();
    artist.registers = registers;
    artist
}

/// The game wants to see a picture that was captured.
pub fn bring_back(mem : &mut Memory) {
    let artist = mem.video.studio.artist();
    mem.vram.bring_back(&artist.vram);
}
