//! The window: both screens next to each other, the mouse as the pen (the right
//! button is a second finger) and the keyboard as the buttons. F1 opens a menu
//! over it.
//!
//! The console is held like a book, turned by 90 degrees: the upper screen is
//! the left page and the touch screen the right one.

use crate::controls::{Action, Settings};
use crate::menu::Menu;
use crate::screen::{Place, Screen};
use hd_runtime::gpu::Painter;
use hd_runtime::video::{HEIGHT, Input, Output, Pen, Screens, Shown, WIDTH};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{MouseButton, TouchPhase, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};

/// Size of a page, which is a screen on its side.
const PAGE_WIDTH : usize = HEIGHT;
const BOOK_WIDTH : usize = 2 * PAGE_WIDTH + GAP;
const BOOK_HEIGHT : usize = WIDTH;

/// A thin line between the pages. The game places a picture that covers both
/// pages 256 pixels apart, not 192, and never draws the part behind the hinge
/// of the console: such pictures only line up with a gap of 64, which is too
/// wide to look good.
const GAP : usize = 4;
const GAP_COLOR : u32 = 0x20_2020;

/// GBATEK, "DS Video Stuff": 59.8261 pictures per second.
const FRAME_TIME : Duration = Duration::from_nanos(16_715_113);

/// The game makes up for a delay up to this by a few faster pictures, because
/// the speakers do not wait for it. A longer one is only a pause.
const MAX_LATE : Duration = Duration::from_millis(50);

/// The pixel of the console at a place in the book: which screen, x and y.
/// None between the pages.
fn console_pixel(x : usize, y : usize) -> Option<(usize, usize, usize)> {
    let (screen, across) = (x / (PAGE_WIDTH + GAP), x % (PAGE_WIDTH + GAP));
    (across < PAGE_WIDTH).then_some((screen, WIDTH - 1 - y, across))
}

/// Both screens as the two pages of a book.
fn book(screens : &Screens) -> Vec<Shown> {
    let gap = Shown { color : GAP_COLOR, ..Shown::default() };
    let pixels = (0..BOOK_HEIGHT).flat_map(|y| (0..BOOK_WIDTH).map(move |x| console_pixel(x, y)));
    pixels.map(|pixel| pixel.map_or(gap, |(screen, x, y)| screens[screen][y * WIDTH + x])).collect()
}

