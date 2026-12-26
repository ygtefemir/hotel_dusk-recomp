//! The menu over the game, opened with F1: which key does what, how the
//! pictures look and how loud it is. Source of the calls: docs.rs/egui and docs.rs/egui-winit.

use crate::controls::{self, ACTIONS, Key, Settings};
use crate::screen::Drawing;
use egui::{Align2, Area, Color32, Event, Frame, Grid, Id, Modal, Modifiers, PointerButton, Pos2, RichText, ScrollArea, Slider, Ui, ViewportId, vec2};
use egui_winit::State;
use gilrs::Button as Pad;
use hd_runtime::dialogue::Log;
use hd_runtime::puzzle::SkipButton;
use hd_runtime::say;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};
use winit::dpi::PhysicalPosition;
use winit::event::WindowEvent;
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::window::Window;

/// Between the rows, and between the columns.
const SPACING : [f32; 2] = [16.0, 8.0];

/// Wide enough for the longest text, so that nothing moves when a key changes.
const COLUMN : f32 = 96.0;

/// How wide the list of what was said is, and how large its letters are.
const LOG_WIDTH : f32 = 640.0;
const LOG_LETTERS : f32 = 18.0;

/// Of the people in that list.
const NAME_COLOR : Color32 = Color32::from_rgb(255, 173, 115);

/// Around the menu.
const MARGIN : i8 = 16;

/// So long the game begins with a hint about the menu, and so long the hint takes
/// to disappear after that.
const HINT_TIME : Duration = Duration::from_secs(10);
const HINT_FADE : Duration = Duration::from_secs(2);
/// How well it can be seen, from 0 to 1.
const HINT_OPACITY : f32 = 0.8;

pub struct Menu {
    pub is_open : bool,
    /// When the hint appeared.
    hint_start : Option<Instant>,
    /// The player has found the menu and needs no hint.
    is_known : bool,
    page : Page,
    /// Translates the events of the window for egui.
    state : State,
}

/// What the list of the actions is about.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Device {
    #[default]
    Keyboard,
    Gamepad,
}

/// What the menu shows besides the settings.
#[derive(Default)]
struct Page {
    /// What was said, and whether that is shown instead of the settings.
    log : Log,
    shows_log : bool,
    device : Device,
    /// The action that gets the next key or button.
    waiting : Option<usize>,
    /// Why the settings could not be saved.
    error : Option<String>,
    /// The player wants to leave the game.
    quits : bool,
    /// Skips the puzzle that is open.
    skip : Arc<SkipButton>,
    /// The player pressed that button and has to say whether they mean it.
    asks : bool,
}

impl Menu {
    pub fn new(window : &Window, skip : Arc<SkipButton>, log : Log) -> Menu {
        let state = State::new(egui::Context::default(), ViewportId::ROOT, window, None, None, None);
        Menu { is_open : false, hint_start : None, is_known : false, page : Page { skip, log, ..Page::default() }, state }
    }

    pub fn set_open(&mut self, open : bool) {
        self.is_open = open;
        self.is_known = true;
        self.page = Page { device : self.page.device, skip : self.page.skip.clone(), log : self.page.log.clone(), ..Page::default() };
    }

    /// Opens the list of what was said, or closes it. While the settings are
    /// open nothing happens.
    pub fn toggle_log(&mut self) {
        if !self.is_open || self.page.shows_log {
            let was_known = self.is_known;
            self.set_open(!self.is_open);
            self.page.shows_log = self.is_open;
            self.is_known = was_known;
        }
    }

    /// The next key is for the menu, whatever it does otherwise.
    pub fn takes_key(&self) -> bool {
        self.is_open && self.page.waiting.is_some()
    }

    pub fn quits(&self) -> bool {
        self.page.quits
    }

    /// A button of the gamepad was pressed while the menu is open. False if the
    /// menu does not need it.
    pub fn pad(&mut self, pad : Pad, settings : &mut Settings) -> bool {
        self.page.pad(pad, settings)
    }

    /// The gamepad presses what is under the mouse, or lets it go.
    pub fn click(&mut self, window : &Window, mouse : PhysicalPosition<f64>, pressed : bool) {
        let scale = egui_winit::pixels_per_point(self.state.egui_ctx(), window);
        let pos = Pos2::new(mouse.x as f32, mouse.y as f32) / scale;
        let button = Event::PointerButton { pos, button : PointerButton::Primary, pressed, modifiers : Modifiers::NONE };
        self.state.egui_input_mut().events.extend([Event::PointerMoved(pos), button]);
        window.request_redraw();
    }

    pub fn set_error(&mut self, error : Option<String>) {
        self.page.error = error;
    }

