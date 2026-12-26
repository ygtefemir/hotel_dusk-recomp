//! The window: both screens next to each other, the mouse as the pen (the right
//! button is a second finger) and the keyboard or a gamepad as the buttons.
//! F1 opens a menu over it.
//!
//! The console is held like a book, turned by 90 degrees: the upper screen is
//! the left page and the touch screen the right one.

use crate::controls::{Action, HINGE, Settings, THIN_GAP};
use crate::menu::Menu;
use crate::pad;
use crate::screen::{Place, Screen};
use crate::speaker::Control;
use gilrs::Button as Pad;
use hd_runtime::dialogue::Log;
use hd_runtime::gpu::Painter;
use hd_runtime::puzzle::SkipButton;
use hd_runtime::{language, say};
use hd_runtime::video::{FAST, HEIGHT, Input, Output, Pen, Screens, Shown, WIDTH};
use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{MouseButton, TouchPhase, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Fullscreen, Window, WindowId};

/// Size of a page, which is a screen on its side.
const PAGE_WIDTH : usize = HEIGHT;
const BOOK_HEIGHT : usize = WIDTH;

/// Of the line between the pages. A wider gap is black like the rest of the window.
const LINE_COLOR : u32 = 0x20_2020;

/// GBATEK, "DS Video Stuff": 59.8261 pictures per second.
const FRAME_TIME : Duration = Duration::from_nanos(16_715_113);

/// The game makes up for a delay up to this by a few faster pictures, because
/// the speakers do not wait for it. A longer one is only a pause.
const MAX_LATE : Duration = Duration::from_millis(50);

/// The pixel of the console at a place in the book: which screen, x and y.
/// None in the gap between the pages, which is `gap` pixels wide.
fn console_pixel(x : usize, y : usize, gap : u8) -> Option<(usize, usize, usize)> {
    let distance = PAGE_WIDTH + gap as usize;
    let (screen, across) = (x / distance, x % distance);
    (across < PAGE_WIDTH).then_some((screen, WIDTH - 1 - y, across))
}

fn book_width(gap : u8) -> usize {
    2 * PAGE_WIDTH + gap as usize
}

fn book_size(gap : u8) -> (u32, u32) {
    (book_width(gap) as u32, BOOK_HEIGHT as u32)
}

/// Both screens as the two pages of a book.
fn book(screens : &Screens, gap : u8) -> Vec<Shown> {
    let between = Shown { color : if gap <= THIN_GAP { LINE_COLOR } else { 0 }, ..Shown::default() };
    let pixels = (0..BOOK_HEIGHT).flat_map(|y| (0..book_width(gap)).map(move |x| console_pixel(x, y, gap)));
    pixels.map(|pixel| pixel.map_or(between, |(screen, x, y)| screens[screen][y * WIDTH + x])).collect()
}

/// What the pen does if the mouse button is pressed at this place.
fn pen(x : f32, y : f32, gap : u8) -> Pen {
    let inside = (0.0..book_width(gap) as f32).contains(&x) && (0.0..BOOK_HEIGHT as f32).contains(&y);
    let (screen, x, y) = inside.then(|| console_pixel(x as usize, y as usize, gap))??;
    (screen == 1).then_some((x as u8, y as u8))
}

/// What presses on the touch screen.
#[derive(Clone, Copy, PartialEq)]
enum Finger {
    /// The left mouse button, which follows the mouse.
    Mouse,
    /// The right mouse button stays where it was pressed: a second finger,
    /// for the switches that have to be pushed together.
    Pinned,
    /// The same two for keys and the gamepad.
    KeyMouse,
    KeyPinned,
    /// A finger on the monitor.
    Touch(u64),
}

/// The screen of the console feels only one place. With several fingers on it
/// that is the one in the middle between them.
fn middle(fingers : impl Iterator<Item = (u8, u8)>) -> Pen {
    let (x, y, count) = fingers.fold((0, 0, 0), |(x, y, n), at| (x + at.0 as u32, y + at.1 as u32, n + 1));
    (count > 0).then(|| ((x / count) as u8, (y / count) as u8))
}

