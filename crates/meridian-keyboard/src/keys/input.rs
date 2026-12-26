use std::time::{Duration, Instant};

use meridian_toolkit::Haptic;
use meridian_typing::{Key as Pressed, Modifiers, Named};

use super::{Keys, Latch, Message, Shift, Shown};
use crate::layout::{Action, Control, Modifier};

const DOUBLE_TAP: Duration = Duration::from_millis(400);
/// Repeatable keys (Backspace, Delete, arrows) start repeating after this delay.
const REPEAT_DELAY: Duration = Duration::from_millis(350);
const REPEAT: Duration = Duration::from_millis(60);
const WORD_REPEAT: Duration = Duration::from_millis(120);
/// After ~1.25 s of sustained Backspace hold, accelerate to whole-word deletion.
const BACKSPACE_ACCEL_TICKS: u32 = 15;

impl Keys {
    pub(super) fn act(&mut self, action: &Action) {
        if !holds(action) {
            self.use_held_down();
        }
        match action {
            Action::Text { plain, shifted } => {
                if self.modifiers_held() == Modifiers::NONE {
                    let text = if self.upper() { shifted } else { plain };
                    self.type_tapped(&text.clone());
                } else if let Some(character) = plain.chars().next() {
                    self.seat.press(Pressed::Character(character), self.held());
                    self.let_go_of_modifiers();
                    self.typed_other();
                }
            }
            Action::Space => self.type_space(),
            Action::Backspace => self.backspace(),
            Action::Enter => self.press(Named::Return),
            Action::Control(control) => self.press(named(*control)),
            Action::Modifier(modifier) => {
                let again = self.tapped_again(action);
                match (self.modifiers.get(modifier), again) {
                    (None, _) => {
                        self.modifiers.insert(*modifier, Latch::Once);
                    }
                    (Some(Latch::Once), true) => {
                        self.modifiers.insert(*modifier, Latch::Locked);
                    }
                    (Some(_), _) => {
                        self.modifiers.remove(modifier);
                    }
                }
            }
            Action::Shift => self.tap_shift(),
            Action::Page(page) => {
                self.let_go_of_presses();
                self.page = *page;
                self.shown = Shown::Keys;
                self.show_page();
            }
            Action::NextLayout => {
                let (group, layouts, _) = self.group();
                meridian_control::switch_layout((group as usize + 1) % layouts + 1);
            }
        }
    }

    pub(super) fn type_text(&mut self, text: &str) {
        self.seat.type_text(text);
        self.took(text);
    }

    pub(super) fn took(&mut self, text: &str) {
        self.glide.cancel();
        self.replaced = None;
        self.strip.take_if(|strip| strip.glided());
        self.last_typed = text.chars().next_back().or(self.last_typed);
        if matches!(self.shift, Shift::Once | Shift::Capital) {
            self.shift = Shift::Off;
        }
    }

    pub(super) fn typed_other(&mut self) {
        self.glide.cancel();
        self.replaced = None;
        self.strip.take_if(|strip| strip.glided());
        self.last_typed = None;
    }

    fn backspace(&mut self) {
        self.seat
            .press(Pressed::Named(Named::BackSpace), self.held());
        self.typed_other();
    }

    pub(super) fn backspace_once(&mut self) {
        self.use_held_down();
        if !self.take_back() {
            self.backspace();
        }
    }

    pub(super) fn start_repeat(&mut self, action: Action) {
        self.repeating_action = Some(action);
        self.repeat_ticks = 0;
        self.repeating = Some(self.sender.after(REPEAT_DELAY, Message::Repeating));
    }

    pub(super) fn stop_repeat(&mut self) {
        self.repeating = None;
        self.repeating_action = None;
        self.repeat_ticks = 0;
    }

    fn press(&mut self, named: Named) {
        self.seat.press(Pressed::Named(named), self.held());
        self.let_go_of_modifiers();
        self.typed_other();
    }

