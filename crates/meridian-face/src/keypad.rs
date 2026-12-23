//! PIN entry pill, touch number pad with individual glass digit buttons, and
//! asynchronous key-click audio routed through meridian-daemon.

use meridian_config::{Store, groups};
use meridian_locale::tr;
use meridian_services::audio::{KEY_ACTION, KEY_PRESS};
use meridian_toolkit::{
    Align, Font, Insets, Keysym, Paint, Secret, View, Weight, Widget, WidgetAccess, WidgetInput,
    WidgetLayout, WidgetLook, empty, grid, icon, label, overlay, row, style::Tier,
    surface::WidgetMaterial,
};

use crate::{ICON, Line, SPACING, Said, look::DIM};

const DIGIT: f32 = 64.0;
const DIGIT_GAP: f32 = 12.0;
const DIGIT_FONT: Font = Font::BODY.weight(Weight::LIGHT).size(26.0);
const PIN_DOT: f32 = 10.0;
pub(crate) const SWITCH: f32 = 32.0;

/// A key pressed on the on-screen PIN number pad.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PadKey {
    Digit(char),
    Erase,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct KeySound {
    pub(crate) enabled: bool,
    pub(crate) volume: f64,
}

impl KeySound {
    pub(crate) fn from_keyboard(keyboard: &groups::Keyboard) -> Self {
        Self {
            enabled: keyboard.key_sound,
            volume: keyboard.key_sound_volume.clamp(0.0, 1.0),
        }
    }

    pub(crate) fn load() -> Self {
        Self::from_keyboard(&Store::desktop().get::<groups::Keyboard>())
    }

    pub(crate) fn sound_for(self, key: PadKey) -> Option<(&'static str, f64)> {
        if !self.enabled || !self.volume.is_finite() || self.volume <= 0.0 {
            return None;
        }
        Some((sound_for_key(key), self.volume.clamp(0.0, 1.0)))
    }
}

pub(crate) fn sound_for_key(key: PadKey) -> &'static str {
    match key {
        PadKey::Digit(_) => KEY_PRESS,
        PadKey::Erase => KEY_ACTION,
    }
}

pub(crate) fn push_digit(
    password: &mut Secret,
    line: &mut Line,
    length: usize,
    digit: char,
) -> Option<Said> {
    let typed = password.as_str();
    if typed.len() >= length {
        return None;
    }
    if matches!(line, Line::Status(_)) {
        *line = Line::Hint;
    }
    // As long as the PIN from the start, so that no copy of it
    // is left behind growing.
    let mut digits = String::with_capacity(length);
    digits.push_str(typed);
    digits.push(digit);
    *password = Secret::from(digits);
    (password.as_str().len() == length).then_some(Said::Submitted)
}

pub(crate) fn erase_digit(password: &mut Secret) {
    let typed = password.as_str();
    let kept = typed.char_indices().last().map_or(0, |(at, _)| at);
    *password = Secret::from(&typed[..kept]);
}

pub(crate) fn switch_entry<M: Clone + 'static>(
    pin: Option<usize>,
    pin_offered: bool,
    wrap: fn(Said) -> M,
) -> Option<View<M>> {
    if !pin_offered {
        return None;
    }
    let text = if pin.is_some() {
        tr!("use-password")
    } else {
        tr!("use-pin")
    };
    Some(
        overlay![
            label(text)
                .opacity(DIM)
                .align(Align::Center, Align::Center)
                .margin(Insets {
                    right: 12.0,
                    left: 12.0,
                    ..Insets::default()
                })
        ]
        .min_size(0.0, SWITCH)
        .radius(meridian_toolkit::style::control_radius(SWITCH))
        .flat_control()
        .on_press(wrap(Said::SwitchEntry))
        .focusable(false)
        .align(Align::Center, Align::Start)
        .into(),
    )
}

pub(crate) fn number_pad<M: Clone + 'static>(disabled: bool, wrap: fn(Said) -> M) -> View<M> {
    let radius = meridian_toolkit::style::control_radius(DIGIT);
    let key = |view: View<M>, pressed: PadKey, name: String, slot: usize| {
        let face = overlay![view.align(Align::Center, Align::Center)]
            .min_size(DIGIT, DIGIT)
            .radius(radius)
            .flat_control()
            .accessible_name(name)
            .on_press(wrap(Said::Pad(pressed)))
            .focusable(false);
        overlay![face]
            .min_size(DIGIT, DIGIT)
            .radius(radius)
            .part(Tier::Bar)
            .enabled(!disabled)
            .key(("face-pin-key", slot))
    };
    let mut keys: Vec<View<M>> = ('1'..='9')
        .chain(['0'])
        .enumerate()
        .map(|(place, digit)| {
            let (column, row) = if digit == '0' {
                (1, 3)
            } else {
                (place % 3, place / 3)
            };
            key(
                label(digit.to_string()).font(DIGIT_FONT).into(),
                PadKey::Digit(digit),
                digit.to_string(),
                place,
            )
            .cell(column, row, 1, 1)
            .into()
        })
        .collect();
    keys.push(
        key(
            icon("edit-clear-symbolic", ICON * 1.5).into(),
            PadKey::Erase,
            tr!("delete"),
            10,
        )
        .cell(2, 3, 1, 1)
        .into(),
    );
    grid(keys)
        .grid_spacing(DIGIT_GAP, DIGIT_GAP)
        .align(Align::Center, Align::Start)
        .margin(Insets {
            top: SPACING,
            bottom: SPACING,
            ..Insets::default()
        })
        .key("face-pin-pad")
        .into()
}

/// A dot for each of the PIN's digits in the password's pill, those
/// typed lit. It takes the digits and Backspace from the keyboard
/// directly instead of using a text field, so no input method or
/// on-screen keys come up for it.
pub(crate) fn pin_field<M: Clone + 'static>(
    length: usize,
    typed: usize,
    pill: impl FnOnce(View<M>) -> View<M>,
    wrap: fn(Said) -> M,
) -> View<M> {
    let dots = (0..length).map(|place| {
        empty()
            .min_size(PIN_DOT, PIN_DOT)
            .radius(PIN_DOT / 2.0)
            .background(Paint::Foreground(if place < typed { 1.0 } else { 0.3 }))
    });
    pill(
        row(dots)
            .spacing(PIN_DOT)
            .align(Align::Center, Align::Center)
            .into(),
    )
    .key("face-pin-pill")
    .accessible_name(tr!("pin"))
    .autofocus()
    .on_key(move |struck| {
        if !struck.pressed {
            return None;
        }
        if struck.keysym == Keysym::BackSpace {
            return Some(wrap(Said::Erase));
        }
        let mut chars = struck.text.chars();
        match (chars.next(), chars.next()) {
            (Some(digit), None) if digit.is_ascii_digit() => Some(wrap(Said::Digit(digit))),
            _ => None,
        }
    })
}