/// Opens and closes the menu.
const MENU : KeyCode = KeyCode::F1;
/// Switches between a window and the whole monitor. Alt and Enter do the same.
const FULL : KeyCode = KeyCode::F11;
/// Together they do the same as `MENU`.
const PAD_MENU : [Pad; 2] = [Pad::Start, Pad::Select];

/// How far the stick moves the pen in a second, in pixels of the book.
const PEN_SPEED : f32 = 260.0;

/// Shared by the window and the game, which run in threads of their own.
struct Shared {
    /// A finished picture that is not in the window yet.
    screens : Option<Screens>,
    input : Input,
    /// The game stands still.
    paused : bool,
}

/// With what wakes the game when it may go on.
type Link = Arc<(Mutex<Shared>, Condvar)>;

/// What the other threads tell the window.
enum Event {
    /// The game has a new picture.
    Picture,
    /// The player did something with the gamepad.
    Pad(pad::State),
    Ended,
}

/// Tells the window that the game has ended, also if it ends with a panic.
struct End(EventLoopProxy<Event>);

impl Drop for End {
    fn drop(&mut self) {
        let _ = self.0.send_event(Event::Ended);
    }
}

/// Opens the window and runs `game` with the output for its pictures and the
/// painter for its 3D scenes. Ends the program when the window is closed. The
/// settings of the player are in the file `path`; the speakers follow `control`,
/// and the menu presses `skip` and shows the `log`.
pub fn run(
    path : PathBuf,
    control : Arc<Control>,
    skip : Arc<SkipButton>,
    log : Log,
    game : impl FnOnce(Output, Painter) -> Result<(), String> + Send + 'static,
) -> Result<(), String> {
    let events = EventLoop::with_user_event().build().map_err(|e| e.to_string())?;
    let shared = Link::new((Mutex::new(Shared { screens : None, input : Input::default(), paused : false }), Condvar::new()));
    let (proxy, end) = (events.create_proxy(), End(events.create_proxy()));
    let output = output(shared.clone(), move || {
        let _ = proxy.send_event(Event::Picture);
    });
    let pads = events.create_proxy();
    pad::watch(move |state| pads.send_event(Event::Pad(state)).is_ok());
    let start = move |painter| {
        std::thread::spawn(move || {
            let _end = end;
            game(output, painter)
        })
    };

    let mut settings = Settings::open(&path);
    language::set(settings.english);
    // RecompLauncher says so when the player sits in front of a television
    settings.full |= std::env::var("RECOMPLAUNCHER_MODE").is_ok_and(|mode| mode == "bigpicture");
    let mut book = Book {
        shared,
        settings,
        path,
        control,
        skip,
        log,
        start : Some(Box::new(start)),
        game : None,
        open : None,
        screens : None,
        mouse : None,
        fingers : Vec::new(),
        keys : Vec::new(),
        pads : Vec::new(),
        stale : Vec::new(),
        result : Ok(()),
        is_dark : true,
        ended : false,
    };
    events.run_app(&mut book).map_err(|e| e.to_string())?;
    book.result?;
    if let Some(game) = book.game.filter(|_| book.ended) {
        return game.join().unwrap_or_else(|_| Err(say!("oyun durdu", "the game stopped")));
    }
    std::process::exit(0) // the game never ends by itself
}

type Game = JoinHandle<Result<(), String>>;

/// The window and what the player does in it.
struct Book {
    shared : Link,
    settings : Settings,
    /// The file of the settings.
    path : PathBuf,
    control : Arc<Control>,
    skip : Arc<SkipButton>,
    log : Log,
    /// Starts the game, as soon as the window is open.
    start : Option<Box<dyn FnOnce(Painter) -> Game>>,
    game : Option<Game>,
    open : Option<(Arc<Window>, Screen, Menu)>,
    /// The last picture, for when the gap changes while the game stands still.
    screens : Option<Screens>,
    /// In pixels of the window.
    mouse : Option<PhysicalPosition<f64>>,
    /// Where they press, in pixels of the window.
    fingers : Vec<(Finger, PhysicalPosition<f64>)>,
    /// The keys that are held.
    keys : Vec<KeyCode>,
    /// The same for the gamepad.
    pads : Vec<Pad>,
    /// Buttons that were pressed for the menu and do nothing in the game until
    /// they go up.
    stale : Vec<Pad>,
    result : Result<(), String>,
    /// The game has not shown a picture yet. Its first start takes a while.
    is_dark : bool,
    ended : bool,
}