    fn tap_shift(&mut self) {
        let again = self.tapped_again(&Action::Shift);
        self.shift = match (self.shift, again) {
            (Shift::Off, _) => Shift::Once,
            (Shift::Once, true) => Shift::Locked,
            (Shift::Capital | Shift::Once | Shift::Locked, _) => Shift::Off,
        };
    }

    fn tapped_again(&mut self, action: &Action) -> bool {
        let now = Instant::now();
        self.tapped
            .replace((action.clone(), now))
            .is_some_and(|(tapped, at)| tapped == *action && now.duration_since(at) < DOUBLE_TAP)
    }

    pub(super) fn upper(&self) -> bool {
        self.shift != Shift::Off || self.held_down().contains(&Action::Shift)
    }

    pub(super) fn modifiers_held(&self) -> Modifiers {
        let down = self.held_down();
        [
            (Modifier::Control, Modifiers::CONTROL),
            (Modifier::Alt, Modifiers::ALT),
            (Modifier::Super, Modifiers::SUPER),
        ]
        .into_iter()
        .filter(|(modifier, _)| {
            self.modifiers.contains_key(modifier) || down.contains(&Action::Modifier(*modifier))
        })
        .fold(Modifiers::NONE, |held, (_, bit)| held | bit)
    }

    fn held(&self) -> Modifiers {
        let shift = matches!(self.shift, Shift::Once | Shift::Locked)
            || self.held_down().contains(&Action::Shift);
        if shift {
            self.modifiers_held() | Modifiers::SHIFT
        } else {
            self.modifiers_held()
        }
    }

    fn let_go_of_modifiers(&mut self) {
        self.modifiers.retain(|_, latch| *latch == Latch::Locked);
        if self.shift == Shift::Once {
            self.shift = Shift::Off;
        }
    }

    pub(super) fn on_repeating(&mut self, start_repeat: bool) -> bool {
        let Some(action) = self.repeating_action.clone() else {
            return false;
        };
        if self.repeating.is_none() {
            return false;
        }
        let had_strip = self.strip.is_some();
        if start_repeat {
            self.mark_repeating_done(&action);
            self.repeat_ticks = 1;
            self.repeating = Some(self.sender.every(REPEAT, Message::Repeat));
        } else {
            self.repeat_ticks = self.repeat_ticks.saturating_add(1);
        }
        self.feedback(Haptic::Key, crate::sound::for_action(&action));
        match action {
            Action::Backspace if self.repeat_ticks >= BACKSPACE_ACCEL_TICKS => {
                if self.repeat_ticks == BACKSPACE_ACCEL_TICKS {
                    self.repeating = Some(self.sender.every(WORD_REPEAT, Message::Repeat));
                }
                self.seat
                    .press(Pressed::Named(Named::BackSpace), Modifiers::CONTROL);
                self.typed_other();
            }
            Action::Backspace => {
                if start_repeat {
                    self.backspace_once();
                } else {
                    self.backspace();
                }
            }
            Action::Control(control) => {
                self.seat.press(Pressed::Named(named(control)), self.held());
                self.typed_other();
            }
            _ => self.stop_repeat(),
        }
        had_strip != self.strip.is_some()
    }

    pub(super) fn on_delete(&mut self, down: bool) {
        if down {
            self.feedback(Haptic::Key, meridian_services::audio::KEY_ACTION);
            self.backspace_once();
            self.start_repeat(Action::Backspace);
        } else {
            self.stop_repeat();
        }
    }
}

pub(super) fn holds(action: &Action) -> bool {
    matches!(action, Action::Shift | Action::Modifier(_))
}

fn named(control: Control) -> Named {
    match control {
        Control::Escape => Named::Escape,
        Control::Tab => Named::Tab,
        Control::Left => Named::Left,
        Control::Right => Named::Right,
        Control::Up => Named::Up,
        Control::Down => Named::Down,
        Control::Home => Named::Home,
        Control::End => Named::End,
        Control::PageUp => Named::PageUp,
        Control::PageDown => Named::PageDown,
        Control::Delete => Named::Delete,
        Control::Function(number) => Named::FUNCTIONS[usize::from(number - 1)],
    }
}
