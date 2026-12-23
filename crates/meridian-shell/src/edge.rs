//! How the panel and the dock look along the display edge they are on, in
//! the styles the panel's and the dock's settings each set: across
//! the display in the session's colors or a color chosen, as islands or
//! a whole bar floating clear of the edge, or hung from the edge with its
//! ends flaring into it.

use std::{
    sync::LazyLock,
    time::{Duration, Instant},
};

use meridian_toolkit::{
    Align, BoxShadow, Insets, Paint, Segment, Spring, Trace, View, Widget, WidgetInput,
    WidgetLayout, WidgetLook, WidgetMotion,
    canvas::{Color, Point},
    empty, overlay, path, stack,
    style::{BackdropPolarity, Choices, Scheme, Style, Tier},
    surface::WidgetMaterial,
};

/// How far an attached part's free corners round, and flare into the edge.
pub const ATTACHED_RADIUS: f32 = 12.0;
const SCHEME_LINE: f32 = 0.08;
const ISLAND_RIM: f32 = 0.06;
const FLARE_STEPS: u16 = 12;

/// The display edge a part is along.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Top,
    Bottom,
    Left,
    Right,
}

/// The styles a part along an edge is drawn in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Look {
    /// Across the display, glass where the session has it.
    Scheme,
    /// Across the display in a color chosen.
    Solid(Color),
    /// Islands of their own, floating clear of the edge.
    Floating,
    /// Whole, floating clear of the edge.
    FloatingBar,
    /// Hung from the edge, flaring into it.
    Attached,
    /// No plate at all, what is on it light or dark by what is behind.
    Transparent,
    /// Filled with the color along the top of the window below it, and
    /// Transparent where no window is.
    AppColor,
}

/// Whether what is behind a part with no plate reads as light or dark,
/// which what is on it is drawn against.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Shade {
    #[default]
    Dark,
    Light,
}

static PLATELESS_STYLE: LazyLock<Style> = LazyLock::new(|| {
    Style::new(Choices {
        scheme: Scheme::Dark,
        glass: true,
        ..Choices::default()
    })
});

/// Hysteresis and 500 ms settle-cooldown tracker for plateless bars
/// (`Look::Transparent`, `Look::AppColor`), backed by [`BackdropPolarity`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ShadeTracker {
    polarity: BackdropPolarity,
}

impl ShadeTracker {
    pub const fn new() -> Self {
        Self {
            polarity: BackdropPolarity::new(),
        }
    }

    pub const fn shade(self) -> Shade {
        match self.polarity.measured() {
            Some(true) => Shade::Light,
            Some(false) | None => Shade::Dark,
        }
    }

    pub fn update_at(&mut self, light: f32, now: Instant) -> (bool, Option<Duration>) {
        let reading = (light.clamp(0.0, 1.0) * 255.0).round() as u8;
        let changed = self
            .polarity
            .update_at(&PLATELESS_STYLE, reading, now)
            .changed();
        let wake = self
            .polarity
            .next_wake()
            .map(|at| at.saturating_duration_since(now));
        (changed, wake)
    }

    pub fn tick_at(&mut self, now: Instant) -> (bool, Option<Duration>) {
        let changed = self.polarity.tick_at(&PLATELESS_STYLE, now).changed();
        let wake = self
            .polarity
            .next_wake()
            .map(|at| at.saturating_duration_since(now));
        (changed, wake)
    }
}

impl Shade {
    /// What `color` reads as, by whichever of white and black shows more
    /// on it.
    pub fn of(color: Color) -> Self {
        if text_on(color)[0] > 0.5 {
            Self::Dark
        } else {
            Self::Light
        }
    }

    /// What is drawn over it: white over dark, near black over light.
    pub fn foreground(self) -> Color {
        match self {
            Self::Dark => [1.0, 1.0, 1.0, 1.0],
            Self::Light => [
                0x12 as f32 / 255.0,
                0x12 as f32 / 255.0,
                0x12 as f32 / 255.0,
                1.0,
            ],
        }
    }
}

impl Look {
    /// The style named `style`, `solid` its color as "#rrggbb" where it is
    /// one of a color chosen.
    pub fn named(style: &str, solid: &str) -> Self {
        match style {
            "solid" => Self::Solid(
                meridian_accent::parse(solid).map_or([0.0, 0.0, 0.0, 1.0], meridian_accent::rgba),
            ),
            "floating" => Self::Floating,
            "floating-bar" => Self::FloatingBar,
            "attached" => Self::Attached,
            "transparent" => Self::Transparent,
            "app-color" => Self::AppColor,
            _ => Self::Scheme,
        }
    }

    pub fn casts(self) -> bool {
        matches!(self, Self::Floating | Self::FloatingBar | Self::Attached)
    }

    pub fn floats(self) -> bool {
        matches!(self, Self::Floating | Self::FloatingBar)
    }

    /// Whether it is glass, while the session's style has glass.
    pub fn glass(self) -> bool {
        !matches!(self, Self::Solid(_) | Self::Transparent | Self::AppColor)
    }