impl ApplicationHandler<Event> for Book {
    /// Comes once, when the program may open windows.
    fn resumed(&mut self, events : &ActiveEventLoop) {
        match open(events, self.settings.gap) {
            Ok((window, screen, painter)) => {
                apply(&self.settings, &window, &screen, &self.control);
                let menu = Menu::new(&window, self.skip.clone(), self.log.clone());
                self.open = Some((window, screen, menu));
                self.game = self.start.take().map(|start| start(painter));
                self.open.iter().for_each(|(window, ..)| window.request_redraw());
            }
            Err(error) => {
                self.result = Err(say!("pencere açılamadı: {error}", "the window could not be opened: {error}"));
                events.exit();
            }
        }
    }

    fn user_event(&mut self, events : &ActiveEventLoop, event : Event) {
        match event {
            Event::Picture => self.open.iter().for_each(|(window, ..)| window.request_redraw()),
            Event::Pad(state) => {
                let Some((window, _, menu)) = &self.open else { return };
                // Another program may be in front
                let has_focus = window.has_focus();
                let (was_open, old) = (menu.is_open, self.settings.clone());
                if has_focus && state.motion != [0.0; 2] {
                    self.steer(state.motion);
                }
                self.pad(if has_focus { state.held } else { Vec::new() });
                self.settle(was_open, old);
                self.quit(events);
            }
            Event::Ended => {
                self.ended = true;
                events.exit();
            }
        }
    }

