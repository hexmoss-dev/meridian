//! The pointer and fingers on a surface's views: what they hover and
//! press, held long or dragged, what they scroll, and fingers read whole
//! by the views that ask for them.

mod band;
mod direct;
mod fingers;
mod gestures;
mod hit;
mod hover;
mod lens;
mod scroll;
#[cfg(test)]
mod tests;

use std::{
    any::Any,
    cell::Cell,
    rc::{Rc, Weak},
    time::{Duration, Instant},
};

use meridian_canvas::NodeId;

#[cfg(test)]
pub(crate) use self::hit::keyed_center;
pub(crate) use self::{
    fingers::Taken,
    gestures::picked_within,
    hit::{
        Secondary, code_editor_bar_at, deepest, drawn_as, drawn_at, find, find_mut,
        has_custom_touch_long_press, holding_indexed, id_of, middle, other_menu, pressed_within,
        secondary, solid, submenu_anchor, unlaid,
    },
};
use crate::{
    haptics::Haptic,
    tree::{Node, Shown},
    view::{
        Axis, Carry, DragData, DragPreview, DropData, Finger, MakesIcon, Modifiers, PointerButton,
        WindowControl,
    },
};

pub(crate) const LONG_PRESS: Duration = Duration::from_millis(500);

const PINCH_STEP: f32 = 1.25;

/// How long the pointer rests on a view before its tooltip shows, and
/// how soon after one went the next shows at once, the pointer going
/// along from one view to the next.
pub(crate) const TOOLTIP_WAIT: Duration = Duration::from_millis(500);
const TOOLTIP_BROWSING: Duration = Duration::from_millis(500);

pub(crate) const POINTER_NEAR: f32 = 8.0;
pub(crate) const TOUCH_NEAR: f32 = 12.0;
pub(crate) const TOUCH_MIN_TARGET: f32 = 44.0;

pub(crate) fn near_for(by: Finger) -> f32 {
    match by {
        Finger::Pointer => POINTER_NEAR,
        Finger::Touch(_) => TOUCH_NEAR,
    }
}

/// How soon after a click on what moves a window or in a text field
/// another makes a double click, as the default of the
/// `gtk-double-click-time` setting; and after a tap, another tap.
pub(crate) const DOUBLE_CLICK: Duration = Duration::from_millis(400);
const DOUBLE_TAP_REACH: f32 = 48.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum WindowAsk {
    Move,
    Control(WindowControl),
    Menu(f32, f32),
}

/// How fast a flung scroll view slows, per second.
const DECELERATION: f32 = 4.0;

/// How fast pages are let go of at least, in pages a second, to turn on
/// to the next page instead of snapping back to the nearest.
const TURNING: f32 = 0.4;

const NOTCH: f32 = 15.0;

const RECENT: Duration = Duration::from_millis(100);
const LATEST: Duration = Duration::from_micros(41_667);

#[derive(Debug, Clone, PartialEq)]
enum Held {
    Touch {
        started: bool,
        dragging: bool,
    },
    Gesture {
        dragging: bool,
        done: bool,
        deferred_menu: bool,
        long: Option<Instant>,
        held_long: bool,
        edged: Option<Instant>,
        recent: Vec<(Instant, (f32, f32))>,
    },
    Lifted(Rc<Cell<bool>>, Option<NodeId>),
    Scrub {
        group: NodeId,
        dragging: bool,
        grab_offset: f32,
        committed: Option<usize>,
        drag_x: Option<f32>,
    },
    InBarDrag {
        tab_slot: NodeId,
        tab_row: NodeId,
        scroll: NodeId,
        grab_offset: f32,
        bar_y: (f32, f32),
        drag_x: f32,
        tear_off_y: f32,
        can_detach: bool,
        last_over: Option<usize>,
        edged: Option<Instant>,
    },
    Scroll {
        scroll: NodeId,
        axis: Axis,
        took: f32,
        offset: f32,
        recent: Vec<(Instant, f32)>,
        pulled: bool,
    },
    CodeScroll {
        editor: NodeId,
        took: (f32, f32),
        offset: (f32, f32),
        recent: Vec<(Instant, (f32, f32))>,
    },
    Band {
        grid: NodeId,
        from: (f32, f32),
        drawn: bool,
        cells: Vec<usize>,
        scroll: Option<(NodeId, Axis)>,
        edged: Option<Instant>,
    },
    Thumb {
        scroll: NodeId,
        axis: Axis,
        took: f32,
        offset: f32,
    },
}

pub(super) enum DragFallback<M> {
    Gesture {
        drag: Option<Rc<dyn Fn(crate::view::Drag) -> Option<M>>>,
        run: Option<Rc<dyn Fn(crate::view::Drag)>>,
    },
    InBar(crate::tree::InBarDragSnapshot<M>),
}

