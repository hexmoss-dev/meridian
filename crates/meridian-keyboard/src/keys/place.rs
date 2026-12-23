//! Where the plate goes and how large it is: along the bottom of the display
//! the keyboard is on, whole, its keys a block in the middle, split or
//! narrowed to one side, or floating where it was dragged; each as tall as
//! it was last resized to, for landscape and portrait apart. Resized, a
//! frame with handles goes round it: a finger dragging it along the bottom
//! makes the keys taller or shorter, and near a side of the centered ones
//! wider or narrower; floating, near an edge or a corner it makes them
//! larger or smaller there, and further in it moves them.

use meridian_toolkit::{
    Align, Finger, Insets, Phase, Touch, View, WidgetInput, WidgetLayout, WidgetLook, column,
    empty, overlay,
    style::{Style, Tier, alpha},
    surface::{Anchor, KeyboardInteractivity, Layer, LayerOptions, Output, WidgetMaterial},
};

use super::{
    Keys, Message,
    look::CARD_RADIUS,
    toolbar::{TOOLBAR_BELOW, TOOLBAR_HEIGHT, TOOLBAR_WIDTH, handle_left_inset},
};
use crate::kept::{Floating, Mode, Orientation};

/// The namespace Meridian knows the keyboard's surface by.
pub const NAMESPACE: &str = "keyboard";
const PADDING: Insets = Insets {
    top: 4.0,
    right: 6.0,
    bottom: 8.0,
    left: 6.0,
};
/// Floating, the room round the plate for its shadow.
const FLOATING_MARGIN: Insets = Insets {
    top: 12.0,
    right: 12.0,
    bottom: 16.0,
    left: 12.0,
};
pub const FLOATING_COMPACT: i32 = 520;
pub const FLOATING_WIDTH: i32 = 580;
pub const FLOATING_WIDE: i32 = 660;
const FLOATING_ROW: i32 = 48;
const FLOATING_ABOVE: i32 = 64;
const NARROWEST: i32 = 384;
const CENTRED_WIDTH: i32 = 720;
const ROW_LOWEST: i32 = 32;
const ROW_TALLEST: i32 = 72;
const HEIGHT_LEAST: f64 = 0.7;
const HEIGHT_MOST: f64 = 1.5;
/// The one-handed keys: this much of the display's width, at most this.
const ONE_HANDED: f64 = 0.78;
const ONE_HANDED_WIDEST: i32 = 480;
/// How far in from an edge of the frame a finger takes that edge, floating
/// or at the sides of the centered keys.
const EDGE_REACH: f32 = 48.0;
const BUILT_IN: [&str; 3] = ["eDP", "LVDS", "DSI"];

/// Where the keyboard's surface is on the display: from its left and its
/// bottom, and how tall.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Frame {
    left: i32,
    bottom: i32,
    height: i32,
}

#[derive(Debug, Clone, Copy, Default)]
struct Edges {
    left: bool,
    right: bool,
    top: bool,
    bottom: bool,
}

/// What a finger drags: the floating plate's handle, which moves it, or the
/// frame round it while it is resized.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grip {
    Handle,
    Frame,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resize {
    Start,
    Reset,
    Done,
}

/// A handle being dragged: by which finger, which edges, how the plate was
/// as it started, and where on the display the finger started.
pub struct Dragging {
    finger: Finger,
    edges: Option<Edges>,
    floating: (i32, i32, i32, i32),
    height: f64,
    centred: i32,
    from: (f32, f32),
    touched: Option<Frame>,
}

impl Keys {
    pub(super) fn output(&self) -> Option<&Output> {
        self.outputs
            .iter()
            .find(|output| {
                BUILT_IN
                    .iter()
                    .any(|prefix| output.name.starts_with(prefix))
            })
            .or_else(|| self.outputs.first())
    }

    pub(super) fn take_up_kept(&mut self) {
        let Some(orientation) =
            (self.output()).map(|output| Orientation::of(output.width, output.height))
        else {
            return;
        };
        self.orientation = orientation;
        self.height = if self.restricted() {
            1.0
        } else {
            self.kept.height(orientation)
        };
        self.centred = if self.restricted() {
            None
        } else {
            self.kept.centred_width(orientation)
        };
        self.one_handed_side = self.kept.side();
        self.floating = self.kept.floating(orientation);
        let mode = match self.kept.mode(orientation) {
            _ if self.login_screen => Mode::Centred,
            _ if self.pulled => Mode::Floating,
            _ if self.locked => Mode::Centred,
            mode => mode,
        };
        self.apply_mode(mode);
    }

