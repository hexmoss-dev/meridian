use std::ops::Range;

use meridian_motion::Spring;
use meridian_text::Font;

use crate::{
    entry::Secret,
    view::{IntoView, Paint, View, Widget},
};

/// A text field, from [`crate::entry()`] or [`crate::password_entry()`].
#[must_use]
pub struct Entry<M> {
    view: View<M>,
    revealable: bool,
}

impl<M> Entry<M> {
    pub(crate) fn new(view: View<M>) -> Self {
        Self {
            view,
            revealable: false,
        }
    }

    /// The font of its text, [`Font::BODY`] unless given.
    pub fn font(mut self, font: Font) -> Self {
        self.view = self.view.font(font);
        self
    }

    /// The color of its text, in place of the foreground it is in.
    pub fn color(mut self, paint: impl Into<Paint>) -> Self {
        self.view = self.view.color(paint);
        self
    }

    /// Its text in the middle of its place while it fits there.
    pub fn centered(mut self) -> Self {
        self.view = self.view.centred();
        self
    }

    /// What it shows, dimmed, while it is empty.
    pub fn placeholder(mut self, text: impl Into<String>) -> Self {
        self.view = self.view.placeholder(text);
        self
    }

    /// Shows `suffix` after its text, selected, while that text is the one
    /// given with the caret at its end, as after typing there: typing goes
    /// on in its place, and Tab, Enter or moving the caret takes it into
    /// the text, which is then told as edited. Given for the text it
    /// completes only.
    pub fn completion(mut self, suffix: impl Into<String>) -> Self {
        self.view = self.view.completion(suffix);
        self
    }

    /// Selects `range` of its text, in bytes, as the focus comes to it
    /// other than by a press, in place of all of it: a file's name without
    /// its extension, to be renamed.
    pub fn select_on_focus(mut self, range: Range<usize>) -> Self {
        self.view = self.view.focus_selects(range);
        self
    }

    /// Lines of text, broken where they reach its width and where Enter
    /// types a newline, as tall as they are; Ctrl+Enter submits it. Given
    /// less room than its lines take, it scrolls to show its caret.
    pub fn multiline(mut self) -> Self {
        self.view = self.view.multiline();
        self
    }

    /// On a multiline field, submits on plain Enter and inserts a newline on
    /// Shift+Enter.
    pub fn submit_on_enter(mut self) -> Self {
        self.view = self.view.submit_on_enter();
        self
    }

    /// Blocks edits, paste, cut, and input methods while allowing text
    /// selection and Ctrl+C copy.
    pub fn read_only(mut self) -> Self {
        self.view = self.view.read_only();
        self
    }

    /// Shows a left gutter with logical line numbers on a multiline field.
    pub fn line_numbers(mut self) -> Self {
        self.view = self.view.line_numbers();
        self
    }

    /// Highlights byte `ranges` behind the text, drawing `active` (index into
    /// `ranges`) with stronger emphasis.
    pub fn highlights(
        mut self,
        ranges: impl IntoIterator<Item = Range<usize>>,
        active: Option<usize>,
    ) -> Self {
        self.view = self.view.highlights(ranges.into_iter().collect(), active);
        self
    }

    /// Highlights every case-insensitive occurrence of `query` in the field's
    /// text, emphasizing match `active`.
    pub fn find(mut self, query: &str, active: Option<usize>) -> Self {
        let ranges = if let crate::view::Kind::Entry(entry) = &self.view.kind {
            find_case_insensitive(entry.text.as_str(), query)
        } else {
            Vec::new()
        };
        self.view = self.view.highlights(ranges, active);
        self
    }

    /// Styles byte ranges of the entry text with colors, weights, italics,
    /// monospace, or underlines.
    pub fn spans(mut self, spans: impl IntoIterator<Item = crate::view::TextSpan>) -> Self {
        self.view = self.view.spans(spans.into_iter().collect());
        self
    }

    /// Asking for digits, which input methods are told, so that on-screen
    /// keys show a number pad.
    pub fn numeric(mut self) -> Self {
        self.view = self.view.digits();
        self
    }

    /// Has the component told what `edited` makes of its text each time it
    /// is edited.
    pub fn on_input(mut self, edited: impl Fn(String) -> M + 'static) -> Self {
        self.view = self.view.on_input(edited);
        self
    }

    /// Has the component told what `edited` makes of a secret field's text
    /// each time it is edited, kept secret.
    pub fn on_password_input(mut self, edited: impl Fn(Secret) -> M + 'static) -> Self {
        self.view = self.view.on_secret_input(edited);
        self
    }

    /// Has the component told `message` when Enter is pressed in it.
    pub fn on_submit(mut self, message: M) -> Self {
        self.view = self.view.on_submit(message);
        self
    }

    /// Intercepts paste actions (Ctrl+V, Shift+Insert, and the built-in text
    /// context menu's Paste item). Returning `Some(message)` delivers `message`
    /// without pasting plain text; returning `None` falls through to native
    /// text paste, preserving caret position, selection, and undo history.
    pub fn on_paste(mut self, pasted: impl Fn() -> Option<M> + 'static) -> Self {
        self.view = self.view.on_paste(pasted);
        self
    }

