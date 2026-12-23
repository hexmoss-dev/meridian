use std::{cell::Cell, rc::Rc};

use meridian_style::Style;
use meridian_text::Typesetter;
use wayland_client::protocol::wl_surface::WlSurface;

use super::{Drawn, On, describe::whole};
use crate::{
    carry::Lifted,
    display::Display,
    input::Lift,
    surface::{IconSurface, Showing},
    tree::{Node, Place},
    view::{Axis, DragPreview, Key, MakesIcon},
};

pub(super) struct Carrying<M> {
    pub(super) lifted: Lifted,
    pub(super) ended: Option<M>,
    pub(super) refused: Option<M>,
    pub(super) detach: Option<M>,
    pub(super) detached: bool,
    pub(super) carried_window: Option<Key>,
    pub(super) turned_down: Rc<Cell<bool>>,
    pub(super) icon: MakesIcon<M>,
    pub(super) lifting: DragPreview,
    pub(super) root: Node<M>,
    pub(super) gone: Vec<Node<M>>,
    /// What it measured as it was last laid out.
    pub(super) size: (u32, u32),
    /// Current drag hotspot in logical pixels from the surface's top-left corner.
    pub(super) hotspot: (i32, i32),
    pub(super) drawn_once: bool,
    pub(super) snap_next_draw: bool,
    // Before the surface, as the popups of the others.
    pub(super) drawn: Drawn,
    pub(super) surface: IconSurface,
}

fn measure_icon<M>(root: &mut Node<M>, typesetter: &mut Typesetter) -> (u32, u32) {
    let width = whole(root.measure(Axis::Across, None, typesetter).1);
    let height = whole(root.measure(Axis::Down, Some(width as f32), typesetter).1);
    (width, height)
}

pub(super) const TOUCH_DRAG_CLEARANCE: f32 = 24.0;

pub(super) fn drag_hotspot(
    (width, height): (u32, u32),
    explicit: Option<meridian_canvas::Point>,
    by_touch: bool,
) -> (i32, i32) {
    let half = |side: u32| (side / 2) as f32;
    let held = explicit.map_or_else(
        || {
            let y = if by_touch {
                height as f32 + TOUCH_DRAG_CLEARANCE
            } else {
                half(height)
            };
            (half(width), y)
        },
        |held| (held.x, held.y),
    );
    (held.0.round() as i32, held.1.round() as i32)
}

impl<M: 'static> Carrying<M> {
    /// Drags `lift` off `origin`, its icon held by its middle unless it
    /// says otherwise: what to tell at once when the drag cannot begin.
    pub(super) fn lift(
        display: &Display,
        mut lift: Lift<M>,
        origin: &WlSurface,
        typesetter: &mut Typesetter,
        reduced_motion: bool,
    ) -> Result<Self, Option<M>> {
        let surface = IconSurface::new(display);
        let Some(lifted) = display.lift(
            lift.by,
            lift.carried,
            lift.thrown_away,
            lift.detach.is_some(),
            origin,
            surface.wl_surface(),
        ) else {
            return Err(lift.ended);
        };
        lift.lifting.settled = reduced_motion;
        let mut root = Node::new((lift.icon)(&lift.lifting));
        let size = measure_icon(&mut root, typesetter);
        let hotspot = drag_hotspot(size, root.look.held, lift.lifting.by_touch);
        surface.hold_by(hotspot);
        Ok(Self {
            lifted,
            ended: lift.ended,
            refused: lift.refused,
            detach: lift.detach,
            detached: false,
            carried_window: None,
            turned_down: lift.turned_down,
            icon: lift.icon,
            lifting: lift.lifting,
            root,
            gone: Vec::new(),
            size,
            hotspot,
            drawn_once: false,
            snap_next_draw: false,
            drawn: Drawn::default(),
            surface,
        })
    }

    pub(super) fn follow(&mut self, typesetter: &mut Typesetter) {
        let settled_cookies = self.surface.take_settled();
        if !settled_cookies.is_empty() {
            self.drawn.settle_arrivals(&settled_cookies);
            for &cookie in &settled_cookies {
                self.root.settle_departing(cookie, &mut self.gone);
            }
        }
        let taken = self.lifted.taken();
        let action = self.lifted.action();
        let settled =
            self.lifting.settled || (self.drawn_once && !self.drawn.has_pending_arrivals());
        if taken == self.lifting.taken
            && action == self.lifting.action
            && settled == self.lifting.settled
        {
            return;
        }
        self.lifting.taken = taken;
        self.lifting.action = action;
        self.lifting.settled = settled;
        self.root.update((self.icon)(&self.lifting), &mut self.gone);
        let new_size = measure_icon(&mut self.root, typesetter);
        let new_hotspot = drag_hotspot(new_size, self.root.look.held, self.lifting.by_touch);
        if new_hotspot != self.hotspot {
            self.hotspot = new_hotspot;
            self.surface.hold_by(new_hotspot);
            self.snap_next_draw = true;
        }
        self.size = new_size;
    }

    fn draw_once(&mut self, display: &Display, typesetter: &mut Typesetter, style: &Style) {
        let (width, height) = self.size;
        let on = On {
            surface: &self.surface,
            parent: None,
            size: self.size,
            content: Place {
                x: 0.0,
                y: 0.0,
                width: width as f32,
                height: height as f32,
            },
            solid: None,
            shows: self.carried_window.is_none(),
            track_arrivals: !self.lifting.settled,
            snap_layout: std::mem::take(&mut self.snap_next_draw),
            snap_on_resize: true,
            snap_glass_ink: false,
        };
        self.drawn.draw(
            on,
            &mut self.root,
            &mut self.gone,
            None,
            display,
            typesetter,
            style,
        );
        self.drawn_once = true;
    }

    pub(super) fn draw(&mut self, display: &Display, typesetter: &mut Typesetter, style: &Style) {
        self.draw_once(display, typesetter, style);
        // `meridian_canvas_v1` omits `settled` for animations replaced, snapped,
        // or destroyed before finishing. If this draw cleared the last pending
        // arrival (or started none), shrink the icon surface immediately.
        if !self.lifting.settled && !self.drawn.has_pending_arrivals() {
            self.follow(typesetter);
            if self.lifting.settled {
                self.draw_once(display, typesetter, style);
            }
        }
    }
}