    pub(super) fn set_mode(&mut self, mode: Mode) {
        self.pulled = false;
        if !self.restricted() {
            self.kept.set_mode(self.orientation, mode);
        }
        self.apply_mode(mode);
    }

    fn apply_mode(&mut self, mode: Mode) {
        if self.mode != mode {
            self.let_go_of_presses();
        }
        self.mode = mode;
        self.put_accents_away();
        self.show_page();
        if mode == Mode::Floating {
            self.move_floating(0, 0);
        }
    }

    pub(super) fn swap_sides(&mut self) {
        self.one_handed_side = self.one_handed_side.other();
        if !self.restricted() {
            self.kept.set_side(self.one_handed_side);
        }
    }

    fn row_height(&self, display: &Output) -> i32 {
        if self.mode == Mode::Floating {
            self.floating_now(display).3
        } else {
            (suited_row(display) * self.height).round() as i32
        }
    }

    pub(super) fn floating_now(&self, display: &Output) -> (i32, i32, i32, i32) {
        let floating = self.floating;
        let widest = (display.width - floating_extra_width() - 8).max(NARROWEST);
        let width = floating
            .width
            .unwrap_or(FLOATING_WIDTH)
            .clamp(NARROWEST, widest);
        let row = floating
            .row
            .unwrap_or(FLOATING_ROW)
            .clamp(ROW_LOWEST, ROW_TALLEST);
        let left = floating
            .left
            .unwrap_or((display.width - floating_surface_width(width)) / 2);
        let bottom = floating.bottom.unwrap_or(FLOATING_ABOVE);
        (left, bottom, width, row)
    }

    pub(super) fn centred_now(&self, display: &Output) -> i32 {
        self.centred
            .unwrap_or(CENTRED_WIDTH)
            .clamp(NARROWEST, self.widest_centred(display))
    }

    fn widest_centred(&self, display: &Output) -> i32 {
        let sides = 2 * self.kept.docked_gap() + (PADDING.left + PADDING.right) as i32;
        (display.width - sides).max(NARROWEST)
    }

    pub(super) fn set_floating_width(&mut self, width: i32) {
        self.floating.width = Some(width);
        self.move_floating(0, 0);
        if !self.restricted() {
            self.kept.set_floating(self.orientation, self.floating);
        }
    }

    pub(super) fn floating_width(&self) -> i32 {
        self.floating.width.unwrap_or(FLOATING_WIDTH)
    }

    pub(super) fn apply_placed(&mut self, left: i32, bottom: i32) -> bool {
        if self.resizing || self.dragging.is_some() {
            return false;
        }
        if self.floating.left == Some(left) && self.floating.bottom == Some(bottom) {
            return false;
        }
        let before = self.floating;
        self.floating.left = Some(left);
        self.floating.bottom = Some(bottom);
        self.move_floating(0, 0);
        if !self.restricted() {
            self.kept.set_floating(self.orientation, self.floating);
        }
        self.floating != before
    }

    pub(super) fn restore_floating(&mut self) -> bool {
        if !self.resizing && self.dragging.is_none() {
            let before = self.floating;
            self.floating = self.kept.floating(self.orientation);
            return self.floating != before;
        }
        false
    }

    fn move_floating(&mut self, dx: i32, dy: i32) {
        let Some(display) = self.output().cloned() else {
            return;
        };
        let (left, bottom, width, row) = self.floating_now(&display);
        let (shown_width, shown_height) = self.surface_size(&display);
        let handled = !self.resizing
            && self
                .dragging
                .as_ref()
                .is_some_and(|dragging| dragging.edges.is_none());
        let left = if handled {
            left + dx
        } else {
            (left + dx).clamp(0, (display.width - shown_width).max(0))
        };
        let bottom = (bottom - dy).clamp(0, (display.height - shown_height).max(0));
        self.floating = Floating {
            left: Some(left),
            bottom: Some(bottom),
            width: Some(width),
            row: Some(row),
        };
    }

