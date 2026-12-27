use std::time::Instant;

use crate::{
    animation::{Animated, Pose, Spring},
    geometry::{Logical, Point, Rectangle},
    gestures::{Hold, rubber, snap},
    outputs::Output,
    seat::{
        events::{AxisFrame, AxisSource},
        keyboard::Keysym,
    },
    state::State,
    stream_workspaces::Streams,
    window::{Window, WindowId, center},
    workspaces::{WorkspaceId, Workspaces},
};

use super::{
    Overview, Place,
    drag::{MIN_DRAG, Press},
};

/// The button closing the window the pointer is over, on its top right
/// corner: how wide, and its color, premultiplied.
const CLOSE_SIZE: f64 = 28.0;
const CLOSE_HOVER_GROW: f64 = 2.0;
const CLOSE_PRESS_SHRINK: f64 = 1.0;
pub const CLOSE_COLOR: [f32; 4] = [0.08, 0.08, 0.08, 0.85];
/// The rim of a window that closes when let go: how wide, and its color,
/// premultiplied.
pub const CLOSE_RIM: f64 = 4.0;
pub const CLOSE_RIM_COLOR: [f32; 4] = [0.85, 0.2, 0.2, 1.0];

impl Overview {
    pub fn close_hovered(&self) -> bool {
        self.close_hovered && self.closer().is_some()
    }

    pub fn close_pressed(&self) -> bool {
        self.pressed
            .is_some_and(|press| press.closing.is_some() && self.closer() == press.closing)
    }

    /// The window whose close button shows: the pointer is over it, and
    /// it is not being dragged.
    pub fn closer(&self) -> Option<WindowId> {
        self.closer
            .filter(|_| self.active && self.dragged().is_none())
    }

    pub fn stream_closer(&self) -> Option<WorkspaceId> {
        self.stream_closer
            .filter(|_| self.active && self.dragged().is_none())
    }

    fn on_close_button(
        &self,
        id: WindowId,
        here: Pose,
        now: Instant,
        point: Point<f64, Logical>,
    ) -> bool {
        self.pose(id, now, here)
            .is_some_and(|pose| close_button(pose.frame).contains(point))
    }

    fn place_at(
        &self,
        windows: &[Window],
        point: Point<f64, Logical>,
        now: Instant,
    ) -> Option<WindowId> {
        self.window_at(windows, point, now, |place| self.is_shown(place))
    }

    fn peek_window_at(
        &self,
        windows: &[Window],
        streams: &Streams,
        point: Point<f64, Logical>,
        now: Instant,
    ) -> Option<WindowId> {
        let workspace = self
            .peek_at(point, now)
            .filter(|&workspace| streams.of_workspace(workspace).is_none())?;
        self.window_at(windows, point, now, |place| place.workspace == workspace)
    }

    fn window_at(
        &self,
        windows: &[Window],
        point: Point<f64, Logical>,
        now: Instant,
        matches: impl Fn(&Place) -> bool,
    ) -> Option<WindowId> {
        windows
            .iter()
            .rev()
            .filter(|window| {
                self.places
                    .iter()
                    .any(|place| place.id == window.id && matches(place))
            })
            .filter(|window| {
                self.pose(window.id, now, window.pose(now))
                    .is_some_and(|pose| pose.frame.contains(point))
            })
            .min_by_key(|window| {
                (
                    !self.above(window.id, now),
                    self.selected != Some(window.id),
                    !window.minimized,
                )
            })
            .map(|window| window.id)
    }

    fn press_at(
        &self,
        windows: &[Window],
        workspaces: &Workspaces,
        streams: &Streams,
        (point, now): (Point<f64, Logical>, Instant),
        closing: Option<WindowId>,
    ) -> Press {
        let ending = self.stream_close_at(streams, point).is_some()
            || self.answer_at(streams, point, now).is_some();
        let pictured = self
            .pictured_at(windows, workspaces, point)
            .filter(|_| !ending);
        let window = if closing.is_some() || ending {
            None
        } else {
            self.place_at(windows, point, now)
                .or(pictured.map(|(id, _, _)| id))
                .or_else(|| self.peek_window_at(windows, streams, point, now))
        };
        let card = window
            .filter(|_| pictured.is_none())
            .and_then(|id| streams.of_window(windows, id)?.workspace);
        Press {
            at: point,
            window,
            from: pictured.map(|(_, workspace, at)| (workspace, at)),
            dragged: None,
            closing,
            velocity: Point::default(),
            moved: now,
            line: None,
            card,
            beside: window.is_none()
                && closing.is_none()
                && !ending
                && self.workspace_at(point).is_none(),
            row: None,
        }
    }

    fn step(&self, by: isize) -> Option<WindowId> {
        let Some(current) = self.index_of(self.selected) else {
            return self.shown_places().next().map(|(_, place)| place.id);
        };
        let range = &self.places[current].group;
        let next = current.checked_add_signed(by)?;
        range.contains(&next).then(|| self.places[next].id)
    }