    /// Has to see all events, also while the menu is closed: where the mouse is
    /// counts as soon as it opens. Escape closes it.
    pub fn event(&mut self, window : &Window, event : &WindowEvent, settings : &mut Settings) {
        if !self.is_open {
            let _ = self.state.on_window_event(window, event);
            let _ = self.state.take_egui_input(window);
            return;
        }
        if let WindowEvent::KeyboardInput { event : key, is_synthetic : false, .. } = event
            && let PhysicalKey::Code(code) = key.physical_key
            && key.state.is_pressed()
            && (self.page.waiting.is_some() || code == KeyCode::Escape)
        {
            let typed = key.key_without_modifiers().to_text().and_then(|text| text.chars().next());
            if !key.repeat {
                self.is_open = self.page.key(code, typed, settings);
                window.request_redraw();
            }
        } else if self.state.on_window_event(window, event).repaint && *event != WindowEvent::RedrawRequested {
            // After a redraw, `draw` knows whether another one is needed
            window.request_redraw();
        }
    }

    /// One picture of the menu. The player may change the settings or close
    /// the menu in it.
    pub fn draw(&mut self, window : &Window, settings : &mut Settings) -> Drawing {
        let Menu { is_open, page, state, .. } = self;
        picture(state, window, |ui| *is_open &= page.show(ui, settings))
    }

    /// Says how the menu opens, but only at the start of the game and until the
    /// player opens it.
    pub fn hint(&mut self, window : &Window) -> Option<Drawing> {
        let start = *self.hint_start.get_or_insert_with(Instant::now);
        let opacity = hint_opacity(start.elapsed()).filter(|_| !self.is_known)?;
        Some(picture(&mut self.state, window, |ui| show_hint(ui, opacity)))
    }

    /// Only this text, in the middle of the window.
    pub fn note(&mut self, window : &Window, text : &str) -> Drawing {
        picture(&mut self.state, window, |ui| _ = ui.centered_and_justified(|ui| ui.heading(text)))
    }
}

/// How well the hint can be seen after this time; None when it is over.
fn hint_opacity(time : Duration) -> Option<f32> {
    let left = (HINT_TIME + HINT_FADE).checked_sub(time)?;
    Some((left.as_secs_f32() / HINT_FADE.as_secs_f32()).min(1.0) * HINT_OPACITY)
}

/// At the bottom between the pages, where it hides nothing if the gap is wide.
fn show_hint(ui : &Ui, opacity : f32) {
    let place = Area::new(Id::unique("hint")).anchor(Align2::CENTER_BOTTOM, vec2(0.0, -f32::from(MARGIN))).interactable(false);
    place.show(ui.ctx(), |ui| {
        ui.set_opacity(opacity);
        Frame::popup(ui.style()).show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(say!("F1: menü", "F1: menu")).size(26.0).strong());
                ui.label(RichText::new("Gamepad: Start + Select").size(15.0));
            });
        });
    });
}

/// Lets egui draw what `content` puts into the window.
fn picture(state : &mut State, window : &Window, content : impl FnMut(&mut Ui)) -> Drawing {
    let input = state.take_egui_input(window);
    let context = state.egui_ctx().clone();
    let output = context.run_ui(input, content);
    state.handle_platform_output(window, output.platform_output);
    // Something still moves
    if output.viewport_output.values().any(|view| view.repaint_delay.is_zero()) {
        window.request_redraw();
    }
    let shapes = context.tessellate(output.shapes, output.pixels_per_point);
    Drawing { shapes, textures : output.textures_delta, pixels_per_point : output.pixels_per_point }
}

impl Page {
    /// A key was pressed that is not for egui. False if that closes the menu.
    fn key(&mut self, code : KeyCode, typed : Option<char>, settings : &mut Settings) -> bool {
        let Some(action) = self.waiting else { return code != KeyCode::Escape };
        if code == KeyCode::Escape {
            self.waiting = None;
        } else if self.device == Device::Keyboard && let Some(key) = Key::new(code, typed) {
            settings.set_key(action, key);
            self.waiting = None;
        }
        true
    }

    fn pad(&mut self, pad : Pad, settings : &mut Settings) -> bool {
        let action = self.waiting.take_if(|_| self.device == Device::Gamepad);
        action.into_iter().for_each(|action| settings.set_pad(action, pad));
        action.is_some()
    }

