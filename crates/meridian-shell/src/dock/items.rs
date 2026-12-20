//! An icon on the dock: an app, a minimized window's picture, a folder, a
//! drive, Show Apps, the Trash, an applet, or a line between groups; with
//! its name over it while the pointer is on it, and a dot under it while
//! its app runs.

use std::time::Instant;

use meridian_toolkit::{
    Align, Image, Insets, Paint, Spring, View, WidgetAccess, WidgetLayout, WidgetLook,
    WidgetMotion, canvas::Filter, column, empty, image, label, memo, overlay, paint, row, spinner,
    style::Tier, surface::WidgetMaterial,
};

use meridian_applets::Lane;

use crate::{apps::Face, edge::Edge, program};

/// The app's icon over the corner of a minimized window's picture, or of a
/// folder's, is this large beside an icon.
pub(super) const BADGE_SIZE: f32 = 0.45;
const GAUGE_WIDTH: f32 = 0.7;
const GAUGE_HEIGHT: f32 = 0.07;
/// A symbolic icon for Show Apps, in a square as large as an icon.
const GLYPH_SIZE: f32 = 0.8;
const PICTURE_FILL: f32 = 0.9;
const PICTURE_ROUNDING: f32 = 0.08;
const ABOVE: f32 = 4.0;
const BESIDE: f32 = 4.0;
const BELOW: f32 = 2.0;
const DOT_ABOVE: f32 = 2.0;
const DOT: f32 = 4.0;
const DOT_LONG: f32 = 12.0;
const DOT_RUNNING: f32 = 0.45;
const NAME_HEIGHT: f32 = 28.0;
const NAME_PADDING: Insets = Insets {
    top: 4.0,
    right: 10.0,
    bottom: 4.0,
    left: 10.0,
};
const LINE: f32 = 1.0;
const LINE_BESIDE: f32 = 5.0;
const LINE_ENDS: f32 = 10.0;
const LINE_OPACITY: f32 = 0.2;
const DIMMED_OPACITY: f32 = 0.55;
const DIMMED_FILTER: Filter = Filter {
    blur: 0.0,
    brightness: 1.0,
    saturation: 0.0,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    App,
    Minimized,
    Launcher,
    Stack,
    Device,
    Trash,
    Program,
    Applet,
    Line,
    Space,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Launch {
    pub at: Instant,
    /// How many windows it had then.
    pub windows: usize,
    /// How many leaps it makes, once that is known.
    pub leaps: Option<u32>,
}

pub(super) struct Item {
    pub kind: Kind,
    /// The desktop file id; for windows of no installed app "window:" and
    /// their app id, "minimized:" and the window's id, "stack:" and a
    /// folder's URI, "device:" and a drive's, "launcher:" for Show Apps,
    /// "trash:" for the Trash, "program:" or "applet:" and an applet's
    /// instance, "line:" and a separator's.
    pub key: String,
    pub name: String,
    /// What screen readers call it, where that is not its name: a
    /// program's own name and label, its name pill saying its tooltip.
    pub spoken: Option<String>,
    pub face: Face,
    /// Over the corner: the icon of the app of a minimized window, or of
    /// what is newest in a folder.
    pub badge: Option<Face>,
    /// A minimized window's picture.
    pub picture: Option<Image>,
    /// The meter a program draws over the foot of its icon.
    pub gauge: Option<program::Gauge>,
    pub app: Option<meridian_desktop::DesktopEntry>,
    pub pinned: bool,
    pub windows: Vec<u32>,
    pub running: bool,
    pub focused: bool,
    /// A window of it asked to be raised and waits to be focused.
    pub attention: bool,
    pub launched: Option<Launch>,
    /// Just come, drawn faded until it is told it arrived.
    pub coming: bool,
    /// Gone, fading where it was before its room closes.
    pub leaving: bool,
    /// Rendered desaturated and dimmed (used for unmounted or locked drives).
    pub dimmed: bool,
    /// Shows an animated spinner badge while a drive operation is in progress.
    pub spinning: bool,
    /// How wide an applet wider than an icon is whole, as it was last laid
    /// out.
    pub wide: Option<f32>,
    /// Which part of the dock its applet is placed in.
    pub lane: Lane,
}

impl Item {
    pub(super) fn new(kind: Kind, key: String) -> Self {
        Self {
            kind,
            key,
            name: String::new(),
            spoken: None,
            face: Face::Named("application-x-executable".to_owned()),
            badge: None,
            picture: None,
            gauge: None,
            app: None,
            pinned: false,
            windows: Vec::new(),
            running: false,
            focused: false,
            attention: false,
            launched: None,
            coming: true,
            leaving: false,
            dimmed: false,
            spinning: false,
            wide: None,
            lane: Lane::Center,
        }
    }

    pub(super) fn size(&self, image: f32, factor: f32) -> (f32, f32) {
        match self.kind {
            Kind::Line => return (LINE + 2.0 * LINE_BESIDE, 0.0),
            Kind::Space => return (self.wide.unwrap_or_default(), 0.0),
            _ => {}
        }
        (
            self.wide.unwrap_or(image) + 2.0 * BESIDE * factor,
            image + (ABOVE + DOT_ABOVE + DOT + BELOW) * factor,
        )
    }

    pub(super) fn content<M: 'static>(
        &self,
        (image_size, factor): (f32, f32),
        edge: Edge,
    ) -> View<M> {
        memo(
            ContentKey {
                kind: self.kind,
                face: self.face.clone(),
                badge: self.badge.clone(),
                picture: self.picture.clone(),
                gauge: self.gauge,
                running: self.running,
                focused: self.focused,
                attention: self.attention,
                dimmed: self.dimmed,
                spinning: self.spinning,
                image_size_bits: image_size.to_bits(),
                factor_bits: factor.to_bits(),
                edge,
            },
            build_item_content,
        )
    }

    /// `view` as screen readers are told of it: by what they call it, its
    /// name pill after where that says otherwise, or by its name.
    pub(super) fn named_for_readers<M>(&self, view: View<M>) -> View<M> {
        match &self.spoken {
            Some(spoken) if *spoken != self.name => view
                .accessible_name(spoken.clone())
                .accessible_description(self.name.clone()),
            Some(spoken) => view.accessible_name(spoken.clone()),
            None if !self.name.is_empty() => view.accessible_name(self.name.clone()),
            None => view,
        }
    }

    /// `shown` in its icon's place, with its dot between it and the dock's
    /// `edge`, `factor` times its size at rest: on a side, the place along
    /// the bottom turned a quarter, so that what is in it is as far from
    /// the edge as there.
    pub(super) fn framed<M: 'static>(&self, factor: f32, edge: Edge, shown: View<M>) -> View<M> {
        framed_with_dot(
            dot_view(
                self.kind,
                self.running,
                self.focused,
                self.attention,
                factor,
                edge,
            ),
            factor,
            edge,
            shown,
        )
    }

    /// Where it shows the windows it stands for, from its corner, its
    /// icon `size` pixels large, `factor` times its size at rest: a
    /// minimized window's picture, otherwise the icon.
    pub(super) fn window_place(&self, size: f32, factor: f32) -> (f32, f32, f32, f32) {
        let (x, y) = (BESIDE * factor, ABOVE * factor);
        match (&self.picture, self.kind) {
            (Some(picture), Kind::Minimized) => {
                let (width, height) = picture_size(picture, size);
                (
                    x + (size - width) / 2.0,
                    y + (size - height) / 2.0,
                    width,
                    height,
                )
            }
            _ => (x, y, size, size),
        }
    }
}