    fn step_row(&self, by: isize) -> Option<WindowId> {
        let Some(current) = self.index_of(self.selected) else {
            return self.shown_places().next().map(|(_, place)| place.id);
        };
        let place = &self.places[current];
        let row = place.row.checked_add_signed(by)?;
        let across = center(place.frame).x;
        self.places[place.group.clone()]
            .iter()
            .filter(|other| other.row == row)
            .min_by(|a, b| {
                let distance = |other: &&Place| (center(other.frame).x - across).abs();
                distance(a).total_cmp(&distance(b))
            })
            .map(|other| other.id)
    }
}

impl State {
    pub(crate) fn overview_scroll(&mut self, frame: &AxisFrame) {
        let touchpad = matches!(
            frame.source,
            Some(AxisSource::Finger | AxisSource::Continuous)
        );
        if !touchpad {
            self.scroll_workspaces(frame);
            return;
        }
        let holding = self
            .shell
            .overview
            .as_ref()
            .is_some_and(|overview| overview.hold.is_some());
        if frame.axis.0 != 0.0 && (holding || frame.axis.0.abs() > frame.axis.1.abs()) {
            self.overview_row_move(None, frame.axis.0);
        }
        let holding = self
            .shell
            .overview
            .as_ref()
            .is_some_and(|overview| overview.hold.is_some());
        if holding && (frame.stop.0 || (frame.stop.1 && frame.axis.0 == 0.0)) {
            self.overview_row_release(false);
        }
    }

    pub(crate) fn overview_row_move(&mut self, output: Option<Output>, by: f64) {
        let now = Instant::now();
        let Some(output) = output.or_else(|| self.current_output()) else {
            return;
        };
        let Some(overview) = self
            .shell
            .overview
            .as_mut()
            .filter(|overview| overview.active)
        else {
            return;
        };
        let Some(view) = overview.views.iter_mut().find(|view| view.output == output) else {
            return;
        };
        if overview
            .hold
            .as_ref()
            .is_none_or(|hold| hold.output != output)
        {
            overview.hold = Some(Hold::new(output, view.offset_at(now), view.active_index()));
        }
        let Some(hold) = overview.hold.as_mut() else {
            return;
        };
        hold.moved(by / view.pitch(now), now);
        view.held = Some(rubber(hold.raw, view.last()));
    }

    pub(crate) fn overview_row_release(&mut self, cancelled: bool) {
        let now = Instant::now();
        let speed = self.spread_speed();
        let Some(overview) = self.shell.overview.as_mut() else {
            return;
        };
        let Some(hold) = overview.hold.take() else {
            return;
        };
        let Some(view) = overview
            .views
            .iter_mut()
            .find(|view| view.output == hold.output)
        else {
            return;
        };
        let current = view.offset_at(now);
        let velocity = if cancelled { 0.0 } else { hold.speed(now) };
        let target = if cancelled {
            hold.start
        } else {
            snap(hold.raw, velocity, hold.start, view.last())
        };
        view.held = None;
        view.offset = Animated::landing(
            current,
            velocity,
            target as f64,
            Spring::SMOOTH.at_speed(speed),
            now,
        );
        if let Some(workspace) = view.at_place(target)
            && workspace != view.active
        {
            self.overview_workspace(workspace);
        }
    }

    pub(crate) fn overview_pressed(&self) -> bool {
        self.shell
            .overview
            .as_ref()
            .is_some_and(|overview| overview.active && overview.pressed.is_some())
    }

