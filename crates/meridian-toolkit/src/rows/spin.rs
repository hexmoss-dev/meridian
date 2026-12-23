//! Numeric stepper range (`Steps`), `SpinRow`, and `SpinButton`.

use std::rc::Rc;

use meridian_motion::Spring;

use super::{control_pill_unset, error_label, fill_line, form_line, size_control_pill};
use crate::{
    IntoView, Widget, WidgetAccess, WidgetInput, WidgetLayout, WidgetLook, WidgetMotion,
    access::Role,
    entry::WIDTH as FIELD_WIDTH,
    i18n::tr,
    paint,
    view::{Align, Insets, Kind, Paint, View, empty, entry, icon},
};

pub(crate) const SPIN_FIELD: f32 = 48.0;
#[cfg(any(test, all(feature = "testing", feature = "own-drawing")))]
pub(crate) const SPIN_BUTTON: f32 = crate::button::SMALL;
pub(crate) const SPIN_SPACING: f32 = 8.0;
#[cfg(all(feature = "testing", feature = "own-drawing"))]
pub(crate) const SPIN_BUTTON_RADIUS: f32 = crate::button::REGULAR_RADIUS;
pub(crate) const SPIN_BUTTON_TEXT: f32 = 14.0;

/// The steps a spin row's value is kept within and moved by; past one
/// end, a value that wraps comes round to the other.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Steps {
    pub lower: f64,
    pub upper: f64,
    pub step: f64,
    pub wraps: bool,
}

impl Steps {
    /// Creates a non-wrapping numeric range from `lower` to `upper` advancing by `step`.
    #[must_use]
    pub const fn new(lower: f64, upper: f64, step: f64) -> Self {
        Self {
            lower,
            upper,
            step,
            wraps: false,
        }
    }

    /// Wraps values stepping past `upper` back to `lower` and vice versa.
    #[must_use]
    pub const fn wrapping(self) -> Self {
        Self {
            wraps: true,
            ..self
        }
    }

    pub(super) fn within(self, value: f64) -> f64 {
        let lower = if self.lower.is_nan() { 0.0 } else { self.lower };
        let upper = if self.upper.is_nan() {
            lower
        } else {
            self.upper
        };
        let (lower, upper) = if lower <= upper {
            (lower, upper)
        } else {
            (upper, lower)
        };
        if value.is_nan() {
            return lower;
        }
        if self.wraps && value > upper {
            lower
        } else if self.wraps && value < lower {
            upper
        } else {
            value.clamp(lower, upper)
        }
    }

    pub(super) fn can_lower(self, value: f64) -> bool {
        self.wraps || value > self.lower
    }

    pub(super) fn can_raise(self, value: f64) -> bool {
        self.wraps || value < self.upper
    }
}

/// A row with a number, from [`spin_row`]: its title, a subtitle under
/// it, the number in a field, then a button down and a button up a step.
/// What is typed stays in the field until Enter is pressed or the field is
/// left, when it is read within its steps.
#[must_use]
pub struct SpinRow<M> {
    line: View<M>,
    title: String,
    subtitle: String,
    number: Number<M>,
    error: Option<String>,
}

struct Number<M> {
    text: String,
    value: f64,
    steps: Steps,
    set: Rc<dyn Fn(f64) -> M>,
}