    fn surface_size(&self, display: &Output) -> (i32, i32) {
        let rows = self.extras.rows() as f32;
        let row = self.row_height(display) as f32;
        let mut height = PADDING.top + TOOLBAR_HEIGHT + TOOLBAR_BELOW + rows * row + PADDING.bottom;
        let width = if self.mode == Mode::Floating {
            height += FLOATING_MARGIN.top + FLOATING_MARGIN.bottom;
            floating_surface_width(self.floating_now(display).2) as f32
        } else {
            height += self.kept.docked_gap() as f32;
            display.width as f32
        };
        (width.ceil() as i32, height.ceil() as i32)
    }

    pub(super) fn frame(&self, display: &Output) -> Frame {
        let (left, bottom) = if self.mode == Mode::Floating {
            let (left, bottom, _, _) = self.floating_now(display);
            (left, bottom)
        } else {
            (0, 0)
        };
        Frame {
            left,
            bottom,
            height: self.surface_size(display).1,
        }
    }

    pub(super) fn layer_options(&self, display: &Output) -> LayerOptions {
        let (anchor, margins) = if self.mode == Mode::Floating {
            let (left, bottom, _, _) = self.floating_now(display);
            (Anchor::Left | Anchor::Bottom, [0, 0, bottom, left])
        } else {
            (Anchor::Left | Anchor::Right | Anchor::Bottom, [0; 4])
        };
        LayerOptions::new()
            .layer(Layer::Overlay)
            .anchor(anchor)
            .exclusive_zone(-1)
            .margins(margins)
            // Its own keys type through the seat.
            .keyboard(KeyboardInteractivity::None)
            .output(display.name.clone())
            .namespace(NAMESPACE)
    }

    pub(super) fn grid_origin_x(&self, display: &Output) -> f32 {
        if self.mode == Mode::OneHanded && self.one_handed_side == crate::kept::Side::Right {
            let content_width =
                (display.width - 2 * self.kept.docked_gap()) as f32 - PADDING.left - PADDING.right;
            (content_width - one_handed_width(display) as f32).max(0.0)
        } else {
            0.0
        }
    }

    pub(super) fn content_width(&self, display: &Output) -> f32 {
        if self.mode == Mode::OneHanded {
            (display.width - 2 * self.kept.docked_gap()) as f32 - PADDING.left - PADDING.right
        } else {
            self.grid.size.0
        }
    }

    pub(super) fn plate(&self, style: &Style, display: &Output) -> View<Message> {
        let row = self.row_height(display) as f32;
        let floating = self.mode == Mode::Floating;
        let content = vec![self.toolbar_view(), self.body(style, display, row)];
        let mut content = overlay![column(content), ..self.preview_overlay(style, display)];
        if self.mode == Mode::Centred {
            content = content
                .min_size(self.centred_now(display) as f32, 0.0)
                .align(Align::Center, Align::Fill);
        }
        let plate = column![content.margin(PADDING)];
        if floating {
            return frosted(plate.into(), Tier::Card)
                .radius(CARD_RADIUS)
                .margin(FLOATING_MARGIN);
        }
        let gap = self.kept.docked_gap() as f32;
        let plate = frosted(plate.into(), Tier::Bar);
        if gap > 0.0 {
            plate.radius(CARD_RADIUS).margin(Insets {
                top: 0.0,
                right: gap,
                bottom: gap,
                left: gap,
            })
        } else {
            plate
        }
    }

    /// The frame round the keys while they are resized, and its handles:
    /// at its corners and sides floating, at its top edge and, centered, its
    /// sides otherwise. They only show where it is taken: a finger anywhere
    /// on it drags it.
    pub(super) fn frame_view(&self, style: &Style) -> View<Message> {
        let accent = style.accent.background;
        let floating = self.mode == Mode::Floating;
        let centred = self.mode == Mode::Centred;
        let ends = [Align::Start, Align::Center, Align::End];
        let mut grips = Vec::new();
        for across in ends {
            for down in ends {
                let size: (f32, f32) = match (across, down) {
                    (Align::Center, Align::Center) => continue,
                    (Align::Center, _) => (48.0, 6.0),
                    (_, Align::Center) => (6.0, 48.0),
                    _ => (14.0, 14.0),
                };
                // Only the top's along the bottom of the display, and the
                // sides' of the centered keys.
                let top = (across, down) == (Align::Center, Align::Start);
                let at_side = across != Align::Center && down == Align::Center;
                if !(floating || top || centred && at_side) {
                    continue;
                }
                grips.push(
                    empty()
                        .min_size(size.0, size.1)
                        .radius(meridian_toolkit::style::control_radius(size.0.min(size.1)))
                        .background(accent)
                        .margin(Insets::all(6.0))
                        .align(across, down),
                );
            }
        }
        overlay(grips)
            .expand()
            .radius(12.0)
            .background(alpha(accent, 0.12))
            .border(2.0, accent)
            .on_touch(|touch| Some(Message::Grip(Grip::Frame, touch)))
            .into()
    }