#[derive(Clone, PartialEq)]
struct ContentKey {
    kind: Kind,
    face: Face,
    badge: Option<Face>,
    picture: Option<Image>,
    gauge: Option<program::Gauge>,
    running: bool,
    focused: bool,
    attention: bool,
    dimmed: bool,
    spinning: bool,
    image_size_bits: u32,
    factor_bits: u32,
    edge: Edge,
}

fn build_item_content<M: 'static>(key: &ContentKey) -> View<M> {
    let image_size = f32::from_bits(key.image_size_bits);
    let factor = f32::from_bits(key.factor_bits);
    let shown = shown_content(key, image_size);
    let dot = dot_view(
        key.kind,
        key.running,
        key.focused,
        key.attention,
        factor,
        key.edge,
    );
    framed_with_dot(dot, factor, key.edge, shown)
}

fn framed_with_dot<M: 'static>(dot: View<M>, factor: f32, edge: Edge, shown: View<M>) -> View<M> {
    let (away, beside, toward) = (ABOVE * factor, BESIDE * factor, BELOW * factor);
    match edge {
        Edge::Left => row![dot, shown]
            .margin(Insets {
                top: beside,
                right: away,
                bottom: beside,
                left: toward,
            })
            .into(),
        Edge::Right => row![shown, dot]
            .margin(Insets {
                top: beside,
                right: toward,
                bottom: beside,
                left: away,
            })
            .into(),
        Edge::Top | Edge::Bottom => column![shown, dot]
            .margin(Insets {
                top: away,
                right: beside,
                bottom: toward,
                left: beside,
            })
            .into(),
    }
}

