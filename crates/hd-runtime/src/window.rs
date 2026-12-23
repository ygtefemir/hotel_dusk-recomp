//! The window: both screens next to each other, the mouse as the pen
//! and the keyboard as the buttons.
//!
//! The console is held like a book, turned by 90 degrees: the upper screen is
//! the left page and the touch screen the right one.

use crate::screen::{Place, Screen};
use hd_runtime::gpu::Painter;
use hd_runtime::video::{HEIGHT, Input, Output, Pen, Screens, Shown, WIDTH};
use std::sync::{Arc, Mutex};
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

/// Keys by their place on the keyboard, not by what is printed on them, and
/// the buttons they press. GBATEK, "GBA Keypad Input"; X and Y come
/// after those. A button for a direction is the one that points there while
/// the console is held like a book.
const KEYS : [(KeyCode, u16); 13] = [
    (KeyCode::KeyX, 1 << 0),         // A
    (KeyCode::KeyZ, 1 << 1),         // B
    (KeyCode::ShiftLeft, 1 << 2),    // SELECT
    (KeyCode::ShiftRight, 1 << 2),
    (KeyCode::Enter, 1 << 3),        // START
    (KeyCode::ArrowUp, 1 << 4),      // right
    (KeyCode::ArrowDown, 1 << 5),    // left
    (KeyCode::ArrowLeft, 1 << 6),    // up
    (KeyCode::ArrowRight, 1 << 7),   // down
    (KeyCode::KeyW, 1 << 8),         // R
    (KeyCode::KeyQ, 1 << 9),         // L
    (KeyCode::KeyS, 1 << 10),        // X
    (KeyCode::KeyA, 1 << 11),        // Y
];

/// Keeps the console closed while it is held. Some puzzles want that.
const LID : KeyCode = KeyCode::Space;
/// Blows into the microphone.
const BLOW : KeyCode = KeyCode::KeyM;

/// Shared by the window and the game, which run in threads of their own.
struct Shared {
    /// A finished picture that is not in the window yet.
    screens : Option<Screens>,
    input : Input,
}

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
/// painter for its 3D scenes. Ends the program when the window is closed.
pub fn run(game : impl FnOnce(Output, Painter) -> Result<(), String> + Send + 'static) -> Result<(), String> {
    let events = EventLoop::with_user_event().build().map_err(|e| e.to_string())?;
    let shared = Arc::new(Mutex::new(Shared { screens : None, input : Input::default() }));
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
        start : Some(Box::new(start)),
        game : None,
        open : None,
        mouse : None,
        held : false,
        buttons : 0,
        lid_closed : false,
        blowing : false,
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
    shared : Arc<Mutex<Shared>>,
    /// Starts the game, as soon as the window is open.
    start : Option<Box<dyn FnOnce(Painter) -> Game>>,
    game : Option<Game>,
    open : Option<(Arc<Window>, Screen)>,
    /// In pixels of the window.
    mouse : Option<PhysicalPosition<f64>>,
    held : bool,
    buttons : u16,
    lid_closed : bool,
    blowing : bool,
    result : Result<(), String>,
    ended : bool,
}

impl ApplicationHandler<Event> for Book {
    /// Comes once, when the program may open windows.
    fn resumed(&mut self, events : &ActiveEventLoop) {
        match open(events) {
            Ok((window, screen, painter)) => {
                self.open = Some((window, screen));
                self.game = self.start.take().map(|start| start(painter));
            }
            Err(error) => self.stop(events, Err(format!("pencere açılamadı: {error}"))),
        }
    }

    fn user_event(&mut self, events : &ActiveEventLoop, event : Event) {
        match event {
            Event::Picture => self.open.iter().for_each(|(window, _)| window.request_redraw()),
            Event::Ended => {
                self.ended = true;
                events.exit();
            }
        }
    }

