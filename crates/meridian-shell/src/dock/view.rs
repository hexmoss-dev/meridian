//! How the dock is drawn: its plate along the edge of its surface with the
//! icons on it, each where the layout puts it, grown near the pointer,
//! leaping while its app starts; and where the compositor is told the
//! icons of windows are. All of it is worked out as along the bottom edge
//! and turned a quarter onto a side.

use meridian_toolkit::meridian::LayerEvents;
use meridian_toolkit::{
    Align, DragData, Paint, Side, Spring, View, Widget, WidgetInput, WidgetLayout, WidgetLook,
    WidgetMotion,
    canvas::Filter,
    empty, overlay, paint,
    style::{Style, Tier},
    surface::{Anchor, KeyboardInteractivity, Layer, LayerOptions, Surface, WidgetMaterial, layer},
};

use super::{
    BOUNCE, Message, ROW_ABOVE, Row,
    hiding::Visibility,
    items::{self, Item, Kind},
    layout::{self, Laid, PLATE_PADDING, Slot},
    programs, shuffle,
};
use crate::{
    edge::{self, ATTACHED_RADIUS, Edge, Look},
    room,
    wayland::Rect,
};

pub(crate) fn plate_radius(icon_height: f32) -> f32 {
    (((icon_height + 2.0 * PLATE_PADDING) * 0.30).clamp(12.0, 28.0) * 2.0).round() * 0.5
}
const POPOVER_GAP: f32 = 8.0;
/// Short critically damped spring used for dock hover magnification (enter,
/// continuous sweep, and exit) so cursor tracking stays fluid at 60-120 Hz
/// without preset bounce or spring-handoff plate detachment.
pub(super) const MAGNIFY_TRACK: Spring = Spring::new(0.06);
const PRESSED: Filter = Filter {
    blur: 0.0,
    brightness: 0.7,
    saturation: 1.0,
};

pub(super) fn moving_spring(zooming: bool, tracking_magnify: bool) -> Spring {
    if zooming || tracking_magnify {
        MAGNIFY_TRACK
    } else {
        Spring::SWIFT
    }
}

fn plate_bounds(pieces: &[layout::Piece], laid: &Laid, length: f32, subpixel: bool) -> (f32, f32) {
    let least = laid.rest_width.ceil() + 2.0 * PLATE_PADDING;
    let (left, right) = if let (Some(first), Some(last), Some(piece)) = (
        laid.slots.first(),
        laid.slots.last(),
        pieces.last().copied(),
    ) {
        let raw_left = first.x - first.gap;
        let raw_right = last.x + piece.width * last.scale + last.after + laid.trailing_gap;
        if subpixel {
            (raw_left - PLATE_PADDING, raw_right + PLATE_PADDING)
        } else {
            (
                raw_left.floor() - PLATE_PADDING,
                raw_right.ceil() + PLATE_PADDING,
            )
        }
    } else {
        let left = ((length - laid.rest_width) / 2.0).floor() - PLATE_PADDING;
        (left, left + laid.rest_width.floor() + 2.0 * PLATE_PADDING)
    };
    if right - left < least {
        let left = if subpixel {
            (length - least) / 2.0
        } else {
            ((length - least) / 2.0).floor()
        };
        (left, left + least)
    } else {
        (left, right)
    }
}

impl Row {
    pub(super) fn magnifies(&self) -> bool {
        self.image_size() > self.icon_size()
    }

    fn tracking_magnify(&self) -> bool {
        self.zoom && self.magnifies() && self.menu.is_none()
    }

    fn moving(&self) -> Spring {
        moving_spring(self.zooming.is_some(), self.tracking_magnify())
    }

    pub(super) fn resting_plate_ends(&self, laid: &Laid) -> (f32, f32) {
        if self.whole_edge() {
            return self.whole_ends();
        }
        let pieces = self.pieces_with(true);
        plate_bounds(&pieces, laid, self.length(), false)
    }

    fn plate_ends_of(&self, pieces: &[layout::Piece], laid: &Laid) -> (f32, f32) {
        if self.whole_edge() {
            return self.whole_ends();
        }
        plate_bounds(pieces, laid, self.length(), self.tracking_magnify())
    }