    pub(crate) fn overview_hover(&mut self, point: Point<f64, Logical>) {
        let from_touch = self.pointer_is_touch();
        if !from_touch {
            self.stream_closer_follows(point);
        }
        let line = self.close_line(point);
        let speed = self.overview_speed();
        let Some(overview) = self.shell.overview.as_mut() else {
            return;
        };
        if let Some(last) = overview
            .pressed
            .as_mut()
            .and_then(|press| press.takes_row(point))
        {
            self.overview_row_move(None, last.x - point.x);
            return;
        }
        if let Some(press) = overview.pressed.as_mut()
            && let Some(id) = press.window
        {
            let far = point - press.at;
            let last = press
                .dragged
                .or_else(|| (far.x.hypot(far.y) >= MIN_DRAG).then_some(press.at));
            if let Some(last) = last {
                let now = Instant::now();
                let starting = press.dragged.is_none();
                let from = press.from;
                press.dragged = Some(point);
                press.line = line;
                let card = press.card.is_some();
                let elapsed = now.saturating_duration_since(press.moved).as_secs_f64();
                if elapsed > 0.0 {
                    let velocity = (point - last).downscale(elapsed);
                    press.velocity = (press.velocity + velocity).downscale(2.0);
                    press.moved = now;
                }
                let past = press.past(point);
                if starting {
                    overview.start_drag(id, from, card, now);
                }
                overview.mark_closing(past, speed, now);
                // A card goes with the press, up or down, and nowhere else.
                if card {
                    self.queue_frame();
                    return;
                }
                let by = point - last;
                // Taken out of a picture, the window shown is the picture
                // carried, even when it has a place of its own too.
                if let Some(flight) = overview.flights.iter_mut().find(|flight| flight.id == id) {
                    flight.motion.shift(by);
                } else if let Some(index) = overview.index_of(Some(id)) {
                    overview.places[index].motion.shift(by);
                }
                // Held over an ordinary card at the side, it waits there to slide over.
                let over = overview
                    .peek_at(point, now)
                    .filter(|&workspace| !overview.is_stream(workspace));
                if over != overview.waiting.map(|(workspace, _)| workspace) {
                    overview.waiting = over.map(|workspace| (workspace, now));
                }
                return;
            }
        }
        // Top-right close buttons are pointer-hover only; touch-down must not reveal one.
        if from_touch {
            return;
        }
        let now = Instant::now();
        // Not while it opens or closes: windows on their way would be
        // picked out and lifted as they pass under the pointer.
        if !overview.open_still(now) {
            overview.closer = None;
            overview.close_hovered = false;
            overview.under_pointer = None;
            return;
        }
        let hovered = overview.place_at(&self.shell.windows, point, now);
        let kept = overview.closer.filter(|&id| {
            self.shell
                .windows
                .iter()
                .find(|window| window.id == id)
                .is_some_and(|window| overview.on_close_button(id, window.pose(now), now, point))
        });
        // A stream is ended from its picture in the strip, not over it.
        let streams = &self.shell.streams;
        let next_closer = kept
            .or(hovered)
            .filter(|&id| streams.of_window(&self.shell.windows, id).is_none());
        let close_hovered = next_closer.is_some_and(|id| {
            self.shell
                .windows
                .iter()
                .find(|window| window.id == id)
                .is_some_and(|window| overview.on_close_button(id, window.pose(now), now, point))
        });
        let closer_changed = std::mem::replace(&mut overview.closer, next_closer) != next_closer;
        let hover_changed =
            std::mem::replace(&mut overview.close_hovered, close_hovered) != close_hovered;
        if std::mem::replace(&mut overview.under_pointer, hovered) != hovered
            && let Some(hovered) = hovered
        {
            self.select(Some(hovered));
        } else if closer_changed || hover_changed {
            self.queue_frame();
        }
    }

    pub(crate) fn overview_pointer_away(&mut self) {
        if let Some(overview) = self.shell.overview.as_mut() {
            let changed = overview.closer.take().is_some()
                || std::mem::take(&mut overview.close_hovered)
                || overview.stream_closer.take().is_some();
            overview.under_pointer = None;
            if changed {
                self.queue_frame();
            }
        }
    }

    /// A window clicked is chosen, a workspace clicked is shown, and a
    /// click beside all of them goes back; on release, so the release does
    /// not reach the window chosen. Dragged across beside them, the row of
    /// workspaces goes with it and settles as fingers leave it. A window dragged onto a workspace goes
    /// there; dragged out of a workspace's picture, it comes to the one shown
    /// anywhere else, and from the one shown it goes back to its place.
    /// Let go near the bottom of the display, or flicked down, it closes.
    /// A press taken back before it was let go of, as fingers becoming a
    /// gesture are: no click comes of it. A window being dragged returns to
    /// its workspace without closing.
    pub(crate) fn overview_press_withdrawn(&mut self) {
        let Some(press) = self
            .shell
            .overview
            .as_ref()
            .and_then(|overview| overview.pressed)
        else {
            return;
        };
        if let Some(point) = press.dragged {
            self.withdraw_overview_drag(press, point);
            return;
        }
        if let Some(overview) = self.shell.overview.as_mut() {
            overview.pressed = None;
        }
        if press.row.is_some() {
            self.overview_row_release(true);
        }
    }

