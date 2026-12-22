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
/// Short critically damped spring used while actively gliding the pointer over
/// magnified icons so slow and fast cursor motion stays fluid at 60-120 Hz
/// without snapping when enter-zoom settles.
const MAGNIFY_TRACK: Spring = Spring::new(0.06);
const PRESSED: Filter = Filter {
    blur: 0.0,
    brightness: 0.7,
    saturation: 1.0,
};

fn moving_spring(zooming: bool, tracking_magnify: bool) -> Spring {
    if zooming {
        Spring::QUICK
    } else if tracking_magnify {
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
            layers.push(self.item_view(style, item, slot, (top, bottom, on), moving));
        }
        let (dx, dy) = on.shift((0.0, self.sunk));
        let content: View<Message> = overlay(layers).expand().offset(dx, dy).into();
        let content = wrap_dock_content(content, look, self.shade, self.following);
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
            .on_wheel(Message::Wheel)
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
        style: &Style,
        item: &Item,
        slot: &Slot,
        (top, bottom, on): (f32, f32, OnSurface),
        moving: Spring,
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
        let mut face = overlay![content].min_size(shown_width, shown_height);
        let (side, (gap_x, gap_y)) = on.popover_side();
        if self.hovered.as_ref() == Some(&item.key) && !item.name.is_empty() && !self.dragging() {
            face = face
                .popover(side, items::name_pill(&item.name))
                .popover_offset(gap_x, gap_y)
                .passive_popover();
        }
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
        if let Some(menu) = self.menu_of(style, item) {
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
        Look::Scheme | Look::Attached => Some(ON_BAR),
        Look::FloatingBar | Look::Floating | Look::Transparent | Look::AppColor => None,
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
mod tests {
    use meridian_applets::Lane;

    use super::*;
    use crate::dock::layout::{Piece, Sizing, Span, lay_out};

    #[test]
    fn moving_spring_tracks_magnification_smoothly_without_snapping() {
        let entering = moving_spring(true, true);
        let tracking = moving_spring(false, true);
        assert_eq!(entering, Spring::QUICK);
        assert_eq!(tracking, MAGNIFY_TRACK);
        assert!(tracking.response < entering.response);
        assert_eq!(moving_spring(false, false), Spring::SWIFT);
    }

    #[test]
    fn subpixel_plate_bounds_progress_smoothly_without_integer_stepping() {
        let piece = Piece {
            width: 112.0,
            height: 120.0,
            fixed: false,
            room: 1.0,
            gap: 0.0,
            after: 0.0,
            lane: Lane::Center,
        };
        let pieces = [piece, piece, piece, piece];
        let base = Sizing {
            icon: 48.0,
            image: 96.0,
            fit: 1.0,
            grown: 1.0,
            pointer: None,
            bounce: 20.0,
            trailing: 0.0,
        };
        let span = Span {
            start: 0.0,
            end: 800.0,
            whole: false,
        };
        let at_rest = lay_out(&pieces, &base, span);
        let start = at_rest.slots[0].x;
        let end = at_rest.slots[3].x + piece.width * base.rest();

        let mut prev = plate_bounds(
            &pieces,
            &lay_out(
                &pieces,
                &Sizing {
                    pointer: Some(start),
                    ..base
                },
                span,
            ),
            800.0,
            true,
        );
        let mut x = start + 0.25;
        let mut fractional_steps = 0usize;
        while x <= end {
            let laid = lay_out(
                &pieces,
                &Sizing {
                    pointer: Some(x),
                    ..base
                },
                span,
            );
            let next = plate_bounds(&pieces, &laid, 800.0, true);
            let dleft = (next.0 - prev.0).abs();
            let dright = (next.1 - prev.1).abs();
            assert!(
                dleft < 0.75 && dright < 0.75,
                "plate bounds jumped at pointer={x:.2}: ({:.3}, {:.3}) -> ({:.3}, {:.3})",
                prev.0,
                prev.1,
                next.0,
                next.1
            );
            if dleft > 1e-4 && dleft < 0.99 || dright > 1e-4 && dright < 0.99 {
                fractional_steps += 1;
            }
            prev = next;
            x += 0.25;
        }
        assert!(
            fractional_steps > 200,
            "expected smooth sub-pixel plate movement, got {fractional_steps} fractional steps"
        );
    }

    struct ChannelTracker {
        sent: std::collections::HashMap<(&'static str, usize), [f32; 4]>,
        motions: std::collections::HashMap<(&'static str, usize), meridian_toolkit::canvas::Motion>,
    }

    impl ChannelTracker {
        fn new() -> Self {
            Self {
                sent: std::collections::HashMap::new(),
                motions: std::collections::HashMap::new(),
            }
        }

        fn update(
            &mut self,
            key: (&'static str, usize),
            channel: meridian_toolkit::canvas::Channel,
            target: [f32; 4],
            spring: Spring,
            now: std::time::Instant,
        ) {
            if let Some(&was) = self.sent.get(&key) {
                if was.map(f32::to_bits) != target.map(f32::to_bits) {
                    let (val, vel) = self
                        .motions
                        .get(&key)
                        .map_or((was, [0.0; 4]), |m| (m.value(now), m.velocity(now)));
                    let anim = meridian_toolkit::canvas::Animation {
                        node: meridian_toolkit::canvas::NodeId(std::num::NonZeroU32::MIN),
                        channel,
                        target,
                        velocity: None,
                        curve: meridian_toolkit::canvas::Curve::Spring {
                            response: spring.response as f32,
                        },
                        cookie: 0,
                    };
                    self.motions.insert(
                        key,
                        meridian_toolkit::canvas::Motion::new(&anim, val, vel, now, 1.0),
                    );
                    self.sent.insert(key, target);
                }
            } else {
                self.sent.insert(key, target);
            }
        }

        fn sample(&mut self, key: (&'static str, usize), now: std::time::Instant) -> [f32; 4] {
            if let Some(motion) = self.motions.get(&key) {
                let value = motion.value(now);
                if motion.done(now) {
                    self.motions.remove(&key);
                }
                value
            } else {
                self.sent[&key]
            }
        }
    }

    fn two_island_pieces(icon_w: f32, icon_h: f32) -> [Piece; 10] {
        let icon = Piece {
            width: icon_w,
            height: icon_h,
            fixed: false,
            room: 1.0,
            gap: 0.0,
            after: 0.0,
            lane: Lane::Center,
        };
        let line = Piece {
            width: super::super::ISLAND_GAP + 2.0 * PLATE_PADDING,
            height: 0.0,
            fixed: true,
            room: 1.0,
            gap: 0.0,
            after: 0.0,
            lane: Lane::Center,
        };
        [icon, icon, icon, icon, icon, icon, icon, line, icon, icon]
    }

    fn two_island_ends(pieces: &[Piece], laid: &Laid, subpixel: bool) -> [(f32, f32); 2] {
        let mut ends = Vec::new();
        let mut run: Option<(f32, f32)> = None;
        for (slot, piece) in laid.slots.iter().zip(pieces) {
            if piece.fixed {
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
            run = Some(run.map_or((left, right), |(start, _)| (start, right)));
        }
        if let Some(last) = run {
            ends.push(last);
        }
        [ends[0], ends[1]]
    }

    fn push_two_island_targets(
        tracker: &mut ChannelTracker,
        pieces: &[Piece],
        laid: &Laid,
        subpixel: bool,
        spring: Spring,
        now: std::time::Instant,
    ) {
        use meridian_toolkit::canvas::Channel;

        for (island, &(left, right)) in two_island_ends(pieces, laid, subpixel).iter().enumerate() {
            tracker.update(
                ("plate_x", island),
                Channel::Translation,
                [left, 0.0, 0.0, 0.0],
                spring,
                now,
            );
            tracker.update(
                ("plate_w", island),
                Channel::Bounds,
                [0.0, 0.0, right - left, 68.0],
                spring,
                now,
            );
        }
        for (idx, (slot, piece)) in laid.slots.iter().zip(pieces).enumerate() {
            if piece.fixed {
                continue;
            }
            let outer_x = slot.x - piece.width * (1.0 - slot.scale) / 2.0;
            let inner_x = (1.0 - slot.scale) * piece.width / 2.0;
            tracker.update(
                ("icon_outer_x", idx),
                Channel::Translation,
                [outer_x, 0.0, 0.0, 0.0],
                spring,
                now,
            );
            tracker.update(
                ("icon_inner_x", idx),
                Channel::Translation,
                [inner_x, 0.0, 0.0, 0.0],
                spring,
                now,
            );
            tracker.update(
                ("icon_scale", idx),
                Channel::Scale,
                [slot.scale, slot.scale, 0.0, 0.0],
                spring,
                now,
            );
        }
    }

    fn sample_island_errors(
        tracker: &mut ChannelTracker,
        icon_w: f32,
        now: std::time::Instant,
    ) -> ((f64, f64), f64, f64) {
        let p0_l = f64::from(tracker.sample(("plate_x", 0), now)[0]);
        let p0_r = p0_l + f64::from(tracker.sample(("plate_w", 0), now)[2]);
        let p1_l = f64::from(tracker.sample(("plate_x", 1), now)[0]);
        let p1_r = p1_l + f64::from(tracker.sample(("plate_w", 1), now)[2]);
        let mut icon_edges = |idx: usize| {
            let left = f64::from(tracker.sample(("icon_outer_x", idx), now)[0])
                + f64::from(tracker.sample(("icon_inner_x", idx), now)[0]);
            let scale = f64::from(tracker.sample(("icon_scale", idx), now)[0]);
            (left, left + f64::from(icon_w) * scale)
        };
        let (i0_l, _) = icon_edges(0);
        let (_, i6_r) = icon_edges(6);
        let (i8_l, _) = icon_edges(8);
        let (_, i9_r) = icon_edges(9);
        let pad = f64::from(PLATE_PADDING);
        let edge_err = (p0_l - (i0_l - pad))
            .abs()
            .max((p0_r - (i6_r + pad)).abs())
            .max((p1_l - (i8_l - pad)).abs())
            .max((p1_r - (i9_r + pad)).abs());
        let expected_gap = f64::from(super::super::ISLAND_GAP + 2.0 * layout::SPACING);
        let gap_err = ((p1_l - p0_r) - expected_gap).abs();
        ((p0_l, p0_r), edge_err, gap_err)
    }

    #[test]
    fn island_plates_stay_locked_to_icons_across_enter_sweep_and_leave() {
        use std::time::{Duration, Instant};

        let (icon_size, image_size) = (48.0_f32, 84.0_f32);
        let factor = image_size / icon_size;
        let icon_w = image_size + 8.0 * factor;
        let pieces = two_island_pieces(icon_w, image_size + 12.0 * factor);
        let span = Span {
            start: 0.0,
            end: 1646.0,
            whole: false,
        };
        let base = Sizing {
            icon: icon_size,
            image: image_size,
            fit: 1.0,
            grown: 1.0,
            pointer: None,
            bounce: 20.0,
            trailing: 0.0,
        };
        let t0 = Instant::now();
        let settle = meridian_motion::Animated::at(1.0)
            .toward(0.0, Spring::QUICK, t0)
            .ends()
            .saturating_duration_since(t0);
        let dt = Duration::from_micros(8333);

        // Fast enter sweep across 200ms -> pause past settle -> slow glide -> leave -> mid-shrink re-enter.
        let mut sequence: Vec<Option<f32>> = vec![None];
        sequence.extend((0..70).map(|step| Some(560.0 + step as f32 * 8.0)));
        sequence.extend(std::iter::repeat_n(Some(1112.0), 42));
        sequence.extend((1..=60).map(|step| Some(1112.0 - step as f32 * 0.25)));
        sequence.extend(std::iter::repeat_n(None, 10));
        sequence.extend((0..35).map(|step| Some(580.0 + step as f32 * 3.0)));

        let mut tracker = ChannelTracker::new();
        let (mut zoom, mut zoom_until, mut zoom_moved, mut prev_ptr) = (false, None, None, None);
        let (mut max_edge_err, mut max_gap_err, mut max_sweep_accel) = (0.0_f64, 0.0_f64, 0.0_f64);
        let (mut prev_edges, mut prev_velocity) = ((0.0_f64, 0.0_f64), (0.0_f64, 0.0_f64));

        for (frame, &ptr) in sequence.iter().enumerate() {
            let now = t0 + dt * frame as u32;
            if let Some(until) = zoom_until
                && now >= until
            {
                zoom_until = super::super::zoom_remaining(zoom_moved.take(), now, settle)
                    .map(|left| now + left);
            }
            if ptr.is_some() != zoom {
                zoom = ptr.is_some();
                zoom_moved = None;
                zoom_until = Some(now + settle);
            } else if zoom && zoom_until.is_some() && ptr != prev_ptr {
                zoom_moved = Some(now);
            }
            prev_ptr = ptr;

            let spring = moving_spring(zoom_until.is_some(), zoom);
            let laid = lay_out(
                &pieces,
                &Sizing {
                    pointer: ptr.filter(|_| zoom),
                    ..base
                },
                span,
            );
            push_two_island_targets(&mut tracker, &pieces, &laid, zoom, spring, now);
            let (edges, edge_err, gap_err) = sample_island_errors(&mut tracker, icon_w, now);
            max_edge_err = max_edge_err.max(edge_err);
            max_gap_err = max_gap_err.max(gap_err);
            if frame > 2 {
                let velocity = (edges.0 - prev_edges.0, edges.1 - prev_edges.1);
                if (10..70).contains(&frame) {
                    max_sweep_accel = max_sweep_accel.max(
                        (velocity.0 - prev_velocity.0)
                            .abs()
                            .max((velocity.1 - prev_velocity.1).abs()),
                    );
                }
                prev_velocity = velocity;
            } else if frame == 2 {
                prev_velocity = (edges.0 - prev_edges.0, edges.1 - prev_edges.1);
            }
            prev_edges = edges;
        }
        assert!(max_edge_err < 0.05, "plate detached by {max_edge_err:.3}px");
        assert!(
            max_gap_err < 0.05,
            "island gap drifted by {max_gap_err:.3}px"
        );
        assert!(
            max_sweep_accel < 2.5,
            "mid-sweep lurch {max_sweep_accel:.2}px/frame"
        );
    }

    #[test]
    fn launch_bounce_keeps_inner_node_mounted_across_launch_and_landing() {
        use meridian_toolkit::{
            Context, button,
            surface::{Component, Surface, WindowOptions, window},
            testing::Driver,
        };

        struct Probe {
            bounce: Option<((f32, f32), u32)>,
        }

        impl Component for Probe {
            type Message = Option<((f32, f32), u32)>;

            fn update(&mut self, bounce: Self::Message) {
                self.bounce = bounce;
            }

            fn view(&self, _cx: &Context) -> Vec<Surface<Self::Message>> {
                let inner: View<Self::Message> = button("Browser").on_press(self.bounce).into();
                vec![window(
                    "dock",
                    WindowOptions::new(),
                    wrap_bounce(inner, self.bounce),
                )]
            }
        }

        let mut driver = Driver::with_size(200.0, 200.0, |_| Probe { bounce: None });
        driver.focus("Browser");
        assert_eq!(driver.focused().as_deref(), Some("Browser"));

        driver.send(Some(((0.0, -20.0), 0)));
        assert_eq!(
            driver.focused().as_deref(),
            Some("Browser"),
            "starting launch bounce must not remount inner dock icon"
        );

        driver.send(Some(((0.0, -20.0), 1)));
        assert_eq!(driver.focused().as_deref(), Some("Browser"));

        driver.send(None);
        assert_eq!(
            driver.focused().as_deref(),
            Some("Browser"),
            "landing launch bounce must not remount inner dock icon"
        );
    }

    #[test]
    fn plateless_dock_content_keeps_inner_node_mounted_across_sunk_changes() {
        use meridian_toolkit::{
            Context, button,
            surface::{Component, Surface, WindowOptions, window},
            testing::Driver,
        };

        struct Probe {
            look: Look,
            sunk: f32,
        }

        impl Component for Probe {
            type Message = f32;

            fn update(&mut self, sunk: f32) {
                self.sunk = sunk;
            }

            fn view(&self, _cx: &Context) -> Vec<Surface<Self::Message>> {
                let content: View<Self::Message> = overlay![button("DockItem").on_press(self.sunk)]
                    .expand()
                    .offset(0.0, self.sunk)
                    .into();
                vec![window(
                    "dock",
                    WindowOptions::new(),
                    wrap_dock_content(content, self.look, edge::Shade::Dark, false),
                )]
            }
        }

        for look in [Look::Transparent, Look::AppColor] {
            let mut driver = Driver::with_size(300.0, 120.0, |_| Probe { look, sunk: 0.0 });
            driver.focus("DockItem");
            driver.send(64.0);
            assert_eq!(driver.focused().as_deref(), Some("DockItem"));
            driver.send(0.0);
            assert_eq!(driver.focused().as_deref(), Some("DockItem"));
        }
    }

    #[test]
    fn input_area_is_empty_while_under_popup_with_no_edge_reveal_strip() {
        let bits = |(x, y, w, h): (f32, f32, f32, f32)| [x, y, w, h].map(f32::to_bits);
        let height = 92.0;
        let plate_top = 24.0;
        let ends = (500.0, 940.0);
        let span = (480.0, 480.0);

        // Hidden normally keeps a 1 px reveal strip at the screen edge.
        let hidden = compute_input_area(false, false, span, ends, height, plate_top, height);
        assert_eq!(bits(hidden), bits((500.0, 91.0, 440.0, 1.0)));

        // While yielding to an overlapping popup, the dock drops its input region
        // completely (0x0) whether hidden or active.
        let hidden_under_popup =
            compute_input_area(true, false, span, ends, height, plate_top, height);
        assert_eq!(bits(hidden_under_popup), bits((0.0, 0.0, 0.0, 0.0)));
        let active_under_popup = compute_input_area(true, true, span, ends, height, plate_top, 0.0);
        assert_eq!(bits(active_under_popup), bits((0.0, 0.0, 0.0, 0.0)));
    }
}