impl<M: 'static> Number<M> {
    fn new(value: f64, steps: Steps, set: impl Fn(f64) -> M + 'static) -> Self {
        let text = if value.fract() == 0.0 {
            format!("{value:.0}")
        } else {
            value.to_string()
        };
        Self {
            text,
            value,
            steps,
            set: Rc::new(set),
        }
    }

    fn field(&self, field: crate::widgets::Entry<M>) -> View<M> {
        let (value, steps, set) = (self.value, self.steps, Rc::clone(&self.set));
        View::from(field.numeric()).on_read(move |typed| {
            let parsed = typed.trim().parse::<f64>().ok().filter(|n| n.is_finite())?;
            let typed = steps.within(parsed);
            #[expect(
                clippy::float_cmp,
                reason = "the number shown, read back unchanged, is the same number"
            )]
            let changed = typed != value;
            changed.then(|| set(typed))
        })
    }

    fn step(&self, name: &str, by: f64) -> View<M> {
        let can = if by < 0.0 {
            self.steps.can_lower(self.value)
        } else {
            self.steps.can_raise(self.value)
        };
        let (value, steps, set) = (self.value, self.steps, Rc::clone(&self.set));
        let mut button: View<M> = View::from(
            crate::overlay![icon(name, 16.0).align(Align::Center, Align::Center)]
                .accessible_name(step_name(name))
                .on_press(set(steps.within(value + by * steps.step)))
                .enabled(can)
                .key(name.to_owned()),
        )
        .on_read(move |typed| {
            let base = typed
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite())
                .map_or(value, |parsed| steps.within(parsed));
            Some(set(steps.within(base + by * steps.step)))
        });
        button.handlers_mut().keeps_popover = true;
        button
    }
}

/// A row titled `title` with `value` kept within `steps`, telling `set`
/// with each number it is set to.
#[track_caller]
pub fn spin_row<M: 'static>(
    title: impl Into<String>,
    value: f64,
    steps: Steps,
    set: impl Fn(f64) -> M + 'static,
) -> SpinRow<M> {
    SpinRow {
        line: crate::overlay(Vec::<View<M>>::new()).into(),
        title: title.into(),
        subtitle: String::new(),
        number: Number::new(value, steps, set),
        error: None,
    }
}

impl<M> SpinRow<M> {
    /// Its subtitle, under its title; none while empty.
    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = subtitle.into();
        self
    }

    /// Its number written as `text`, in place of in plain digits.
    pub fn shown_as(mut self, text: impl Into<String>) -> Self {
        self.number.text = text.into();
        self
    }

    /// Shows an inline validation error under the field and rims the field in
    /// the error color while `message` is non-empty.
    pub fn error(mut self, message: impl Into<String>) -> Self {
        let message = message.into();
        self.error = (!message.is_empty()).then_some(message);
        self
    }
}

impl<M: 'static> From<SpinRow<M>> for View<M> {
    fn from(spin_row: SpinRow<M>) -> Self {
        let SpinRow {
            mut line,
            title,
            subtitle,
            number,
            error,
        } = spin_row;
        let access = line.handlers_mut().access.get_or_insert_with(Box::default);
        access.role.get_or_insert(Role::Group);
        access.name.get_or_insert(title.clone());
        access.description.get_or_insert(subtitle.clone());
        let metrics = crate::density::density_metrics();
        let button_size = metrics.small_button;
        let button_radius = metrics.small_button_radius;
        let mut field = crate::overlay![
            number
                .field(
                    entry(&number.text)
                        .accessible_name(title.clone())
                        .accessible_description(subtitle.clone())
                        .centered()
                        .max_width(SPIN_FIELD),
                )
                .align(Align::Fill, Align::Center)
                .margin(Insets::x(8.0))
        ]
        .min_size(SPIN_FIELD, button_size)
        .radius(button_radius)
        .clip()
        .background(Paint::Foreground(0.1))
        .focus_within()
        .align(Align::End, Align::Center)
        .key("field");
        if error.is_some() {
            field = field.border(1.0, paint::ERROR);
        }
        let step = |name: &str, by: f64| {
            number
                .step(name, by)
                .min_size(button_size, button_size)
                .radius(button_radius)
                .align(Align::Center, Align::Center)
                .background(Paint::Foreground(0.1))
                .hover_background(Paint::Foreground(0.15))
                .pressed_background(Paint::Foreground(0.3))
                .color_transition(Spring::QUICK)
                .press_scale()
        };
        let row_controls = crate::row![
            field,
            step("list-remove-symbolic", -1.0),
            step("list-add-symbolic", 1.0),
        ]
        .spacing(SPIN_SPACING);
        let control: View<M> = match error {
            Some(message) => crate::column![row_controls, error_label(message)]
                .spacing(4.0)
                .align(Align::End, Align::Center)
                .into(),
            None => row_controls.into(),
        };
        fill_line(line, form_line(title, subtitle, control)).focus_within()
    }
}