    pub(super) fn surface_view(&self, style: &Style) -> Surface<Message> {
        let pieces = self.pieces();
        let laid = self.laid_with(&pieces);
        let height = self.height(&laid);
        let size = height.ceil() as u32;
        let exclusive_zone = if self.visibility == Visibility::Always {
            (height - laid.headroom) as i32 - room::given_to_tiles(ROW_ABOVE as i32)
        } else {
            0
        };
        // Along all of its edge, so that it keeps its size as icons come
        // and go; the plate is laid out in its middle.
        let (anchor, size) = match self.edge() {
            Edge::Left => (Anchor::Left | Anchor::Top | Anchor::Bottom, (size, 0)),
            Edge::Right => (Anchor::Right | Anchor::Top | Anchor::Bottom, (size, 0)),
            Edge::Top | Edge::Bottom => (Anchor::Bottom | Anchor::Left | Anchor::Right, (0, size)),
        };
        let options = LayerOptions::new()
            // Over the apps' card, on the layer the card is on, and over it.
            .layer(if self.over_apps {
                Layer::Overlay
            } else {
                Layer::Top
            })
            .anchor(anchor)
            .size(size.0, size.1)
            .exclusive_zone(exclusive_zone)
            // Taking the keyboard would take the focus from the window
            // whose icon is clicked, so the click could not tell that it
            // had it.
            .keyboard(KeyboardInteractivity::None)
            .namespace("dock")
            .passive(true);
        let dock = layer("dock", options, self.root(style, &pieces, &laid, height))
            .on_made(Message::Made)
            .on_output(Message::OnOutput)
            .on_shown(Message::Shown)
            .on_covered(Message::Covered);
        if self.look().plateless() {
            dock.on_behind(Message::Behind)
        } else {
            dock
        }
    }

    pub(super) fn on_surface(&self, height: f32) -> OnSurface {
        OnSurface {
            edge: self.edge(),
            deep: height,
        }
    }

    fn root(
        &self,
        style: &Style,
        pieces: &[layout::Piece],
        laid: &Laid,
        height: f32,
    ) -> View<Message> {
        let look = self.look();
        let on = self.on_surface(height);
        let bottom = height - self.row_below() - PLATE_PADDING;
        let top = bottom - laid.rest_height;
        let moving = self.moving();
        let mut layers: Vec<View<Message>> = self
            .plates(style, look, pieces, laid, (top - PLATE_PADDING, on))
            .into_iter()
            .map(|plate| plate.animate(moving))
            .collect();
        for (item, slot) in self.row.iter().zip(&laid.slots) {
            // Islands are parted where lines would be.
            if look == Look::Floating && item.kind == Kind::Line {
                continue;
            }
            layers.push(self.item_view(item, slot, (top, bottom, on), moving, style.motion_style));
        }
        if let Some(pill_anchor) = self.name_pill_anchor(pieces, bottom, on, style.motion_style) {
            layers.push(pill_anchor);
        }
        let (dx, dy) = on.shift((0.0, self.sunk));
        let content: View<Message> = overlay(layers).expand().offset(dx, dy).into();
        let content = wrap_dock_content(
            content,
            look,
            self.shade.shade(style.scheme),
            self.following,
        );
        let (x, y, width, area_height) = self.input_area_of(pieces, laid, height);
        let area = on
            .place(empty(), (x, y), (width, area_height))
            .input_region();
        let length = self.length();
        let apps = self.has_applet("apps");
        let surface = overlay![area, content].expand().on_sized(Message::Sized);
        let surface = if self.magnifies() {
            surface.on_pointer(move |at| Message::Pointer(at.map(|at| on.along(at).min(length))))
        } else {
            surface.on_hover(|inside| Message::Pointer(inside.then_some(0.0)))
        };
        surface
            .on_scroll(Message::Wheel)
            .on_scroll_end(Message::WheelEnd)
            .on_drop(move |carry| shuffle::carried(apps, &carry))
            .into()
    }

