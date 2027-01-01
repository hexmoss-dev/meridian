//! Styled multiline `TextArea` and read-only `log_view`.

use meridian_text::Font;

use super::error_label;
use crate::{
    IntoView, Widget, WidgetLayout, WidgetLook,
    controls::LIST_RADIUS,
    paint,
    view::{Insets, Kind, Length, Paint, View, entry},
};

const TEXT_AREA_MIN_HEIGHT: f32 = 88.0;
/// Inner padding around a [`TextArea`]'s text.
const TEXT_AREA_PADDING: f32 = 12.0;

/// A styled multiline text area, from [`text_area`]: wraps an editable or
/// read-only multiline [`crate::Entry`] inside a rounded field container with
/// consistent padding, surface fill, and focus ring.
#[must_use]
pub struct TextArea<M> {
    box_view: View<M>,
    field: crate::widgets::Entry<M>,
    min_height: f32,
    max_height: Option<f32>,
    error: Option<String>,
}

/// A styled multiline text area holding `text`.
///
/// Borrows `text` as `&str` to match [`crate::entry`], since callers usually
/// pass a field from component state on every rebuild.
#[doc(alias = "multiline")]
#[doc(alias = "editor")]
#[track_caller]
pub fn text_area<M>(text: &str) -> TextArea<M> {
    TextArea {
        box_view: crate::overlay(Vec::<View<M>>::new())
            .radius(LIST_RADIUS)
            .clip()
            .background(Paint::Foreground(0.08))
            .focus_within()
            .into(),
        field: entry(text).multiline(),
        min_height: TEXT_AREA_MIN_HEIGHT,
        max_height: None,
        error: None,
    }
}

/// A read-only monospace multiline text view suited to streaming logs and
/// transcripts, backed by paragraph-incremental layout and viewport-sliced
/// rendering with full cross-line selection, find highlights, and copy.
///
/// Borrows `text` as `&str` to match [`crate::entry`], since callers usually
/// pass a buffer from component state on every rebuild.
#[doc(alias = "console")]
#[doc(alias = "transcript")]
#[track_caller]
pub fn log_view<M>(text: &str) -> TextArea<M> {
    text_area(text).font(Font::MONOSPACE).read_only()
}

impl<M> TextArea<M> {
    /// Dimmed placeholder text shown while empty.
    pub fn placeholder(mut self, text: impl Into<String>) -> Self {
        self.field = self.field.placeholder(text);
        self
    }

    /// Sets the text font (`Font::BODY` by default).
    pub fn font(mut self, font: Font) -> Self {
        self.field = self.field.font(font);
        self
    }

    /// Disallows editing while keeping text selection and copy active.
    pub fn read_only(mut self) -> Self {
        self.field = self.field.read_only();
        self
    }

    /// Shows a left gutter with logical line numbers.
    pub fn line_numbers(mut self) -> Self {
        self.field = self.field.line_numbers();
        self
    }

    /// Highlights every case-insensitive occurrence of `query`, emphasizing
    /// match `active`.
    pub fn find(mut self, query: &str, active: Option<usize>) -> Self {
        self.field = self.field.find(query, active);
        self
    }

    /// Highlights byte `ranges`, emphasizing `active`.
    pub fn highlights(
        mut self,
        ranges: impl IntoIterator<Item = std::ops::Range<usize>>,
        active: Option<usize>,
    ) -> Self {
        self.field = self.field.highlights(ranges, active);
        self
    }

    /// Styles byte ranges of the text with colors, weights, italics,
    /// monospace, or underlines.
    pub fn spans(mut self, spans: impl IntoIterator<Item = crate::view::TextSpan>) -> Self {
        self.field = self.field.spans(spans);
        self
    }

    /// Sets minimum height in logical pixels (default 88 px).
    pub fn min_height(mut self, height: impl Into<Length>) -> Self {
        self.min_height = height.into().0;
        self
    }

    /// Caps height in logical pixels; lines past this scroll inside the field.
    pub fn max_height(mut self, height: impl Into<Length>) -> Self {
        self.max_height = Some(height.into().0);
        self
    }

    /// Shows an inline validation error under the text area and rims its box
    /// in the error color while `message` is non-empty.
    pub fn error(mut self, message: impl Into<String>) -> Self {
        let message = message.into();
        self.error = (!message.is_empty()).then_some(message);
        self
    }

    /// Tells what `edited` makes of the text after each edit.
    pub fn on_input(mut self, edited: impl Fn(String) -> M + 'static) -> Self {
        self.field = self.field.on_input(edited);
        self
    }

    /// Tells `message` on Ctrl+Enter (or plain Enter when [`Self::submit_on_enter`] is set).
    pub fn on_submit(mut self, message: M) -> Self {
        self.field = self.field.on_submit(message);
        self
    }

    /// Intercepts paste actions (Ctrl+V, Shift+Insert, and the built-in text
    /// context menu's Paste item). Returning `Some(message)` delivers `message`
    /// without pasting plain text; returning `None` falls through to native
    /// text paste.
    pub fn on_paste(mut self, pasted: impl Fn() -> Option<M> + 'static) -> Self {
        self.field = self.field.on_paste(pasted);
        self
    }

    /// Submits on plain Enter and inserts a newline on Shift+Enter.
    pub fn submit_on_enter(mut self) -> Self {
        self.field = self.field.submit_on_enter();
        self
    }
}

impl<M> From<TextArea<M>> for View<M> {
    fn from(area: TextArea<M>) -> Self {
        let TextArea {
            mut box_view,
            field,
            min_height,
            max_height,
            error,
        } = area;
        box_view.kind = Kind::Overlay(vec![
            crate::overlay![field.margin(Insets::all(TEXT_AREA_PADDING))]
                .radius(LIST_RADIUS)
                .clip()
                .into(),
        ]);
        box_view = box_view.min_size(0.0, min_height);
        if let Some(most) = max_height {
            box_view = box_view.max_height(most);
        }
        match error {
            Some(message) => {
                crate::column![box_view.border(1.0, paint::ERROR), error_label(message),]
                    .spacing(4.0)
                    .into()
            }
            None => box_view,
        }
    }
}

impl<M> IntoView<M> for TextArea<M> {}

impl<M> Widget for TextArea<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            box_view: change(self.box_view),
            ..self
        }
    }
}
