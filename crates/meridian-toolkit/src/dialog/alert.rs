use meridian_text::Font;

use super::{
    ALERT_RADIUS, ALERT_SIDES, ALERT_TOP, ALERT_WIDTH, ANSWER_SPACING, BOTTOM_ANSWER_SPACING,
    DIALOG_ROOM, bottom_answer_height, sheet, wrap_scrim,
};
use crate::access::Role;
use crate::button::button;
use crate::paint;
use crate::view::{
    Axis, Insets, IntoView, Kind, View, Widget, WidgetInput, WidgetLayout, WidgetLook, column,
    empty, label, responsive, row, scroll,
};

/// How an alert's answer looks.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Plain,
    /// The one most asked for, filled with the accent.
    Suggested,
    /// One that loses something, filled with red.
    Destructive,
}

/// An alert, from [`alert`]: its heading over its body, a view under
/// them if it has one, then its answers side by side, each telling its
/// message.
#[must_use]
pub struct Alert<M> {
    sheet: View<M>,
    heading: String,
    body: String,
    content: Option<View<M>>,
    answers: Vec<(String, Answer, M)>,
    pub(super) disabled: Vec<usize>,
    escape: Option<M>,
    scrim: bool,
}

/// An alert headed `heading`, with no answers yet.
#[doc(alias = "confirm_dialog")]
#[doc(alias = "message_dialog")]
#[track_caller]
pub fn alert<M>(heading: impl Into<String>) -> Alert<M> {
    Alert {
        sheet: sheet(ALERT_RADIUS, ALERT_WIDTH, empty()).modal(),
        heading: heading.into(),
        body: String::new(),
        content: None,
        answers: Vec::new(),
        disabled: Vec::new(),
        escape: None,
        scrim: true,
    }
}

impl<M> Alert<M> {
    /// What it says under its heading; none while empty.
    pub fn body(mut self, body: impl Into<String>) -> Self {
        self.body = body.into();
        self
    }

    /// A view under its body, such as a field to fill in.
    pub fn content(mut self, content: impl IntoView<M>) -> Self {
        self.content = Some(content.into());
        self
    }

    /// An answer labeled `label` after those it has, telling `answered`.
    pub fn answer(mut self, label: impl Into<String>, look: Answer, answered: M) -> Self {
        self.answers.push((label.into(), look, answered));
        self
    }

    /// `answers` after those it has, each its label, look and message.
    pub fn answers(
        mut self,
        answers: impl IntoIterator<Item = (impl Into<String>, Answer, M)>,
    ) -> Self {
        self.answers.extend(
            answers
                .into_iter()
                .map(|(text, look, msg)| (text.into(), look, msg)),
        );
        self
    }

    /// Disables the answer button at index `at` when `enabled` is `false`.
    pub fn answer_enabled(mut self, at: usize, enabled: bool) -> Self {
        if enabled {
            self.disabled.retain(|&index| index != at);
        } else if !self.disabled.contains(&at) {
            self.disabled.push(at);
        }
        self
    }

    /// Message sent when Escape is pressed; defaults to the first plain answer
    /// (or the sole non-destructive answer).
    pub fn escape(mut self, message: M) -> Self {
        self.escape = Some(message);
        self
    }

    /// Omits the backdrop scrim behind the alert sheet.
    pub fn no_scrim(mut self) -> Self {
        self.scrim = false;
        self
    }
}

fn alert_escape_message<M: Clone>(escape: Option<M>, answers: &[(String, Answer, M)]) -> Option<M> {
    escape
        .or_else(|| {
            answers
                .iter()
                .find(|(_, look, _)| matches!(look, Answer::Plain))
                .map(|(_, _, msg)| msg.clone())
        })
        .or_else(|| {
            (answers.len() == 1 && !matches!(answers[0].1, Answer::Destructive))
                .then(|| answers[0].2.clone())
        })
}

fn alert_focus_index<M>(answers: &[(String, Answer, M)], disabled: &[usize]) -> Option<usize> {
    answers
        .iter()
        .enumerate()
        .find(|(at, (_, look, _))| !disabled.contains(at) && !matches!(look, Answer::Destructive))
        .map(|(at, _)| at)
}

