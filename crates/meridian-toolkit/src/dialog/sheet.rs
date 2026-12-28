use meridian_text::Font;

use super::{
    ALERT_SIDES, ANSWER_SPACING, BOTTOM_ANSWER_SPACING, DIALOG_HEADER, DIALOG_ROOM, SHEET_RADIUS,
    apply_width, bottom_answer_height, sheet, wrap_scrim,
};
use crate::access::Role;
use crate::button::button;
use crate::paint;
use crate::view::{
    Align, Axis, Insets, IntoView, Kind, Length, Sink, View, Widget, WidgetAccess, WidgetInput,
    WidgetLayout, WidgetLook, column, empty, label, responsive, scroll, spinner,
};

const DIALOG_WIDTH: f32 = 420.0;
const BUSY_WIDTH: f32 = 360.0;

/// A modal dialog, from [`dialog`]: titled header with a close button,
/// optional scrolled body, Escape dismissal, and a window scrim (omitted
/// automatically when [`WidgetLayout::whole_window`] or [`Self::no_scrim`] is
/// set).
#[must_use]
pub struct Dialog<M> {
    sheet: View<M>,
    title: String,
    width: f32,
    max_height: Option<f32>,
    close: Sink<M>,
    escape: Option<Sink<M>>,
    content: View<M>,
    scrim: bool,
    dismiss_on_scrim: bool,
}

#[track_caller]
pub(crate) fn modal_sheet<M>(width: f32) -> View<M> {
    sheet(SHEET_RADIUS, width, empty()).modal()
}

/// A dialog titled `title` over `content`, closed by its header button or
/// Escape telling `close`. Defaults to 420 px wide with a blocking scrim.
#[track_caller]
pub fn dialog<M: Clone>(
    title: impl Into<String>,
    close: M,
    content: impl IntoView<M>,
) -> Dialog<M> {
    dialog_sink(title, Sink::Tell(close), content)
}

#[track_caller]
pub(crate) fn dialog_on_sheet<M: Clone>(
    sheet: View<M>,
    title: impl Into<String>,
    close: M,
    content: impl IntoView<M>,
) -> Dialog<M> {
    Dialog {
        sheet,
        title: title.into(),
        width: DIALOG_WIDTH,
        max_height: None,
        close: Sink::Tell(close),
        escape: None,
        content: content.into(),
        scrim: true,
        dismiss_on_scrim: false,
    }
}

#[track_caller]
pub(crate) fn dialog_sink<M: Clone>(
    title: impl Into<String>,
    close: Sink<M>,
    content: impl IntoView<M>,
) -> Dialog<M> {
    Dialog {
        sheet: sheet(SHEET_RADIUS, DIALOG_WIDTH, empty()).modal(),
        title: title.into(),
        width: DIALOG_WIDTH,
        max_height: None,
        close,
        escape: None,
        content: content.into(),
        scrim: true,
        dismiss_on_scrim: false,
    }
}

impl<M> Dialog<M> {
    /// Sets the dialog sheet's width in logical pixels (default 420 px).
    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.width = width.into().0;
        self
    }

    /// Scrolls the dialog's content vertically once taller than `max_height`.
    pub fn max_height(mut self, max_height: impl Into<Length>) -> Self {
        self.max_height = Some(max_height.into().0);
        self
    }

    /// Omits the backdrop scrim behind the dialog sheet.
    pub fn no_scrim(mut self) -> Self {
        self.scrim = false;
        self
    }

    /// Closes the dialog when the backdrop scrim outside the sheet is pressed.
    pub fn dismiss_on_scrim(mut self) -> Self {
        self.dismiss_on_scrim = true;
        self
    }

    pub(crate) fn on_escape(mut self, message: M) -> Self {
        self.escape = Some(Sink::Tell(message));
        self
    }
}

fn has_vertical_scroll<M>(view: &View<M>) -> bool {
    match &view.kind {
        Kind::Scroll(scroll) if scroll.axis == Axis::Down => true,
        Kind::Scroll(scroll) => has_vertical_scroll(&scroll.content),
        Kind::Overlay(children) | Kind::Boxed(crate::view::Boxed { children, .. }) => {
            children.iter().any(has_vertical_scroll)
        }
        Kind::Stack(stack) => stack.children.iter().any(has_vertical_scroll),
        _ => false,
    }
}

