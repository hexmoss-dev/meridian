//! What a window shows over what is in it for a moment: a dialog on a
//! sheet, an alert asking for an answer, and a toast telling of something
//! done, and a choice of colors, with the shade dimming the window under
//! all but the toast. In a window too narrow for them, dialogs and alerts
//! lie along its bottom.

use std::time::Duration;

use meridian_motion::Spring;
use meridian_style::{Scheme, Tier};
use meridian_text::Font;

use crate::{controls, i18n::tr, paint};

use crate::access::Role;
use crate::button::{button, icon_button};
use crate::view::{
    Align, Axis, Insets, IntoView, Key, Keysym, Kind, Length, Paint, Sink, View, Widget,
    WidgetAccess, WidgetInput, WidgetLayout, WidgetLook, WidgetMotion, column, empty, entry, grid,
    icon, label, overlay, responsive, row, scroll, spinner,
};

pub(crate) const DIALOG_WIDTH: f32 = 420.0;
const BUSY_WIDTH: f32 = 360.0;

/// How round a dialog's sheet is, and an alert's.
pub const SHEET_RADIUS: f32 = 18.0;
pub(crate) const ALERT_RADIUS: f32 = 18.0;
pub(crate) const ALERT_WIDTH: f32 = 372.0;
pub(crate) const ALERT_SIDES: f32 = 24.0;
pub(crate) const ALERT_TOP: f32 = 32.0;
pub(crate) const ANSWER_SPACING: f32 = 12.0;
pub(crate) const DIALOG_ROOM: f32 = 24.0;
pub(crate) const BOTTOM_INSET: f32 = crate::app_window::INSET;
#[cfg(all(feature = "testing", feature = "own-drawing"))]
pub(crate) const BOTTOM_RADIUS: f32 =
    meridian_style::WINDOW_RADIUS - BOTTOM_INSET / meridian_style::CONTINUOUS;
#[cfg(any(test, all(feature = "testing", feature = "own-drawing")))]
pub(crate) const BOTTOM_ANSWER: f32 = 50.0;
pub(crate) const BOTTOM_ANSWER_SPACING: f32 = 10.0;
pub(crate) const DIALOG_HEADER: f32 = 47.0;
#[cfg(all(feature = "testing", feature = "own-drawing"))]
pub(crate) const TOAST: f32 = 40.0;

fn bottom_answer_height() -> f32 {
    crate::density::density_metrics().large_button + 6.0
}

fn toast_height() -> f32 {
    crate::density::density_metrics().small_button + 12.0
}

fn banner_height() -> f32 {
    crate::density::density_metrics().regular_button + 14.0
}
pub(crate) const TOAST_BOTTOM: f32 = 24.0;
pub(crate) const TOAST_SIDES: f32 = 12.0;
const PALETTE: [[u32; 5]; 9] = [
    [0x99c1f1, 0x62a0ea, 0x3584e4, 0x1c71d8, 0x1a5fb4],
    [0x8ff0a4, 0x57e389, 0x33d17a, 0x2ec27e, 0x26a269],
    [0xf9f06b, 0xf8e45c, 0xf6d32d, 0xf5c211, 0xe5a50a],
    [0xffbe6f, 0xffa348, 0xff7800, 0xe66100, 0xc64600],
    [0xf66151, 0xed333b, 0xe01b24, 0xc01c28, 0xa51d2d],
    [0xdc8add, 0xc061cb, 0x9141ac, 0x813d9c, 0x613583],
    [0xcdab8f, 0xb5835a, 0x986a44, 0x865e3c, 0x63452c],
    [0xffffff, 0xf6f5f4, 0xdeddda, 0xc0bfbc, 0x9a9996],
    [0x77767b, 0x5e5c64, 0x3d3846, 0x241f31, 0x000000],
];
pub(crate) const SWATCH: f32 = 36.0;
pub(crate) const SWATCH_SPACING: f32 = 6.0;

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