    fn window_event(&mut self, events : &ActiveEventLoop, _ : WindowId, event : WindowEvent) {
        let Some((window, screen, menu)) = &mut self.open else { return };
        let (was_open, old) = (menu.is_open, self.settings.clone());
        let is_for_menu = menu.takes_key();
        menu.event(window, &event, &mut self.settings);
        match event {
            WindowEvent::CloseRequested => events.exit(),
            WindowEvent::Resized(size) => {
                screen.resize(size.width, size.height);
                window.request_redraw();
            }
            WindowEvent::RedrawRequested => {
                // Turning the pages takes a while; the game does not wait for it
                let screens = self.shared.0.lock().unwrap().screens.take();
                if let Some(screens) = screens {
                    screen.load(&book(&screens, self.settings.gap));
                    self.screens = Some(screens);
                    self.is_dark = false;
                }
                let drawing = match menu.is_open {
                    true => Some(menu.draw(window, &mut self.settings)),
                    false if self.is_dark => Some(menu.note(window, &say!("Oyun hazırlanıyor...", "Getting the game ready..."))),
                    false => menu.hint(window),
                };
                if let Err(error) = screen.show(drawing) {
                    self.result = Err(error);
                    events.exit();
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                // The stick moves the mouse by parts of a pixel, which are
                // missing in this answer to it
                let is_answer = |at : PhysicalPosition<f64>| (at.x - position.x).abs() < 1.0 && (at.y - position.y).abs() < 1.0;
                if !self.mouse.is_some_and(is_answer) {
                    self.mouse = Some(position);
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let finger = match button {
                    MouseButton::Left => Finger::Mouse,
                    MouseButton::Right => Finger::Pinned,
                    _ => return,
                };
                let at = self.mouse.filter(|_| state.is_pressed());
                press(&mut self.fingers, finger, at);
            }
            WindowEvent::Touch(touch) => {
                let down = matches!(touch.phase, TouchPhase::Started | TouchPhase::Moved);
                press(&mut self.fingers, Finger::Touch(touch.id), down.then_some(touch.location));
            }
            WindowEvent::KeyboardInput { event : key, .. } => {
                let PhysicalKey::Code(code) = key.physical_key else { return };
                if !key.repeat {
                    let fills = key_changed(&mut self.keys, code, key.state.is_pressed());
                    self.settings.full ^= fills;
                    if code == MENU && key.state.is_pressed() {
                        menu.set_open(!menu.is_open);
                    }
                    if key.state.is_pressed() && !is_for_menu && matches!(self.settings.action(code), Some(Action::Log)) {
                        menu.toggle_log();
                    }
                }
            }
            // Other windows get to know when the keys go up
            WindowEvent::Focused(false) => {
                self.fingers.clear();
                self.keys.clear();
                self.pads.clear();
            }
            _ => {}
        }
        self.settle(was_open, old);
        self.quit(events);
    }
}

impl Book {
    /// Moves the mouse like the stick of the gamepad says, inside of the window.
    fn steer(&mut self, motion : [f32; 2]) {
        let Some((window, screen, _)) = &self.open else { return };
        let (place, size) = (screen.place(), window.inner_size());
        // It begins in the middle of the page that feels the pen
        let start = (PAGE_WIDTH as f32 * 1.5 + self.settings.gap as f32, BOOK_HEIGHT as f32 / 2.0);
        let start = PhysicalPosition::new(place.left + start.0 * place.scale, place.top + start.1 * place.scale).cast();
        let at = steered(self.mouse.unwrap_or(start), motion.map(|part| part * PEN_SPEED * place.scale), size);
        self.mouse = Some(at);
        // Without this the pen still works, but nobody sees where it is
        let _ = window.set_cursor_position(at);
    }

    /// These buttons of the gamepad are held now.
    fn pad(&mut self, held : Vec<Pad>) {
        let Some((window, _, menu)) = &mut self.open else { return };
        let is_new = |pad : &Pad| !self.pads.contains(pad);
        for pad in held.iter().copied().filter(is_new) {
            if menu.is_open && menu.pad(pad, &mut self.settings) {
                continue;
            }
            if PAD_MENU.contains(&pad) && PAD_MENU.iter().all(|pad| held.contains(pad)) || menu.is_open && pad == Pad::East {
                menu.set_open(!menu.is_open);
            } else if matches!(self.settings.pad_action(pad), Some(Action::Log)) {
                menu.toggle_log();
            }
        }
        let clicks = |pads : &[Pad]| pads.contains(&Pad::South);
        if menu.is_open && clicks(&held) != clicks(&self.pads) && let Some(mouse) = self.mouse {
            menu.click(window, mouse, clicks(&held));
        }
        self.stale.retain(|pad| held.contains(pad));
        self.pads = held;
    }

    fn quit(&self, events : &ActiveEventLoop) {
        if self.open.as_ref().is_some_and(|(.., menu)| menu.quits()) {
            events.exit();
        }
    }

    /// After every event: follows the settings if they are not the `old` ones
    /// any more, and tells the game what the player does.
    fn settle(&mut self, was_open : bool, old : Settings) {
        let Some((window, screen, menu)) = &mut self.open else { return };
        if self.settings != old {
            language::set(self.settings.english);
            apply(&self.settings, window, screen, &self.control);
            menu.set_error(self.settings.save(&self.path).err());
        }
        if self.settings.gap != old.gap {
            screen.resize_picture(book_size(self.settings.gap));
            self.screens.iter().for_each(|screens| screen.load(&book(screens, self.settings.gap)));
        }
        // Nothing that was pressed for the menu may reach the game
        if menu.is_open || was_open {
            self.fingers.clear();
            self.keys.clear();
            self.stale.clone_from(&self.pads);
        }
        if menu.is_open != was_open || self.settings != old {
            window.request_redraw();
        }
        let pads : Vec<Pad> = self.pads.iter().copied().filter(|pad| !self.stale.contains(pad)).collect();
        let held = held(&self.settings, &self.keys, &pads);
        self.mouse.into_iter().for_each(|mouse| follow(&mut self.fingers, &held, mouse));
        let place = screen.place();
        let pen = middle(self.fingers.iter().filter_map(|(_, at)| {
            let (x, y) = in_book(*at, place);
            pen(x, y, self.settings.gap)
        }));
        let mut shared = self.shared.0.lock().unwrap();
        shared.input = Input { pen, ..input(&held) };
        shared.paused = menu.is_open;
        self.control.fast.store(shared.input.fast, Relaxed);
        self.shared.1.notify_one();
    }
}

/// Does what the settings say, apart from the controls.
fn apply(settings : &Settings, window : &Window, screen : &Screen, control : &Control) {
    screen.set_smooth(settings.soft, settings.sharp, settings.text);
    control.volume.store(settings.volume, Relaxed);
    if window.fullscreen().is_some() != settings.full {
        // On the monitor where the window is
        window.set_fullscreen(settings.full.then_some(Fullscreen::Borderless(None)));
    }
}

/// Keeps the keys that are held. Returns whether this one switches between a
/// window and the whole monitor; then it does nothing in the game, where Enter
/// is a button.
fn key_changed(keys : &mut Vec<KeyCode>, code : KeyCode, is_down : bool) -> bool {
    let has_alt = keys.iter().any(|key| matches!(key, KeyCode::AltLeft | KeyCode::AltRight));
    let fills = is_down && (code == FULL || has_alt && matches!(code, KeyCode::Enter | KeyCode::NumpadEnter));
    keys.retain(|held| *held != code);
    if is_down && !fills {
        keys.push(code);
    }
    fills
}

/// What the held keys and buttons do.
fn held(settings : &Settings, keys : &[KeyCode], pads : &[Pad]) -> Vec<Action> {
    let keys = keys.iter().filter_map(|key| settings.action(*key));
    keys.chain(pads.iter().filter_map(|pad| settings.pad_action(*pad))).collect()
}

/// What the game gets of that, without the pen.
fn input(held : &[Action]) -> Input {
    let mut input = Input::default();
    for action in held {
        match action {
            Action::Button(button) => input.buttons |= button,
            Action::Lid => input.lid_closed = true,
            Action::Blow => input.blowing = true,
            Action::Fast => input.fast = true,
            Action::Press | Action::Pin | Action::Log => {}
        }
    }
    input
}

/// Moves the fingers that go where the mouse goes, and presses or lifts those
/// that belong to keys and buttons.
fn follow(fingers : &mut Vec<(Finger, PhysicalPosition<f64>)>, held : &[Action], mouse : PhysicalPosition<f64>) {
    fingers.iter_mut().filter(|(finger, _)| *finger == Finger::Mouse).for_each(|(_, at)| *at = mouse);
    press(fingers, Finger::KeyMouse, held.iter().any(|action| matches!(action, Action::Press)).then_some(mouse));
    let pinned = fingers.iter().find(|(finger, _)| *finger == Finger::KeyPinned).map_or(mouse, |(_, at)| *at);
    press(fingers, Finger::KeyPinned, held.iter().any(|action| matches!(action, Action::Pin)).then_some(pinned));
}

/// Where something in the window is after it was moved. It stays inside.
fn steered(at : PhysicalPosition<f64>, [x, y] : [f32; 2], size : PhysicalSize<u32>) -> PhysicalPosition<f64> {
    let inside = |at : f64, by : f32, size : u32| (at + by as f64).clamp(0.0, size.saturating_sub(1) as f64);
    PhysicalPosition::new(inside(at.x, x, size.width), inside(at.y, y, size.height))
}

/// Puts a finger down or moves it. Without a place it is lifted.
fn press(fingers : &mut Vec<(Finger, PhysicalPosition<f64>)>, finger : Finger, at : Option<PhysicalPosition<f64>>) {
    fingers.retain(|(other, _)| *other != finger);
    fingers.extend(at.map(|at| (finger, at)));
}

/// Opens the window in the middle of the monitor, as large as four fifths of
/// it. The pages are `gap` pixels apart.
fn open(events : &ActiveEventLoop, gap : u8) -> Result<(Arc<Window>, Screen, Painter), String> {
    let (book, widest) = (book_size(gap), book_size(HINGE));
    let monitor = events.primary_monitor().or_else(|| events.available_monitors().next()).ok_or("monitör yok")?;
    let room = monitor.size();
    let scale = crate::screen::place(book, (room.width * 4 / 5, room.height * 4 / 5)).scale.max(1.0);
    let size = PhysicalSize::new(book.0 as f32 * scale, book.1 as f32 * scale);
    let options = Window::default_attributes()
        .with_title("Hotel Dusk")
        .with_inner_size(size)
        .with_min_inner_size(PhysicalSize::new(widest.0, widest.1))
        .with_visible(false);
    let window = Arc::new(events.create_window(options).map_err(|e| e.to_string())?);
    let middle = |start : i32, room : u32, size : u32| start + (room as i32 - size as i32) / 2;
    let (corner, size) = (monitor.position(), window.outer_size());
    window.set_outer_position(PhysicalPosition::new(
        middle(corner.x, room.width, size.width),
        middle(corner.y, room.height, size.height),
    ));
    let (mut screen, painter) = Screen::new(window.clone(), book)?;
    // Black until the first picture is there
    screen.show(None)?;
    window.set_visible(true);
    Ok((window, screen, painter))
}

/// The place in the book for one in the window.
fn in_book(at : PhysicalPosition<f64>, place : Place) -> (f32, f32) {
    ((at.x as f32 - place.left) / place.scale, (at.y as f32 - place.top) / place.scale)
}

/// Hands pictures to the window, and holds the game back to the speed of the
/// console, or completely while the menu is open. `tell` lets the window know
/// about a new picture.
fn output(shared : Link, tell : impl Fn() + Send + 'static) -> Output {
    let mut next = Instant::now();
    Box::new(move |screens| {
        let is_fast = shared.0.lock().unwrap().input.fast;
        next += if is_fast { FRAME_TIME / FAST } else { FRAME_TIME };
        let now = Instant::now();
        if now > next + MAX_LATE {
            next = now;
        }
        std::thread::sleep(next.saturating_duration_since(now));
        let screens = screens.clone();
        let (shared, wake) = &*shared;
        shared.lock().unwrap().screens = Some(screens);
        tell();
        wake.wait_while(shared.lock().unwrap(), |shared| shared.paused).unwrap().input
    })
}

/// Writes picture number `frame` to a file, for looking at it without a window.
pub fn save_picture(path : String, frame : u32) -> Output {
    let mut count = 0;
    Box::new(move |screens| {
        count += 1;
        if count == frame && let Err(error) = std::fs::write(&path, bmp(&book(screens, THIN_GAP))) {
            eprintln!("{path} yazılamadı: {error}");
        }
        Input::default()
    })
}

/// The simplest kind of BMP file: 32 bits per pixel, first line at the top.
fn bmp(picture : &[Shown]) -> Vec<u8> {
    const HEADERS : u32 = 54;
    let size = picture.len() as u32 * 4;
    let mut file = b"BM".to_vec();
    let mut put = |value : u32| file.extend(value.to_le_bytes());
    // File header, then BITMAPINFOHEADER; a negative height means top to bottom
    let width = picture.len() / BOOK_HEIGHT;
    let sizes = [HEADERS + size, 0, HEADERS, 40, width as u32, (BOOK_HEIGHT as u32).wrapping_neg()];
    sizes.into_iter().chain([32 << 16 | 1, 0, size, 0, 0, 0, 0]).for_each(&mut put);
    picture.iter().map(|pixel| pixel.color).for_each(put);
    file
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(color : u32) -> Shown {
        Shown { color, ..Shown::default() }
    }

    /// The pen lands on the pixel that is drawn under the mouse, and only on
    /// the right page, with any gap.
    #[test]
    fn pen_matches_the_picture() {
        let screen = |n : u32| (0..(WIDTH * HEIGHT) as u32).map(|at| shown(n << 16 | at)).collect::<Vec<_>>();
        for (gap, line) in [(THIN_GAP, Some(LINE_COLOR)), (0, None), (HINGE, Some(0))] {
            let picture = book(&[screen(0), screen(1)], gap);
            let (width, right) = (book_width(gap), PAGE_WIDTH + gap as usize);
            assert_eq!(picture.len(), width * BOOK_HEIGHT);
            for (x, y) in [(right, 0), (width - 1, 255), (right + 58, 100)] {
                let (pen_x, pen_y) = pen(x as f32 + 0.5, y as f32 + 0.5, gap).unwrap();
                assert_eq!(picture[y * width + x].color, (1 << 16) + pen_y as u32 * 256 + pen_x as u32);
            }
            // The top left corner of the console is at the bottom left of a page
            assert_eq!((pen(right as f32, 255.0, gap), picture[255 * width].color), (Some((0, 0)), 0));
            let outside = [(right as f32 - 0.1, 10.0), (-1.0, 10.0), (width as f32, 10.0), (right as f32 + 8.0, 256.0)];
            assert_eq!(outside.map(|(x, y)| pen(x, y, gap)), [None; 4]);
            line.into_iter().for_each(|color| assert_eq!([picture[PAGE_WIDTH].color, picture[right - 1].color], [color; 2]));
        }
    }

    /// Two fingers feel like one in the middle, and each can be lifted alone.
    #[test]
    fn two_fingers() {
        let at = PhysicalPosition::new;
        let mut fingers = Vec::new();
        press(&mut fingers, Finger::Pinned, Some(at(1.0, 2.0)));
        press(&mut fingers, Finger::Mouse, Some(at(3.0, 4.0)));
        press(&mut fingers, Finger::Mouse, Some(at(5.0, 6.0)));
        assert!(fingers == [(Finger::Pinned, at(1.0, 2.0)), (Finger::Mouse, at(5.0, 6.0))]);
        press(&mut fingers, Finger::Pinned, None);
        assert!(fingers == [(Finger::Mouse, at(5.0, 6.0))]);
        let places = [(250, 48), (230, 144)];
        assert_eq!([2, 1, 0].map(|n| middle(places[..n].iter().copied())), [Some((240, 96)), Some((250, 48)), None]);
    }

    /// The pen of the gamepad goes with the mouse, its second finger does not,
    /// and both go up with their buttons.
    #[test]
    fn fingers_of_the_gamepad() {
        let at = PhysicalPosition::new;
        let mut fingers = Vec::new();
        follow(&mut fingers, &[Action::Pin, Action::Lid], at(1.0, 2.0));
        follow(&mut fingers, &[Action::Pin, Action::Press], at(3.0, 4.0));
        follow(&mut fingers, &[Action::Pin, Action::Press], at(5.0, 6.0));
        assert!(fingers == [(Finger::KeyMouse, at(5.0, 6.0)), (Finger::KeyPinned, at(1.0, 2.0))]);
        follow(&mut fingers, &[Action::Press], at(5.0, 6.0));
        assert!(fingers == [(Finger::KeyMouse, at(5.0, 6.0))]);
        follow(&mut fingers, &[], at(5.0, 6.0));
        assert!(fingers.is_empty());
        let steered = |motion| steered(at(10.0, 20.5), motion, PhysicalSize::new(100, 50));
        assert_eq!([steered([0.25, -0.5]), steered([-20.0, 99.0])], [at(10.25, 20.0), at(0.0, 49.0)]);
    }

    /// The mouse points at the same pixel in a window of any size.
    #[test]
    fn mouse_follows_the_size() {
        let place = Place { left : 100.0, top : 20.0, scale : 2.5 };
        let at = |x : f64, y : f64| in_book(PhysicalPosition::new(x, y), place);
        assert_eq!([at(100.0, 20.0), at(350.0, 145.0)], [(0.0, 0.0), (100.0, 50.0)]);
        assert_eq!(at(99.0, 20.0).0, -0.4);
    }

    fn link(input : Input, paused : bool) -> Link {
        Link::new((Mutex::new(Shared { screens : None, input, paused }), Condvar::new()))
    }

    /// While the menu is open the window gets one more picture, and the game
    /// waits. Then it goes on with the newest input.
    #[test]
    fn menu_stops_the_game() {
        let shared = link(Input::default(), true);
        let mut output = output(shared.clone(), || ());
        let game = std::thread::spawn(move || output(&[1, 2].map(|color| vec![shown(color); WIDTH * HEIGHT])));
        std::thread::sleep(5 * FRAME_TIME);
        assert!(!game.is_finished());
        let mut state = shared.0.lock().unwrap();
        assert!(state.screens.is_some());
        (state.paused, state.input.buttons) = (false, 5);
        shared.1.notify_one();
        drop(state);
        assert_eq!(game.join().unwrap().buttons, 5);
    }

    /// Alt and Enter fill the monitor, and Enter does not reach the game, also if
    /// Alt goes up first. Without Alt it does.
    #[test]
    fn alt_and_enter() {
        use KeyCode::{AltLeft, Enter, F11, KeyW};
        let mut keys = Vec::new();
        let steps = [(KeyW, true), (AltLeft, true), (Enter, true), (AltLeft, false), (Enter, false), (F11, true)];
        assert_eq!(steps.map(|(key, is_down)| key_changed(&mut keys, key, is_down)), [false, false, true, false, false, true]);
        assert_eq!(keys, [KeyW]);
        assert!(!key_changed(&mut keys, Enter, true));
        assert_eq!(keys, [KeyW, Enter]);
    }

    /// Several keys work together, also with the gamepad; one without an action
    /// does nothing.
    #[test]
    fn held_keys() {
        let settings = Settings::default();
        let held = [KeyCode::KeyF, KeyCode::KeyG, KeyCode::Space, KeyCode::ArrowUp, KeyCode::KeyW];
        let input = |keys : &[KeyCode], pads : &[Pad]| input(&super::held(&settings, keys, pads));
        assert!(input(&held, &[]) == Input { buttons : 1 << 0 | 1 << 4, lid_closed : true, ..Input::default() });
        assert!(input(&[KeyCode::KeyM], &[]) == Input { blowing : true, ..Input::default() });
        let both = input(&[KeyCode::ArrowUp], &[Pad::South, Pad::DPadUp, Pad::Mode]);
        assert!(both == Input { buttons : 1 << 0 | 1 << 4, ..Input::default() });
    }

    /// The game waits for the speed of the console, and gets the input.
    #[test]
    fn output_keeps_the_speed() {
        let input = Input { pen : Some((3, 4)), buttons : 5, ..Input::default() };
        let shared = link(input, false);
        let mut output = output(shared.clone(), || ());
        let screens = [1, 2].map(|color| vec![shown(color); WIDTH * HEIGHT]);
        let start = Instant::now();
        assert!((0..6).all(|_| output(&screens) == input));
        assert!(start.elapsed() >= 5 * FRAME_TIME);
        let picture = book(&shared.0.lock().unwrap().screens.take().unwrap(), 0);
        assert_eq!([picture[PAGE_WIDTH - 1], picture[PAGE_WIDTH]], [1, 2].map(shown));
    }

    /// Faster while the player wants it, but not as fast as the PC can.
    #[test]
    fn faster() {
        let shared = link(Input { fast : true, ..Input::default() }, false);
        let mut output = output(shared, || ());
        let screens = [1, 2].map(|color| vec![shown(color); WIDTH * HEIGHT]);
        let start = Instant::now();
        (0..13).for_each(|_| _ = output(&screens));
        assert!((4 * FRAME_TIME..9 * FRAME_TIME).contains(&start.elapsed()), "{:?}", start.elapsed());
    }

    /// The size fields of the file are right.
    #[test]
    fn bmp_size() {
        let pixels = book_width(THIN_GAP) * BOOK_HEIGHT;
        let file = bmp(&vec![shown(0); pixels]);
        assert_eq!(&file[18..22], &(book_width(THIN_GAP) as u32).to_le_bytes()[..]);
        assert_eq!((file.len(), &file[2..6]), (54 + pixels * 4, &(file.len() as u32).to_le_bytes()[..]));
    }
}
