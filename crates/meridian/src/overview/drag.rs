use std::time::{Duration, Instant};

use crate::{
    animation::{Animated, Kind, Motion, Pose, Spring},
    geometry::{Logical, Point, Rectangle},
    outputs::Output,
    seat::events::InputTime,
    shell::output_area,
    state::State,
    stream_workspaces::Streams,
    window::WindowId,
    workspaces::WorkspaceId,
};

use super::{Overview, layout::placed_pose};

/// Pointer distance threshold that starts a window drag instead of a click.
pub(super) const MIN_DRAG: f64 = 8.0;
/// How long a window is held over a card at the side before the row slides
/// over to it.
pub(super) const CARRY_WAIT: Duration = meridian_motion::SPRING_LOADING;
const SHRINK_REACH: f64 = 240.0;
const CLOSE_LINE: f64 = 0.15;
const CLOSE_SHRINK: f64 = 0.6;
/// A window flicked down this fast, in
/// logical pixels a second, is closed wherever it is let go, when it moved
/// that fast this recently.
const FLICK_SPEED: f64 = 1200.0;
const FLICK_RECENT: Duration = Duration::from_millis(80);
/// How long a window let go to close waits for its app before it goes back.
const CLOSE_WAIT: Duration = Duration::from_secs(1);

#[derive(Debug)]
pub(super) struct Riding {
    pub(super) output: Output,
    pub(super) workspace: WorkspaceId,
    pub(super) offset: f64,
    moved: f64,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Press {
    pub(super) at: Point<f64, Logical>,
    pub(super) window: Option<WindowId>,
    pub(super) from: Option<(WorkspaceId, Rectangle<f64, Logical>)>,
    pub(super) dragged: Option<Point<f64, Logical>>,
    pub(super) closing: Option<WindowId>,
    pub(super) velocity: Point<f64, Logical>,
    pub(super) moved: Instant,
    pub(super) line: Option<f64>,
    pub(super) card: Option<WorkspaceId>,
    pub(super) beside: bool,
    pub(super) row: Option<Point<f64, Logical>>,
}

#[derive(Debug)]
pub(super) struct Thrown {
    pub(super) workspace: WorkspaceId,
    pub(super) down: Animated,
    up: bool,
    pub(super) asked: Animated,
}

impl Thrown {
    pub(super) fn new(
        workspace: WorkspaceId,
        (down, velocity): (f64, f64),
        (away, asks): (Option<f64>, bool),
        (down_speed, fade_speed): (f64, f64),
        now: Instant,
    ) -> Self {
        let down_spring = Spring::SMOOTH.at_speed(down_speed);
        let fade_spring = Spring::SMOOTH.at_speed(fade_speed);
        let asked = Animated::at(0.0);
        Self {
            workspace,
            down: Animated::let_go(down, velocity, away.unwrap_or(0.0), down_spring, now),
            up: down < 0.0 || away.is_some_and(|away| away < 0.0),
            asked: if away.is_some() && asks {
                asked.toward(1.0, fade_spring, now)
            } else {
                asked
            },
        }
    }

    pub(super) fn answer(
        &mut self,
        answer: Answer,
        (down_speed, fade_speed): (f64, f64),
        now: Instant,
    ) {
        let down_spring = Spring::SMOOTH.at_speed(down_speed);
        let fade_spring = Spring::SMOOTH.at_speed(fade_speed);
        self.asked = self.asked.toward(0.0, fade_spring, now);
        if answer == Answer::Keep {
            self.down = self.down.toward(0.0, down_spring, now);
        }
    }