    pub(super) fn grip(&mut self, grip: Grip, touch: Touch) -> bool {
        let Some(display) = self.output().cloned() else {
            return false;
        };
        let mut at = (touch.x, touch.y);
        // A finger is told where it is on the frame, which stays in the
        // middle of the display as the centered keys widen: where it is on
        // the surface instead, or each step would widen them further.
        if self.mode == Mode::Centred {
            at.0 += (display.width as f32 - touch.width) / 2.0;
        } else if self.mode == Mode::Floating {
            at.0 += match grip {
                Grip::Handle => {
                    FLOATING_MARGIN.left
                        + PADDING.left
                        + handle_left_inset(self.clipboard_enabled())
                }
                Grip::Frame => FLOATING_MARGIN.left + PADDING.left,
            };
        }
        match touch.phase {
            Phase::Down => {
                if self.dragging.is_some() {
                    return false;
                }
                let had_visual =
                    !self.presses.is_empty() || self.offered.is_some() || self.previewed.is_some();
                self.let_go_of_presses();
                let edges = match grip {
                    Grip::Handle => None,
                    Grip::Frame => self.edges_at((touch.x, touch.y), (touch.width, touch.height)),
                };
                let drawn = self.drawn.get();
                self.dragging = Some(Dragging {
                    finger: touch.finger,
                    edges,
                    floating: self.floating_now(&display),
                    height: self.height,
                    centred: self.centred_now(&display),
                    from: on_display(&display, at, drawn),
                    touched: matches!(touch.finger, Finger::Touch(_)).then_some(drawn),
                });
                had_visual
            }
            Phase::Moved => {
                let Some(dragging) = self
                    .dragging
                    .as_ref()
                    .filter(|dragging| dragging.finger == touch.finger)
                else {
                    return false;
                };
                let frame = dragging.touched.unwrap_or_else(|| self.drawn.get());
                let to = on_display(&display, at, frame);
                let before = (self.floating, self.height.to_bits(), self.centred);
                self.follow_drag(&display, to);
                before != (self.floating, self.height.to_bits(), self.centred)
            }
            Phase::Up | Phase::Canceled => {
                if self
                    .dragging
                    .as_ref()
                    .is_none_or(|dragging| dragging.finger != touch.finger)
                {
                    return false;
                }
                let moved = self
                    .dragging
                    .take()
                    .is_some_and(|dragging| dragging.edges.is_none());
                // Resized, it is kept once done.
                if !moved || self.resizing {
                    return false;
                }
                // Off a side by more than a third, pulled keys go down; less,
                // they come back wholly on the display where let go, as a
                // finger moving them up or down drifts aside too.
                let (left, _, _, _) = self.floating_now(&display);
                let width = self.surface_size(&display).0;
                if should_dismiss_floating(left, width, display.width) {
                    meridian_control::tell("on-screen-keyboard off");
                    false
                } else {
                    let before = self.floating;
                    self.move_floating(0, 0);
                    if !self.restricted() {
                        self.kept.set_floating(self.orientation, self.floating);
                    }
                    self.floating != before
                }
            }
        }
    }

    fn edges_at(&self, (x, y): (f32, f32), (width, height): (f32, f32)) -> Option<Edges> {
        let near = Edges {
            left: x < EDGE_REACH,
            right: x > width - EDGE_REACH,
            top: y < EDGE_REACH,
            bottom: y > height - EDGE_REACH,
        };
        match self.mode {
            Mode::Floating => (near.left || near.right || near.top || near.bottom).then_some(near),
            Mode::Centred if near.left || near.right => Some(Edges {
                bottom: false,
                ..near
            }),
            _ => Some(Edges {
                top: true,
                ..Edges::default()
            }),
        }
    }