    /// False if the player closes the menu.
    fn show(&mut self, ui : &mut Ui, settings : &mut Settings) -> bool {
        if self.shows_log {
            return self.show_log(ui);
        }
        let content = |ui : &mut Ui| {
            ui.heading(say!("Kontroller", "Controls"));
            ui.horizontal(|ui| {
                for (device, name) in [(Device::Keyboard, say!("Klavye", "Keyboard")), (Device::Gamepad, "Gamepad".into())] {
                    if ui.selectable_value(&mut self.device, device, name).changed() {
                        self.waiting = None;
                    }
                }
            });
            ui.add_space(SPACING[1]);
            // Two actions next to each other, so that it is not too high
            let keys = Grid::new("keys").num_columns(6).min_col_width(COLUMN).spacing(SPACING).show(ui, |ui| {
                for row in 0..ACTIONS.div_ceil(2) {
                    [row, row + ACTIONS.div_ceil(2)].into_iter().filter(|&n| n < ACTIONS).for_each(|n| self.row(ui, n, settings));
                    ui.end_row();
                }
            });
            // The lines below would take the whole window
            ui.set_max_width(keys.response.rect.width());
            ui.add_space(SPACING[1]);
            ui.weak(match self.device {
                Device::Keyboard => say!(
                    "Sol fare düğmesi kalem, sağ fare düğmesi ikinci parmak. W, A, S, D de yürütür, başka bir iş vermediysen.",
                    "The left mouse button is the pen, the right one a second finger. W, A, S and D also walk, unless you use them for something else."
                ),
                Device::Gamepad => say!(
                    "Sol çubuk yön tuşlarıyla aynı işi yapar, sağ çubuk kalemi gezdirir. Start ve Select birlikte bu menüyü açar, A tıklar.",
                    "The left stick does the same as the D-pad, the right one moves the pen. Start and Select together open this menu, A clicks."
                ),
            });
            // Nobody finds this out alone
            ui.weak(say!(
                "İki şeyi birlikte itmek için: birinin üstünde ikinci parmağı basılı tut, öbürüne kalemle bas ve kalemi it.",
                "To push two things together: hold the second finger on one, press the pen on the other and move the pen."
            ));
            ui.separator();
            ui.checkbox(&mut settings.sharp, say!("Karakterleri ve çizimleri keskinleştir", "Sharpen people and drawings"));
            ui.checkbox(&mut settings.text, say!("Yazıları yumuşat", "Smooth text"));
            ui.checkbox(&mut settings.soft, say!("3D dokuları yumuşat", "Smooth 3D textures"));
            ui.checkbox(&mut settings.full, say!("Tam ekran (F11 ya da Alt+Enter)", "Full screen (F11 or Alt+Enter)"));
            ui.horizontal(|ui| {
                ui.label(say!("Sayfaların arası", "Gap between the pages"));
                ui.add(Slider::new(&mut settings.gap, 0..=controls::HINGE));
                ui.weak(say!("64: iki sayfaya yayılan resimler hizalanır", "64: pictures across both pages line up"));
            });
            ui.horizontal(|ui| {
                ui.label(say!("Ses", "Volume"));
                ui.add(Slider::new(&mut settings.volume, 0..=100).prefix(say!("%", "")).suffix(say!("", "%")));
            });
            ui.horizontal(|ui| {
                ui.label("Dil / Language");
                ui.radio_value(&mut settings.english, false, "Türkçe");
                ui.radio_value(&mut settings.english, true, "English");
            });
            if let Some(error) = &self.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            ui.separator();
            if self.skip.enabled.load(Relaxed) && self.skip_row(ui) {
                return false;
            }
            ui.horizontal(|ui| {
                self.shows_log = ui.button(say!("Konuşma geçmişi", "Past dialogue")).clicked();
                if ui.button(say!("Varsayılana dön", "Back to the defaults")).clicked() {
                    settings.reset();
                    self.waiting = None;
                }
                self.quits |= ui.button(say!("Oyundan çık", "Quit the game")).clicked();
                !ui.button(say!("Kapat (F1)", "Close (F1)")).clicked()
            }).inner
        };
        let room = ui.ctx().content_rect().size() * 0.9;
        let in_modal = |ui : &mut Ui| {
            ui.set_max_size(room);
            // A small window cannot show everything at once
            ScrollArea::both().show(ui, content).inner
        };
        let frame = Frame::popup(ui.style()).inner_margin(MARGIN);
        Modal::new(Id::unique("menu")).frame(frame).show(ui.ctx(), in_modal).inner
    }

