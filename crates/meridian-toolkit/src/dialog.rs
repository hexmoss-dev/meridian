//! What a window shows over what is in it for a moment: a dialog on a
//! sheet, an alert asking for an answer, and a toast telling of something
//! done, and a choice of colors, with the shade dimming the window under
//! all but the toast. In a window too narrow for them, dialogs and alerts
//! lie along its bottom.

mod alert;
mod color_chooser;
mod notices;
mod sheet;

#[cfg(test)]
use alert::alert_answer_button;
pub use alert::{Alert, Answer, alert};
#[cfg(test)]
use color_chooser::{PALETTE, SWATCH};
pub use color_chooser::{color_chooser, color_of, hex, parse_hex};
pub(crate) use notices::toast_sink_at;
pub use notices::{Banner, Toast, banner, toast};
pub use sheet::{BusyDialog, Dialog, FormDialog, busy_dialog, dialog, form_dialog};
pub(crate) use sheet::{dialog_on_sheet, dialog_sink, modal_sheet};

use meridian_motion::{MotionStyle, Spring};
use meridian_style::Scheme;

use crate::{controls, paint};

use crate::view::{
    Align, FadePose, Insets, IntoView, Kind, Paint, Sink, View, Widget, WidgetAccess, WidgetInput,
    WidgetLayout, WidgetLook, WidgetMotion, empty,
};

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
pub(crate) const TOAST_BOTTOM: f32 = 24.0;
pub(crate) const TOAST_SIDES: f32 = 12.0;
#[cfg(all(feature = "testing", feature = "own-drawing"))]
pub(crate) const BANNER_HEIGHT: f32 = 48.0;

fn bottom_answer_height() -> f32 {
    crate::density::density_metrics().large_button + 6.0
}

fn toast_height() -> f32 {
    crate::density::density_metrics().small_button + 12.0
}

fn banner_height() -> f32 {
    crate::density::density_metrics().regular_button + 14.0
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
    let mut along_bottom = empty()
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
            apply_fade_pose(look, sheet_fade_for(style.motion_style));
        })
        .slide_fade_transition(Spring::SWIFT, 0.0, 24.0);
    along_bottom.look_mut().glass_scope = Some(crate::view::GlassScope::Scheme);
    let mut sheet = View::from(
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
    .below_width(width + 2.0 * DIALOG_ROOM, along_bottom);
    sheet.look_mut().glass_scope = Some(crate::view::GlassScope::Scheme);
    sheet
}

fn apply_width<M>(mut sheet: View<M>, width: f32) -> View<M> {
    sheet.layout.least[0] = width;
    sheet.layout.most[0] = Some(width);
    if let Some(alt) = &mut sheet.alternate {
        alt.when = crate::view::When::Below(width + 2.0 * DIALOG_ROOM);
    }
    sheet
}