    /// Moves or resizes the plate as far as the handle dragged has gone,
    /// to `to` on the display, since it was taken.
    fn follow_drag(&mut self, display: &Output, to: (f32, f32)) {
        let Some(dragging) = &self.dragging else {
            return;
        };
        let (edges, start, height, centred, from) = (
            dragging.edges,
            dragging.floating,
            dragging.height,
            dragging.centred,
            dragging.from,
        );
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let (left, bottom, width, row) = start;
        let rows = self.extras.rows();
        let Some(edges) = edges else {
            let shown_width = self.surface_size(display).0;
            let next_left = if self.resizing {
                left + dx.round() as i32
            } else {
                drag_lead_left(left, from.0, to.0, shown_width, display.width)
            };
            self.floating = Floating {
                left: Some(next_left),
                bottom: Some(bottom - dy.round() as i32),
                width: Some(width),
                row: Some(row),
            };
            self.move_floating(0, 0);
            return;
        };
        if self.mode != Mode::Floating {
            if edges.top {
                let tall = suited_row(display) * height * f64::from(rows);
                let scale = height * (tall - f64::from(dy)) / tall;
                self.height = scale.clamp(HEIGHT_LEAST, HEIGHT_MOST);
            }
            // Kept in the middle, the keys grow at both sides as one is
            // dragged.
            let grown = 2 * dx.round() as i32;
            let widest = self.widest_centred(display);
            if edges.right {
                self.centred = Some((centred + grown).clamp(NARROWEST, widest));
            }
            if edges.left {
                self.centred = Some((centred - grown).clamp(NARROWEST, widest));
            }
            return;
        }
        self.resize_floating(
            display,
            edges,
            start,
            (dx.round() as i32, dy.round() as i32),
        );
    }

    fn resize_floating(
        &mut self,
        display: &Output,
        edges: Edges,
        (left, bottom, width, row): (i32, i32, i32, i32),
        (dx, dy): (i32, i32),
    ) {
        let rows = self.extras.rows();
        let extra_width = floating_extra_width();
        let widest = (display.width - extra_width).max(NARROWEST);
        let mut floating = (left, bottom, width, row);
        if edges.right {
            let max_right = widest.min((display.width - left - extra_width).max(NARROWEST));
            floating.2 = (width + dx).clamp(NARROWEST, max_right);
        }
        if edges.left {
            let max_left = widest.min((left + width).max(NARROWEST));
            floating.2 = (width - dx).clamp(NARROWEST, max_left);
            floating.0 = left + width - floating.2;
        }
        if edges.top {
            let max_top = ((display.height - bottom - floating_chrome_height()).max(0) / rows)
                .clamp(ROW_LOWEST, ROW_TALLEST);
            floating.3 = (row - dy / rows).clamp(ROW_LOWEST, max_top);
        }
        if edges.bottom {
            let max_bottom = (row + bottom.max(0) / rows).clamp(ROW_LOWEST, ROW_TALLEST);
            floating.3 = (row + dy / rows).clamp(ROW_LOWEST, max_bottom);
            floating.1 = bottom - (floating.3 - row) * rows;
        }
        self.floating = Floating {
            left: Some(floating.0),
            bottom: Some(floating.1),
            width: Some(floating.2),
            row: Some(floating.3),
        };
        self.move_floating(0, 0);
    }

    pub(super) fn resize(&mut self, step: Resize) {
        match step {
            Resize::Start => {
                self.let_go_of_presses();
                self.resizing = true;
            }
            Resize::Reset => {
                if self.mode == Mode::Floating {
                    self.floating = Floating {
                        width: None,
                        row: None,
                        ..self.floating
                    };
                    self.move_floating(0, 0);
                } else {
                    self.height = 1.0;
                    self.centred = None;
                }
            }
            Resize::Done => {
                if self.mode == Mode::Floating {
                    self.move_floating(0, 0);
                }
                // Kept while still resizing, or the first kept would set the
                // plate out again as the rest was.
                if !self.restricted() {
                    self.kept
                        .set_size(self.orientation, self.height, self.centred, self.floating);
                }
                self.resizing = false;
            }
        }
    }
}