    /// Whether it has no plate of its own: what is on it is drawn light or
    /// dark by what is behind.
    pub fn plateless(self) -> bool {
        matches!(self, Self::Transparent | Self::AppColor)
    }
}

/// `part` across the display along `edge`, in the session's colors or
/// glass, a line along its free side where it is not glass.
pub fn across<M>(style: &Style, edge: Edge, part: View<M>) -> View<M> {
    if style.glass {
        return part.part(Tier::Bar).radius(0.0);
    }
    let window = style.dialog;
    part.background(window.background)
        .foreground(window.foreground)
        .box_shadow(line_inside(edge, alpha(window.foreground, SCHEME_LINE)))
}

/// Like [`across`], using the polarity-invariant neutral whisper fill when
/// glass is active so icon-only edge bars such as the Dock stay visually steady
/// across backdrop polarity flips.
pub fn across_neutral<M>(style: &Style, edge: Edge, part: View<M>) -> View<M> {
    if style.glass {
        let mut bar = part
            .tier_glass(Tier::Bar)
            .background(ATTACHED_NEUTRAL_FILL)
            .foreground(ATTACHED_FOREGROUND)
            .radius(0.0);
        if style.shadows_enabled {
            bar = bar.box_shadow(depth(style));
        }
        return bar;
    }
    across(style, edge, part)
}

/// `part` across the display in `color`, its text whichever of white and
/// black shows more on it.
pub fn solid<M>(part: View<M>, color: Color) -> View<M> {
    part.background(color).foreground(text_on(color))
}

/// `part` filled with `color`, taken from the window it runs on into,
/// gliding to the next it is given, what is on it white or near black,
/// whichever shows more.
pub fn tinted<M>(part: View<M>, color: Color) -> View<M> {
    plateless(
        part.background(color).color_transition(Spring::SWIFT),
        Shade::of(color),
    )
}

/// `part` with no plate, what is on it drawn for `shade` behind it, going
/// over to the other with a short cross-fade.
pub fn plateless<M>(part: View<M>, shade: Shade) -> View<M> {
    stack(shade, [part.foreground(shade.foreground()).key(shade)])
        .crossfade(Spring::SWIFT)
        .into()
}

/// An island, or a floating bar, rimmed and casting the bar tier's shadow
/// in the session's window color, or glass where the session has it.
pub fn plain_or_glass<M>(style: &Style, part: View<M>) -> View<M> {
    if style.glass {
        return part.part(Tier::Bar);
    }
    let window = style.dialog;
    part.background(window.background)
        .foreground(window.foreground)
        .border(1.0, alpha(window.foreground, ISLAND_RIM))
        .box_shadow(depth(style))
}

/// A part hung from `edge`, `deep` from it and as long as it is
/// given, its corners away from the edge round and those at the edge
/// flaring `flare` into it beyond its ends, all in its color, glass or
/// not, `content` on it.
pub fn attached<M: 'static>(
    style: &Style,
    edge: Edge,
    flare: f32,
    deep: f32,
    content: View<M>,
) -> View<M> {
    attached_with(style, edge, flare, deep, content, None, ATTACHED_FILL)
}

/// Like [`attached`], animating its inner plate layers and end flares on
/// `spring` with a polarity-invariant neutral whisper glass fill when glass is
/// active so width changes glide instead of snapping ahead of the outer box.
pub fn attached_animated_neutral<M: 'static>(
    style: &Style,
    edge: Edge,
    flare: f32,
    deep: f32,
    content: View<M>,
    spring: Spring,
) -> View<M> {
    attached_with(
        style,
        edge,
        flare,
        deep,
        content,
        Some(spring),
        ATTACHED_NEUTRAL_FILL,
    )
}

fn animate_if<M>(view: View<M>, spring: Option<Spring>) -> View<M> {
    match spring {
        Some(spring) => view.animate(spring),
        None => view,
    }
}

const ATTACHED_FILL: Paint = Paint::styled(|style| {
    Paint::Color(if style.glass {
        style.glass(Tier::Bar).fill
    } else {
        style.dialog.background
    })
});

const ATTACHED_NEUTRAL_FILL: Paint = Paint::styled(|style| {
    Paint::Color(if style.glass {
        style.neutral_glass_fill()
    } else {
        style.dialog.background
    })
});

const ATTACHED_FOREGROUND: Paint = Paint::styled(|style| {
    Paint::Color(if style.glass {
        style.glass(Tier::Bar).foreground
    } else {
        style.dialog.foreground
    })
});

