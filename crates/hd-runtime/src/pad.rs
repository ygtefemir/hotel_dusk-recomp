//! The gamepad. Source of the calls: docs.rs/gilrs.

use crate::controls::PADS;
use gilrs::{Axis, Button, Gamepad, Gilrs};

/// How far the stick has to be moved. Two directions at once are possible.
const FAR : f32 = 0.5;

/// Calls `tell` with all buttons that are held whenever that changes, in a
/// thread of its own, until it returns false. A PC where this does not work
/// can still be played with the mouse and the keyboard.
pub fn watch(tell : impl Fn(Vec<Button>) -> bool + Send + 'static) {
    std::thread::spawn(move || {
        let mut pads = match Gilrs::new() {
            Ok(pads) => pads,
            Err(error) => return eprintln!("gamepad kullanılamıyor: {error}"),
        };
        let mut old = Vec::new();
        while pads.next_event_blocking(None).is_some() {
            // The library keeps in mind what the events said
            let held = held(|button| pads.gamepads().any(|(_, pad)| is_held(&pad, button)));
            if held != old && !tell(held.clone()) {
                return;
            }
            old = held;
        }
    });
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
}