impl<M: 'static> IntoView<M> for SpinRow<M> {}

impl<M: 'static> Widget for SpinRow<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            line: change(self.line),
            ..self
        }
    }
}

fn step_name(icon: &str) -> String {
    if icon == "list-remove-symbolic" {
        tr!("decrease")
    } else {
        tr!("increase")
    }
}

/// A number in a field with a button down and a button up a step after
/// it, all on one pill, from [`spin_button`]. What is typed stays in the
/// field until Enter is pressed or the field is left, when it is read
/// within its steps.
#[must_use]
pub struct SpinButton<M> {
    pill: View<M>,
    number: Number<M>,
    small: bool,
    on_toolbar: bool,
}

/// A spin button with `value` kept within `steps`, telling `set` with each
/// number it is set to.
#[track_caller]
pub fn spin_button<M: 'static>(
    value: f64,
    steps: Steps,
    set: impl Fn(f64) -> M + 'static,
) -> SpinButton<M> {
    SpinButton {
        pill: control_pill_unset(
            View::from(crate::row(Vec::<View<M>>::new()).clip())
                .styled(|_, _| {})
                .focus_within(),
        ),
        number: Number::new(value, steps, set),
        small: false,
        on_toolbar: false,
    }
}

impl<M> SpinButton<M> {
    /// Its number written as `text`, in place of in plain digits.
    pub fn shown_as(mut self, text: impl Into<String>) -> Self {
        self.number.text = text.into();
        self
    }

    /// Uses small-button height and radius for compact bars.
    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }

    /// Sizes the spin button for a toolbar capsule with concentric corners.
    pub fn on_toolbar(mut self) -> Self {
        self.small = true;
        self.on_toolbar = true;
        self
    }
}

impl<M: 'static> From<SpinButton<M>> for View<M> {
    fn from(spin_button: SpinButton<M>) -> Self {
        let SpinButton {
            pill,
            number,
            small,
            on_toolbar,
        } = spin_button;
        let metrics = crate::density::density_metrics();
        let step_width = if small {
            metrics.small_button
        } else {
            metrics.regular_button
        };
        let mut pill = pill;
        pill.styling[0] = Box::new(move |_, look, style| {
            if !on_toolbar && style.app_glass() {
                crate::controls::app_glass_plate(look, style);
            } else {
                look.fill = Some(Paint::Foreground(0.1).into());
            }
        });
        let mut pill = size_control_pill(pill, small, on_toolbar);
        // Named, it holds its field and buttons as one, the field called
        // as it is.
        let mut field = entry(&number.text).max_width(FIELD_WIDTH.0);
        if let Some(access) = pill.handlers.get_mut().and_then(|h| h.access.as_mut())
            && let Some(name) = access.name.clone()
        {
            access.role.get_or_insert(Role::Group);
            field = field.accessible_name(name);
        }
        let field = number
            .field(field)
            .align(Align::Start, Align::Center)
            .margin(Insets {
                left: if small { 10.0 } else { SPIN_BUTTON_TEXT },
                ..Insets::default()
            })
            .key("field");
        let line = |at: &str| {
            empty()
                .min_size(1.0, 0.0)
                .background(Paint::Foreground(0.1))
                .key(("line", at.to_owned()))
        };
        let step = |name: &str, by: f64| {
            number
                .step(name, by)
                .min_size(step_width, 0.0)
                .hover_background(Paint::Foreground(0.05))
                .pressed_background(Paint::Foreground(0.15))
                .color_transition(Spring::QUICK)
        };
        if let Kind::Boxed(boxed) = &mut pill.kind {
            boxed.children = vec![
                field,
                line("down"),
                step("list-remove-symbolic", -1.0),
                line("up"),
                step("list-add-symbolic", 1.0),
            ];
        }
        pill
    }
}

impl<M: 'static> IntoView<M> for SpinButton<M> {}

impl<M: 'static> Widget for SpinButton<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            pill: change(self.pill),
            ..self
        }
    }
}