/// The window shaded under a dialog, which takes presses meant for what
/// is under it, telling `dismissed` of one.
#[doc(alias = "backdrop")]
#[doc(alias = "modal_backdrop")]
#[track_caller]
pub fn scrim<M>(dismissed: Option<M>) -> View<M> {
    scrim_sink(dismissed.map(Sink::Tell))
}

#[track_caller]
pub(crate) fn scrim_sink<M>(dismissed: Option<Sink<M>>) -> View<M> {
    let shade = empty()
        .expand()
        .background(Paint::styled(|style| {
            Paint::Color(match style.scheme {
                Scheme::Light => [0.0, 0.0, 0.024, 0.14],
                Scheme::Dark => [0.0, 0.0, 0.024, 0.5],
            })
        }))
        .fade_transition(Spring::SWIFT)
        .input_region()
        .hidden_from_access();
    match dismissed {
        Some(dismissed) => dismissed.attach_press(shade),
        None => shade,
    }
}

#[track_caller]
fn sheet<M>(radius: f32, width: f32, content: View<M>) -> View<M> {
    let along_bottom = empty()
        .clip()
        .background(paint::WINDOW)
        .foreground(paint::ON_WINDOW)
        .align(Align::Fill, Align::End)
        .margin(Insets::all(BOTTOM_INSET))
        .styled_layout(|layout, look, style| {
            layout.margin = Insets::all(crate::app_window::window_inset(style.corner_scale));
            look.radii = [crate::app_window::panel_radius(style); 4];
            look.corner_scale = Some(crate::view::CornerScaling::Concentric {
                simple: style.simple_corners,
            });
            if style.shadows_enabled {
                look.box_shadow = Some(controls::cast(style.shadows.dialog));
            }
        })
        .slide_fade_transition(Spring::SWIFT, 0.0, 24.0);
    View::from(
        crate::overlay![content]
            .min_size(width, 0.0)
            .max_width(width)
            .radius(radius)
            .clip(),
    )
    .styled(|look, style| {
        if style.shadows_enabled {
            look.box_shadow = Some(controls::cast(style.shadows.dialog));
        }
    })
    .background(paint::WINDOW)
    .foreground(paint::ON_WINDOW)
    .input_region()
    .align(Align::Center, Align::Center)
    .below_width(width + 2.0 * DIALOG_ROOM, along_bottom)
}

fn apply_width<M>(mut sheet: View<M>, width: f32) -> View<M> {
    sheet.layout.least[0] = width;
    sheet.layout.most[0] = Some(width);
    if let Some(alt) = &mut sheet.alternate {
        alt.when = crate::view::When::Below(width + 2.0 * DIALOG_ROOM);
    }
    sheet
}

fn wrap_scrim<M: Clone>(mut sheet: View<M>, with_scrim: bool, dismiss: Option<Sink<M>>) -> View<M> {
    if sheet.handlers.whole_window() {
        return sheet;
    }
    if sheet.layout.margin == Insets::default() {
        sheet.layout.margin = Insets::y(DIALOG_ROOM);
    }
    sheet = sheet.fade_scaled(Spring::SWIFT, 0.94);
    if let Some(alt) = &mut sheet.alternate
        && alt.look.fade.is_none()
    {
        alt.look.fade = sheet.look.fade;
    }
    if !with_scrim {
        return sheet;
    }
    let key = sheet.key.take();
    let mut wrapped: View<M> = crate::overlay![scrim_sink(dismiss), sheet].into();
    wrapped.look_mut().fade = Some(crate::view::FadeTransition {
        spring: Spring::SWIFT,
        scale: None,
        offset: meridian_canvas::Point::default(),
        children_only: true,
    });
    wrapped.key = key;
    wrapped
}

