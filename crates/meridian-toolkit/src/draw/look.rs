use meridian_canvas::{Border, Clip, Color, Filter, Group, NodeData, Point, Rect, Rectangle};
use meridian_motion::Spring;
use meridian_text::Spot;

use super::{HoverReveal, INSENSITIVE, MARQUEE_FADE, PULSE_DIMS, REVEAL_TOUCH_REST, SUNK};
use crate::{
    tree::{self, BAR_ROOM, BAR_SLIM, BAR_WIDE, Node, Place, Shown, Touched},
    view::{Axis, Insets, Look, Paint, Slide},
};

#[derive(Clone, Copy)]
pub(super) struct InheritedLook {
    pub(super) foreground: Color,
    pub(super) link: Color,
    pub(super) recolor: Option<Spring>,
    pub(super) held: bool,
    pub(super) hover_revealed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DrawnFrom {
    place: Place,
    touched: Touched,
    raw_touched: Touched,
    foreground: Color,
    link: Color,
    recolor: Option<Spring>,
    held: bool,
    hover_revealed: bool,
    touch_reveal: bool,
    reduced_motion: bool,
    cut_spring: Option<Spring>,
    stuck: Option<meridian_canvas::Sticky>,
    slide: Option<Slide>,
    scroll_bounds: Option<Insets>,
    owned_open: Option<bool>,
    lens_flight: crate::lens::LensFlight,
    raised_child: Option<usize>,
}

impl DrawnFrom {
    pub(super) fn of<M>(node: &Node<M>, inherited: InheritedLook, mode: super::DrawMode) -> Self {
        let mut place = node.place;
        if width_free_label(node) {
            place.width = f32::INFINITY;
        }
        Self {
            place,
            touched: touched(node),
            raw_touched: node.touched,
            foreground: inherited.foreground,
            link: inherited.link,
            recolor: inherited.recolor,
            held: inherited.held,
            hover_revealed: inherited.hover_revealed,
            touch_reveal: mode.touch_reveal,
            reduced_motion: mode.pace.snaps_spatial(),
            cut_spring: node.cut_spring,
            stuck: node.stuck,
            slide: node.slide,
            scroll_bounds: node.scroll_bounds,
            owned_open: node.owned_open,
            lens_flight: node.sent.lens_flight,
            raised_child: node
                .touched_within
                .then(|| {
                    node.children
                        .iter()
                        .position(|child| child.touched.lens_drag_x.is_some())
                })
                .flatten(),
        }
    }
}

fn has_box_paint(look: &Look) -> bool {
    look.fill.is_some()
        || look.hovered.is_some()
        || look.pressed.is_some()
        || look.drop_fill.is_some()
        || look.focused.is_some()
        || look.border.is_some()
        || look.surface_rim.is_some()
        || look.hovered_border.is_some()
        || look.drop_border.is_some()
        || look.glass.is_some()
        || look.held_lens.is_some()
        || look.lens_only
        || look.box_shadow.is_some()
}

pub(super) fn dims_text_only<M>(node: &Node<M>) -> bool {
    let look = &node.look;
    matches!(node.shown, Shown::Label(_))
        && node.children.is_empty()
        && !node.handlers.insensitive()
        && look.opacity > 0.0
        && look.opacity < 1.0
        && !has_box_paint(look)
        && look.drop_shadows.is_empty()
        && look.spring.is_none()
        && !look.pulse
}

pub(super) fn group_of<M>(
    node: &Node<M>,
    whole: Rect,
    keep_pivot: bool,
    hover_reveal: HoverReveal,
    reduced_motion: bool,
) -> NodeData {
    let look = &node.look;
    let sunk = if look.sinks && node.touched.pressed {
        SUNK
    } else {
        1.0
    };
    let (scale_x, scale_y) = crate::lens::effective_scale(node, sunk, reduced_motion);
    let live_pos = crate::reorder::is_lifted_key(node.key)
        .then(crate::reorder::live_lifted_position)
        .flatten();
    let (translation, scale) = posed_xy(
        look,
        node.place,
        node.touched.lens_drag_x,
        live_pos,
        scale_x,
        scale_y,
    );
    let reveal_scale = match hover_reveal {
        HoverReveal::Hidden => 0.0,
        HoverReveal::TouchRest => REVEAL_TOUCH_REST,
        HoverReveal::Shown => 1.0,
    };
    let base_opacity = if reveal_scale == 0.0 || node.touched.torn_off {
        0.0
    } else if node.handlers.insensitive() {
        look.opacity * reveal_scale * INSENSITIVE
    } else if dims_text_only(node) && hover_reveal == HoverReveal::Shown {
        1.0
    } else {
        look.opacity * reveal_scale
    };
    let opacity = if look.pulse && look.pulse_phase.is_some() {
        base_opacity * (1.0 - PULSE_DIMS / 2.0)
    } else {
        base_opacity
    };
    let turn = effective_turn(node);
    let own_clip = look.clip && !casts_out(node)
        || matches!(
            node.shown,
            Shown::Entry(_) | Shown::CodeEditor(_) | Shown::Marquee(_)
        )
        || matches!(&node.shown, Shown::Scroll(scrolled) if scrolled.paged.is_some());
    let has_slide_out = node
        .departing
        .iter()
        .any(|departing| departing.slide_out && departing.cookie.is_some());
    NodeData::Group(Group {
        translation,
        scale,
        turn,
        // Its middle, only while turned or rotating back to zero: a group sent
        // again each time its size changes would stop what glides in it.
        pivot: if !keep_pivot && turn == 0.0 {
            Point::default()
        } else {
            Point {
                x: node.place.width / 2.0,
                y: node.place.height / 2.0,
            }
        },
        filter: filter(look, node.touched),
        opacity,
        // A scroll view's direct content reports rectangular bounds (expanded
        // only by scroll bleed and margin) for edge fades; deeper descendants
        // emit a clip only when they clip themselves, so outer shadows bleed
        // freely. Popped carousel pages skip the tracking clip while sliding out.
        clip: if own_clip {
            Some(Clip {
                rect: whole,
                radii: look.drawn_radii(whole.width, whole.height),
                fade: match &node.shown {
                    Shown::Marquee(_) => Point {
                        x: MARQUEE_FADE,
                        y: 0.0,
                    },
                    _ => Point::default(),
                },
            })
        } else {
            node.scroll_bounds
                .filter(|_| !has_slide_out)
                .map(|bleed| Clip {
                    rect: Rect {
                        x: whole.x - bleed.left,
                        y: whole.y - bleed.top,
                        width: whole.width + bleed.left + bleed.right,
                        height: whole.height + bleed.top + bleed.bottom,
                    },
                    radii: [0.0; 4],
                    fade: Point::default(),
                })
        },
        shadows: look.drop_shadows.clone(),
        sticky: node.stuck,
    })
}

pub(super) fn thumb_placed(scrolled: &tree::Scrolled, place: Place) -> (Point, Rect) {
    let (shown, room) = match scrolled.axis {
        Axis::Down => (place.height, place.width),
        Axis::Across => (place.width, place.height),
    };
    let (start, length) = scrolled.thumb(shown, scrolled.offset);
    let thick = if scrolled.bar.hovered || scrolled.bar.held {
        BAR_WIDE
    } else {
        BAR_SLIM
    };
    let edge = room - BAR_ROOM - BAR_WIDE;
    match scrolled.axis {
        Axis::Down => (
            Point { x: edge, y: start },
            Rect {
                x: BAR_WIDE - thick,
                y: 0.0,
                width: thick,
                height: length,
            },
        ),
        Axis::Across => (
            Point { x: start, y: edge },
            Rect {
                x: 0.0,
                y: BAR_WIDE - thick,
                width: length,
                height: thick,
            },
        ),
    }
}

pub(super) fn effective_turn<M>(node: &Node<M>) -> f32 {
    match (node.owned_open, node.look.owned_turn) {
        (Some(open), Some((_, degrees))) => {
            if open {
                degrees
            } else {
                0.0
            }
        }
        _ => node.look.turn,
    }
}

pub(super) fn cuts<M>(node: &Node<M>) -> bool {
    matches!(&node.shown, Shown::Scroll(scrolled) if scrolled.paged.is_none()) || casts_out(node)
}

pub(super) fn casts_out<M>(node: &Node<M>) -> bool {
    let rounded_glass = node.look.glass.is_some()
        && node
            .look
            .drawn_radii(node.place.width, node.place.height)
            .iter()
            .any(|&radius| radius > 0.0);
    node.look.clip
        && (node.look.box_shadow.is_some_and(|shadow| !shadow.inset)
            || node.look.surface_rim.is_some()
            || rounded_glass)
        && !matches!(
            node.shown,
            Shown::Scroll(_) | Shown::Entry(_) | Shown::CodeEditor(_) | Shown::Marquee(_)
        )
}

pub(super) fn unfolds<M>(node: &Node<M>) -> bool {
    node.look.folds && node.look.spring.is_some() && node.sent.group.is_none()
}

pub(super) fn shut(bounds: [f32; 4]) -> [f32; 4] {
    [bounds[0], bounds[1], bounds[2], 0.0]
}

pub(super) fn posed(look: &Look, place: Place, zoom: f32) -> (Point, Point) {
    let scale = look.scale * zoom;
    posed_xy(look, place, None, None, scale, scale)
}

fn posed_xy(
    look: &Look,
    place: Place,
    drag_x: Option<u32>,
    live_pos: Option<(f32, f32)>,
    scale_x: f32,
    scale_y: f32,
) -> (Point, Point) {
    let offset = look.offset;
    let corner = live_pos
        .map(|(x, y)| Point { x, y })
        .or(look.drawn_at)
        .unwrap_or(Point {
            x: place.x,
            y: place.y,
        });
    let base_x = drag_x.map_or(corner.x, f32::from_bits);
    (
        Point {
            x: base_x + offset.x + (1.0 - scale_x) * place.width / 2.0,
            y: corner.y + offset.y + (1.0 - scale_y) * place.height / 2.0,
        },
        Point {
            x: scale_x,
            y: scale_y,
        },
    )
}

fn width_free_label<M>(node: &Node<M>) -> bool {
    let Shown::Label(text) = &node.shown else {
        return false;
    };
    let look = &node.look;
    let t = touched(node);
    node.layout.align[0] == crate::view::Align::Start
        && !text.label.selectable
        && text.fitted.is_none()
        && !look.clip
        && !has_box_paint(look)
        && look.turn == 0.0
        && !node.sent.turned
        && look.owned_turn.is_none()
        && look.scale.to_bits() == 1.0_f32.to_bits()
        && !look.sinks
        && look.held_scale.is_none()
        && look.held_lens.is_none()
        && look.wave.is_none()
        && look.arrival.is_none()
        && !t.focused
        && node.scroll_bounds.is_none()
        && node.sent.ring_group.is_none()
}

pub(super) fn touched<M>(node: &Node<M>) -> Touched {
    Touched {
        pressed: node.touched.pressed
            || node
                .popover
                .as_ref()
                .is_some_and(|popover| popover.options.owned),
        hovered: node.touched.hovered || node.touched.taking,
        ..node.touched
    }
}

pub(super) fn steady<M>(node: &Node<M>) -> bool {
    if crate::reorder::is_lifted_key(node.key) {
        return false;
    }
    match &node.shown {
        Shown::Picture(crate::view::Pictured::Held { .. }) => true,
        Shown::Label(text) if text.label.selectable => false,
        Shown::Entry(_)
        | Shown::CodeEditor(_)
        | Shown::RichText(_)
        | Shown::Scroll(_)
        | Shown::LazyGrid(_)
        | Shown::LazyList(_)
        | Shown::Picture(_)
        | Shown::Levels(_) => false,
        _ => true,
    }
}

pub(super) fn transition_settled<M>(node: &Node<M>) -> bool {
    let spec = node
        .look
        .transition
        .or_else(|| super::animate::implicit_resize_transition(node));
    let explicit = match (spec, node.sent.transition) {
        (None, None) => true,
        (Some((_, key)), Some((was, None))) => was == key,
        _ => false,
    };
    explicit && node.sent.fold_transition.is_none()
}

pub(crate) fn decoration_lines(
    spots: &[&Spot],
    metric: impl Fn(&Spot) -> (f32, f32),
) -> Vec<(f32, f32, f32, f32)> {
    let mut lines: Vec<(f32, f32, f32, f32)> = Vec::new();
    for spot in spots {
        let (raw_y, raw_h) = metric(spot);
        let (top, size) = (raw_y.round(), raw_h.round().max(1.0));
        match lines.last_mut() {
            Some(line) if line.2.to_bits() == top.to_bits() && (line.1 - spot.left).abs() < 0.5 => {
                line.1 = spot.right;
            }
            _ => lines.push((spot.left, spot.right, top, size)),
        }
    }
    lines
}

pub(super) fn underlines(spots: &[&Spot]) -> Vec<(f32, f32, f32, f32)> {
    decoration_lines(spots, |spot| (spot.underline, spot.underline_size))
}

pub(super) fn covered((width, height): (u32, u32), place: Place) -> Rect {
    let (width, height) = (width as f32, height as f32);
    let scale = (place.width / width).max(place.height / height);
    let (shown_width, shown_height) = (place.width / scale, place.height / scale);
    Rect {
        x: (width - shown_width) / 2.0,
        y: (height - shown_height) / 2.0,
        width: shown_width,
        height: shown_height,
    }
}

pub(super) fn own_foreground(look: &Look, touched: Touched) -> Option<Paint> {
    look.hovered_foreground
        .filter(|_| touched.hovered || touched.pressed)
        .or(look.foreground)
}

fn active_fill(look: &Look, touched: Touched) -> Option<crate::view::Fill> {
    [
        (touched.taking, look.drop_fill),
        (touched.pressed, look.pressed),
        (touched.hovered, look.hovered),
        (touched.focused, look.focused),
    ]
    .into_iter()
    .find_map(|(on, fill)| fill.filter(|_| on))
    .or(look.fill)
}

pub(super) fn link_for(
    look: &Look,
    touched: Touched,
    foreground: Color,
    current: Color,
    default_link: Color,
) -> Color {
    let Some(fill) = active_fill(look, touched) else {
        return current;
    };
    let (bg, _) = fill.over(foreground);
    if bg[3] < 0.4 {
        return current;
    }
    if meridian_style::contrast_ratio(default_link, bg) >= 3.0 {
        default_link
    } else {
        foreground
    }
}

fn filter(look: &Look, touched: Touched) -> Option<Filter> {
    look.pressed_filter
        .filter(|_| touched.pressed)
        .or(look.filter)
}

pub(super) fn background(
    look: &Look,
    touched: Touched,
    rimmed: bool,
    place: Place,
    foreground: Color,
) -> Option<Rectangle> {
    let border = look
        .drop_border
        .filter(|_| touched.taking)
        .or_else(|| {
            look.hovered_border
                .filter(|_| rimmed && (touched.hovered || touched.pressed))
        })
        .or_else(|| look.border.filter(|_| rimmed));
    let fill = active_fill(look, touched);
    if fill.is_none() && border.is_none() {
        return None;
    }
    let (color, bottom) = fill.map_or(([0.0; 4], None), |fill| fill.over(foreground));
    Some(Rectangle {
        rect: Rect {
            x: 0.0,
            y: 0.0,
            width: place.width,
            height: place.height,
        },
        radii: look.drawn_radii(place.width, place.height),
        color,
        bottom,
        border: border.map(|(width, paint)| Border {
            width,
            color: paint.over(foreground),
        }),
    })
}