    fn plates(
        &self,
        style: &Style,
        look: Look,
        pieces: &[layout::Piece],
        laid: &Laid,
        (top, on): (f32, OnSurface),
    ) -> Vec<View<Message>> {
        // A bar reaches the edge, under the room kept below what is on it.
        let bar = matches!(look, Look::Scheme | Look::Solid(_));
        let deep =
            laid.rest_height + 2.0 * PLATE_PADDING + if bar { self.row_below() } else { 0.0 };
        let placed = |plate: View<Message>, left: f32, right: f32| {
            on.place(plate, (left, top), (right - left, deep))
        };
        let (left, right) = self.plate_ends_of(pieces, laid);
        let radius = plate_radius(laid.rest_height);
        let plate = match look {
            Look::Transparent | Look::AppColor => return Vec::new(),
            Look::Scheme => edge::across(style, on.edge, empty()),
            Look::Solid(color) => edge::solid(empty(), color),
            Look::FloatingBar => empty().radius(radius).part(Tier::Bar),
            Look::Attached => {
                // Along the whole edge, it flares only as far as the room
                // left beside it.
                let flare = if self.whole_edge() {
                    left.min(ATTACHED_RADIUS)
                } else {
                    ATTACHED_RADIUS
                };
                let plate =
                    edge::attached_animated(style, on.edge, flare, deep, empty(), self.moving());
                return vec![placed(plate, left - flare, right + flare).key("plate")];
            }
            Look::Floating => {
                return self
                    .island_ends_of(pieces, laid)
                    .into_iter()
                    .enumerate()
                    .map(|(at, (left, right))| {
                        let island = empty().radius(radius).part(Tier::Bar);
                        placed(island, left, right).key(("plate", at))
                    })
                    .collect();
            }
        };
        vec![placed(plate, left, right).key("plate")]
    }

    fn island_ends_of(&self, pieces: &[layout::Piece], laid: &Laid) -> Vec<(f32, f32)> {
        let subpixel = self.tracking_magnify();
        let mut ends = Vec::new();
        let mut run: Option<(f32, f32)> = None;
        let mut lane = None;
        for ((item, slot), piece) in self.row.iter().zip(&laid.slots).zip(pieces) {
            if lane.replace(item.lane) != Some(item.lane) {
                ends.extend(run.take());
            }
            if matches!(item.kind, Kind::Line | Kind::Space) {
                ends.extend(run.take());
                continue;
            }
            let raw_left = slot.x - slot.gap;
            let raw_right = slot.x + piece.width * slot.scale + slot.after;
            let (left, right) = if subpixel {
                (raw_left - PLATE_PADDING, raw_right + PLATE_PADDING)
            } else {
                (
                    raw_left.floor() - PLATE_PADDING,
                    raw_right.ceil() + PLATE_PADDING,
                )
            };
            run = Some(run.map_or((left, right), |(left, _)| (left, right)));
        }
        if let Some((left, right)) = run {
            let trailing = if subpixel {
                laid.trailing_gap
            } else {
                laid.trailing_gap.ceil()
            };
            ends.push((left, right + trailing));
        }
        if ends.is_empty() {
            ends.push(self.plate_ends_of(pieces, laid));
        }
        ends
    }

    /// Where the dock takes the pointer: as wide as the plate gets while
    /// icons grow under it, otherwise the plate down to the bottom edge, of
    /// which a hidden dock leaves the bottom row of the display for the
    /// pointer to find, except while yielding to an overlapping popup.
    fn input_area_of(
        &self,
        pieces: &[layout::Piece],
        laid: &Laid,
        height: f32,
    ) -> (f32, f32, f32, f32) {
        let width = self.length();
        let active = self.pointer_inside || self.dragging();
        let active_span = if self.whole_edge() {
            let (left, right) = self.plate_ends_of(pieces, laid);
            (left, right - left)
        } else {
            let span = layout::wanted_width_of(laid, &self.sizing()).min(width);
            ((width - span) / 2.0, span)
        };
        let resting_ends = self.plate_ends_of(pieces, laid);
        let plate_top = height - self.row_below() - laid.rest_height - 2.0 * PLATE_PADDING;
        compute_input_area(
            self.under_popup,
            active,
            active_span,
            resting_ends,
            height,
            plate_top,
            self.sunk,
        )
    }