/// A full-window modal media lightbox overlay, from [`lightbox`]: fades a
/// dark scrim on [`Spring::QUICK`], scales and fades its stage on
/// [`Spring::SWIFT`], and slides optional top and bottom floating chrome
/// bars in and out on [`Spring::QUICK`].
#[must_use]
pub struct Lightbox<M> {
    shell: View<M>,
    stage: View<M>,
    top: Option<View<M>>,
    bottom: Option<View<M>>,
    close: M,
    scrim_opacity: f32,
}

/// Full-window modal media lightbox over a dark scrim; pressing the scrim
/// or Escape tells `close`.
#[track_caller]
pub fn lightbox<M: Clone>(stage: impl IntoView<M>, close: M) -> Lightbox<M> {
    let shell: View<M> = empty()
        .modal()
        .shortcut("Escape", close.clone())
        .key("lightbox");
    Lightbox {
        shell,
        stage: stage.into(),
        top: None,
        bottom: None,
        close,
        scrim_opacity: 0.88,
    }
}

impl<M> Lightbox<M> {
    /// Floating chrome anchored at the top of the lightbox, sliding in from
    /// above on [`Spring::QUICK`].
    pub fn top(mut self, view: impl IntoView<M>) -> Self {
        self.top = Some(view.into());
        self
    }

    /// Floating chrome anchored at the bottom of the lightbox, sliding in
    /// from below on [`Spring::QUICK`].
    pub fn bottom(mut self, view: impl IntoView<M>) -> Self {
        self.bottom = Some(view.into());
        self
    }

    /// Opacity of the dark scrim behind the media stage (default `0.88`).
    pub fn scrim_opacity(mut self, opacity: f32) -> Self {
        self.scrim_opacity = opacity.clamp(0.0, 1.0);
        self
    }
}

fn absorb_chrome_presses<M>(view: &mut View<M>) {
    let paints_surface = view.look.fill.is_some()
        || view.look.glass.is_some()
        || view.look.border.is_some()
        || !view.styling.is_empty();
    if paints_surface {
        view.handlers_mut().solid = true;
    }
    if let Some(children) = view.kind.children_mut() {
        for child in children {
            absorb_chrome_presses(child);
        }
    } else if let Kind::Scroll(scroll) = &mut view.kind {
        absorb_chrome_presses(&mut scroll.content);
    } else if let Kind::Marquee(child, _) = &mut view.kind {
        absorb_chrome_presses(child);
    }
}

impl<M: Clone> From<Lightbox<M>> for View<M> {
    fn from(lightbox: Lightbox<M>) -> Self {
        let backdrop: View<M> = empty()
            .expand()
            .background([0.0, 0.0, 0.0, lightbox.scrim_opacity])
            .fade_transition(Spring::QUICK)
            .input_region()
            .hidden_from_access()
            .on_press(lightbox.close)
            .key("lightbox-scrim");
        let stage: View<M> = crate::overlay![lightbox.stage]
            .fade_scaled(Spring::SWIFT, 0.94)
            .key("lightbox-stage")
            .into();
        let mut layers: Vec<View<M>> = vec![backdrop, stage];
        if let Some(mut top) = lightbox.top {
            absorb_chrome_presses(&mut top);
            layers.push(
                crate::overlay![top]
                    .align(Align::Fill, Align::Start)
                    .slide_fade_transition(Spring::QUICK, 0.0, -12.0)
                    .key("lightbox-top")
                    .into(),
            );
        }
        if let Some(mut bottom) = lightbox.bottom {
            absorb_chrome_presses(&mut bottom);
            layers.push(
                crate::overlay![bottom]
                    .align(Align::Fill, Align::End)
                    .slide_fade_transition(Spring::QUICK, 0.0, 12.0)
                    .key("lightbox-bottom")
                    .into(),
            );
        }
        let mut wrapped = lightbox.shell;
        wrapped.kind = Kind::Overlay(layers);
        wrapped.look_mut().fade = Some(crate::view::FadeTransition {
            spring: Spring::SWIFT,
            scale: None,
            offset: meridian_canvas::Point::default(),
            children_only: true,
        });
        wrapped
    }
}