#[derive(Debug)]
struct Press {
    by: Finger,
    target: NodeId,
    from: (f32, f32),
    at: (f32, f32),
    set_from: Option<f32>,
    held: Held,
    since: Instant,
    motion: crate::lens::LensMotion,
    felt: Option<Haptic>,
    keys: Modifiers,
    clicks: u8,
    drag_fallback: Option<Box<dyn Any>>,
}

#[derive(Debug)]
struct Springing {
    view: NodeId,
    opens: Option<Instant>,
    carried: DragData,
}

#[derive(Debug)]
struct Edging {
    scroll: NodeId,
    carry: Carry,
    since: Option<Instant>,
}

#[derive(Debug, Default)]
pub(crate) struct Fingers {
    pointer: Option<(f32, f32)>,
    presses: Vec<Press>,
    torn_off: Vec<(NodeId, Weak<Cell<bool>>)>,
    taking: Option<NodeId>,
    carried_at: Option<(f32, f32)>,
    springing: Option<Springing>,
    edging: Option<Edging>,
    wheeled: Option<(NodeId, Vec<(Instant, f32)>)>,
    notched: (f32, f32),
    pinch_steps: i32,
    pinching: Option<Pinching>,
    followed_pinch: Option<crate::view::Pinch>,
    browsing: Option<Instant>,
    rests: bool,
    clicked: Option<(Instant, (f32, f32))>,
    double_clicked: Option<(NodeId, Instant, (f32, f32))>,
    tapped: Option<(NodeId, Instant, (f32, f32))>,
    touch_clicks: Option<(NodeId, Instant, (f32, f32), u8)>,
    pub(crate) asks: Vec<WindowAsk>,
    pub(crate) felt: Vec<Haptic>,
    pub(crate) pressed: Pressed,
    direct_hover: Option<NodeId>,
    direct_capture: Option<(NodeId, u8)>,
    direct_click: Option<DirectClick>,
    popup_hover_anchor: Option<NodeId>,
    defer_hover_on_leave: bool,
    deferred_hover_sync: bool,
    modifiers: Modifiers,
    pub(crate) direct_consumed: bool,
    long_press_touch: Option<Finger>,
    touch_active: bool,
    pace: crate::draw::Pace,
}

type DirectClick = (NodeId, PointerButton, u8, Instant, (f32, f32));

#[derive(Debug)]
struct Pinching {
    fingers: [(Finger, (f32, f32)); 2],
    apart: f32,
}

impl Pinching {
    fn apart(&self) -> f32 {
        let [(_, a), (_, b)] = self.fingers;
        (a.0 - b.0).hypot(a.1 - b.1)
    }

    fn has(&self, finger: Finger) -> bool {
        self.fingers.iter().any(|(by, _)| *by == finger)
    }