fn scrolls_vertically<M>(view: &View<M>) -> bool {
    match &view.kind {
        Kind::Scroll(scroll) if scroll.axis == Axis::Down => true,
        Kind::Scroll(scroll) if scroll.paged.is_some() => has_vertical_scroll(&scroll.content),
        _ => false,
    }
}

#[track_caller]
fn scroll_dialog_content<M>(
    content: View<M>,
    max_height: Option<f32>,
    bottom_corner: crate::view::CornerClearance,
) -> View<M> {
    if max_height.is_none() && scrolls_vertically(&content) {
        return content;
    }
    scroll(Axis::Down, content)
        .bar_ends_with_corners(
            (0.0, crate::view::CornerClearance::None),
            (0.0, bottom_corner),
        )
        .max_content_size(max_height.unwrap_or(f32::INFINITY))
        .into()
}

impl<M: Clone> From<Dialog<M>> for View<M> {
    fn from(dialog: Dialog<M>) -> Self {
        let Dialog {
            sheet,
            title,
            width,
            max_height,
            close,
            escape,
            content,
            scrim,
            dismiss_on_scrim,
        } = dialog;
        let mut sheet = apply_width(sheet, width);
        let escaped = escape.unwrap_or_else(|| close.clone());
        let scrim_dismiss = dismiss_on_scrim.then(|| close.clone());
        let close_btn = crate::window_buttons::close_button_sink(close)
            .align(Align::End, Align::Center)
            .margin(Insets {
                right: ((DIALOG_HEADER - crate::window_buttons::CIRCLE) / 2.0).floor(),
                ..Insets::default()
            })
            .key("close");
        let header = crate::overlay![heading(title.clone(), 48.0), close_btn]
            .min_size(0.0, DIALOG_HEADER)
            .window_handle()
            .key("header");
        let content = scroll_dialog_content(
            content,
            max_height,
            crate::view::CornerClearance::Scaled(SHEET_RADIUS),
        );
        sheet.kind = Kind::Overlay(vec![
            crate::column![header, content.expand().key("content")].into(),
        ]);
        let access = sheet.handlers.access_mut();
        access.role.get_or_insert(Role::Dialog);
        access.name.get_or_insert(title);
        let sheet = escaped.attach_shortcut(sheet, "Escape");
        wrap_scrim(sheet, scrim, scrim_dismiss)
    }
}

impl<M: Clone> IntoView<M> for Dialog<M> {}

impl<M: Clone> Widget for Dialog<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            sheet: change(self.sheet),
            ..self
        }
    }
}

#[track_caller]
fn heading<M>(title: String, end: f32) -> View<M> {
    let sides = end.max(ALERT_SIDES);
    label(title)
        .font(Font::HEADING)
        .ellipsize()
        .align(Align::Center, Align::Center)
        .margin(Insets {
            left: sides,
            right: sides,
            ..Insets::default()
        })
        .into()
}

/// A modal form dialog, from [`form_dialog`]: titled header, content
/// (optionally scrolled via [`Self::max_height`]), Cancel and Confirm buttons
/// at its end, Escape cancellation, and a non-dismissing backdrop scrim.
#[must_use]
pub struct FormDialog<M> {
    sheet: View<M>,
    title: String,
    width: f32,
    max_height: Option<f32>,
    cancel: Option<(String, M)>,
    confirm: Option<(String, Option<M>, bool)>,
    content: View<M>,
    scrim: bool,
}

/// A form dialog titled `title` over `content`. Configure actions with
/// [`FormDialog::cancel`] and [`FormDialog::confirm`] (or
/// [`FormDialog::destructive_confirm`]). Defaults to 420 px wide.
#[track_caller]
pub fn form_dialog<M: Clone>(title: impl Into<String>, content: impl IntoView<M>) -> FormDialog<M> {
    FormDialog {
        sheet: sheet(SHEET_RADIUS, DIALOG_WIDTH, empty()).modal(),
        title: title.into(),
        width: DIALOG_WIDTH,
        max_height: None,
        cancel: None,
        confirm: None,
        content: content.into(),
        scrim: true,
    }
}