impl<M: Clone> IntoView<M> for Lightbox<M> {}

impl<M: Clone> Widget for Lightbox<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            shell: change(self.shell),
            ..self
        }
    }
}

#[cfg(all(feature = "testing", feature = "own-drawing"))]
pub(crate) const BANNER_HEIGHT: f32 = 48.0;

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
        let btn = button(text.clone()).on_press(msg.clone());
        buttons.push(style_form_button(btn, along_bottom).key("cancel").into());
    }
    if let Some((text, msg, destructive)) = confirm {
        let styled = if *destructive {
            if along_bottom {
                button(text.clone()).foreground(paint::DESTRUCTIVE_TEXT)
            } else {
                button(text.clone()).destructive()
            }
        } else {
            button(text.clone()).suggested()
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
    disabled: Vec<usize>,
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

fn alert_answer_button<M: Clone>(
    at: usize,
    (text, look, pressed): (String, Answer, M),
    along_bottom: bool,
    enabled: bool,
    auto_focus: bool,
) -> crate::button::Button<M> {
    let button = button(text).large();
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

/// A toast, from [`toast`]: what it tells along the bottom of the window,
/// with a button doing something about it if it has one, and a button
/// closing it.
#[must_use]
pub struct Toast<M> {
    bar: View<M>,
    text: String,
    action: Option<(String, Sink<M>)>,
    dismissed: Sink<M>,
    timeout: Option<Duration>,
}

/// A toast along the bottom of the window telling `text`, closed by its
/// button telling `dismissed`.
///
/// Inside an [`App`](crate::App), prefer [`Sender::toast`](crate::Sender::toast)
/// for ephemeral notifications. When placing a declarative `toast(...)`
/// directly in a view with [`Toast::timeout`], chain `.key(generation)` so
/// repeating the same message text restarts the dismissal timer.
#[track_caller]
pub fn toast<M>(text: impl Into<String>, dismissed: M) -> Toast<M> {
    toast_sink(text, Sink::Tell(dismissed))
}

#[track_caller]
pub(crate) fn toast_sink<M>(text: impl Into<String>, dismissed: Sink<M>) -> Toast<M> {
    toast_sink_at(text, dismissed, TOAST_BOTTOM)
}

#[track_caller]
pub(crate) fn toast_sink_at<M>(
    text: impl Into<String>,
    dismissed: Sink<M>,
    bottom: f32,
) -> Toast<M> {
    let height = toast_height();
    Toast {
        bar: View::from(
            overlay(Vec::<View<M>>::new())
                .min_size(0.0, height)
                .radius(meridian_style::control_radius(height)),
        )
        .styled(|look, style| {
            crate::view::widget::material::app_part(look, style, Tier::Menu, style.floating);
        })
        .align(Align::Center, Align::End)
        .margin(Insets {
            top: TOAST_SIDES,
            right: TOAST_SIDES,
            bottom,
            left: TOAST_SIDES,
        })
        .slide_fade_transition(Spring::SWIFT, 0.0, 16.0),
        text: text.into(),
        action: None,
        dismissed,
        timeout: None,
    }
}

impl<M> Toast<M> {
    /// A button labeled `label` before its close button, telling
    /// `pressed`.
    pub fn action(mut self, label: impl Into<String>, pressed: M) -> Self {
        self.action = Some((label.into(), Sink::Tell(pressed)));
        self
    }

    pub(crate) fn action_sink(mut self, label: impl Into<String>, pressed: Sink<M>) -> Self {
        self.action = Some((label.into(), pressed));
        self
    }

    /// Closes it too once it has shown for `after`, telling `dismissed`.
    /// The pointer or a finger on it holds it, and it waits all of `after`
    /// again once they leave; another text shown in it starts the wait
    /// again too.
    pub fn timeout(mut self, after: Duration) -> Self {
        self.timeout = Some(after);
        self
    }
}

impl<M: Clone> From<Toast<M>> for View<M> {
    fn from(toast: Toast<M>) -> Self {
        let Toast {
            mut bar,
            text,
            action,
            dismissed,
            timeout,
        } = toast;
        if let Some(after) = timeout {
            bar = dismissed.clone().attach_expires(bar, after);
            bar.key.get_or_insert(Key::of(&text));
        }
        let close = crate::window_buttons::close_button_sink(dismissed).key("close");
        let action = action.map(|(text, pressed)| {
            let metrics = crate::density::density_metrics();
            pressed.attach_press(
                crate::overlay![
                    label(text)
                        .font(Font::HEADING)
                        .align(Align::Center, Align::Center)
                        .margin(Insets {
                            left: 10.0,
                            right: 10.0,
                            ..Insets::default()
                        })
                ]
                .min_size(0.0, metrics.small_button)
                .radius(metrics.small_button_radius)
                .hover_background(Paint::Foreground(0.15))
                .pressed_background(Paint::Foreground(0.3))
                .color_transition(Spring::QUICK)
                .key("action")
                .into(),
            )
        });
        let content = crate::row![
            label(text)
                .wrap()
                .align(Align::Start, Align::Center)
                .expand_width()
                .margin(Insets {
                    left: 6.0,
                    right: 6.0,
                    ..Insets::default()
                }),
            ..action,
            close,
        ]
        .spacing(6.0)
        .margin(Insets {
            top: 6.0,
            right: 6.0,
            bottom: 6.0,
            left: 12.0,
        });
        bar.kind = Kind::Overlay(vec![content.into()]);
        bar
    }
}

impl<M: Clone> IntoView<M> for Toast<M> {}

impl<M: Clone> Widget for Toast<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            bar: change(self.bar),
            ..self
        }
    }
}