    pub(crate) fn overview_button(&mut self, pressed: bool) {
        let point = self.shell.pointer;
        let now = Instant::now();
        let line = self.close_line(point);
        let speed = self.overview_speed();
        let Some(overview) = self.shell.overview.as_mut() else {
            return;
        };
        if pressed {
            self.overview_press_down(point, now, line);
            return;
        }
        let on_close_button = |overview: &Overview, id: WindowId| {
            self.shell
                .windows
                .iter()
                .find(|window| window.id == id)
                .is_some_and(|window| overview.on_close_button(id, window.pose(now), now, point))
        };
        let Some(press) = overview.pressed else {
            return;
        };
        if press.row.is_some() {
            overview.pressed = None;
            self.overview_row_release(false);
            return;
        }
        let on_strip = overview.workspace_at(point).is_some();
        let workspace = overview
            .workspace_at(point)
            .or_else(|| overview.peek_at(point, now));
        overview.waiting = None;
        overview.riding = None;
        // As it shows while it is held.
        let carried = press.window.and_then(|id| {
            let window = self.shell.windows.iter().find(|window| window.id == id)?;
            overview.pose(id, now, window.pose(now))
        });
        overview.pressed = None;
        if let Some(id) = press.closing {
            if on_close_button(overview, id) {
                self.close(id);
            } else {
                self.queue_frame();
            }
            return;
        }
        if self.stream_let_go(press, point, carried) {
            return;
        }
        let Some(overview) = self.shell.overview.as_mut() else {
            return;
        };
        if let (Some(id), Some(_)) = (press.window, press.dragged)
            && press.closes(point, now)
        {
            self.close_dragged(id, carried);
            return;
        }
        overview.mark_closing(false, speed, now);
        match (press.window, press.dragged, workspace) {
            (Some(id), Some(_), _) => {
                let from = press.from.map(|(from, _)| from);
                let target = workspace.filter(|&workspace| !overview.is_stream(workspace));
                let on_strip = on_strip && target.is_some();
                let effective = target.or_else(|| {
                    let shown = self.current_workspace();
                    if self.shell.workspaces.is_stream(shown) {
                        from.or_else(|| self.shell.window(id).map(|window| window.workspace))
                    } else {
                        Some(shown)
                    }
                });
                let target_in_view = effective.is_some_and(|workspace| {
                    self.shell
                        .overview
                        .as_ref()
                        .is_some_and(|overview| overview.card_shows(workspace, now))
                });
                // Let go on a picture in the strip, it goes from the hand and
                // grows in its place in the card peeking in, if one does.
                let grows = on_strip && target_in_view;
                self.drop_on_workspace(id, from, effective, carried, target_in_view, grows);
            }
            (_, _, Some(workspace)) => self.overview_workspace(workspace),
            _ => {
                let chosen = overview.place_at(&self.shell.windows, point, now);
                self.close_overview(chosen);
            }
        }
    }

    fn overview_press_down(&mut self, point: Point<f64, Logical>, now: Instant, line: Option<f64>) {
        let Some(overview) = self.shell.overview.as_mut() else {
            return;
        };
        let windows = &self.shell.windows;
        let closing = overview.closer().filter(|&id| {
            windows
                .iter()
                .find(|window| window.id == id)
                .is_some_and(|window| overview.on_close_button(id, window.pose(now), now, point))
        });
        let mut press = overview.press_at(
            windows,
            &self.shell.workspaces,
            &self.shell.streams,
            (point, now),
            closing,
        );
        press.line = line;
        let pressed_close = press.closing.is_some();
        overview.pressed = Some(press);
        if pressed_close {
            self.queue_frame();
        }
    }

    pub(crate) fn overview_key(&mut self, keysym: Keysym, typed: Option<char>) {
        if let Some(character) = typed.filter(|c| !c.is_control() && !c.is_whitespace()) {
            self.open_search_from_overview(Some(character));
            return;
        }
        let Some(overview) = self.shell.overview.as_ref() else {
            return;
        };
        let selected = overview.selected;
        match keysym {
            Keysym::Escape => self.close_overview(None),
            Keysym::Return | Keysym::KP_Enter | Keysym::space => self.close_overview(selected),
            Keysym::Right | Keysym::Tab => self.select_some(overview.step(1)),
            Keysym::Left | Keysym::ISO_Left_Tab => self.select_some(overview.step(-1)),
            Keysym::Down => self.select_some(overview.step_row(1)),
            Keysym::Up => self.select_some(overview.step_row(-1)),
            _ => {}
        }
    }

    fn select_some(&mut self, id: Option<WindowId>) {
        if id.is_some() {
            self.select(id);
        }
    }
}

pub(super) fn close_button(frame: Rectangle<f64, Logical>) -> Rectangle<f64, Logical> {
    close_button_area(frame, false, false)
}

/// Close button circle centered on the top-right corner of `frame`, lifting
/// slightly on hover and settling subtly when pressed.
pub fn close_button_area(
    frame: Rectangle<f64, Logical>,
    hovered: bool,
    pressed: bool,
) -> Rectangle<f64, Logical> {
    let size = if pressed {
        CLOSE_SIZE - CLOSE_PRESS_SHRINK
    } else if hovered {
        CLOSE_SIZE + CLOSE_HOVER_GROW
    } else {
        CLOSE_SIZE
    };
    let middle = Point::from((frame.loc.x + frame.size.w, frame.loc.y));
    Rectangle::new(
        middle - Point::from((size / 2.0, size / 2.0)),
        (size, size).into(),
    )
}