    /// What was said, with the newest at the bottom, where the list begins. False
    /// if the player closes it.
    fn show_log(&self, ui : &mut Ui) -> bool {
        let room = ui.ctx().content_rect().size();
        let content = |ui : &mut Ui| {
            ui.set_width(LOG_WIDTH.min(room.x * 0.9));
            ui.heading(say!("Konuşma geçmişi", "Past dialogue"));
            ui.separator();
            let log = self.log.lock().unwrap();
            if log.is_empty() {
                ui.weak(say!("Henüz kimse konuşmadı.", "Nobody has said anything yet."));
            }
            // The rest is for the heading and the button
            let list = ScrollArea::vertical().max_height(room.y * 0.9 - 130.0).auto_shrink([false, true]).stick_to_bottom(true);
            list.show(ui, |ui| {
                for saying in log.iter() {
                    let text = RichText::new(&saying.text).size(LOG_LETTERS).color(ui.visuals().strong_text_color());
                    if let Some(name) = saying.speaker {
                        ui.label(RichText::new(name).color(NAME_COLOR));
                    }
                    ui.label(if saying.thought || saying.speaker.is_none() { text.italics() } else { text });
                    ui.add_space(SPACING[1]);
                }
            });
            ui.separator();
            !ui.button(say!("Kapat", "Close")).clicked()
        };
        let frame = Frame::popup(ui.style()).inner_margin(MARGIN);
        Modal::new(Id::unique("log")).frame(frame).show(ui.ctx(), content).inner
    }

    /// For players who cannot get on in a puzzle. True if they skip it.
    fn skip_row(&mut self, ui : &mut Ui) -> bool {
        ui.horizontal(|ui| {
            if !self.asks {
                self.asks = ui.button(say!("Bulmacayı atla", "Skip this puzzle")).clicked();
                return false;
            }
            ui.label(say!("Bulmaca çözülmüş sayılacak. Atlansın mı?", "The puzzle will count as solved. Skip it?"));
            let skips = ui.button(say!("Evet, atla", "Yes, skip it")).clicked();
            self.asks = !ui.button(say!("Hayır", "No")).clicked();
            self.skip.pressed.store(skips, Relaxed);
            skips
        }).inner
    }

    /// An action, its key and the button for another key.
    fn row(&mut self, ui : &mut Ui, action : usize, settings : &Settings) {
        ui.label(controls::name(action));
        if self.waiting == Some(action) {
            ui.label(RichText::new(say!("bir tuşa bas…", "press a key…")).color(Color32::YELLOW));
            if ui.button(say!("vazgeç", "cancel")).clicked() {
                self.waiting = None;
            }
        } else {
            ui.strong(match self.device {
                Device::Keyboard => settings.key(action).label(),
                Device::Gamepad => settings.pad(action).into(),
            });
            if ui.button(say!("değiştir", "change")).clicked() {
                self.waiting = Some(action);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Context, RawInput, Rect, Shape, vec2};

    /// The menu without a window.
    #[derive(Default)]
    struct Player {
        context : Context,
        page : Page,
        settings : Settings,
        closed : bool,
    }

    impl Player {
        /// Shows the menu and gives the texts in it back, each with a place
        /// inside of it.
        fn look(&mut self, events : Vec<Event>) -> Vec<(String, Pos2)> {
            let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 700.0)));
            let input = RawInput { events, screen_rect, ..RawInput::default() };
            let mut output = self.context.run_ui(input, |ui| self.closed |= !self.page.show(ui, &mut self.settings));
            let shapes = std::mem::take(&mut output.shapes);
            output.drop_without_applying_deltas();
            let text = |shape : Shape| match shape {
                Shape::Text(text) => Some((text.galley.text().to_string(), text.visual_bounding_rect().center())),
                _ => None,
            };
            shapes.into_iter().filter_map(|shape| text(shape.shape)).collect()
        }