    fn item_view(
        &self,
        item: &Item,
        slot: &Slot,
        (top, bottom, on): (f32, f32, OnSurface),
        moving: Spring,
        motion_style: meridian_motion::MotionStyle,
    ) -> View<Message> {
        // Taken up by a drag, its place is left empty.
        let carried = self
            .taken
            .as_ref()
            .is_some_and(|taken| taken.key == item.key);
        let opacity = if item.coming || item.leaving || carried {
            0.0
        } else {
            1.0
        };
        if item.kind == Kind::Space {
            return empty().key(&item.key);
        }
        if item.kind == Kind::Line {
            return self.line_view(item, slot, (top, bottom, on), opacity, moving);
        }
        let (image, factor) = (self.image_size(), self.factor());
        let (width, height) = item.size(image, factor);
        let scale = slot.scale;
        let y = bottom - height * scale;
        let (key, secondary, middle, hovered) = (
            item.key.clone(),
            item.key.clone(),
            item.key.clone(),
            item.key.clone(),
        );
        // The name and the menu are on popups of their own, the one fading
        // as the other comes.
        let content = if item.kind == Kind::Applet {
            item.framed(factor, on.edge, self.applet_shown(item, image))
        } else {
            item.content((image, factor), on.edge)
        };
        let (shown_width, shown_height) = on.turned((width, height));
        let face = overlay![content].min_size(shown_width, shown_height);
        let (side, (gap_x, gap_y)) = on.popover_side();
        let anchor = crate::motion::SurfaceAnchor::from_side(side);
        let mut inner: View<Message> = overlay![face]
            .scale(scale)
            .opacity(opacity)
            .pressed_filter(PRESSED)
            .focusable(false)
            .on_press(Message::Pressed(key))
            .on_touch_long_press(Message::Secondary(secondary.clone()))
            .on_secondary_press(move |_, _| Message::Secondary(secondary.clone()))
            .on_middle_press(Message::Middle(middle))
            .on_hover(move |on| Message::Hovered(hovered.clone(), on))
            .into();
        inner = item.named_for_readers(inner);
        if item.kind == Kind::Program {
            inner = inner.on_wheel(programs::wheeled(item.key.clone()));
        }
        if matches!(item.kind, Kind::App | Kind::Minimized) {
            let key = item.key.clone();
            // Not the dock's own icons, nor the app grid's, being moved.
            inner = inner.spring_loaded(move |carried| {
                (!matches!(carried, DragData::Text(Some(_)))).then(|| Message::Rested(key.clone()))
            });
        }
        if self.drop_target.as_ref() == Some(&item.key) {
            inner = inner
                .radius(meridian_toolkit::style::control_radius(
                    shown_width.min(shown_height),
                ))
                .background(paint::GLASS_CONTROL_PRESSED);
        }
        // Dropped, it snaps straight to its resting size without fading and
        // growing back out of its place.
        if let Some(landing) = self
            .landing
            .as_ref()
            .filter(|landing| landing.key == item.key)
        {
            inner = inner.enter_scaled(1.0, landing.count);
        }
        inner = self.carrying(item, scale, inner.animate(moving));
        if let Some(menu) = self.menu_of(item, motion_style) {
            let menu = crate::motion::apply_card_pose(menu, motion_style, anchor, Spring::SWIFT);
            inner = inner
                .popover(side, menu)
                .popover_offset(gap_x, gap_y)
                .on_popover_dismissed(Message::MenuClosed);
        }
        let bounce = item.launched.map(|launched| {
            (
                on.shift((0.0, -self.bounce_height())),
                launched.leaps.unwrap_or(0),
            )
        });
        let wrapped = wrap_bounce(inner, bounce);
        let outer = on.place_scaled(wrapped, (slot.x, y), (width, height), scale);
        self.arriving(item, on, outer)
            .animate(moving)
            .key(&item.key)
    }

    fn name_pill_anchor(
        &self,
        pieces: &[layout::Piece],
        bottom: f32,
        on: OnSurface,
        motion_style: meridian_motion::MotionStyle,
    ) -> Option<View<Message>> {
        if self.dragging() || self.menu.is_some() {
            return None;
        }
        let hovered_key = self.hovered.as_deref()?;
        let (index, item) = self
            .row
            .iter()
            .enumerate()
            .find(|(_, item)| item.key == hovered_key)?;
        if item.name.is_empty() || matches!(item.kind, Kind::Space | Kind::Line) {
            return None;
        }
        let resting = layout::lay_out(
            pieces,
            &layout::Sizing {
                pointer: None,
                ..self.sizing()
            },
            self.span(),
        );
        let rest_slot = resting.slots.get(index)?;
        let (width, height) = item.size(self.image_size(), self.factor());
        let peak_scale = if self.magnifies() {
            self.grown
        } else {
            rest_slot.scale
        };
        let rest_w = (width * rest_slot.scale).round();
        let anchor_h = (height * peak_scale).round();
        let (side, (gap_x, gap_y)) = on.popover_side();
        let anchor = crate::motion::SurfaceAnchor::from_side(side);
        let pill = crate::motion::apply_pill_pose(
            items::name_pill(&item.name),
            motion_style,
            anchor,
            Spring::QUICK,
        );
        Some(
            on.place(
                empty(),
                (rest_slot.x.round(), (bottom - anchor_h).round()),
                (rest_w, anchor_h),
            )
            .popover(side, pill)
            .popover_offset(gap_x, gap_y)
            .passive_popover()
            .key(("dock-name-pill", &item.key)),
        )
    }