    fn middle(&self) -> (f32, f32) {
        let [(_, a), (_, b)] = self.fingers;
        (a.0.midpoint(b.0), a.1.midpoint(b.1))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ContextMenuOpen {
    pub(crate) id: NodeId,
    pub(crate) local: (f32, f32),
    pub(crate) keyed: bool,
    pub(crate) touch: Option<Finger>,
    pub(crate) builtin_text: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Pressed {
    pub(crate) opened: Vec<NodeId>,
    pub(crate) switches: Vec<(NodeId, crate::view::Key)>,
    pub(crate) toggles_reveal: Vec<NodeId>,
    pub(crate) toggles_expand: Vec<NodeId>,
    pub(crate) context_menus: Vec<ContextMenuOpen>,
    pub(crate) picked: bool,
}

impl Pressed {
    pub(crate) fn add(&mut self, other: Self) {
        self.opened.extend(other.opened);
        self.switches.extend(other.switches);
        self.toggles_reveal.extend(other.toggles_reveal);
        self.toggles_expand.extend(other.toggles_expand);
        self.context_menus.extend(other.context_menus);
        self.picked |= other.picked;
    }
}

pub(crate) struct Lift<M> {
    pub(crate) by: Finger,
    pub(crate) carried: DropData,
    pub(crate) thrown_away: bool,
    pub(crate) icon: MakesIcon<M>,
    pub(crate) lifting: DragPreview,
    pub(crate) ended: Option<M>,
    pub(crate) refused: Option<M>,
    pub(crate) detach: Option<M>,
    pub(crate) turned_down: Rc<Cell<bool>>,
}

fn along(axis: Axis, (x, y): (f32, f32)) -> f32 {
    match axis {
        Axis::Across => x,
        Axis::Down => y,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Frame {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) scale: f32,
    pub(crate) top: Option<f32>,
}

impl Frame {
    pub(crate) const SURFACE: Self = Self {
        x: 0.0,
        y: 0.0,
        scale: 1.0,
        top: None,
    };

    pub(crate) fn of<M>(self, node: &Node<M>) -> Self {
        let place = drawn_at(node);
        let scale = node.look.scale;
        let (x, y) = (
            place.x + place.width * (1.0 - scale) / 2.0,
            place.y + place.height * (1.0 - scale) / 2.0,
        );
        let mut y = self.y + y * self.scale;
        if let (Some(sticky), Some(top)) = (node.stuck, self.top) {
            let highest = top + sticky.top * self.scale;
            if y < highest {
                y = highest.min(self.y + sticky.until * self.scale).max(y);
            }
        }
        Self {
            x: self.x + x * self.scale,
            y,
            scale: self.scale * scale,
            top: self.top,
        }
    }

    pub(crate) fn within<M>(self, node: &Node<M>) -> Self {
        let (dx, dy) = unlaid(node);
        let top = match node.shown {
            Shown::Scroll(_) => Some(self.y),
            _ => self.top,
        };
        Self {
            x: self.x - dx * self.scale,
            y: self.y - dy * self.scale,
            top,
            ..self
        }
    }

    /// The frame child `index` of `node` (framed by `self`) is laid out in:
    /// a scroll view's pinned header (`index > 0`) stays fixed at `self`,
    /// unaffected by unlaid scroll offsets.
    pub(crate) fn within_child<M>(self, node: &Node<M>, index: usize) -> Self {
        if index > 0 && matches!(node.shown, Shown::Scroll(_)) {
            return self;
        }
        self.within(node)
    }

    pub(crate) fn local(self, (x, y): (f32, f32)) -> Option<(f32, f32)> {
        (self.scale > 0.0).then(|| ((x - self.x) / self.scale, (y - self.y) / self.scale))
    }

    fn covers<M>(self, node: &Node<M>, at: (f32, f32)) -> bool {
        self.covers_for(node, at, false)
    }

    pub(super) fn covers_for<M>(self, node: &Node<M>, at: (f32, f32), touch: bool) -> bool {
        let reach = node
            .handlers
            .get()
            .map(|h| {
                if touch {
                    let (min_x, min_y) = if h.touch_min_target {
                        (
                            ((TOUCH_MIN_TARGET - node.place.width) / 2.0).max(0.0),
                            ((TOUCH_MIN_TARGET - node.place.height) / 2.0).max(0.0),
                        )
                    } else {
                        (0.0, 0.0)
                    };
                    crate::view::Insets {
                        top: h.reach.top.max(h.touch_reach.top).max(min_y),
                        right: h.reach.right.max(h.touch_reach.right).max(min_x),
                        bottom: h.reach.bottom.max(h.touch_reach.bottom).max(min_y),
                        left: h.reach.left.max(h.touch_reach.left).max(min_x),
                    }
                } else {
                    h.reach
                }
            })
            .unwrap_or_default();
        self.local(at).is_some_and(|(x, y)| {
            x >= -reach.left
                && y >= -reach.top
                && x < node.place.width + reach.right
                && y < node.place.height + reach.bottom
        })
    }

    fn may_hold<M>(self, node: &Node<M>, at: (f32, f32)) -> bool {
        self.may_hold_for(node, at, false)
    }

    pub(super) fn may_hold_for<M>(self, node: &Node<M>, at: (f32, f32), touch: bool) -> bool {
        if node.handlers.spills() || self.covers_for(node, at, touch) {
            return true;
        }
        if touch
            && node.holds.touch_slop
            && !node.look.clip
            && !matches!(node.shown, Shown::Scroll(_))
        {
            let pad = TOUCH_MIN_TARGET / 2.0;
            return self.local(at).is_some_and(|(x, y)| {
                x >= -pad && y >= -pad && x < node.place.width + pad && y < node.place.height + pad
            });
        }
        false
    }
}

enum Away<M> {
    Lift(Lift<M>),
    Window,
}

enum Hit {
    Found(NodeId),
    Blocked,
    Missed,
}

pub(super) fn latest_span<T: Copy>(recent: &[(Instant, T)], now: Instant) -> Option<(T, T, f32)> {
    let &(last_at, last_pos) = recent.last()?;
    if now.saturating_duration_since(last_at) > LATEST {
        return None;
    }
    let first = recent
        .iter()
        .find(|&&(when, _)| last_at.saturating_duration_since(when) <= LATEST)
        .filter(|&&(when, _)| when < last_at)
        .or_else(|| recent.iter().rev().nth(1));
    let &(first_at, first_pos) = first?;
    let took = last_at.saturating_duration_since(first_at).as_secs_f32();
    (took > 0.0).then_some((first_pos, last_pos, took))
}