pub(super) fn alert_answer_button<M: Clone>(
    at: usize,
    (text, look, pressed): (String, Answer, M),
    along_bottom: bool,
    enabled: bool,
    auto_focus: bool,
) -> crate::button::Button<M> {
    let button = button(text).large().floating();
    let button = match look {
        Answer::Plain => button,
        Answer::Suggested => button.suggested(),
        Answer::Destructive if along_bottom => button.foreground(paint::DESTRUCTIVE_TEXT),
        Answer::Destructive => button.destructive(),
    };
    let button = if along_bottom {
        let height = bottom_answer_height();
        button
            .min_size(0.0, height)
            .radius(meridian_style::control_radius(height))
    } else {
        button
    }
    .on_press(pressed)
    .enabled(enabled)
    .expand_width()
    .key(("answer", at));
    if auto_focus && enabled {
        button.focus_on_show()
    } else {
        button
    }
}

impl<M: Clone> From<Alert<M>> for View<M> {
    fn from(alert: Alert<M>) -> Self {
        let Alert {
            mut sheet,
            heading,
            body,
            content,
            answers,
            disabled,
            escape,
            scrim,
        } = alert;
        let escaped = alert_escape_message(escape, &answers);
        let access = sheet.handlers.access_mut();
        access.role.get_or_insert(Role::AlertDialog);
        access.name.get_or_insert(heading.clone());
        access.description.get_or_insert(body.clone());
        let mut message: Vec<View<M>> = Vec::new();
        if !heading.is_empty() {
            message.push(
                label(heading)
                    .font(Font::TITLE)
                    .wrap()
                    .centered()
                    .key("heading")
                    .into(),
            );
        }
        if !body.is_empty() {
            message.push(label(body).wrap().centered().key("body").into());
        }
        if let Some(content) = content {
            message.push(content.margin(Insets {
                top: 8.0,
                ..Insets::default()
            }));
        }
        let message_bottom = if answers.is_empty() {
            crate::view::CornerClearance::Scaled(ALERT_RADIUS)
        } else {
            crate::view::CornerClearance::None
        };
        let message = scroll(
            Axis::Down,
            column(message).spacing(10.0).margin(Insets {
                top: ALERT_TOP,
                right: ALERT_SIDES,
                bottom: 9.0,
                left: ALERT_SIDES,
            }),
        )
        .bar_ends_with_corners(
            (0.0, crate::view::CornerClearance::Scaled(ALERT_RADIUS)),
            (0.0, message_bottom),
        )
        .max_content_size(f32::INFINITY)
        .expand();
        let focus_at = alert_focus_index(&answers, &disabled);
        let beside = row(answers.iter().cloned().enumerate().map(|(at, said)| {
            alert_answer_button(
                at,
                said,
                false,
                !disabled.contains(&at),
                focus_at == Some(at),
            )
        }))
        .homogeneous()
        .spacing(ANSWER_SPACING);
        let stacked = column(answers.into_iter().enumerate().map(|(at, said)| {
            alert_answer_button(
                at,
                said,
                true,
                !disabled.contains(&at),
                focus_at == Some(at),
            )
        }))
        .spacing(BOTTOM_ANSWER_SPACING);
        let answers = responsive(ALERT_WIDTH + 2.0 * DIALOG_ROOM, stacked, beside).margin(Insets {
            top: 12.0,
            right: ALERT_SIDES,
            bottom: ALERT_SIDES,
            left: ALERT_SIDES,
        });
        sheet.kind = Kind::Overlay(vec![
            crate::column![message.key("message"), answers.key("answers")].into(),
        ]);
        let sheet = match escaped {
            Some(msg) => sheet.shortcut("Escape", msg),
            None => sheet,
        };
        wrap_scrim(sheet, scrim, None)
    }
}

impl<M: Clone> IntoView<M> for Alert<M> {}

impl<M: Clone> Widget for Alert<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            sheet: change(self.sheet),
            ..self
        }
    }
}