    fn window_event(&mut self, events : &ActiveEventLoop, _ : WindowId, event : WindowEvent) {
        let Some((window, screen)) = &mut self.open else { return };
        match event {
            WindowEvent::CloseRequested => events.exit(),
            WindowEvent::Resized(size) => {
                screen.resize(size.width, size.height);
                window.request_redraw();
            }
            WindowEvent::RedrawRequested => {
                // Turning the pages takes a while; the game does not wait for it
                let screens = self.shared.lock().unwrap().screens.take();
                screens.iter().for_each(|screens| screen.load(&book(screens)));
                if let Err(error) = screen.show() {
                    self.stop(events, Err(error));
                }
                return;
            }
            WindowEvent::CursorMoved { position, .. } => self.mouse = Some(position),
            WindowEvent::MouseInput { state, button : MouseButton::Left, .. } => self.held = state.is_pressed(),
            // A finger on the monitor
            WindowEvent::Touch(touch) => {
                self.mouse = Some(touch.location);
                self.held = matches!(touch.phase, TouchPhase::Started | TouchPhase::Moved);
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let PhysicalKey::Code(code) = event.physical_key else { return };
                let pressed = event.state.is_pressed();
                match code {
                    LID => self.lid_closed = pressed,
                    BLOW => self.blowing = pressed,
                    _ => {
                        let Some((_, button)) = KEYS.iter().find(|(key, _)| *key == code) else { return };
                        self.buttons = if pressed { self.buttons | button } else { self.buttons & !button };
                    }
                }
            }
            // Other windows get to know when the keys go up
            WindowEvent::Focused(false) => {
                (self.held, self.buttons, self.lid_closed, self.blowing) = (false, 0, false, false);
            }
            _ => return,
        }
        let pen = self.mouse.filter(|_| self.held).and_then(|mouse| {
            let (x, y) = in_book(mouse, screen.place());
            pen(x, y)
        });
        self.shared.lock().unwrap().input = Input { pen, buttons : self.buttons, lid_closed : self.lid_closed, blowing : self.blowing };
    }
}

impl Book {
    fn stop(&mut self, events : &ActiveEventLoop, result : Result<(), String>) {
        self.result = result;
        events.exit();
    }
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
    let (screen, painter) = Screen::new(window.clone(), book)?;
    // Black until the first picture is there
    screen.show()?;
    window.set_visible(true);
    Ok((window, screen, painter))
}

/// The place in the book for one in the window.
fn in_book(at : PhysicalPosition<f64>, place : Place) -> (f32, f32) {
    ((at.x as f32 - place.left) / place.scale, (at.y as f32 - place.top) / place.scale)
}

/// Hands pictures to the window, and holds the game back to the speed of the
/// console. `tell` lets the window know about a new picture.
fn output(shared : Arc<Mutex<Shared>>, tell : impl Fn() + Send + 'static) -> Output {
    let mut next = Instant::now();
    Box::new(move |screens| {
        next += FRAME_TIME;
        let now = Instant::now();
        if now > next + MAX_LATE {
            next = now;
        }
        std::thread::sleep(next.saturating_duration_since(now));
        let screens = screens.clone();
        let input = {
            let mut shared = shared.lock().unwrap();
            shared.screens = Some(screens);
            shared.input
        };
        tell();
        input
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

    /// The mouse points at the same pixel in a window of any size.
    #[test]
    fn mouse_follows_the_size() {
        let place = Place { left : 100.0, top : 20.0, scale : 2.5 };
        let at = |x : f64, y : f64| in_book(PhysicalPosition::new(x, y), place);
        assert_eq!([at(100.0, 20.0), at(350.0, 145.0)], [(0.0, 0.0), (100.0, 50.0)]);
        assert_eq!(at(99.0, 20.0).0, -0.4);
    }

    /// The game waits for the speed of the console, and gets the input.
    #[test]
    fn output_keeps_the_speed() {
        let input = Input { pen : Some((3, 4)), buttons : 5, ..Input::default() };
        let shared = Arc::new(Mutex::new(Shared { screens : None, input }));
        let mut output = output(shared.clone(), || ());
        let screens = [1, 2].map(|color| vec![shown(color); WIDTH * HEIGHT]);
        let start = Instant::now();
        assert!((0..6).all(|_| output(&screens) == input));
        assert!(start.elapsed() >= 5 * FRAME_TIME);
        let picture = book(&shared.lock().unwrap().screens.take().unwrap());
        assert_eq!([picture[PAGE_WIDTH - 1], picture[PAGE_WIDTH + GAP]], [1, 2].map(shown));
    }

    /// The size fields of the file are right.
    #[test]
    fn bmp_size() {
        let file = bmp(&vec![shown(0); BOOK_WIDTH * BOOK_HEIGHT]);
        assert_eq!((file.len(), &file[2..6]), (54 + BOOK_WIDTH * BOOK_HEIGHT * 4, &(file.len() as u32).to_le_bytes()[..]));
    }
}
