use std::cell::{Cell, RefCell};
use std::hash::Hash;
use std::rc::{Rc, Weak};
use std::sync::LazyLock;

use meridian_motion::Spring;
use meridian_style::Scheme;

use super::target::ActiveDrag;
use crate::{
    Align, Insets, Paint, View, Widget, WidgetAccess, WidgetInput, WidgetLayout, WidgetLook,
    WidgetMotion,
    controls::{LIST_RADIUS, cast},
    paint,
    rows::ROW_SIDES,
    view::{Key, empty},
};

const LIFT_SCALE: f32 = 1.015;
const SLOT_FILL: f32 = 0.04;

static LIFTED_NODE_KEY: LazyLock<Key> = LazyLock::new(|| Key::of("reorder-lifted"));

thread_local! {
    static ACTIVE_LIFTED: RefCell<Weak<LiveLifted>> = const { RefCell::new(Weak::new()) };
}

pub(crate) fn is_lifted_key(key: Option<Key>) -> bool {
    key == Some(*LIFTED_NODE_KEY)
}

pub(crate) fn live_lifted_position() -> Option<(f32, f32)> {
    ACTIVE_LIFTED.with(|slot| {
        let state = slot.borrow().upgrade()?;
        state.local_position()
    })
}

#[derive(Debug, Default)]
pub(super) struct LiveLifted {
    surface_pos: Cell<Option<(f32, f32)>>,
    overlay_origin: Cell<Option<(f32, f32)>>,
    root_origin: Cell<(f32, f32)>,
}

impl LiveLifted {
    pub(super) fn activate(this: &Rc<Self>, surface_pos: (f32, f32)) {
        this.surface_pos.set(Some(surface_pos));
        ACTIVE_LIFTED.with(|slot| {
            *slot.borrow_mut() = Rc::downgrade(this);
        });
    }

    pub(super) fn set_surface_pos(&self, surface_pos: (f32, f32)) {
        self.surface_pos.set(Some(surface_pos));
    }

    pub(super) fn set_root_origin(&self, origin: (f32, f32)) {
        self.root_origin.set(origin);
    }

    pub(super) fn set_overlay_origin(&self, origin: (f32, f32)) {
        self.overlay_origin.set(Some(origin));
    }

    pub(super) fn clear(&self) {
        self.surface_pos.set(None);
        self.overlay_origin.set(None);
    }

    pub(super) fn local_position(&self) -> Option<(f32, f32)> {
        let (sx, sy) = self.surface_pos.get()?;
        let (ox, oy) = self
            .overlay_origin
            .get()
            .unwrap_or_else(|| self.root_origin.get());
        Some((sx - ox, sy - oy))
    }

    pub(super) fn local_for(&self, surface_pos: (f32, f32)) -> (f32, f32) {
        let (ox, oy) = self
            .overlay_origin
            .get()
            .unwrap_or_else(|| self.root_origin.get());
        (surface_pos.0 - ox, surface_pos.1 - oy)
    }
}

#[track_caller]
pub(super) fn recessed_slot<K: Clone + Eq + Hash + 'static, M: 'static>(
    drag: &ActiveDrag<K>,
    visible: bool,
) -> View<M> {
    let slot = crate::overlay![empty().margin(Insets::x(ROW_SIDES))]
        .min_size(0.0, drag.height)
        .key(("reorder-slot", drag.item.clone()));
    if visible {
        slot.background(Paint::Foreground(SLOT_FILL)).into()
    } else {
        slot.into()
    }
}

#[track_caller]
pub(super) fn separator_view<M>(at: usize) -> View<M> {
    empty()
        .min_size(0.0, 1.0)
        .background(paint::LIST_SEPARATOR)
        .hidden_from_access()
        .key(("reorder-sep", at))
}

pub(super) fn round_card_ends<M>(lined: &mut [View<M>]) {
    if let Some(first) = lined.first_mut() {
        let radii = &mut first.look_mut().radii;
        radii[0] = LIST_RADIUS;
        radii[1] = LIST_RADIUS;
    }
    if let Some(last) = lined.last_mut() {
        let radii = &mut last.look_mut().radii;
        radii[2] = LIST_RADIUS;
        radii[3] = LIST_RADIUS;
    }
}

#[track_caller]
pub(super) fn floating_preview<M: 'static>(
    surface_pos: (f32, f32),
    width: f32,
    height: f32,
    content: View<M>,
    stacked: bool,
    live: &Rc<LiveLifted>,
) -> View<M> {
    let (x, y) = live.local_for(surface_pos);
    let card: View<M> = View::from(crate::overlay![content])
        .min_size(width, height)
        .max_width(width)
        .radius(LIST_RADIUS)
        .clip()
        .styled(|look, style| {
            let fill = match style.scheme {
                Scheme::Light => style.list.background,
                Scheme::Dark => style.overlay.background,
            };
            look.fill = Some(fill.into());
            look.border = Some((1.0, style.card.rim.into()));
            if style.shadows_enabled {
                look.box_shadow = Some(cast(style.shadows.card));
            }
        })
        .scale(LIFT_SCALE)
        .animate(Spring::SWIFT);
    let stack: View<M> = if stacked {
        stacked_preview(card, width, height)
    } else {
        card
    };
    let lifted: View<M> = View::from(crate::overlay![stack])
        .inert()
        .align(Align::Start, Align::Start)
        .position(x, y)
        .key("reorder-lifted");
    let live = Rc::clone(live);
    View::from(crate::overlay![lifted])
        .inert()
        .expand()
        .on_placed_run(move |place| {
            live.set_overlay_origin((place.x, place.y));
        })
        .key("reorder-lifted-layer")
}

#[track_caller]
fn stacked_preview<M: 'static>(card: View<M>, width: f32, height: f32) -> View<M> {
    let peek_width = (width - 12.0).max(0.0);
    let peek: View<M> = empty()
        .min_size(peek_width, height)
        .max_width(peek_width)
        .radius(LIST_RADIUS)
        .styled(|look, style| {
            let fill = match style.scheme {
                Scheme::Light => style.list.background,
                Scheme::Dark => style.overlay.background,
            };
            look.fill = Some(fill.into());
            look.border = Some((1.0, style.card.rim.into()));
        })
        .opacity(0.7)
        .margin(Insets {
            top: 5.0,
            left: 6.0,
            ..Insets::default()
        })
        .align(Align::Start, Align::Start);
    crate::overlay![peek, card].into()
}