fn attached_body<M: 'static>(
    style: &Style,
    edge: Edge,
    flare: f32,
    deep: f32,
    content: View<M>,
    spring: Option<Spring>,
    fill: Paint,
) -> View<M> {
    // Top left, top right, bottom right, bottom left: which meet the edge.
    let at_edge = match edge {
        Edge::Top => [true, true, false, false],
        Edge::Bottom => [false, false, true, true],
        Edge::Left => [true, false, false, true],
        Edge::Right => [false, true, true, false],
    };
    let radii = at_edge.map(|at| if at { 0.0 } else { ATTACHED_RADIUS });
    let mut body = vec![];
    if style.glass {
        body.push(animate_if(
            empty()
                .tier_glass(Tier::Bar)
                .radii(at_edge.map(|at| if at { -flare } else { ATTACHED_RADIUS })),
            spring,
        ));
    }
    let mut plate = empty().background(fill).radii(radii);
    if style.shadows_enabled {
        plate = plate.box_shadow(depth(style));
    }
    body.push(animate_if(plate, spring));
    body.push(content);
    let along = matches!(edge, Edge::Top | Edge::Bottom);
    // Over each other, the flares at the ends: in a row the body would be
    // given all it takes, past the room there is.
    let body = overlay(body);
    let body = if along {
        body.min_size(0.0, deep).margin(Insets {
            right: flare,
            left: flare,
            ..Insets::default()
        })
    } else {
        body.min_size(deep, 0.0).margin(Insets {
            top: flare,
            bottom: flare,
            ..Insets::default()
        })
    }
    .input_region();
    animate_if(body.into(), spring)
}

fn attached_with<M: 'static>(
    style: &Style,
    edge: Edge,
    flare: f32,
    deep: f32,
    content: View<M>,
    spring: Option<Spring>,
    fill: Paint,
) -> View<M> {
    let body = attached_body(style, edge, flare, deep, content, spring, fill);
    let (start, end) = match edge {
        Edge::Top => ((Align::Start, Align::Start), (Align::End, Align::Start)),
        Edge::Bottom => ((Align::Start, Align::End), (Align::End, Align::End)),
        Edge::Left => ((Align::Start, Align::Start), (Align::Start, Align::End)),
        Edge::Right => ((Align::End, Align::Start), (Align::End, Align::End)),
    };
    // The flares over the body: under its glass they would be blurred
    // into it.
    overlay![
        body,
        animate_if(
            flare_view(flare, edge, true, fill).align(start.0, start.1),
            spring
        ),
        animate_if(
            flare_view(flare, edge, false, fill).align(end.0, end.1),
            spring
        ),
    ]
    .foreground(ATTACHED_FOREGROUND)
    .into()
}

fn flare_view<M>(width: f32, edge: Edge, start: bool, fill: Paint) -> View<M> {
    if width <= 0.0 {
        return empty();
    }
    // A point of the flare's square given along the edge and away from it,
    // from its corner at the edge away from the part.
    let point = |along: f32, away: f32| {
        let along = if start { along } else { 1.0 - along };
        match edge {
            Edge::Top => (along, away),
            Edge::Bottom => (along, 1.0 - away),
            Edge::Left => (away, along),
            Edge::Right => (1.0 - away, along),
        }
    };
    let (x, y) = point(0.0, 0.0);
    let mut segments = vec![Segment::Move(x, y)];
    // Filled from the edge to the quarter circle whose middle is the
    // flare's corner away from both the edge and the part.
    for (along, away) in [(1.0, 0.0), (1.0, 1.0)] {
        let (x, y) = point(along, away);
        segments.push(Segment::Line(x, y));
    }
    for step in 1..FLARE_STEPS {
        let angle = std::f32::consts::FRAC_PI_2 * f32::from(step) / f32::from(FLARE_STEPS);
        let (x, y) = point(angle.cos(), 1.0 - angle.sin());
        segments.push(Segment::Line(x, y));
    }
    segments.push(Segment::Close);
    path(segments, Trace::Fill(fill))
        .min_size(width, width)
        .into()
}

/// The bar tier's shadow.
pub fn depth(style: &Style) -> BoxShadow {
    let shadow = style.shadows.bar;
    BoxShadow {
        offset: Point {
            x: shadow.x,
            y: shadow.y,
        },
        blur: shadow.blur,
        spread: shadow.spread,
        color: shadow.color,
        inset: false,
    }
}

fn line_inside(edge: Edge, color: Color) -> BoxShadow {
    let (x, y) = match edge {
        Edge::Top => (0.0, -1.0),
        Edge::Bottom => (0.0, 1.0),
        Edge::Left => (-1.0, 0.0),
        Edge::Right => (1.0, 0.0),
    };
    BoxShadow {
        offset: Point { x, y },
        blur: 0.0,
        spread: 0.0,
        color,
        inset: true,
    }
}

fn alpha(color: Color, amount: f32) -> Color {
    [color[0], color[1], color[2], color[3] * amount]
}

/// White or black, whichever has more contrast on `background`.
pub fn text_on(background: Color) -> Color {
    let linear = |channel: f32| meridian_accent::srgb_to_linear(f64::from(channel)) as f32;
    let luminance = 0.2126 * linear(background[0])
        + 0.7152 * linear(background[1])
        + 0.0722 * linear(background[2]);
    if 1.05 / (luminance + 0.05) >= (luminance + 0.05) / 0.05 {
        [1.0; 4]
    } else {
        [0.0, 0.0, 0.0, 1.0]
    }
}

#[cfg(test)]
mod tests;