/// How wide the one-handed keys are on `display`.
pub fn one_handed_width(display: &Output) -> i32 {
    ((f64::from(display.width) * ONE_HANDED).round() as i32).min(ONE_HANDED_WIDEST)
}

fn suited_row(display: &Output) -> f64 {
    (f64::from(display.height) * 0.07).clamp(44.0, 72.0)
}

fn floating_extra_width() -> i32 {
    (PADDING.left + PADDING.right + FLOATING_MARGIN.left + FLOATING_MARGIN.right).ceil() as i32
}

fn floating_chrome_height() -> i32 {
    (PADDING.top
        + TOOLBAR_HEIGHT
        + TOOLBAR_BELOW
        + PADDING.bottom
        + FLOATING_MARGIN.top
        + FLOATING_MARGIN.bottom)
        .ceil() as i32
}

/// How wide a floating surface is round keys `keys` wide: the plate's
/// padding and the room round it for its shadow.
fn floating_surface_width(keys: i32) -> i32 {
    let keys = (keys as f32).max(TOOLBAR_WIDTH);
    (keys + PADDING.left + PADDING.right + FLOATING_MARGIN.left + FLOATING_MARGIN.right).ceil()
        as i32
}

fn on_display(display: &Output, at: (f32, f32), frame: Frame) -> (f32, f32) {
    (
        frame.left as f32 + at.0,
        (display.height - frame.bottom - frame.height) as f32 + at.1,
    )
}

fn frosted(plate: View<Message>, tier: Tier) -> View<Message> {
    plate.part(tier).frost_of(Tier::Backdrop)
}

/// Horizontal position while dragging a floating plate by its handle: 1:1
/// inside the display, and quadratically leading the finger past either edge
/// so the plate clears the bezel as the finger reaches it.
fn drag_lead_left(
    start_left: i32,
    from_x: f32,
    to_x: f32,
    shown_width: i32,
    display_width: i32,
) -> i32 {
    let shown_w = shown_width as f32;
    let display_w = display_width as f32;
    let max_x = (display_width - shown_width).max(0) as f32;
    let raw_left = start_left as f32 + (to_x - from_x);
    if raw_left < 0.0 {
        let grip_x = (from_x - start_left as f32).clamp(1.0, shown_w.max(1.0));
        let u = (to_x / grip_x).clamp(0.0, 1.0);
        let remaining = (shown_w - grip_x).max(0.0);
        (-shown_w + grip_x * u + remaining * u * (2.0 - u)).round() as i32
    } else if raw_left > max_x {
        let grip_x = (from_x - start_left as f32).clamp(1.0, shown_w.max(1.0));
        let grip_right = (shown_w - grip_x).clamp(1.0, shown_w.max(1.0));
        let u = ((display_w - to_x) / grip_right).clamp(0.0, 1.0);
        let remaining = (shown_w - grip_right).max(0.0);
        (display_w - (grip_right * u + remaining * u * (2.0 - u))).round() as i32
    } else {
        raw_left.round() as i32
    }
}

fn should_dismiss_floating(left: i32, shown_width: i32, display_width: i32) -> bool {
    let off = (-left).max(left + shown_width - display_width);
    off > shown_width / 3
}

#[cfg(test)]
mod tests {
    use super::{drag_lead_left, should_dismiss_floating};

    #[test]
    fn drag_lead_tracks_one_to_one_inside_display_bounds() {
        let display_w = 1440;
        let shown_w = 616;
        let start_left = 400;
        let from_x = 400.0 + 352.0;

        for dx in [-400.0, -150.0, 0.0, 200.0, 424.0] {
            assert_eq!(
                drag_lead_left(start_left, from_x, from_x + dx, shown_w, display_w),
                start_left + dx as i32
            );
        }
    }