    fn line_view(
        &self,
        item: &Item,
        slot: &Slot,
        (top, bottom, on): (f32, f32, OnSurface),
        opacity: f32,
        moving: Spring,
    ) -> View<Message> {
        let along = item.size(0.0, 1.0).0;
        let line = items::line(bottom - top, on.edge).opacity(opacity);
        let line_x = if self.tracking_magnify() {
            slot.x
        } else {
            slot.x.round()
        };
        on.place(line, (line_x, top), (along, bottom - top))
            .animate(moving)
            .key(&item.key)
    }

    fn arriving(&self, item: &Item, on: OnSurface, outer: View<Message>) -> View<Message> {
        match &self.landing {
            Some(landing) if landing.key == item.key => {
                let (from_x, from_y) = on.shift(landing.from);
                outer.enter_from(from_x, from_y, landing.count)
            }
            _ => outer,
        }
    }

    pub(super) fn send_rectangles(&mut self, pieces: &[layout::Piece], laid: &Laid, bottom: f32) {
        let Some(surface) = self.surface.clone() else {
            return;
        };
        let (image, factor) = (self.image_size(), self.factor());
        let on = self.on_surface(self.height(laid));
        let rect = |at: (f32, f32), size: (f32, f32)| {
            let ((x, y), (width, height)) = on.box_of(at, size);
            rect(x, y, width, height)
        };
        let place = |item: &Item, slot: &Slot| {
            let (_, height) = item.size(image, factor);
            let (x, y, width, shown) = item.window_place(image, factor);
            let top = bottom - height * slot.scale + self.sunk;
            rect(
                (slot.x + x * slot.scale, top + y * slot.scale),
                (width * slot.scale, shown * slot.scale),
            )
        };
        let own_places: Vec<u32> = self
            .row
            .iter()
            .filter(|item| item.kind == Kind::Minimized && !item.leaving)
            .filter_map(|item| item.windows.first().copied())
            .collect();
        let mut wanted: Vec<(u32, Rect)> = Vec::new();
        for (item, slot) in self.row.iter().zip(&laid.slots) {
            if !matches!(item.kind, Kind::App | Kind::Minimized) || item.leaving {
                continue;
            }
            let rect = place(item, slot);
            for id in &item.windows {
                // A minimized window goes to its own place, not to its
                // app's.
                if item.kind == Kind::App && own_places.contains(id) {
                    continue;
                }
                wanted.push((*id, rect));
            }
        }
        // Without the apps, the others go where a picture of them would, or
        // toward the middle of the dock.
        if !self.has_applet("apps") {
            let last_picture = self
                .row
                .iter()
                .zip(&laid.slots)
                .rfind(|(item, _)| item.kind == Kind::Minimized && !item.leaving)
                .map(|(item, slot)| place(item, slot));
            let rect = last_picture.unwrap_or_else(|| {
                let (left, right) = self.plate_ends_of(pieces, laid);
                let middle = bottom - laid.rest_height / 2.0 + self.sunk;
                rect(
                    (
                        f32::midpoint(left, right) - image / 2.0,
                        middle - image / 2.0,
                    ),
                    (image, image),
                )
            });
            for window in self.shell.wayland.windows() {
                if !wanted.iter().any(|(id, _)| *id == window.id) {
                    wanted.push((window.id, rect));
                }
            }
        }
        for &(id, rect) in &wanted {
            if self.sent.get(&id) != Some(&rect) {
                self.shell.wayland.set_rectangle(id, &surface, rect);
                self.sent.insert(id, rect);
            }
        }
        // Those it does not show go nowhere of its own.
        let wayland = &self.shell.wayland;
        self.sent.retain(|&id, _| {
            let kept = wanted.iter().any(|(shown, _)| *shown == id);
            if !kept {
                wayland.set_rectangle(id, &surface, Rect::default());
            }
            kept
        });
    }
}

const ON_BAR: Paint = Paint::styled(|style| {
    Paint::Color(if style.glass {
        style.glass(Tier::Bar).foreground
    } else {
        style.dialog.foreground
    })
});