impl<M> FormDialog<M> {
    /// Sets the dialog sheet's width in logical pixels (default 420 px).
    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.width = width.into().0;
        self
    }

    /// Scrolls the form content vertically once taller than `max_height`.
    pub fn max_height(mut self, max_height: impl Into<Length>) -> Self {
        self.max_height = Some(max_height.into().0);
        self
    }

    /// Adds the canceling action button (`label`), also triggered by Escape.
    pub fn cancel(mut self, label: impl Into<String>, message: M) -> Self {
        self.cancel = Some((label.into(), message));
        self
    }

    /// Adds the suggested confirm button (`label`), disabled while `message`
    /// is `None`.
    pub fn confirm(mut self, label: impl Into<String>, message: Option<M>) -> Self {
        self.confirm = Some((label.into(), message, false));
        self
    }

    /// Adds a destructive confirm button (`label`), disabled while `message`
    /// is `None`.
    pub fn destructive_confirm(mut self, label: impl Into<String>, message: Option<M>) -> Self {
        self.confirm = Some((label.into(), message, true));
        self
    }

    /// Omits the backdrop scrim behind the dialog sheet.
    pub fn no_scrim(mut self) -> Self {
        self.scrim = false;
        self
    }
}

fn style_form_button<M>(
    btn: crate::button::Button<M>,
    along_bottom: bool,
) -> crate::button::Button<M> {
    if along_bottom {
        let height = bottom_answer_height();
        btn.large()
            .min_size(0.0, height)
            .radius(meridian_style::control_radius(height))
            .expand_width()
    } else {
        btn
    }
}

fn form_action_buttons<M: Clone>(
    cancel: Option<&(String, M)>,
    confirm: Option<&(String, Option<M>, bool)>,
    along_bottom: bool,
) -> Vec<View<M>> {
    let mut buttons = Vec::new();
    if let Some((text, msg)) = cancel {
        let btn = button(text.clone()).floating().on_press(msg.clone());
        buttons.push(style_form_button(btn, along_bottom).key("cancel").into());
    }
    if let Some((text, msg, destructive)) = confirm {
        let styled = if *destructive {
            if along_bottom {
                button(text.clone())
                    .floating()
                    .foreground(paint::DESTRUCTIVE_TEXT)
            } else {
                button(text.clone()).floating().destructive()
            }
        } else {
            button(text.clone()).floating().suggested()
        };
        let btn = match msg {
            Some(pressed) => styled.on_press(pressed.clone()),
            // A button still, though it does nothing yet.
            None => styled.enabled(false).role(Role::Button),
        };
        buttons.push(style_form_button(btn, along_bottom).key("confirm").into());
    }
    buttons
}

impl<M: Clone> From<FormDialog<M>> for View<M> {
    fn from(dialog: FormDialog<M>) -> Self {
        let FormDialog {
            sheet,
            title,
            width,
            max_height,
            cancel,
            confirm,
            content,
            scrim,
        } = dialog;
        let mut sheet = apply_width(sheet, width);
        let escaped = cancel.as_ref().map(|(_, msg)| msg.clone());
        let has_buttons = cancel.is_some() || confirm.is_some();
        let header = crate::overlay![heading(title.clone(), ALERT_SIDES)]
            .min_size(0.0, DIALOG_HEADER)
            .window_handle()
            .key("header");
        let bottom_corner = if has_buttons {
            crate::view::CornerClearance::None
        } else {
            crate::view::CornerClearance::Scaled(SHEET_RADIUS)
        };
        let content = scroll_dialog_content(content, max_height, bottom_corner);
        let answers = has_buttons.then(|| {
            let beside = crate::row(form_action_buttons(
                cancel.as_ref(),
                confirm.as_ref(),
                false,
            ))
            .spacing(ANSWER_SPACING)
            .align(Align::End, Align::Center);
            let stacked =
                crate::column(form_action_buttons(cancel.as_ref(), confirm.as_ref(), true))
                    .spacing(BOTTOM_ANSWER_SPACING);
            responsive(width + 2.0 * DIALOG_ROOM, stacked, beside)
                .margin(Insets {
                    top: 0.0,
                    right: ALERT_SIDES,
                    bottom: ALERT_SIDES,
                    left: ALERT_SIDES,
                })
                .key("answers")
        });
        sheet.kind = Kind::Overlay(vec![
            crate::column![header, content.expand().key("content"), ..answers].into(),
        ]);
        let access = sheet.handlers.access_mut();
        access.role.get_or_insert(Role::Dialog);
        access.name.get_or_insert(title);
        let sheet = match escaped {
            Some(msg) => sheet.shortcut("Escape", msg),
            None => sheet,
        };
        wrap_scrim(sheet, scrim, None)
    }
}