    fn on_its_side(&self, distance: f64) -> f64 {
        if self.up {
            distance.min(0.0)
        } else {
            distance.max(0.0)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Answer {
    Keep,
    End,
}

impl Press {
    pub(super) fn takes_row(&mut self, point: Point<f64, Logical>) -> Option<Point<f64, Logical>> {
        if !self.beside {
            return None;
        }
        let far = point - self.at;
        let across = far.x.abs() >= MIN_DRAG && far.x.abs() > far.y.abs();
        let deciding = self.dragged.is_none();
        let last = self
            .row
            .or_else(|| (across && deciding).then_some(self.at))?;
        self.row = Some(point);
        Some(last)
    }

    pub(super) fn pulled(&self, pointer: Point<f64, Logical>) -> f64 {
        pointer.y - self.at.y
    }

    pub(super) fn past(&self, pointer: Point<f64, Logical>) -> bool {
        self.line.is_some_and(|line| pointer.y >= line)
    }

    pub(super) fn closes(&self, pointer: Point<f64, Logical>, now: Instant) -> bool {
        let pulled = self.velocity.y;
        let flicked = now.saturating_duration_since(self.moved) <= FLICK_RECENT
            && pulled >= FLICK_SPEED
            && pulled > 2.0 * self.velocity.x.abs();
        self.past(pointer) || flicked
    }
}

#[derive(Debug)]
pub(super) struct Flight {
    pub(super) id: WindowId,
    pub(super) motion: Motion,
    pub(super) carried: bool,
}

impl Overview {
    /// How far the red rim shows around a window at `now`: the one dragged,
    /// or the one let go to close.
    pub fn close_rim(&self, id: WindowId, now: Instant) -> f32 {
        let marked =
            self.dragged() == Some(id) || self.closing.is_some_and(|(closing, _)| closing == id);
        if marked {
            self.rim.value(now).clamp(0.0, 1.0) as f32
        } else {
            0.0
        }
    }

    pub(super) fn mark_closing(&mut self, shown: bool, speed: f64, now: Instant) {
        let to = if shown { 1.0 } else { 0.0 };
        if (self.rim.target() - to).abs() > f64::EPSILON {
            self.rim = self.rim.toward(to, Spring::QUICK.at_speed(speed), now);
        }
    }

    pub(super) fn lowered(
        &self,
        workspace: WorkspaceId,
        frame: Rectangle<f64, Logical>,
        now: Instant,
    ) -> (Rectangle<f64, Logical>, f32) {
        let down = self.card_down(workspace, now);
        let asked = self
            .thrown
            .as_ref()
            .filter(|thrown| thrown.workspace == workspace)
            .map_or(0.0, |thrown| thrown.asked.value(now).clamp(0.0, 1.0));
        let mut moved = frame;
        moved.loc.y += down;
        let left = (1.0 - down.abs() / frame.size.h.max(1.0)).clamp(0.0, 1.0) * (1.0 - asked);
        (moved, left as f32)
    }

    fn card_down(&self, workspace: WorkspaceId, now: Instant) -> f64 {
        if let Some(press) = self.pressed
            && let Some(pointer) = press.dragged
            && press.card == Some(workspace)
        {
            let reach = self.card_reach(workspace, now);
            return resisted(press.pulled(pointer), reach).0;
        }
        self.thrown
            .as_ref()
            .filter(|thrown| thrown.workspace == workspace)
            .map_or(0.0, |thrown| thrown.on_its_side(thrown.down.value(now)))
    }

    /// How far a card thrown away still has to go at `now`, down, or up
    /// when less than nothing.
    pub fn thrown_left(&self, workspace: WorkspaceId, now: Instant) -> Option<f64> {
        let thrown = self
            .thrown
            .as_ref()
            .filter(|thrown| thrown.workspace == workspace && thrown.down.target() != 0.0)?;
        Some(thrown.on_its_side(thrown.down.target() - thrown.down.value(now)))
    }

    pub(super) fn card_reach(&self, workspace: WorkspaceId, now: Instant) -> f64 {
        self.resting_card(workspace, now)
            .map_or(1.0, |card| card.frame.size.h)
    }

    /// The stream whose card is away, its place asking whether to end it,
    /// where that place is on `output`, and how far the question shows.
    pub fn asking(
        &self,
        output: &Output,
        now: Instant,
    ) -> Option<(WorkspaceId, Rectangle<f64, Logical>, f32)> {
        let thrown = self.thrown.as_ref()?;
        let shown = thrown.asked.value(now).clamp(0.0, 1.0);
        let card = self
            .resting_cards(output, now)
            .into_iter()
            .find(|card| card.workspace == thrown.workspace)?;
        (shown > 0.0).then_some((thrown.workspace, card.frame, shown as f32))
    }

    pub(super) fn answer_at(
        &self,
        streams: &Streams,
        point: Point<f64, Logical>,
        now: Instant,
    ) -> Option<(WorkspaceId, Option<Answer>)> {
        let thrown = self
            .thrown
            .as_ref()
            .filter(|thrown| thrown.asked.target() > 0.0)?;
        let card = self.resting_card(thrown.workspace, now)?;
        if !card.frame.contains(point) {
            return None;
        }
        let places = streams
            .of_workspace(thrown.workspace)?
            .question
            .as_ref()?
            .places(card.frame);
        let answer = if places.keep.contains(point) {
            Some(Answer::Keep)
        } else if places.end.contains(point) {
            Some(Answer::End)
        } else {
            None
        };
        Some((thrown.workspace, answer))
    }

    pub(super) fn throw(
        &mut self,
        workspace: WorkspaceId,
        (down, velocity): (f64, f64),
        (away, asks): (Option<f64>, bool),
        speeds: (f64, f64),
        now: Instant,
    ) {
        self.thrown = Some(Thrown::new(
            workspace,
            (down, velocity),
            (away, asks),
            speeds,
            now,
        ));
    }

    pub(super) fn answered(&mut self, answer: Answer, speeds: (f64, f64), now: Instant) {
        if let Some(thrown) = self.thrown.as_mut() {
            thrown.answer(answer, speeds, now);
        }
    }

    pub(super) fn near_strip(&self, pose: Pose, here: Pose, pointer: Point<f64, Logical>) -> Pose {
        let Some(thumbnail) = self
            .strip
            .iter()
            .find(|thumbnail| output_area(&thumbnail.output).to_f64().contains(pointer))
        else {
            return pose;
        };
        let area = output_area(&thumbnail.output);
        let picture = thumbnail.frame.size.w / f64::from(area.size.w.max(1)) * here.frame.size.w;
        let width = pose.frame.size.w;
        if width <= picture {
            return pose;
        }
        let bottom = thumbnail.frame.loc.y + thumbnail.frame.size.h;
        let near = 1.0 - ((pointer.y - bottom) / SHRINK_REACH).clamp(0.0, 1.0);
        let scale = 1.0 + (picture / width - 1.0) * near;
        Pose {
            frame: Rectangle::new(
                pointer + (pose.frame.loc - pointer).upscale(scale),
                pose.frame.size.upscale(scale),
            ),
            ..pose
        }
    }

    pub(super) fn flight_pose(&self, id: WindowId, now: Instant, here: Pose) -> Option<Pose> {
        self.flights
            .iter()
            .find(|flight| flight.id == id)
            .map(|flight| flight.motion.pose(now, here))
    }

    /// Whether a window goes over the rest: dragged, on its way into a
    /// workspace's picture, or back to its place once let go.
    pub fn above(&self, id: WindowId, now: Instant) -> bool {
        self.dragged() == Some(id)
            || self.flights.iter().any(|flight| flight.id == id)
            || self.landing(now) == Some(id)
    }

    pub(super) fn start_drag(
        &mut self,
        id: WindowId,
        from: Option<(WorkspaceId, Rectangle<f64, Logical>)>,
        card: bool,
        now: Instant,
    ) {
        if let Some((_, pictured)) = from {
            let pose = placed_pose(pictured);
            self.flights.push(Flight {
                id,
                motion: Motion::new(Kind::Spread, pose, Some(pose), now, f64::INFINITY),
                carried: true,
            });
            return;
        }
        if card {
            return;
        }
        let Some(index) = self.index_of(Some(id)) else {
            return;
        };
        let progress = self.progress(now);
        let place = &self.places[index];
        let across = self.views[place.view].shift(place.workspace, progress, self.reduced, now);
        if across.abs() > f64::EPSILON {
            self.places[index].motion.shift((across, 0.0).into());
        }
    }

    /// The window a button is dragging.
    pub fn dragged(&self) -> Option<WindowId> {
        self.pressed
            .filter(|press| press.dragged.is_some())
            .and_then(|press| press.window)
    }

    /// The workspace a window dragged would be dropped on: one in the
    /// strip, or one whose card peeks in at the side.
    pub fn drop_target(&self, pointer: Point<f64, Logical>, now: Instant) -> Option<WorkspaceId> {
        if self.pressed.is_some_and(|press| press.card.is_some()) {
            return None;
        }
        self.dragged()?;
        self.workspace_at(pointer)
            .or_else(|| self.peek_at(pointer, now))
            .filter(|&workspace| !self.is_stream(workspace))
    }

    pub(super) fn flying(&self) -> Vec<WindowId> {
        self.flights.iter().map(|flight| flight.id).collect()
    }
}

impl State {
    pub(super) fn withdraw_overview_drag(&mut self, press: Press, point: Point<f64, Logical>) {
        let now = Instant::now();
        let speed = self.overview_speed();
        let spread_speed = self.spread_speed();
        let Some(overview) = self.shell.overview.as_mut() else {
            return;
        };
        overview.waiting = None;
        overview.riding = None;
        let carried = press.window.and_then(|id| {
            let window = self.shell.windows.iter().find(|window| window.id == id)?;
            overview.pose(id, now, window.pose(now))
        });
        overview.pressed = None;
        overview.mark_closing(false, speed, now);
        if let Some(workspace) = press.card {
            let reach = overview.card_reach(workspace, now);
            let (down, _) = resisted(press.pulled(point), reach);
            overview.throw(
                workspace,
                (down, 0.0),
                (None, false),
                (spread_speed, speed),
                now,
            );
            return;
        }
        let Some(id) = press.window else {
            return;
        };
        let from = press.from.map(|(workspace, _)| workspace);
        let origin = from.or_else(|| {
            self.shell
                .windows
                .iter()
                .find(|window| window.id == id)
                .map(|window| window.workspace)
        });
        let in_view = origin.is_some_and(|workspace| overview.card_shows(workspace, now));
        self.drop_on_workspace(id, from, origin, carried, in_view, false);
    }

    pub(super) fn stream_let_go(
        &mut self,
        press: Press,
        point: Point<f64, Logical>,
        carried: Option<Pose>,
    ) -> bool {
        let now = Instant::now();
        let speed = self.overview_speed();
        let spread_speed = self.spread_speed();
        let streams = &self.shell.streams;
        let Some(overview) = self.shell.overview.as_mut() else {
            return false;
        };
        if let Some(ending) = overview.stream_close_at(streams, press.at) {
            if overview.stream_close_at(streams, point) == Some(ending)
                && let Some(stream) = streams.of_workspace(ending)
            {
                stream.ask_to_disconnect();
            }
            return true;
        }
        if let Some((asked, answer)) = overview.answer_at(streams, press.at, now) {
            if let Some(answer) = answer.filter(|&answer| {
                overview.answer_at(streams, point, now) == Some((asked, Some(answer)))
            }) {
                if answer == Answer::End
                    && let Some(stream) = streams.of_workspace(asked)
                {
                    stream.end();
                }
                overview.answered(answer, (spread_speed, speed), now);
            }
            return true;
        }
        if let (Some(workspace), Some(_)) = (press.card, press.dragged) {
            overview.mark_closing(false, speed, now);
            let stream = streams.of_workspace(workspace);
            let closes = press.closes(point, now);
            let reach = overview.card_reach(workspace, now);
            let away = match stream {
                Some(stream) if closes && stream.question.is_none() => {
                    stream.ask_to_disconnect();
                    None
                }
                _ => closes.then_some(reach),
            };
            let (down, follows) = resisted(press.pulled(point), reach);
            let velocity = press.velocity.y * follows;
            let asks = stream.is_some();
            overview.throw(
                workspace,
                (down, velocity),
                (away, asks),
                (spread_speed, speed),
                now,
            );
            return true;
        }
        let Some((id, stream)) = press
            .window
            .and_then(|id| Some((id, streams.of_window(&self.shell.windows, id)?)))
        else {
            return false;
        };
        overview.mark_closing(false, speed, now);
        // Carried out of its picture in the strip.
        if press.dragged.is_some() {
            // Its client has the user confirm first, so it goes back to its
            // place instead of waiting to close.
            if press.closes(point, now) {
                stream.ask_to_disconnect();
            }
            let own = stream.workspace;
            let in_view = own.is_some_and(|workspace| overview.card_shows(workspace, now));
            self.drop_on_workspace(id, None, own, carried, in_view, false);
            return true;
        }
        if let Some(window) = self.shell.windows.iter().find(|window| window.id == id)
            && let Some(pose) = overview.pose(id, now, window.pose(now))
        {
            let width = f64::from(window.frame().size.w.max(1));
            return stream.press_lost(pose.frame, pose.frame.size.w / width, point);
        }
        false
    }

    pub(super) fn drop_on_workspace(
        &mut self,
        id: WindowId,
        from: Option<WorkspaceId>,
        workspace: Option<WorkspaceId>,
        carried: Option<Pose>,
        in_view: bool,
        grows: bool,
    ) {
        let Some(on) = self.shell.window(id).map(|window| window.workspace) else {
            return;
        };
        let shown = self.current_workspace();
        let Some(overview) = self.shell.overview.as_mut() else {
            return;
        };
        let selected = overview.selected;
        overview.flights.retain(|flight| flight.id != id);
        // Laid out again, it goes to its place from where it was let go.
        if let Some(carried) = carried.filter(|_| !grows) {
            overview.flights.push(Flight {
                id,
                motion: Motion::new(
                    Kind::Spread,
                    carried,
                    Some(carried),
                    Instant::now(),
                    f64::INFINITY,
                ),
                carried: false,
            });
        }
        let target = match workspace {
            Some(workspace) if workspace == on || !self.shell.workspaces.is_stream(workspace) => {
                workspace
            }
            _ if !self.shell.workspaces.is_stream(shown) => shown,
            _ => from.unwrap_or(on),
        };
        if target != from.unwrap_or(on) {
            self.send_to_workspace(id, target);
            self.tidy_workspaces();
        }
        if target == shown {
            if let Some(overview) = self.shell.overview.as_mut() {
                overview.landing = Some(id);
            }
            // Let go over another window, it comes before it.
            self.focus(Some(id));
            self.spread_again(if from.is_some() || on != shown {
                Some(id)
            } else {
                selected
            });
            return;
        }
        if in_view
            && !grows
            && let Some(overview) = self.shell.overview.as_mut()
        {
            overview.landing = Some(id);
        }
        if self.focused() == Some(id) {
            self.focus(self.front());
        }
        let selected = selected.filter(|&selected| selected != id);
        self.spread_again(selected.or_else(|| self.focused()));
        if grows {
            self.grow_into_place(id);
        } else if let Some(carried) = carried.filter(|_| !in_view) {
            self.fly_into_picture(id, target, carried);
        }
    }

    pub(super) fn close_dragged(&mut self, id: WindowId, carried: Option<Pose>) {
        let now = Instant::now();
        let speed = self.overview_speed();
        if let Some(overview) = self.shell.overview.as_mut() {
            overview.flights.retain(|flight| flight.id != id);
            if let Some(carried) = carried {
                overview.flights.push(Flight {
                    id,
                    motion: Motion::new(Kind::Spread, carried, Some(carried), now, f64::INFINITY),
                    carried: true,
                });
            }
            overview.closing = Some((id, now));
            overview.mark_closing(true, speed, now);
        }
        self.close(id);
    }

    pub(super) fn back_from_closing(&mut self, now: Instant) {
        let speed = self.overview_speed();
        let spread_speed = self.spread_speed();
        let Some(overview) = self.shell.overview.as_mut() else {
            return;
        };
        let Some((id, since)) = overview.closing else {
            return;
        };
        if now.saturating_duration_since(since) < CLOSE_WAIT {
            return;
        }
        overview.closing = None;
        overview.mark_closing(false, speed, now);
        let workspace = self
            .shell
            .windows
            .iter()
            .find(|window| window.id == id)
            .map(|window| window.workspace);
        if overview
            .thrown
            .as_ref()
            .is_some_and(|thrown| Some(thrown.workspace) == workspace)
        {
            overview.answered(Answer::Keep, (spread_speed, speed), now);
        }
        // Laid out again, it goes to its place from where it is held.
        for flight in &mut overview.flights {
            if flight.id == id {
                flight.carried = false;
            }
        }
        let selected = overview.selected;
        self.spread_again(selected);
    }

    pub(super) fn close_line(&self, point: Point<f64, Logical>) -> Option<f64> {
        let area = output_area(&self.output_at(point)?).to_f64();
        Some(area.loc.y + area.size.h * (1.0 - CLOSE_LINE))
    }

    fn grow_into_place(&mut self, id: WindowId) {
        let now = Instant::now();
        let speed = self.spread_speed();
        let reduced = self.shell.desktop.animations.reduced;
        let Some(place) = self
            .shell
            .overview
            .as_mut()
            .and_then(|overview| overview.places.iter_mut().find(|place| place.id == id))
        else {
            return;
        };
        let to = placed_pose(place.frame.to_f64());
        let middle = to.frame.loc + to.frame.size.downscale(2.0).to_point();
        let from = Pose {
            frame: Rectangle::new(middle, (1.0, 1.0).into()),
            ..to
        };
        place.motion = Motion::new(Kind::Spread, from, Some(to), now, speed).calmed(reduced);
    }

    fn fly_into_picture(&mut self, id: WindowId, workspace: WorkspaceId, from: Pose) {
        let now = Instant::now();
        let speed = self.overview_speed();
        let reduced = self.shell.desktop.animations.reduced;
        let Some(window) = self.shell.windows.iter().find(|window| window.id == id) else {
            return;
        };
        let frame = window.frame();
        let Some(overview) = self.shell.overview.as_mut() else {
            return;
        };
        let mut pictures = overview
            .strip
            .iter()
            .filter(|thumbnail| thumbnail.workspace == workspace);
        let Some(first) = pictures.clone().next() else {
            return;
        };
        let to = pictures
            .find_map(|thumbnail| thumbnail.picture_of(frame))
            .map_or_else(|| from.iconified(first.frame.to_i32_round()), placed_pose);
        overview.flights.retain(|flight| flight.id != id);
        overview.flights.push(Flight {
            id,
            motion: Motion::new(Kind::Spread, from, Some(to), now, speed).calmed(reduced),
            carried: false,
        });
    }

    pub(super) fn start_riding(&mut self, workspace: WorkspaceId, now: Instant) {
        let Some(overview) = self.shell.overview.as_mut() else {
            return;
        };
        if overview.dragged().is_none() {
            return;
        }
        overview.riding = overview
            .views
            .iter()
            .find(|view| view.index(workspace).is_some())
            .map(|view| Riding {
                output: view.output.clone(),
                workspace,
                offset: view.offset_at(now),
                moved: 0.0,
            });
    }

    /// Takes the pointer along with the row as it slides, so that it stays
    /// over the same spot of the workspace it waited on, and with it the
    /// window it holds; moved off that workspace's card, as up to the
    /// strip, it is left where it is put.
    pub(super) fn ride(&mut self, now: Instant) {
        let pointer = self.shell.pointer;
        let Some(overview) = self.shell.overview.as_mut() else {
            return;
        };
        let (progress, reduced) = (overview.progress(now), overview.reduced);
        let Some(riding) = overview.riding.as_mut() else {
            return;
        };
        let Some(view) = overview
            .views
            .iter()
            .find(|view| view.output == riding.output)
        else {
            overview.riding = None;
            return;
        };
        let along = -(view.offset_at(now) - riding.offset) * view.pitch(now);
        let area = output_area(&riding.output).to_f64();
        let x =
            (pointer.x + along - riding.moved).clamp(area.loc.x, area.loc.x + area.size.w - 1.0);
        let on_card = view
            .cards(progress, reduced, now)
            .iter()
            .any(|card| card.workspace == riding.workspace && card.frame.contains((x, pointer.y)));
        if !on_card {
            overview.riding = None;
            return;
        }
        riding.moved += x - pointer.x;
        if view.offset.done(now) {
            overview.riding = None;
        }
        if (x - pointer.x).abs() > f64::EPSILON {
            self.pointer_moved((x, pointer.y).into(), InputTime::now());
        }
    }
}

fn resisted(raw: f64, reach: f64) -> (f64, f64) {
    let (raw, reach) = (raw.max(0.0), reach.max(1.0));
    let follows = reach / (raw + reach);
    (raw * follows, follows * follows)
}

pub(super) fn toward_close(
    pose: Pose,
    at: Point<f64, Logical>,
    pointer: Point<f64, Logical>,
    line: Option<f64>,
) -> Pose {
    let Some(line) = line.filter(|&line| line > at.y) else {
        return pose;
    };
    let near = ((pointer.y - at.y) / (line - at.y)).clamp(0.0, 1.0);
    let scale = 1.0 - (1.0 - CLOSE_SHRINK) * near;
    Pose {
        frame: Rectangle::new(
            pointer + (pose.frame.loc - pointer).upscale(scale),
            pose.frame.size.upscale(scale),
        ),
        ..pose
    }
}