    /// Shows what a secret field holds as it is, in place of dots, while
    /// `revealed`: it is still never copied out or told to input methods.
    pub fn show_password(mut self, revealed: bool) -> Self {
        self.view = self.view.revealed(revealed);
        self
    }

    /// Adds a trailing eye toggle button inside the field that reveals or
    /// conceals the secret without component state.
    pub fn revealable(mut self) -> Self {
        self.revealable = true;
        self
    }
}

impl<M> From<Entry<M>> for View<M> {
    fn from(entry: Entry<M>) -> Self {
        use crate::{WidgetAccess, WidgetLayout, WidgetLook};
        if !entry.revealable {
            return entry.view;
        }
        let mut inner = entry.view;
        if let crate::view::Kind::Entry(field) = &mut inner.kind {
            field.owned_reveal = true;
        }
        let margin = std::mem::take(&mut inner.layout.margin);
        let key = inner.key.take();
        let eye_icon = |icon_name: &str, name: String, shown: bool| {
            crate::icon(icon_name, 16.0)
                .opacity(meridian_style::DIM)
                .align(crate::view::Align::Center, crate::view::Align::Center)
                .accessible_name(name)
                .hidden_from_access()
                .key(shown)
        };
        let icons = crate::view::owned_stack(
            false,
            [
                eye_icon(
                    "view-reveal-symbolic",
                    crate::i18n::tr!("show-password"),
                    false,
                ),
                eye_icon(
                    "view-conceal-symbolic",
                    crate::i18n::tr!("hide-password"),
                    true,
                ),
            ],
        )
        .crossfade(Spring::QUICK)
        .align(crate::view::Align::Center, crate::view::Align::Center);
        let mut toggle = inline_icon_button_with(icons, None).key("reveal");
        toggle.handlers_mut().toggle_reveal = true;
        let mut row: View<M> = crate::row![
            inner
                .expand_width()
                .align(crate::view::Align::Fill, crate::view::Align::Center)
                .key("entry"),
            toggle,
        ]
        .spacing(4.0)
        .align(crate::view::Align::Fill, crate::view::Align::Center)
        .expand_width()
        .margin(margin)
        .into();
        row.key = key;
        row
    }
}

impl<M> IntoView<M> for Entry<M> {}

impl<M> Widget for Entry<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            view: change(self.view),
            revealable: self.revealable,
        }
    }
}

/// Concentric flat icon button sized to sit inside a field pill with a 3 px inset.
#[track_caller]
pub(crate) fn inline_icon_button<M>(icon_name: &str, name: impl Into<String>) -> View<M> {
    use crate::{WidgetLayout, WidgetLook, view::Align};
    let icon = crate::icon(icon_name, 16.0)
        .opacity(meridian_style::DIM)
        .align(Align::Center, Align::Center);
    inline_icon_button_with(icon, Some(name.into()))
}

#[track_caller]
fn inline_icon_button_with<M>(content: impl IntoView<M>, name: Option<String>) -> View<M> {
    use crate::{WidgetAccess, WidgetLayout, WidgetLook, WidgetMotion, access::Role, view::Align};
    let metrics = crate::density::density_metrics();
    let mut button: View<M> = crate::overlay![content]
        .min_size(metrics.small_button, metrics.small_button)
        .radius_within(
            metrics.regular_button_radius,
            crate::navigation::CAPSULE_ROOM,
        )
        .hover_background(Paint::Foreground(0.07))
        .pressed_background(Paint::Foreground(0.16))
        .color_transition(Spring::QUICK)
        .press_scale()
        .align(Align::Center, Align::Center)
        .role(Role::Button)
        .into();
    if let Some(name) = name {
        button = button.accessible_name(name);
    }
    button.handlers_mut().keeps_popover = true;
    button
}

fn find_case_insensitive(text: &str, query: &str) -> Vec<Range<usize>> {
    let needle = query.to_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }
    let mut folded = String::with_capacity(text.len());
    let mut byte_map: Vec<(usize, usize, usize)> = Vec::with_capacity(text.len());
    for (orig_start, ch) in text.char_indices() {
        let orig_end = orig_start + ch.len_utf8();
        for lower in ch.to_lowercase() {
            folded.push(lower);
        }
        let fold_end = folded.len();
        byte_map.resize(fold_end, (orig_start, orig_end, fold_end));
    }
    let mut ranges = Vec::new();
    let mut from = 0;
    while let Some(pos) = folded[from..].find(&needle) {
        let start = from + pos;
        let end = start + needle.len();
        let orig_start = byte_map[start].0;
        let orig_end = byte_map[end - 1].1;
        ranges.push(orig_start..orig_end);
        from = byte_map[end - 1].2;
    }
    ranges
}

#[cfg(test)]
mod tests;