        /// Clicks on the text number `n` of those that say `text`.
        fn click(&mut self, text : &str, n : usize) {
            // The first pictures only measure how large everything is
            (0..3).for_each(|_| _ = self.look(vec![]));
            let pos = self.look(vec![]).into_iter().filter(|(found, _)| found == text).nth(n).unwrap().1;
            let button = |pressed| Event::PointerButton { pos, button : PointerButton::Primary, pressed, modifiers : Modifiers::NONE };
            self.look(vec![Event::PointerMoved(pos)]);
            self.look(vec![button(true)]);
            self.look(vec![button(false)]);
        }
    }

    /// The hint stays, fades and is gone.
    #[test]
    fn hint_disappears() {
        let after = |seconds| hint_opacity(Duration::from_secs(seconds));
        assert_eq!([0, 10, 11, 13].map(after), [Some(HINT_OPACITY), Some(HINT_OPACITY), Some(HINT_OPACITY / 2.0), None]);
    }

    /// Each button changes the key of the action next to it, and Escape
    /// changes nothing.
    #[test]
    fn change_keys() {
        let mut player = Player::default();
        // The buttons are found line by line
        for (n, action) in [(0, 0), (1, 9), (17, 17)] {
            player.click("değiştir", n);
            assert_eq!(player.page.waiting, Some(action));
            assert!(player.page.key(KeyCode::Escape, None, &mut player.settings));
            assert_eq!((player.page.waiting, &player.settings), (None, &Settings::default()));
        }
        player.click("değiştir", 0);
        // F1 cannot be chosen: still waiting
        assert!(player.page.key(KeyCode::F1, None, &mut player.settings));
        assert_eq!(player.page.waiting, Some(0));
        assert!(player.page.key(KeyCode::KeyG, Some('g'), &mut player.settings));
        assert_eq!((player.page.waiting, player.settings.key(0).label().as_str()), (None, "G"));
        assert!(player.look(vec![]).iter().any(|(text, _)| text == "G"));
        assert!(!player.page.key(KeyCode::Escape, None, &mut player.settings));
    }

    /// The page of the gamepad waits for its buttons, not for keys.
    #[test]
    fn change_buttons() {
        let mut player = Player::default();
        assert!(!player.page.pad(Pad::East, &mut player.settings));
        player.click("değiştir", 0);
        assert!(!player.page.pad(Pad::East, &mut player.settings));
        assert_eq!((player.page.waiting, &player.settings), (Some(0), &Settings::default()));
        player.click("Gamepad", 0);
        assert_eq!(player.page.waiting, None);
        player.click("değiştir", 0);
        assert!(player.page.key(KeyCode::KeyG, Some('g'), &mut player.settings));
        assert_eq!(player.page.waiting, Some(0));
        assert!(player.page.pad(Pad::East, &mut player.settings));
        assert_eq!((player.page.waiting, player.settings.pad(0), player.settings.pad(1)), (None, "B / Daire", "A / Çarpı"));
        assert_eq!(player.settings.key(0), Settings::default().key(0));
    }

    /// The button is only there during a puzzle, and asks before it does
    /// something.
    #[test]
    fn skip_a_puzzle() {
        let mut player = Player::default();
        assert!(!player.look(vec![]).iter().any(|(text, _)| text == "Bulmacayı atla"));
        let skip = player.page.skip.clone();
        skip.enabled.store(true, Relaxed);
        player.click("Bulmacayı atla", 0);
        player.click("Hayır", 0);
        player.click("Bulmacayı atla", 0);
        assert!(!skip.pressed.load(Relaxed) && !player.closed);
        player.click("Evet, atla", 0);
        assert!(skip.pressed.load(Relaxed) && player.closed);
    }

    /// The button shows what was said, with the names, instead of the settings.
    #[test]
    fn past_dialogue() {
        let mut player = Player::default();
        let has = |player : &mut Player, text : &str| {
            // As in `click`: a list that is new is only measured at first
            (0..3).for_each(|_| _ = player.look(vec![]));
            player.look(vec![]).iter().any(|(found, _)| found == text)
        };
        player.click("Konuşma geçmişi", 1);
        assert!(has(&mut player, "Henüz kimse konuşmadı.") && !has(&mut player, "Kontroller"));
        let saying = |speaker, text : &str| hd_runtime::dialogue::Saying { speaker, thought : false, text : text.into() };
        player.page.log.lock().unwrap().extend([saying(None, "December, 1979"), saying(Some("Louis"), "Hey, man.")]);
        assert!(["December, 1979", "Louis", "Hey, man."].iter().all(|text| has(&mut player, text)));
        player.click("Kapat", 0);
        assert!(player.closed);
    }

    /// The other buttons do what they say.
    #[test]
    fn other_buttons() {
        let mut player = Player::default();
        player.click("3D dokuları yumuşat", 0);
        player.click("Karakterleri ve çizimleri keskinleştir", 0);
        player.click("Yazıları yumuşat", 0);
        player.click("Tam ekran (F11 ya da Alt+Enter)", 0);
        assert!(player.settings.soft && !player.settings.sharp && player.settings.text && player.settings.full);
        player.click("değiştir", 0);
        player.click("vazgeç", 0);
        assert_eq!(player.page.waiting, None);
        player.click("Varsayılana dön", 0);
        assert!(player.settings.full && !player.settings.soft && player.settings.sharp && !player.settings.text && !player.closed);
        player.click("English", 0);
        assert!(player.settings.english);
        player.click("Kapat (F1)", 0);
        assert!(player.closed && !player.page.quits);
        player.click("Oyundan çık", 0);
        assert!(player.page.quits);
    }
}
