//! The gamepad. Source of the calls: docs.rs/gilrs.

use crate::controls::PADS;
use gilrs::{Axis, Button, Gamepad, Gilrs};
use hd_runtime::say;
use std::time::{Duration, Instant};

/// How far the stick has to be moved. Two directions at once are possible.
const FAR : f32 = 0.5;

/// A resting stick is never exactly in the middle.
const REST : f32 = 0.15;

/// How often the pen moves.
const TICK : Duration = Duration::from_millis(8);

/// What the player does with it.
pub struct State {
    /// The buttons that are held.
    pub held : Vec<Button>,
    /// How far the right stick moved the pen since the last time, to the right
    /// and down. Held as far as possible it is 1 in a second.
    pub motion : [f32; 2],
}

/// Calls `tell` whenever the player does something, in a thread of its own,
/// until it returns false. A PC where this does not work can still be played
/// with the mouse and the keyboard.
pub fn watch(tell : impl Fn(State) -> bool + Send + 'static) {
    std::thread::spawn(move || {
        let mut pads = match Gilrs::new() {
            Ok(pads) => pads,
            Err(error) => return eprintln!("{}", say!("gamepad kullanılamıyor: {error}", "no gamepads: {error}")),
        };
        let (mut old, mut speed, mut last) = (Vec::new(), [0.0; 2], Instant::now());
        loop {
            // While the stick is held nothing new happens, but the pen moves
            let moves = speed != [0.0; 2];
            if pads.next_event_blocking(moves.then_some(TICK)).is_none() && !moves {
                return;
            }
            // The library keeps in mind what the events said
            let held = held(|button| pads.gamepads().any(|(_, pad)| is_held(&pad, button)));
            let time = last.elapsed();
            if held == old && moves && time < TICK {
                continue; // the stick sends events faster than anybody can see
            }
            let motion = speed.map(|speed| speed * time.as_secs_f32());
            if (held != old || moves) && !tell(State { held : held.clone(), motion }) {
                return;
            }
            let sticks = pads.gamepads().map(|(_, pad)| pen_speed([Axis::RightStickX, Axis::RightStickY].map(|axis| pad.value(axis))));
            speed = sticks.into_iter().find(|speed| *speed != [0.0; 2]).unwrap_or_default();
            (old, last) = (held, Instant::now());
        }
    });
}

/// Slow near the middle, so that small things can be hit. Up is positive for
/// the stick, but down for the pen.
fn pen_speed([x, y] : [f32; 2]) -> [f32; 2] {
    let far = x.hypot(y);
    if far < REST { [0.0; 2] } else { [x * far, -y * far] }
}

fn held(is_held : impl Fn(Button) -> bool) -> Vec<Button> {
    PADS.iter().map(|(button, _)| *button).filter(|button| is_held(*button)).collect()
}

/// The left stick does the same as the four buttons for the directions.
fn is_held(pad : &Gamepad, button : Button) -> bool {
    pad.is_pressed(button) || points_to(button, [Axis::LeftStickX, Axis::LeftStickY].map(|axis| pad.value(axis)))
}

/// Up and right are positive.
fn points_to(button : Button, [x, y] : [f32; 2]) -> bool {
    match button {
        Button::DPadUp => y > FAR,
        Button::DPadDown => y < -FAR,
        Button::DPadLeft => x < -FAR,
        Button::DPadRight => x > FAR,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A resting stick is never exactly in the middle.
    #[test]
    fn stick() {
        let buttons = |stick| held(|button| points_to(button, stick));
        assert_eq!(buttons([0.2, -0.3]), []);
        assert_eq!(buttons([0.0, 1.0]), [Button::DPadUp]);
        assert_eq!(buttons([-0.7, -0.7]), [Button::DPadDown, Button::DPadLeft]);
    }

    /// The pen stands still, creeps or runs, and goes up when the stick does.
    #[test]
    fn pen() {
        assert_eq!(pen_speed([0.1, -0.1]), [0.0, 0.0]);
        assert_eq!(pen_speed([0.5, 0.0]), [0.25, 0.0]);
        assert_eq!(pen_speed([0.0, 1.0]), [0.0, -1.0]);
    }
}