impl<M: Clone> IntoView<M> for FormDialog<M> {}

impl<M: Clone> Widget for FormDialog<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            sheet: change(self.sheet),
            ..self
        }
    }
}

/// A non-dismissible modal progress sheet, from [`busy_dialog`], showing a
/// spinner and status text, with an optional cancel button.
#[must_use]
pub struct BusyDialog<M> {
    sheet: View<M>,
    title: String,
    body: String,
    width: f32,
    cancel: Option<(String, M)>,
    scrim: bool,
}

/// A modal busy sheet headed `title` with status `body` and a spinner. Cannot
/// be dismissed by clicking outside or pressing Escape unless
/// [`BusyDialog::cancel`] is set.
#[track_caller]
pub fn busy_dialog<M: Clone>(title: impl Into<String>, body: impl Into<String>) -> BusyDialog<M> {
    BusyDialog {
        sheet: sheet(SHEET_RADIUS, BUSY_WIDTH, empty()).modal(),
        title: title.into(),
        body: body.into(),
        width: BUSY_WIDTH,
        cancel: None,
        scrim: true,
    }
}

impl<M> BusyDialog<M> {
    /// Sets the dialog sheet's width in logical pixels (default 360 px).
    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.width = width.into().0;
        self
    }

    /// Offers a cancel button (`label`), also triggered by Escape.
    pub fn cancel(mut self, label: impl Into<String>, message: M) -> Self {
        self.cancel = Some((label.into(), message));
        self
    }

    /// Omits the backdrop scrim behind the dialog sheet.
    pub fn no_scrim(mut self) -> Self {
        self.scrim = false;
        self
    }
}

impl<M: Clone> From<BusyDialog<M>> for View<M> {
    fn from(dialog: BusyDialog<M>) -> Self {
        let BusyDialog {
            sheet,
            title,
            body,
            width,
            cancel,
            scrim,
        } = dialog;
        let mut sheet = apply_width(sheet, width);
        let escaped = cancel.as_ref().map(|(_, msg)| msg.clone());
        let mut parts: Vec<View<M>> = vec![
            spinner()
                .min_size(32.0, 32.0)
                .align(Align::Center, Align::Center),
        ];
        if !title.is_empty() {
            parts.push(
                label(title.clone())
                    .font(Font::TITLE)
                    .wrap()
                    .centered()
                    .align(Align::Center, Align::Start)
                    .into(),
            );
        }
        if !body.is_empty() {
            parts.push(
                label(body.clone())
                    .wrap()
                    .centered()
                    .opacity(meridian_style::DIM)
                    .align(Align::Center, Align::Start)
                    .into(),
            );
        }
        if let Some((text, msg)) = cancel {
            parts.push(
                button(text)
                    .floating()
                    .on_press(msg)
                    .align(Align::Center, Align::Start)
                    .margin(Insets {
                        top: 8.0,
                        ..Insets::default()
                    })
                    .key("cancel")
                    .into(),
            );
        }
        sheet.kind = Kind::Overlay(vec![
            column(parts)
                .spacing(12.0)
                .margin(Insets::all(ALERT_SIDES))
                .into(),
        ]);
        let access = sheet.handlers.access_mut();
        access.role.get_or_insert(Role::Dialog);
        access.name.get_or_insert(title);
        access.description.get_or_insert(body);
        let sheet = match escaped {
            Some(msg) => sheet.shortcut("Escape", msg),
            None => sheet,
        };
        wrap_scrim(sheet, scrim, None)
    }
}

impl<M: Clone> IntoView<M> for BusyDialog<M> {}

impl<M: Clone> Widget for BusyDialog<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            sheet: change(self.sheet),
            ..self
        }
    }
}
