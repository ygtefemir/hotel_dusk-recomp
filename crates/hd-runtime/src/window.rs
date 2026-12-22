//! The window: both screens next to each other, the mouse as the pen
//! and the keyboard as the buttons.
//!
//! The console is held like a book, turned by 90 degrees: the upper screen is
//! the left page and the touch screen the right one.

use hd_runtime::video::{HEIGHT, Input, Output, Pen, WIDTH};
use minifb::{Key, MouseButton, MouseMode, Scale, Window, WindowOptions};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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
fn book(screens : &[Vec<u32>; 2]) -> Vec<u32> {
    let pixels = (0..BOOK_HEIGHT).flat_map(|y| (0..BOOK_WIDTH).map(move |x| console_pixel(x, y)));
    pixels.map(|pixel| pixel.map_or(GAP_COLOR, |(screen, x, y)| screens[screen][y * WIDTH + x])).collect()
}

/// What the pen does if the mouse button is pressed at this place.
fn pen(x : f32, y : f32) -> Pen {
    let inside = (0.0..BOOK_WIDTH as f32).contains(&x) && (0.0..BOOK_HEIGHT as f32).contains(&y);
    let (screen, x, y) = inside.then(|| console_pixel(x as usize, y as usize))??;
    (screen == 1).then_some((x as u8, y as u8))
}

/// Keys and the buttons they press. GBATEK, "GBA Keypad Input"; X and Y come
/// after those. A button for a direction is the one that points there while
/// the console is held like a book.
const KEYS : [(Key, u16); 13] = [
    (Key::X, 1 << 0),          // A
    (Key::Z, 1 << 1),          // B
    (Key::LeftShift, 1 << 2),  // SELECT
    (Key::RightShift, 1 << 2),
    (Key::Enter, 1 << 3),      // START
    (Key::Up, 1 << 4),         // right
    (Key::Down, 1 << 5),       // left
    (Key::Left, 1 << 6),       // up
    (Key::Right, 1 << 7),      // down
    (Key::W, 1 << 8),          // R
    (Key::Q, 1 << 9),          // L
    (Key::S, 1 << 10),         // X
    (Key::A, 1 << 11),         // Y
];

/// Shared by the window and the game, which run in threads of their own.
struct Shared {
    picture : Vec<u32>,
    input : Input,
}

/// Opens the window and runs `game` with the output for its pictures. Ends
/// the program when the window is closed.
pub fn run(game : impl FnOnce(Output) -> Result<(), String> + Send + 'static) -> Result<(), String> {
    let shared = Arc::new(Mutex::new(Shared { picture : vec![0; BOOK_WIDTH * BOOK_HEIGHT], input : Input::default() }));
    let output = output(shared.clone());
    let options = WindowOptions { scale : Scale::X2, ..WindowOptions::default() };
    let mut window =
        Window::new("Hotel Dusk", BOOK_WIDTH, BOOK_HEIGHT, options).map_err(|e| format!("pencere açılamadı: {e}"))?;
    window.set_target_fps(120); // so that the mouse is read often enough
    let game = std::thread::spawn(move || game(output));

    while window.is_open() && !game.is_finished() {
        let touched = window.get_mouse_pos(MouseMode::Discard).filter(|_| window.get_mouse_down(MouseButton::Left));
        let pressed = KEYS.iter().filter(|(key, _)| window.is_key_down(*key));
        let buttons = pressed.fold(0, |all, (_, button)| all | button);
        let picture = {
            let mut shared = shared.lock().unwrap();
            shared.input = Input { pen : touched.and_then(|(x, y)| pen(x, y)), buttons };
            shared.picture.clone()
        };
        window.update_with_buffer(&picture, BOOK_WIDTH, BOOK_HEIGHT).map_err(|e| e.to_string())?;
    }
    if game.is_finished() {
        return game.join().unwrap_or_else(|_| Err("oyun durdu".into()));
    }
    std::process::exit(0) // the game never ends by itself
}

/// Hands pictures to the window, and holds the game back to the speed of the
/// console.
fn output(shared : Arc<Mutex<Shared>>) -> Output {
    let mut next = Instant::now();
    Box::new(move |screens| {
        let picture = book(screens);
        next += FRAME_TIME;
        let now = Instant::now();
        if now > next + MAX_LATE {
            next = now;
        }
        std::thread::sleep(next.saturating_duration_since(now));
        let mut shared = shared.lock().unwrap();
        shared.picture = picture;
        shared.input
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
fn bmp(picture : &[u32]) -> Vec<u8> {
    const HEADERS : u32 = 54;
    let size = picture.len() as u32 * 4;
    let mut file = b"BM".to_vec();
    let mut put = |value : u32| file.extend(value.to_le_bytes());
    // File header, then BITMAPINFOHEADER; a negative height means top to bottom
    let sizes = [HEADERS + size, 0, HEADERS, 40, BOOK_WIDTH as u32, (BOOK_HEIGHT as u32).wrapping_neg()];
    sizes.into_iter().chain([32 << 16 | 1, 0, size, 0, 0, 0, 0]).for_each(&mut put);
    picture.iter().copied().for_each(put);
    file
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pen lands on the pixel that is drawn under the mouse, and only on
    /// the right page.
    #[test]
    fn pen_matches_the_picture() {
        let screen = |n : u32| (0..(WIDTH * HEIGHT) as u32).map(|at| n << 16 | at).collect::<Vec<_>>();
        let picture = book(&[screen(0), screen(1)]);
        let right = PAGE_WIDTH + GAP;
        for (x, y) in [(right, 0), (BOOK_WIDTH - 1, 255), (right + 58, 100)] {
            let (pen_x, pen_y) = pen(x as f32 + 0.5, y as f32 + 0.5).unwrap();
            assert_eq!(picture[y * BOOK_WIDTH + x], (1 << 16) + pen_y as u32 * 256 + pen_x as u32);
        }
        // The top left corner of the console is at the bottom left of a page
        assert_eq!((pen(right as f32, 255.0), picture[255 * BOOK_WIDTH]), (Some((0, 0)), 0));
        let outside = [(right as f32 - 0.1, 10.0), (-1.0, 10.0), (BOOK_WIDTH as f32, 10.0), (right as f32 + 8.0, 256.0)];
        assert_eq!(outside.map(|(x, y)| pen(x, y)), [None; 4]);
    }

    /// The game waits for the speed of the console, and gets the input.
    #[test]
    fn output_keeps_the_speed() {
        let input = Input { pen : Some((3, 4)), buttons : 5 };
        let shared = Arc::new(Mutex::new(Shared { picture : Vec::new(), input }));
        let mut output = output(shared.clone());
        let screens = [vec![1; WIDTH * HEIGHT], vec![2; WIDTH * HEIGHT]];
        let start = Instant::now();
        assert!((0..6).all(|_| output(&screens) == input));
        assert!(start.elapsed() >= 5 * FRAME_TIME);
        let picture = &shared.lock().unwrap().picture;
        assert_eq!([picture[PAGE_WIDTH - 1], picture[PAGE_WIDTH + GAP]], [1, 2]);
    }

    /// The size fields of the file are right.
    #[test]
    fn bmp_size() {
        let file = bmp(&vec![0; BOOK_WIDTH * BOOK_HEIGHT]);
        assert_eq!((file.len(), &file[2..6]), (54 + BOOK_WIDTH * BOOK_HEIGHT * 4, &(file.len() as u32).to_le_bytes()[..]));
    }
}