fn shown_content<M: 'static>(key: &ContentKey, size: f32) -> View<M> {
    match (&key.picture, key.kind) {
        (Some(picture), Kind::Minimized) => shown_minimized(key, picture, size),
        (_, Kind::Launcher) => {
            let symbolic = matches!(&key.face, Face::Named(name) if name.ends_with("-symbolic"));
            let drawn = if symbolic { size * GLYPH_SIZE } else { size };
            overlay![key.face.view(drawn).align(Align::Center, Align::Center)]
                .min_size(size, size)
                .into()
        }
        _ => shown_icon(key, size),
    }
}

fn shown_minimized<M: 'static>(key: &ContentKey, picture: &Image, size: f32) -> View<M> {
    let (shown_width, shown_height) = picture_size(picture, size);
    let mut layers = vec![
        image(picture)
            .min_size(shown_width, shown_height)
            .radius(shown_width.min(shown_height) * PICTURE_ROUNDING)
            .clip()
            .align(Align::Center, Align::Center),
    ];
    layers.extend(
        key.badge
            .as_ref()
            .map(|face| face.view(size * BADGE_SIZE).align(Align::End, Align::End)),
    );
    let view: View<M> = overlay(layers).min_size(size, size).into();
    if key.dimmed {
        view.filter(DIMMED_FILTER).opacity(DIMMED_OPACITY)
    } else {
        view
    }
}

fn shown_icon<M: 'static>(key: &ContentKey, size: f32) -> View<M> {
    let mut layers = vec![key.face.view(size)];
    if !key.spinning {
        layers.extend(
            key.badge
                .as_ref()
                .map(|face| face.view(size * BADGE_SIZE).align(Align::End, Align::End)),
        );
    }
    layers.extend(key.gauge.map(|gauge| {
        program::gauge(gauge, size * GAUGE_WIDTH, size * GAUGE_HEIGHT)
            .align(Align::Center, Align::End)
    }));
    let base: View<M> = overlay(layers).min_size(size, size).into();
    let base = if key.dimmed {
        base.filter(DIMMED_FILTER).opacity(DIMMED_OPACITY)
    } else {
        base
    };
    if key.spinning {
        overlay![base, spinner_badge(size)]
            .min_size(size, size)
            .into()
    } else {
        base
    }
}

/// Short while its app runs, long while it is in use, in the accent
/// while a window of it asks to be raised; not there otherwise.
fn dot_view<M: 'static>(
    kind: Kind,
    running: bool,
    focused: bool,
    attention: bool,
    factor: f32,
    edge: Edge,
) -> View<M> {
    let running = running && kind != Kind::Minimized;
    let long = running && focused;
    let opacity = if attention || long {
        1.0
    } else if running {
        DOT_RUNNING
    } else {
        0.0
    };
    let paint = if attention {
        paint::ACCENT_TEXT
    } else {
        Paint::Foreground(1.0)
    };
    let (length, thick, gap) = (
        if long { DOT_LONG } else { DOT } * factor,
        DOT * factor,
        DOT_ABOVE * factor,
    );
    let dot = empty()
        .radius(thick / 2.0)
        .background(paint)
        .opacity(opacity)
        .animate(Spring::QUICK);
    // Along the edge, as long as the dots are at most, away from the
    // icon by its gap.
    match edge {
        Edge::Left | Edge::Right => {
            let (align, margin) = if edge == Edge::Left {
                (
                    Align::End,
                    Insets {
                        right: gap,
                        ..Insets::default()
                    },
                )
            } else {
                (
                    Align::Start,
                    Insets {
                        left: gap,
                        ..Insets::default()
                    },
                )
            };
            overlay![dot.min_size(thick, length).align(align, Align::Center)]
                .min_size(thick, DOT_LONG * factor)
                .align(align, Align::Center)
                .margin(margin)
                .into()
        }
        Edge::Top | Edge::Bottom => overlay![
            dot.min_size(length, thick)
                .align(Align::Center, Align::Start)
        ]
        .min_size(DOT_LONG * factor, thick)
        .align(Align::Center, Align::Start)
        .margin(Insets {
            top: gap,
            ..Insets::default()
        })
        .into(),
    }
}