    #[test]
    fn drag_lead_reaches_full_offscreen_at_both_bezels_with_c1_handoff() {
        let display_w = 1440;
        let shown_w = 616;
        let max_x = display_w - shown_w;
        let start_left = 400;

        for grip in [153.0_f32, 308.0, 352.0, 500.0] {
            let from_x = start_left as f32 + grip;
            let grip_right = shown_w as f32 - grip;

            // Exact handoff and unit slope across left edge (raw_left == 0).
            assert_eq!(
                drag_lead_left(start_left, from_x, grip, shown_w, display_w),
                0
            );
            let just_inside_left =
                drag_lead_left(start_left, from_x, grip + 2.0, shown_w, display_w);
            let just_past_left = drag_lead_left(start_left, from_x, grip - 2.0, shown_w, display_w);
            assert_eq!(just_inside_left, 2);
            assert_eq!(
                just_past_left, -2,
                "left handoff must have unit slope at raw_left=0 for grip {grip}"
            );

            // Full off-screen at left bezel (and clamped beyond it).
            assert_eq!(
                drag_lead_left(start_left, from_x, 0.0, shown_w, display_w),
                -shown_w
            );
            assert_eq!(
                drag_lead_left(start_left, from_x, -25.0, shown_w, display_w),
                -shown_w
            );

            // Exact handoff and unit slope across right edge (raw_left == max_x).
            let right_edge_x = display_w as f32 - grip_right;
            assert_eq!(
                drag_lead_left(start_left, from_x, right_edge_x, shown_w, display_w),
                max_x
            );
            let just_inside_right =
                drag_lead_left(start_left, from_x, right_edge_x - 2.0, shown_w, display_w);
            let just_past_right =
                drag_lead_left(start_left, from_x, right_edge_x + 2.0, shown_w, display_w);
            assert_eq!(just_inside_right, max_x - 2);
            assert_eq!(
                just_past_right,
                max_x + 2,
                "right handoff must have unit slope at raw_left=max_x for grip {grip}"
            );

            // Full off-screen at right bezel (and clamped beyond it).
            assert_eq!(
                drag_lead_left(start_left, from_x, display_w as f32, shown_w, display_w),
                display_w
            );
            assert_eq!(
                drag_lead_left(
                    start_left,
                    from_x,
                    display_w as f32 + 25.0,
                    shown_w,
                    display_w
                ),
                display_w
            );
        }
    }

    #[test]
    fn center_grip_matches_compositor_pull_lead_curve() {
        let display_w = 1440;
        let shown_w = 600;
        let lead = shown_w as f32 / 2.0;
        let start_left = 420;
        let from_x = start_left as f32 + lead;

        for came_in in [0.0_f32, 30.0, 100.0, 150.0, 240.0, 300.0] {
            let u = came_in / lead;
            let expected_left = (-shown_w as f32 + came_in + lead * u * (2.0 - u)).round() as i32;
            assert_eq!(
                drag_lead_left(start_left, from_x, came_in, shown_w, display_w),
                expected_left
            );

            let right_to = display_w as f32 - came_in;
            let expected_right =
                (display_w as f32 - (came_in + lead * u * (2.0 - u))).round() as i32;
            assert_eq!(
                drag_lead_left(start_left, from_x, right_to, shown_w, display_w),
                expected_right
            );
        }
    }

    #[test]
    fn mid_drag_reversal_returns_smoothly_to_one_to_one() {
        let display_w = 1440;
        let shown_w = 616;
        let start_left = 400;
        let from_x = start_left as f32 + 352.0;

        let near_bezel = drag_lead_left(start_left, from_x, 40.0, shown_w, display_w);
        assert!(near_bezel < -400);
        let pulling_back = drag_lead_left(start_left, from_x, 200.0, shown_w, display_w);
        assert!(pulling_back > near_bezel && pulling_back < 0);
        let back_inside = drag_lead_left(start_left, from_x, 500.0, shown_w, display_w);
        assert_eq!(back_inside, start_left + (500.0 - from_x) as i32);
    }

    #[test]
    fn dismiss_threshold_holds_for_partial_and_full_bezel_overhang() {
        let display_w = 1440;
        let shown_w = 616;
        let third = shown_w / 3;

        assert!(!should_dismiss_floating(0, shown_w, display_w));
        assert!(!should_dismiss_floating(-third, shown_w, display_w));
        assert!(should_dismiss_floating(-(third + 1), shown_w, display_w));
        assert!(should_dismiss_floating(-shown_w, shown_w, display_w));

        let max_x = display_w - shown_w;
        assert!(!should_dismiss_floating(max_x, shown_w, display_w));
        assert!(!should_dismiss_floating(max_x + third, shown_w, display_w));
        assert!(should_dismiss_floating(
            max_x + third + 1,
            shown_w,
            display_w
        ));
        assert!(should_dismiss_floating(display_w, shown_w, display_w));
    }
}
