//! Modal question dialogs requested by settings pages.

use std::rc::Rc;

use meridian_locale::tr;
use meridian_toolkit::{
    Align, Answer, Axis, Insets, Secret, View, Widget, WidgetInput, WidgetLayout, WidgetLook,
    alert, column, label, overlay, password_entry, scroll,
};

use super::{Message, Ui};
use crate::applets;

pub(super) const ASKED_FIELD: &str = "asked";
/// How tall what a question lists is at most before it scrolls.
const LISTING_HEIGHT: f32 = 240.0;

/// A question over the window and every dialog, asked by a page: its
/// heading and body, lines listed under them as written, a field to type
/// in with its placeholder, and the answers.
pub struct Asked {
    pub heading: String,
    pub body: String,
    pub listing: Option<String>,
    /// A button under what it lists, telling its message and leaving the
    /// question open.
    pub aside: Option<(String, Message)>,
    pub field: Option<String>,
    /// Its field holds a password, shown as dots and wiped as it goes.
    pub secret: bool,
    pub answers: Vec<Reply>,
}

/// An answer to a question, telling what `told` makes of the text typed;
/// one `needing_text` is pressed only once there is some.
pub struct Reply {
    pub label: String,
    pub look: Answer,
    pub told: Rc<dyn Fn(&str) -> Message>,
    pub needing_text: bool,
}

impl Reply {
    pub fn new(label: impl Into<String>, look: Answer, told: Message) -> Self {
        Self {
            label: label.into(),
            look,
            told: Rc::new(move |_| told.clone()),
            needing_text: false,
        }
    }

    /// One pressed only once some text is typed, which it tells.
    pub fn with_text(
        label: impl Into<String>,
        look: Answer,
        told: impl Fn(&str) -> Message + 'static,
    ) -> Self {
        Self {
            label: label.into(),
            look,
            told: Rc::new(told),
            needing_text: true,
        }
    }

    /// One that only closes the question.
    pub fn close(label: impl Into<String>) -> Self {
        Self::new(label, Answer::Plain, Message::Refresh)
    }
}

impl Asked {
    pub fn new(heading: impl Into<String>, body: impl Into<String>, answers: Vec<Reply>) -> Self {
        Self {
            heading: heading.into(),
            body: body.into(),
            listing: None,
            aside: None,
            field: None,
            secret: false,
            answers,
        }
    }

    /// Tells that what `heading` names failed, and why.
    pub fn failure(heading: impl Into<String>, error: impl Into<String>) -> Self {
        Self::new(heading, error, vec![Reply::close(tr!("close"))])
    }
}

pub(super) fn question_view(ui: &Ui, asked: &Asked, asked_secret: &Secret) -> View<Message> {
    let text = ui.draft(ASKED_FIELD).unwrap_or_default();
    let mut extra: Vec<View<_>> = Vec::new();
    if let Some(listing) = &asked.listing {
        extra.push(
            scroll(
                Axis::Down,
                label(listing.clone())
                    .font(meridian_toolkit::Font::MONOSPACE.size(9.0))
                    .wrap()
                    .align(Align::Start, Align::Start),
            )
            .max_content_size(LISTING_HEIGHT)
            .key("listing")
            .into(),
        );
    }
    if let Some((text, told)) = &asked.aside {
        extra.push(
            applets::flat_button(None, Some(text.clone()), text, told.clone())
                .align(Align::Center, Align::Start)
                .key("aside"),
        );
    }
    if let Some(placeholder) = &asked.field {
        let submitted = asked.answers.len().checked_sub(1).map(Message::Answer);
        let field = if asked.secret {
            password_entry(asked_secret).on_password_input(Message::AskedSecret)
        } else {
            meridian_toolkit::entry(text)
                .on_input(|text| Message::Draft(ASKED_FIELD.to_owned(), text))
        };
        let field = field
            .placeholder(placeholder.clone())
            .focus_on_show()
            .align(Align::Fill, Align::Center)
            .margin(Insets {
                left: 9.0,
                right: 9.0,
                ..Insets::default()
            });
        let field = match submitted {
            Some(submitted) => field.on_submit(submitted),
            None => field,
        };
        let metrics = meridian_toolkit::density_metrics();
        extra.push(
            overlay![field]
                .min_size(0.0, metrics.regular_button)
                .radius(metrics.regular_button_radius)
                .background(meridian_toolkit::Paint::Foreground(0.1))
                .focus_within()
                .key("field")
                .into(),
        );
    }
    let has_text = asked_has_text(asked, ui.draft(ASKED_FIELD), asked_secret.as_str());
    let answers = asked
        .answers
        .iter()
        .enumerate()
        .map(|(at, reply)| (reply.label.clone(), reply.look, Message::Answer(at)));
    let mut alert = alert(asked.heading.clone())
        .body(asked.body.clone())
        .answers(answers);
    for (at, reply) in asked.answers.iter().enumerate() {
        if !asked_answer_enabled(reply, has_text) {
            alert = alert.answer_enabled(at, false);
        }
    }
    if extra.is_empty() {
        alert.into()
    } else {
        alert.content(column(extra).spacing(12.0)).into()
    }
}

pub(super) fn asked_has_text(asked: &Asked, draft: Option<&str>, secret: &str) -> bool {
    if asked.secret {
        !secret.trim().is_empty()
    } else {
        draft.is_some_and(|text| !text.trim().is_empty())
    }
}

pub(super) fn asked_answer_enabled(reply: &Reply, has_text: bool) -> bool {
    !reply.needing_text || has_text
}