fn wrap_dock_content<M: 'static>(
    content: View<M>,
    look: Look,
    shade: edge::Shade,
    following: bool,
) -> View<M> {
    let content = if following {
        content
    } else {
        content.animate(Spring::SWIFT)
    };
    match foreground(look) {
        Some(color) => content.foreground(color),
        None if look.plateless() => edge::plateless(content, shade),
        None => content,
    }
}

fn wrap_bounce<M: 'static>(inner: View<M>, bounce: Option<((f32, f32), u32)>) -> View<M> {
    let mut carrier = overlay![inner];
    if let Some((by, leaps)) = bounce {
        carrier = carrier.bounce_toward(by, BOUNCE.as_secs_f32(), leaps);
    }
    overlay![carrier].into()
}

fn foreground(look: Look) -> Option<Paint> {
    match look {
        Look::Solid(color) => Some(Paint::Color(edge::text_on(color))),
        Look::Scheme | Look::Attached | Look::FloatingBar | Look::Floating => Some(ON_BAR),
        Look::Transparent | Look::AppColor => None,
    }
}

fn compute_input_area(
    under_popup: bool,
    active: bool,
    active_span: (f32, f32),
    resting_ends: (f32, f32),
    height: f32,
    plate_top: f32,
    sunk: f32,
) -> (f32, f32, f32, f32) {
    if under_popup {
        return (0.0, 0.0, 0.0, 0.0);
    }
    if active {
        return (active_span.0, 0.0, active_span.1, height);
    }
    let (left, right) = resting_ends;
    let top = (plate_top + sunk)
        .floor()
        .clamp(0.0, (height - 1.0).max(0.0));
    (left, top, right - left, height - top)
}

#[derive(Debug, Clone, Copy)]
pub(super) struct OnSurface {
    pub edge: Edge,
    pub deep: f32,
}

impl OnSurface {
    fn side(self) -> bool {
        matches!(self.edge, Edge::Left | Edge::Right)
    }

    pub(super) fn box_of(
        self,
        (x, y): (f32, f32),
        (width, height): (f32, f32),
    ) -> ((f32, f32), (f32, f32)) {
        match self.edge {
            Edge::Left => ((self.deep - y - height, x), (height, width)),
            Edge::Right => ((y, x), (height, width)),
            Edge::Top | Edge::Bottom => ((x, y), (width, height)),
        }
    }

    fn turned(self, (width, height): (f32, f32)) -> (f32, f32) {
        if self.side() {
            (height, width)
        } else {
            (width, height)
        }
    }

    fn shift(self, (along, toward): (f32, f32)) -> (f32, f32) {
        match self.edge {
            Edge::Left => (-toward, along),
            Edge::Right => (toward, along),
            Edge::Top | Edge::Bottom => (along, toward),
        }
    }

    fn popover_side(self) -> (Side, (f32, f32)) {
        match self.edge {
            Edge::Left => (Side::Right, (POPOVER_GAP, 0.0)),
            Edge::Right => (Side::Left, (-POPOVER_GAP, 0.0)),
            Edge::Top | Edge::Bottom => (Side::Top, (0.0, -POPOVER_GAP)),
        }
    }

    fn place_scaled<M>(
        self,
        view: View<M>,
        at: (f32, f32),
        size: (f32, f32),
        scale: f32,
    ) -> View<M> {
        let ((x, y), _) = self.box_of(at, (size.0 * scale, size.1 * scale));
        let (width, height) = self.turned(size);
        view.align(Align::Start, Align::Start).offset(
            x - width * (1.0 - scale) / 2.0,
            y - height * (1.0 - scale) / 2.0,
        )
    }

    fn along(self, (x, y): (f32, f32)) -> f32 {
        if self.side() { y } else { x }
    }

    pub(super) fn place<M>(self, view: View<M>, at: (f32, f32), size: (f32, f32)) -> View<M> {
        let ((x, y), (width, height)) = self.box_of(at, size);
        view.min_size(width, height)
            .align(Align::Start, Align::Start)
            .offset(x, y)
    }
}

fn rect(x: f32, y: f32, width: f32, height: f32) -> Rect {
    Rect {
        x: x.round() as i32,
        y: y.round() as i32,
        width: width.round() as i32,
        height: height.round() as i32,
    }
}

#[cfg(test)]
mod tests;