pub(crate) fn wrap_scrim<M: Clone>(
    mut sheet: View<M>,
    with_scrim: bool,
    dismiss: Option<Sink<M>>,
) -> View<M> {
    if sheet.handlers.whole_window() {
        return sheet;
    }
    if sheet.layout.margin == Insets::default() {
        sheet.layout.margin = Insets::y(DIALOG_ROOM);
    }
    sheet = sheet
        .fade_scaled(Spring::SWIFT, 0.94)
        .styled(|look, style| {
            apply_fade_pose(look, modal_fade_for(style.motion_style));
        });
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
        turn: 0.0,
        lift: 0.0,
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
        let stage: View<M> = View::from(crate::overlay![lightbox.stage])
            .fade_scaled(Spring::SMOOTH, 0.94)
            .styled(|look, style| {
                apply_fade_pose(look, lightbox_fade_for(style.motion_style));
            })
            .key("lightbox-stage");
        let mut layers: Vec<View<M>> = vec![backdrop, stage];
        if let Some(mut top) = lightbox.top {
            absorb_chrome_presses(&mut top);
            layers.push(
                View::from(
                    crate::overlay![top]
                        .align(Align::Fill, Align::Start)
                        .slide_fade_transition(Spring::QUICK, 0.0, -10.0)
                        .key("lightbox-top"),
                )
                .styled(|look, style| {
                    apply_fade_pose(look, lightbox_chrome_fade_for(style.motion_style, -1.0));
                }),
            );
        }
        if let Some(mut bottom) = lightbox.bottom {
            absorb_chrome_presses(&mut bottom);
            layers.push(
                View::from(
                    crate::overlay![bottom]
                        .align(Align::Fill, Align::End)
                        .slide_fade_transition(Spring::QUICK, 0.0, 10.0)
                        .key("lightbox-bottom"),
                )
                .styled(|look, style| {
                    apply_fade_pose(look, lightbox_chrome_fade_for(style.motion_style, 1.0));
                }),
            );
        }
        let mut wrapped = lightbox.shell;
        wrapped.kind = Kind::Overlay(layers);
        if lightbox.scrim_opacity >= 0.5 {
            wrapped.look_mut().glass_scope = Some(crate::view::GlassScope::Dark);
        }
        wrapped.look_mut().fade = Some(crate::view::FadeTransition {
            spring: Spring::SWIFT,
            scale: None,
            offset: meridian_canvas::Point::default(),
            turn: 0.0,
            lift: 0.0,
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

fn apply_fade_pose(look: &mut crate::view::Look, pose: FadePose) {
    if let Some(fade) = &mut look.fade
        && !fade.children_only
    {
        fade.scale = pose.scale;
        fade.offset = pose.offset;
        fade.turn = pose.turn;
        fade.lift = pose.lift;
    }
}

fn modal_fade_for(style: MotionStyle) -> FadePose {
    match style {
        MotionStyle::DepthPeel => FadePose {
            scale: Some(0.94),
            ..FadePose::default()
        },
        MotionStyle::MagneticFan => FadePose {
            scale: Some(0.91),
            offset: meridian_canvas::Point { x: 0.0, y: 14.0 },
            turn: 1.4,
            lift: 0.0,
        },
        MotionStyle::StackLift => FadePose {
            scale: Some(0.95),
            offset: meridian_canvas::Point { x: 0.0, y: -10.0 },
            turn: 0.0,
            lift: 8.0,
        },
    }
}

fn sheet_fade_for(style: MotionStyle) -> FadePose {
    match style {
        MotionStyle::DepthPeel => FadePose {
            offset: meridian_canvas::Point { x: 0.0, y: 24.0 },
            ..FadePose::default()
        },
        MotionStyle::MagneticFan => FadePose {
            scale: Some(0.96),
            offset: meridian_canvas::Point { x: 0.0, y: 32.0 },
            ..FadePose::default()
        },
        MotionStyle::StackLift => FadePose {
            offset: meridian_canvas::Point { x: 0.0, y: 20.0 },
            lift: 8.0,
            ..FadePose::default()
        },
    }
}

fn lightbox_fade_for(style: MotionStyle) -> FadePose {
    match style {
        MotionStyle::DepthPeel => FadePose {
            scale: Some(0.94),
            ..FadePose::default()
        },
        MotionStyle::MagneticFan => FadePose {
            scale: Some(0.92),
            offset: meridian_canvas::Point { x: -14.0, y: -10.0 },
            turn: 1.4,
            lift: 0.0,
        },
        MotionStyle::StackLift => FadePose {
            scale: Some(0.96),
            offset: meridian_canvas::Point { x: 0.0, y: 14.0 },
            turn: 0.0,
            lift: 0.0,
        },
    }
}

fn lightbox_chrome_fade_for(style: MotionStyle, dir: f32) -> FadePose {
    match style {
        MotionStyle::DepthPeel => FadePose {
            offset: meridian_canvas::Point {
                x: 0.0,
                y: dir * 10.0,
            },
            ..FadePose::default()
        },
        MotionStyle::MagneticFan => FadePose {
            scale: Some(0.96),
            offset: meridian_canvas::Point {
                x: 0.0,
                y: dir * 16.0,
            },
            ..FadePose::default()
        },
        MotionStyle::StackLift => FadePose {
            offset: meridian_canvas::Point {
                x: 0.0,
                y: dir * 12.0,
            },
            lift: 4.0,
            ..FadePose::default()
        },
    }
}

#[cfg(test)]
mod tests;