pub(super) fn icon_middle(image: f32, factor: f32) -> f32 {
    ABOVE * factor + image / 2.0
}

fn picture_size(picture: &Image, size: f32) -> (f32, f32) {
    let (width, height) = picture.size();
    let (width, height) = (width as f32, height as f32);
    let fit = PICTURE_FILL * size / width.max(height).max(1.0);
    (width * fit, height * fit)
}

pub(super) fn line<M: 'static>(across: f32, edge: Edge) -> View<M> {
    let (length, room) = (
        (across - 2.0 * LINE_ENDS).max(0.0),
        LINE + 2.0 * LINE_BESIDE,
    );
    let line = empty()
        .background(Paint::Foreground(LINE_OPACITY))
        .align(Align::Center, Align::Center);
    match edge {
        Edge::Left | Edge::Right => overlay![line.min_size(length, LINE)]
            .min_size(across, room)
            .into(),
        Edge::Top | Edge::Bottom => overlay![line.min_size(LINE, length)]
            .min_size(room, across)
            .into(),
    }
}

pub(super) fn name_pill<M: 'static>(name: &str) -> View<M> {
    overlay![
        label(name)
            .align(Align::Center, Align::Center)
            .margin(NAME_PADDING)
    ]
    .min_size(0.0, NAME_HEIGHT)
    .radius(meridian_toolkit::style::control_radius(NAME_HEIGHT))
    .part(Tier::Bar)
    .into()
}

fn spinner_badge<M: 'static>(size: f32) -> View<M> {
    let badge_size = (size * BADGE_SIZE).round().max(18.0);
    let ring = (badge_size * 0.65).round().max(12.0);
    overlay![
        spinner()
            .min_size(ring, ring)
            .align(Align::Center, Align::Center)
    ]
    .min_size(badge_size, badge_size)
    .radius(meridian_toolkit::style::control_radius(badge_size))
    .part(Tier::Bar)
    .align(Align::End, Align::End)
    .into()
}

#[cfg(test)]
mod tests {
    use meridian_toolkit::{
        Align, Context, Placed, View, WidgetLayout,
        surface::{Component, Surface, WindowOptions, window},
        testing::Driver,
    };

    use super::*;

    #[test]
    fn name_pill_and_spinner_badge_lay_out_with_explicit_squircle_dimensions() {
        #[derive(Clone)]
        enum Msg {
            Pill(Placed),
            Badge(Placed),
        }
        struct Probe {
            pill: Option<Placed>,
            badge: Option<Placed>,
        }
        impl Component for Probe {
            type Message = Msg;
            fn update(&mut self, msg: Msg) {
                match msg {
                    Msg::Pill(placed) => self.pill = Some(placed),
                    Msg::Badge(placed) => self.badge = Some(placed),
                }
            }
            fn view(&self, _: &Context) -> Vec<Surface<Msg>> {
                let content: View<Msg> = meridian_toolkit::col![
                    name_pill("Files")
                        .align(Align::Start, Align::Start)
                        .on_placed(Msg::Pill),
                    spinner_badge(48.0)
                        .align(Align::Start, Align::Start)
                        .on_placed(Msg::Badge),
                ]
                .into();
                vec![window("dock-items", WindowOptions::default(), content)]
            }
        }

        let driver = Driver::with_size(200.0, 200.0, |_| Probe {
            pill: None,
            badge: None,
        });
        let (pill, badge) = driver.with(|probe| (probe.pill, probe.badge));
        let pill = pill.expect("name_pill laid out");
        let badge = badge.expect("spinner_badge laid out");
        assert!(pill.height >= NAME_HEIGHT - 0.01);
        assert!(meridian_toolkit::style::control_radius(NAME_HEIGHT) < NAME_HEIGHT / 2.0 - 0.01);
        let expected_badge = (48.0 * BADGE_SIZE).round().max(18.0);
        assert!((badge.width - expected_badge).abs() < 0.01);
        assert!((badge.height - expected_badge).abs() < 0.01);
        assert!(
            meridian_toolkit::style::control_radius(expected_badge) < expected_badge / 2.0 - 0.01
        );
    }
}