/// What the pen does if the mouse button is pressed at this place.
fn pen(x : f32, y : f32) -> Pen {
    let inside = (0.0..BOOK_WIDTH as f32).contains(&x) && (0.0..BOOK_HEIGHT as f32).contains(&y);
    let (screen, x, y) = inside.then(|| console_pixel(x as usize, y as usize))??;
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

/// What the game tells the window.
enum Event {
    Picture,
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
/// settings of the player are in the file `path`.
pub fn run(path : PathBuf, game : impl FnOnce(Output, Painter) -> Result<(), String> + Send + 'static) -> Result<(), String> {
    let events = EventLoop::with_user_event().build().map_err(|e| e.to_string())?;
    let shared = Link::new((Mutex::new(Shared { screens : None, input : Input::default(), paused : false }), Condvar::new()));
    let (proxy, end) = (events.create_proxy(), End(events.create_proxy()));
    let output = output(shared.clone(), move || {
        let _ = proxy.send_event(Event::Picture);
    });
    let start = move |painter| {
        std::thread::spawn(move || {
            let _end = end;
            game(output, painter)
        })
    };

    let mut book = Book {
        shared,
        settings : Settings::open(&path),
        path,
        start : Some(Box::new(start)),
        game : None,
        open : None,
        mouse : None,
        fingers : Vec::new(),
        keys : Vec::new(),
        result : Ok(()),
        ended : false,
    };
    events.run_app(&mut book).map_err(|e| e.to_string())?;
    book.result?;
    if let Some(game) = book.game.filter(|_| book.ended) {
        return game.join().unwrap_or_else(|_| Err("oyun durdu".into()));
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
    /// Starts the game, as soon as the window is open.
    start : Option<Box<dyn FnOnce(Painter) -> Game>>,
    game : Option<Game>,
    open : Option<(Arc<Window>, Screen, Menu)>,
    /// In pixels of the window.
    mouse : Option<PhysicalPosition<f64>>,
    /// Where they press, in pixels of the window.
    fingers : Vec<(Finger, PhysicalPosition<f64>)>,
    /// The keys that are held.
    keys : Vec<KeyCode>,
    result : Result<(), String>,
    ended : bool,
}

impl ApplicationHandler<Event> for Book {
    /// Comes once, when the program may open windows.
    fn resumed(&mut self, events : &ActiveEventLoop) {
        match open(events) {
            Ok((window, screen, painter)) => {
                screen.set_soft(self.settings.soft);
                let menu = Menu::new(&window);
                self.open = Some((window, screen, menu));
                self.game = self.start.take().map(|start| start(painter));
            }
            Err(error) => {
                self.result = Err(format!("pencere açılamadı: {error}"));
                events.exit();
            }
        }
    }

    fn user_event(&mut self, events : &ActiveEventLoop, event : Event) {
        match event {
            Event::Picture => self.open.iter().for_each(|(window, ..)| window.request_redraw()),
            Event::Ended => {
                self.ended = true;
                events.exit();
            }
        }
    }

    fn window_event(&mut self, events : &ActiveEventLoop, _ : WindowId, event : WindowEvent) {
        let Some((window, screen, menu)) = &mut self.open else { return };
        let (was_open, old) = (menu.is_open, self.settings.clone());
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
                screens.iter().for_each(|screens| screen.load(&book(screens)));
                let drawing = menu.is_open.then(|| menu.draw(window, &mut self.settings));
                if let Err(error) = screen.show(drawing) {
                    self.result = Err(error);
                    events.exit();
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.mouse = Some(position);
                self.fingers.iter_mut().filter(|(finger, _)| *finger == Finger::Mouse).for_each(|(_, at)| *at = position);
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
                self.keys.retain(|held| *held != code);
                if key.state.is_pressed() {
                    self.keys.push(code);
                }
                if code == MENU && key.state.is_pressed() && !key.repeat {
                    menu.set_open(!menu.is_open);
                }
            }
            // Other windows get to know when the keys go up
            WindowEvent::Focused(false) => {
                self.fingers.clear();
                self.keys.clear();
            }
            _ => {}
        }
        if self.settings != old {
            screen.set_soft(self.settings.soft);
            menu.set_error(self.settings.save(&self.path).err());
        }
        // Nothing that was pressed for the menu may reach the game
        if menu.is_open || was_open {
            self.fingers.clear();
            self.keys.clear();
        }
        if menu.is_open != was_open || self.settings != old {
            window.request_redraw();
        }
        let place = screen.place();
        let pen = middle(self.fingers.iter().filter_map(|(_, at)| {
            let (x, y) = in_book(*at, place);
            pen(x, y)
        }));
        let mut shared = self.shared.0.lock().unwrap();
        shared.input = Input { pen, ..input(&self.settings, &self.keys) };
        shared.paused = menu.is_open;
        self.shared.1.notify_one();
    }
}

/// What the held keys do.
fn input(settings : &Settings, keys : &[KeyCode]) -> Input {
    let mut input = Input::default();
    for action in keys.iter().filter_map(|key| settings.action(*key)) {
        match action {
            Action::Button(button) => input.buttons |= button,
            Action::Lid => input.lid_closed = true,
            Action::Blow => input.blowing = true,
        }
    }
    input
}

/// Puts a finger down or moves it. Without a place it is lifted.
fn press(fingers : &mut Vec<(Finger, PhysicalPosition<f64>)>, finger : Finger, at : Option<PhysicalPosition<f64>>) {
    fingers.retain(|(other, _)| *other != finger);
    fingers.extend(at.map(|at| (finger, at)));
}

/// Opens the window in the middle of the monitor, as large as four fifths of
/// it.
fn open(events : &ActiveEventLoop) -> Result<(Arc<Window>, Screen, Painter), String> {
    let book = (BOOK_WIDTH as u32, BOOK_HEIGHT as u32);
    let monitor = events.primary_monitor().or_else(|| events.available_monitors().next()).ok_or("monitör yok")?;
    let room = monitor.size();
    let scale = crate::screen::place(book, (room.width * 4 / 5, room.height * 4 / 5)).scale.max(1.0);
    let size = PhysicalSize::new(book.0 as f32 * scale, book.1 as f32 * scale);
    let options = Window::default_attributes()
        .with_title("Hotel Dusk")
        .with_inner_size(size)
        .with_min_inner_size(PhysicalSize::new(book.0, book.1))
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
        next += FRAME_TIME;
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
        if count == frame && let Err(error) = std::fs::write(&path, bmp(&book(screens))) {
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
    let sizes = [HEADERS + size, 0, HEADERS, 40, BOOK_WIDTH as u32, (BOOK_HEIGHT as u32).wrapping_neg()];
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
    /// the right page.
    #[test]
    fn pen_matches_the_picture() {
        let screen = |n : u32| (0..(WIDTH * HEIGHT) as u32).map(|at| shown(n << 16 | at)).collect::<Vec<_>>();
        let picture = book(&[screen(0), screen(1)]);
        let right = PAGE_WIDTH + GAP;
        for (x, y) in [(right, 0), (BOOK_WIDTH - 1, 255), (right + 58, 100)] {
            let (pen_x, pen_y) = pen(x as f32 + 0.5, y as f32 + 0.5).unwrap();
            assert_eq!(picture[y * BOOK_WIDTH + x].color, (1 << 16) + pen_y as u32 * 256 + pen_x as u32);
        }
        // The top left corner of the console is at the bottom left of a page
        assert_eq!((pen(right as f32, 255.0), picture[255 * BOOK_WIDTH].color), (Some((0, 0)), 0));
        let outside = [(right as f32 - 0.1, 10.0), (-1.0, 10.0), (BOOK_WIDTH as f32, 10.0), (right as f32 + 8.0, 256.0)];
        assert_eq!(outside.map(|(x, y)| pen(x, y)), [None; 4]);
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

    /// Several keys work together; one without an action does nothing.
    #[test]
    fn held_keys() {
        let settings = Settings::default();
        let held = [KeyCode::KeyX, KeyCode::KeyG, KeyCode::Space, KeyCode::ArrowUp];
        assert!(input(&settings, &held) == Input { buttons : 1 << 0 | 1 << 4, lid_closed : true, ..Input::default() });
        assert!(input(&settings, &[KeyCode::KeyM]) == Input { blowing : true, ..Input::default() });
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
        let picture = book(&shared.0.lock().unwrap().screens.take().unwrap());
        assert_eq!([picture[PAGE_WIDTH - 1], picture[PAGE_WIDTH + GAP]], [1, 2].map(shown));
    }

    /// The size fields of the file are right.
    #[test]
    fn bmp_size() {
        let file = bmp(&vec![shown(0); BOOK_WIDTH * BOOK_HEIGHT]);
        assert_eq!((file.len(), &file[2..6]), (54 + BOOK_WIDTH * BOOK_HEIGHT * 4, &(file.len() as u32).to_le_bytes()[..]));
    }
}