/// `color` as `#rrggbb`.
pub fn hex(color: u32) -> String {
    format!("#{:06x}", color & 0x00ff_ffff)
}

/// A color written `#rrggbb`, `rrggbb`, `#rgb`, or `rgb`.
pub fn parse_hex(text: &str) -> Option<u32> {
    let trimmed = text.trim();
    let digits = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    match digits.len() {
        6 => u32::from_str_radix(digits, 16).ok(),
        3 => {
            let short = u32::from_str_radix(digits, 16).ok()?;
            let red = (short >> 8) & 0xf;
            let green = (short >> 4) & 0xf;
            let blue = short & 0xf;
            Some(((red * 0x11) << 16) | ((green * 0x11) << 8) | (blue * 0x11))
        }
        _ => None,
    }
}

/// `color`, `0xrrggbb`, as 0..1 RGBA.
pub fn color_of(color: u32) -> [f32; 4] {
    let [_, red, green, blue] = color.to_be_bytes();
    let channel = |value: u8| f32::from(value) / 255.0;
    [channel(red), channel(green), channel(blue), 1.0]
}

/// A dialog titled `title` offering the palette's colors and one typed,
/// `text` as typed so far; the one `chosen` ticked. A color pressed, or
/// one typed and entered, tells `picked`.
#[track_caller]
pub fn color_chooser<M: Clone + 'static>(
    title: impl Into<String>,
    chosen: Option<u32>,
    text: &str,
    edited: impl Fn(String) -> M + 'static,
    picked: impl Fn(u32) -> M,
    close: M,
) -> View<M> {
    let swatches = PALETTE.iter().enumerate().flat_map(|(column, shades)| {
        let picked = &picked;
        shades.iter().enumerate().map(move |(at, &color)| {
            let tick = (chosen == Some(color)).then(|| {
                let light = meridian_style::contrast_ratio([1.0; 4], color_of(color)) < 3.0;
                icon("object-select-symbolic", 16.0)
                    .foreground(if light {
                        [0.0, 0.0, 0.0, 0.8]
                    } else {
                        [1.0, 1.0, 1.0, 1.0]
                    })
                    .fade_transition(Spring::QUICK)
                    .align(Align::Center, Align::Center)
            });
            overlay(tick)
                .min_size(0.0, SWATCH)
                .radius(meridian_style::control_radius(SWATCH))
                .background(color_of(color))
                .border(1.0, Paint::Foreground(0.15))
                .press_scale()
                .tooltip(hex(color))
                .on_press(picked(color))
                .role(Role::RadioButton)
                .toggled(chosen == Some(color))
                .cell(column, at, 1, 1)
                .key(color)
        })
    });
    let metrics = crate::density::density_metrics();
    let typed = parse_hex(text);
    let invalid = !text.trim().is_empty() && typed.is_none();
    let mut field = crate::overlay![
        entry(text)
            .placeholder("#rrggbb")
            .on_input(edited)
            .align(Align::Fill, Align::Center)
            .margin(Insets::x(crate::rows::SPIN_BUTTON_TEXT))
    ]
    .min_size(0.0, metrics.regular_button)
    .radius(metrics.regular_button_radius)
    .clip()
    .background(Paint::Foreground(0.1))
    .focus_within()
    .expand_width()
    .key("field");
    if invalid {
        field = field.border(1.0, paint::DESTRUCTIVE);
    }
    let preview = empty()
        .min_size(metrics.regular_button, metrics.regular_button)
        .radius(metrics.regular_button_radius)
        .background(typed.map_or([0.0; 4], color_of))
        .border(1.0, Paint::Foreground(0.15))
        .color_transition(Spring::QUICK)
        .key("preview");
    let entered = typed.map(&picked);
    let apply = match entered.clone() {
        Some(msg) => button(tr!("apply")).suggested().on_press(msg),
        None => button(tr!("apply"))
            .suggested()
            .enabled(false)
            .role(Role::Button),
    }
    .key("apply");
    let custom = crate::row![preview, field, apply]
        .spacing(6.0)
        .on_key(move |keystroke| {
            (keystroke.pressed && matches!(keystroke.keysym, Keysym::Return | Keysym::KP_Enter))
                .then(|| entered.clone())
                .flatten()
        });
    let content = crate::column![
        grid(swatches)
            .spacing(SWATCH_SPACING)
            .grid_homogeneous(true, false)
            .align(Align::Fill, Align::Start)
            .key("palette"),
        custom.key("custom"),
    ]
    .spacing(18.0)
    .margin(Insets {
        top: 6.0,
        right: 18.0,
        bottom: 18.0,
        left: 18.0,
    });
    let columns = PALETTE.len() as f32;
    let width = columns * SWATCH + (columns - 1.0) * SWATCH_SPACING + 2.0 * 18.0;
    dialog(title, close, content).width(width).into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum BannerTone {
    #[default]
    Accent,
    Success,
    Warning,
    Error,
}

/// A banner, from [`banner`]: a message that stays above a page's content
/// while what it tells is so, as that the app is offline, with an optional
/// action button and close button.
#[must_use]
pub struct Banner<M> {
    bar: View<M>,
    text: String,
    tone: BannerTone,
    action: Option<(String, M)>,
    dismiss: Option<M>,
}

/// A banner telling `text` above a page's content.
#[doc(alias = "notice")]
#[track_caller]
pub fn banner<M>(text: impl Into<String>) -> Banner<M> {
    let height = banner_height();
    Banner {
        bar: overlay(Vec::<View<M>>::new())
            .min_size(0.0, height)
            .radius(meridian_style::control_radius(height))
            .clip()
            .animate(Spring::SWIFT)
            .collapse_transition()
            .role(Role::Group)
            .into(),
        text: text.into(),
        tone: BannerTone::Accent,
        action: None,
        dismiss: None,
    }
}

impl<M> Banner<M> {
    /// A button labeled `label` at its end, telling `pressed`.
    pub fn action(mut self, label: impl Into<String>, pressed: M) -> Self {
        self.action = Some((label.into(), pressed));
        self
    }

    /// Adds a close button at the banner's end, sending `dismissed`.
    pub fn on_dismiss(mut self, dismissed: M) -> Self {
        self.dismiss = Some(dismissed);
        self
    }

    /// Tints the banner in the success color.
    pub fn success(mut self) -> Self {
        self.tone = BannerTone::Success;
        self
    }

    /// Tints the banner in the warning color.
    pub fn warning(mut self) -> Self {
        self.tone = BannerTone::Warning;
        self
    }

    /// Tints the banner in the error color.
    pub fn error(mut self) -> Self {
        self.tone = BannerTone::Error;
        self
    }
}

impl<M> From<Banner<M>> for View<M> {
    fn from(banner: Banner<M>) -> Self {
        let Banner {
            mut bar,
            text,
            tone,
            action,
            dismiss,
        } = banner;
        if bar.look.fill.is_none() {
            bar = bar.styled(move |look, style| {
                if crate::view::widget::material::app_glass_active(style) {
                    let glass = crate::view::widget::material::surface_glass(style, Tier::Bar);
                    let signal = match tone {
                        BannerTone::Accent => style.accent.background,
                        BannerTone::Success => style.success.background,
                        BannerTone::Warning => style.warning.background,
                        BannerTone::Error => style.error.background,
                    };
                    look.glass = Some(crate::view::Glass::for_tier(style, Tier::Bar));
                    look.fill = Some(banner_glass_fill(glass.fill, signal).into());
                    look.foreground = Some(glass.foreground.into());
                    if let Some(depth) = glass.depth {
                        look.box_shadow = Some(controls::cast(depth));
                    }
                } else {
                    let tint = match tone {
                        BannerTone::Accent => meridian_style::alpha(style.accent.background, 0.2),
                        BannerTone::Success => meridian_style::alpha(style.success.background, 0.2),
                        BannerTone::Warning => {
                            meridian_style::alpha(style.warning.background, 0.22)
                        }
                        BannerTone::Error => meridian_style::alpha(style.error.background, 0.2),
                    };
                    look.glass = None;
                    look.fill = Some(tint.into());
                }
            });
        }
        let content = crate::row![
            label(text)
                .wrap()
                .align(Align::Start, Align::Center)
                .expand_width(),
            ..action.map(|(text, pressed)| {
                button(text)
                    .on_glass()
                    .on_press(pressed)
                    .align(Align::End, Align::Center)
                    .key("action")
            }),
            ..dismiss.map(|dismissed| {
                icon_button("window-close-symbolic", crate::i18n::tr!("close"))
                    .flat()
                    .small()
                    .on_press(dismissed)
                    .align(Align::End, Align::Center)
                    .key("dismiss")
            }),
        ]
        .spacing(12.0)
        .margin(Insets {
            top: 8.0,
            right: 8.0,
            bottom: 8.0,
            left: 16.0,
        });
        bar.kind = Kind::Overlay(vec![content.into()]);
        bar
    }
}

fn banner_glass_fill(
    base: meridian_style::Color,
    signal: meridian_style::Color,
) -> meridian_style::Color {
    const TINT_SHARE: f32 = 0.18;
    [
        base[0] * (1.0 - TINT_SHARE) + signal[0] * TINT_SHARE,
        base[1] * (1.0 - TINT_SHARE) + signal[1] * TINT_SHARE,
        base[2] * (1.0 - TINT_SHARE) + signal[2] * TINT_SHARE,
        base[3].max(TINT_SHARE),
    ]
}

impl<M> IntoView<M> for Banner<M> {}

impl<M> Widget for Banner<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            bar: change(self.bar),
            ..self
        }
    }
}

#[cfg(test)]
mod tests;
