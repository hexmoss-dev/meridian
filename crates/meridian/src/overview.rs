//! The overview: the windows of the workspace shown, spread out side by side
//! over their outputs and scaled down alike, to pick one from, under a strip
//! of every workspace to go to or drag a window onto. Windows stay where
//! they are for their clients and keep drawing; only where they are drawn
//! changes.

mod layout;
mod row;
mod search;
mod title;

use std::{
    hash::{DefaultHasher, Hash, Hasher},
    time::{Duration, Instant},
};

use crate::{
    animation::{Animated, Kind, Motion, Pose, Spring},
    geometry::{Logical, Point, Rectangle, Size},
    gestures::{Hold, rubber, snap},
    layers::usable_area,
    outputs::Output,
    render::stream::{CHIP_ROOM, close_button as stream_close_button},
    scene::Id,
    seat::{
        events::{AxisFrame, AxisSource, InputTime},
        keyboard::Keysym,
    },
    shell::output_area,
    state::{Shell, State},
    stream_workspaces::Streams,
    window::{Window, WindowId, center},
    workspaces::{WorkspaceId, Workspaces},
};

use self::layout::{CARD_RADIUS, card, inside, lay_out, lift, placed_pose, strip};
pub use self::row::CardShown;
use self::row::View;
pub(crate) use self::title::{DARK_INK, WHITE_INK, set_title, title_pill_rect};
pub use self::title::{TITLE_MAX_WIDTH, TITLE_PAD_X, TITLE_PAD_Y, TITLE_PILL, Title};
use meridian_vulkan::Texture;

/// How far the highlight reaches out around the selected window.
pub const HIGHLIGHT: f64 = 5.0;
/// Width of the crisp specular catchlight rim around the glass highlight halo.
pub const HIGHLIGHT_RIM: f64 = 1.5;
/// Premultiplied: white, faint.
pub const HIGHLIGHT_COLOR: [f32; 4] = [0.3, 0.3, 0.3, 0.3];
/// Premultiplied: subtle dark halo for light mode.
pub const LIGHT_HIGHLIGHT_COLOR: [f32; 4] = [0.0, 0.0, 0.0, 0.22];
const DARK_GLASS_HIGHLIGHT: [f32; 4] = [0.22, 0.23, 0.26, 0.28];
const LIGHT_GLASS_HIGHLIGHT: [f32; 4] = [0.10, 0.12, 0.16, 0.14];
const DARK_GLASS_HIGHLIGHT_RIM: [f32; 4] = [0.76, 0.78, 0.82, 0.82];
const LIGHT_GLASS_HIGHLIGHT_RIM: [f32; 4] = [0.10, 0.12, 0.16, 0.42];
const DARK_GLASS_TITLE_TRANSITION: [f32; 4] = [0.08, 0.08, 0.10, 0.72];
const LIGHT_GLASS_TITLE_TRANSITION: [f32; 4] = [0.84, 0.85, 0.88, 0.86];
/// Premultiplied black over the wallpaper blurred behind the cards.
pub const DIM_COLOR: [f32; 4] = [0.0, 0.0, 0.0, 0.4];
/// Premultiplied cool light frost over the blurred wallpaper in light mode.
pub const LIGHT_DIM_COLOR: [f32; 4] = [0.33, 0.335, 0.345, 0.36];
/// Opaque soft neutral backdrop behind the cards when glass is off in light mode.
pub const LIGHT_BACKDROP: [f32; 4] = [0.933, 0.933, 0.933, 1.0];

pub const fn backdrop_color(dark: bool, frosted: bool) -> [f32; 4] {
    match (dark, frosted) {
        (true, true) => DIM_COLOR,
        (false, true) => LIGHT_DIM_COLOR,
        (true, false) => crate::settings::BACKDROP,
        (false, false) => LIGHT_BACKDROP,
    }
}

pub const fn highlight_color(dark: bool) -> [f32; 4] {
    if dark {
        HIGHLIGHT_COLOR
    } else {
        LIGHT_HIGHLIGHT_COLOR
    }
}

pub const fn glass_highlight_fill(dark: bool) -> [f32; 4] {
    if dark {
        DARK_GLASS_HIGHLIGHT
    } else {
        LIGHT_GLASS_HIGHLIGHT
    }
}

pub const fn glass_highlight_rim(dark: bool) -> [f32; 4] {
    if dark {
        DARK_GLASS_HIGHLIGHT_RIM
    } else {
        LIGHT_GLASS_HIGHLIGHT_RIM
    }
}

pub const fn glass_title_transition_fill(dark: bool) -> [f32; 4] {
    if dark {
        DARK_GLASS_TITLE_TRANSITION
    } else {
        LIGHT_GLASS_TITLE_TRANSITION
    }
}
/// How far the ring reaches out around the workspace shown, and the one a
/// window would be dropped on.
pub const WORKSPACE_RING: f64 = 3.0;
/// Across the dot on a workspace with a window wanting attention, and how
/// far in from the corner of its picture.
pub const ATTENTION_MARK: f64 = 10.0;
pub const ATTENTION_INSET: f64 = 6.0;
/// The button closing the window the pointer is over, on its top right
/// corner: how wide, and its color, premultiplied.
pub const CLOSE_SIZE: f64 = 28.0;
const CLOSE_HOVER_GROW: f64 = 2.0;
const CLOSE_PRESS_SHRINK: f64 = 1.0;
pub const CLOSE_COLOR: [f32; 4] = [0.08, 0.08, 0.08, 0.85];
/// Pointer distance threshold that starts a window drag instead of a click.
const MIN_DRAG: f64 = 8.0;
/// How long a window is held over a card at the side before the row slides
/// over to it.
const CARRY_WAIT: Duration = meridian_motion::SPRING_LOADING;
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
/// The rim of a window that closes when let go: how wide, and its color,
/// premultiplied.
pub const CLOSE_RIM: f64 = 4.0;
pub const CLOSE_RIM_COLOR: [f32; 4] = [0.85, 0.2, 0.2, 1.0];

#[derive(Debug)]
pub struct Overview {
    /// True while open; false while animating closed as windows return.
    pub active: bool,
    places: Vec<Place>,
    selected: Option<WindowId>,
    pressed: Option<Press>,
    /// How far the dim, the highlight, the title and the strip are shown.
    pub shown: Animated,
    pub title: Option<Title>,
    title_window: Option<WindowId>,
    pub title_pill: Id,
    pub title_shadow: crate::render::shadow::SliceIds,
    pub dim: Id,
    pub highlight: Id,
    pub highlight_rim: Id,
    closer: Option<WindowId>,
    close_hovered: bool,
    stream_closer: Option<WorkspaceId>,
    pub close_button: Id,
    pub close_icon: Id,
    pub close_shadow: crate::render::shadow::SliceIds,
    rim: Animated,
    pub close_rim: Id,
    closing: Option<(WindowId, Instant)>,
    thrown: Option<Thrown>,
    views: Vec<View>,
    /// Every workspace on every output, along the top of those that have
    /// more than one.
    pub strip: Vec<WorkspaceThumbnail>,
    flights: Vec<Flight>,
    landing: Option<WindowId>,
    /// The window the pointer was last over: one is selected as the
    /// pointer comes over it, so keys can select another under it.
    under_pointer: Option<WindowId>,
    hold: Option<Hold>,
    held: Option<f64>,
    waiting: Option<(WorkspaceId, Instant)>,
    riding: Option<Riding>,
    reduced: bool,
    laid: bool,
}

#[derive(Debug)]
struct Riding {
    output: Output,
    workspace: WorkspaceId,
    offset: f64,
    moved: f64,
}

#[derive(Debug, Clone, Copy)]
struct Press {
    at: Point<f64, Logical>,
    window: Option<WindowId>,
    from: Option<(WorkspaceId, Rectangle<f64, Logical>)>,
    dragged: Option<Point<f64, Logical>>,
    closing: Option<WindowId>,
    velocity: Point<f64, Logical>,
    moved: Instant,
    line: Option<f64>,
    card: Option<WorkspaceId>,
    beside: bool,
    row: Option<Point<f64, Logical>>,
}

#[derive(Debug)]
struct Thrown {
    workspace: WorkspaceId,
    down: Animated,
    up: bool,
    asked: Animated,
}

impl Thrown {
    fn new(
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

    fn answer(&mut self, answer: Answer, (down_speed, fade_speed): (f64, f64), now: Instant) {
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
enum Answer {
    Keep,
    End,
}

impl Press {
    fn takes_row(&mut self, point: Point<f64, Logical>) -> Option<Point<f64, Logical>> {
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

    fn pulled(&self, pointer: Point<f64, Logical>) -> f64 {
        pointer.y - self.at.y
    }

    fn past(&self, pointer: Point<f64, Logical>) -> bool {
        self.line.is_some_and(|line| pointer.y >= line)
    }

    fn closes(&self, pointer: Point<f64, Logical>, now: Instant) -> bool {
        let pulled = self.velocity.y;
        let flicked = now.saturating_duration_since(self.moved) <= FLICK_RECENT
            && pulled >= FLICK_SPEED
            && pulled > 2.0 * self.velocity.x.abs();
        self.past(pointer) || flicked
    }
}

#[derive(Debug)]
struct Flight {
    id: WindowId,
    motion: Motion,
    carried: bool,
}

/// A workspace in the strip, as an output shows it.
#[derive(Debug)]
pub struct WorkspaceThumbnail {
    pub output: Output,
    pub workspace: WorkspaceId,
    pub frame: Rectangle<f64, Logical>,
    pub texture: Option<Texture>,
    /// New with each picture, for the output to see it changed.
    pub element: Id,
    pub ring: Id,
    pub ring_rim: Id,
    /// The dot of a workspace with a window wanting attention.
    pub mark: Id,
    drawn: Option<u64>,
}

impl WorkspaceThumbnail {
    pub(crate) fn picture_of(
        &self,
        frame: Rectangle<i32, Logical>,
    ) -> Option<Rectangle<f64, Logical>> {
        let area = output_area(&self.output);
        frame.overlaps(area).then(|| {
            let scale = self.frame.size.w / f64::from(area.size.w.max(1));
            Rectangle::new(
                self.frame.loc + (frame.loc - area.loc).to_f64().upscale(scale),
                frame.size.to_f64().upscale(scale),
            )
        })
    }
}

#[derive(Debug)]
struct Place {
    id: WindowId,
    frame: Rectangle<i32, Logical>,
    laid_from: Size<i32, Logical>,
    group: std::ops::Range<usize>,
    row: usize,
    workspace: WorkspaceId,
    view: usize,
    motion: Motion,
}

impl Overview {
    /// Where a window is drawn at `now`, if it is laid out; `here` is how it
    /// is at rest.
    pub fn pose(&self, id: WindowId, now: Instant, here: Pose) -> Option<Pose> {
        let carried = self.dragged() == Some(id);
        let place = self.places.iter().find(|place| place.id == id);
        let pose = self
            .flight_pose(id, now, here)
            .or_else(|| Some(self.place_pose(place?, now, here, carried)))?;
        let (frame, left) = match place {
            Some(place) => self.lowered(place.workspace, pose.frame, now),
            None => (pose.frame, 1.0),
        };
        let pose = Pose {
            frame,
            alpha: pose.alpha * left,
            ..pose
        };
        Some(match self.pressed {
            Some(Press {
                at,
                window: Some(dragged),
                from,
                dragged: Some(pointer),
                line,
                card: None,
                ..
            }) if dragged == id => {
                let pose = if from.is_none() {
                    self.near_strip(pose, here, pointer)
                } else {
                    pose
                };
                toward_close(pose, at, pointer, line)
            }
            _ => pose,
        })
    }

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

    fn mark_closing(&mut self, shown: bool, speed: f64, now: Instant) {
        let to = if shown { 1.0 } else { 0.0 };
        if (self.rim.target() - to).abs() > f64::EPSILON {
            self.rim = self.rim.toward(to, Spring::QUICK.at_speed(speed), now);
        }
    }

    fn place_pose(&self, place: &Place, now: Instant, here: Pose, carried: bool) -> Pose {
        let progress = self.progress(now);
        let view = &self.views[place.view];
        let across = if carried {
            0.0
        } else {
            view.shift(place.workspace, progress, self.reduced, now)
        };
        let placed = place.motion.pose(now, here);
        let mut pose = if self.reduced {
            Pose {
                alpha: placed.alpha * progress as f32,
                ..placed
            }
        } else {
            here.toward(placed, progress, progress)
        };
        pose.frame.loc.x += across;
        pose
    }

    /// How far the overview is open at `now`, from 0 as the desktop is to 1
    /// with the windows spread.
    pub fn progress(&self, now: Instant) -> f64 {
        self.held
            .unwrap_or_else(|| self.shown.value(now))
            .clamp(0.0, 1.0)
    }

    /// The cards of `output`'s row as they are drawn at `now`: the one in the
    /// middle grows out of the output as the overview opens, or only fades
    /// in, and the ones at its sides slide in.
    pub fn cards(&self, output: &Output, now: Instant) -> Vec<CardShown> {
        let mut cards = self.resting_cards(output, now);
        for card in &mut cards {
            let (frame, left) = self.lowered(card.workspace, card.frame, now);
            card.frame = frame;
            card.alpha *= left;
        }
        cards
    }

    fn resting_cards(&self, output: &Output, now: Instant) -> Vec<CardShown> {
        self.views
            .iter()
            .find(|view| view.output == *output)
            .map(|view| view.cards(self.progress(now), self.reduced, now))
            .unwrap_or_default()
    }

    fn resting_card(&self, workspace: WorkspaceId, now: Instant) -> Option<CardShown> {
        self.views
            .iter()
            .flat_map(|view| view.cards(self.progress(now), self.reduced, now))
            .find(|card| card.workspace == workspace)
    }

    fn lowered(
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

    fn card_reach(&self, workspace: WorkspaceId, now: Instant) -> f64 {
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

    fn answer_at(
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

    fn throw(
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

    fn answered(&mut self, answer: Answer, speeds: (f64, f64), now: Instant) {
        if let Some(thrown) = self.thrown.as_mut() {
            thrown.answer(answer, speeds, now);
        }
    }

    /// How round the cards are at `now`: square on the desktop, and as round
    /// as they get once open, or at once with reduced motion.
    pub fn card_radius(&self, now: Instant) -> f64 {
        if self.reduced {
            CARD_RADIUS
        } else {
            CARD_RADIUS * self.progress(now)
        }
    }

    /// How round a picture in the strip is: as round as the card it stands
    /// for, at its size.
    pub fn picture_radius(&self, thumbnail: &WorkspaceThumbnail) -> f64 {
        self.views
            .iter()
            .find(|view| view.output == thumbnail.output)
            .map_or(0.0, |view| {
                CARD_RADIUS * thumbnail.frame.size.w / view.frame.size.w.max(1.0)
            })
    }

    fn peek_at(&self, point: Point<f64, Logical>, now: Instant) -> Option<WorkspaceId> {
        let progress = self.progress(now);
        self.views.iter().find_map(|view| {
            let area = output_area(&view.output).to_f64();
            if !area.contains(point) {
                return None;
            }
            view.cards(progress, self.reduced, now)
                .into_iter()
                .find(|card| card.workspace != view.active && card.frame.contains(point))
                .map(|card| card.workspace)
        })
    }

    fn card_shows(&self, workspace: WorkspaceId, now: Instant) -> bool {
        let progress = self.progress(now);
        self.views.iter().any(|view| {
            let area = output_area(&view.output).to_f64();
            view.cards(progress, self.reduced, now)
                .iter()
                .any(|card| card.workspace == workspace && card.frame.overlaps(area))
        })
    }

    fn near_strip(&self, pose: Pose, here: Pose, pointer: Point<f64, Logical>) -> Pose {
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

    fn flight_pose(&self, id: WindowId, now: Instant, here: Pose) -> Option<Pose> {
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

    pub fn open_still(&self, now: Instant) -> bool {
        self.active && self.held.is_none() && self.shown.done(now)
    }

    /// Resting frame of `id` in the spread (with selection lift when selected).
    pub fn resting_frame(&self, id: WindowId) -> Option<Rectangle<f64, Logical>> {
        let place = self.places.iter().find(|place| place.id == id)?;
        let frame = place.frame.to_f64();
        Some(if self.selected == Some(id) {
            lift(frame)
        } else {
            frame
        })
    }

    pub fn close_hovered(&self) -> bool {
        self.close_hovered && self.closer().is_some()
    }

    pub fn close_pressed(&self) -> bool {
        self.pressed
            .is_some_and(|press| press.closing.is_some() && self.closer() == press.closing)
    }

    fn landing(&self, now: Instant) -> Option<WindowId> {
        self.landing.filter(|&id| {
            self.places
                .iter()
                .any(|place| place.id == id && !place.motion.done(now))
        })
    }

    pub fn selected(&self) -> Option<WindowId> {
        self.selected.filter(|_| self.active)
    }

    /// The window whose title pill is shown: the active selection (hidden
    /// while dragging a window), or the last selected window fading out as
    /// the overview closes.
    pub fn title_window(&self) -> Option<WindowId> {
        if self.dragged().is_some() {
            return None;
        }
        if self.active {
            self.selected
        } else {
            self.title_window
        }
    }

    /// Drops cached GPU thumbnails so they are redrawn on a recreated device.
    pub fn drop_gpu_caches(&mut self) {
        for thumbnail in &mut self.strip {
            thumbnail.texture = None;
            thumbnail.drawn = None;
        }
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

    fn is_shown(&self, place: &Place) -> bool {
        self.views[place.view].active == place.workspace
    }

    fn shown_places(&self) -> impl Iterator<Item = (usize, &Place)> {
        self.places
            .iter()
            .enumerate()
            .filter(|(_, place)| self.is_shown(place))
    }

    /// The windows of the workspaces shown laid out and where, without the
    /// selected one's lift.
    pub fn places(&self) -> Vec<(WindowId, Rectangle<i32, Logical>)> {
        self.shown_places()
            .map(|(_, place)| (place.id, place.frame))
            .collect()
    }

    pub fn animating(&self, now: Instant) -> bool {
        !self.shown.done(now)
            || self.held.is_some()
            || self.waiting.is_some()
            || self.views.iter().any(|view| view.moving(now))
            || self.places.iter().any(|place| !place.motion.done(now))
            || self.flights.iter().any(|flight| !flight.motion.done(now))
            || !self.rim.done(now)
            || self.closing.is_some()
            || self
                .thrown
                .as_ref()
                .is_some_and(|thrown| !thrown.down.done(now) || !thrown.asked.done(now))
    }

    /// Whether it has closed and every window is back.
    pub fn over(&self, now: Instant) -> bool {
        !self.active && !self.animating(now)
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

    fn start_drag(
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
        self.dragged()?;
        self.workspace_at(pointer)
            .or_else(|| self.peek_at(pointer, now))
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

    fn stream_close_at(
        &self,
        streams: &Streams,
        point: Point<f64, Logical>,
    ) -> Option<WorkspaceId> {
        self.strip
            .iter()
            .filter(|thumbnail| streams.of_workspace(thumbnail.workspace).is_some())
            .find(|thumbnail| stream_close_button(thumbnail.frame).contains(point))
            .map(|thumbnail| thumbnail.workspace)
    }

    fn workspace_at(&self, point: Point<f64, Logical>) -> Option<WorkspaceId> {
        self.strip
            .iter()
            .find(|thumbnail| thumbnail.frame.contains(point))
            .map(|thumbnail| thumbnail.workspace)
    }

    fn pictured_at(
        &self,
        windows: &[Window],
        workspaces: &Workspaces,
        point: Point<f64, Logical>,
    ) -> Option<(WindowId, WorkspaceId, Rectangle<f64, Logical>)> {
        let thumbnail = self
            .strip
            .iter()
            .find(|thumbnail| thumbnail.frame.contains(point))?;
        windows
            .iter()
            .rev()
            .filter(|window| workspaces.holds(window, thumbnail.workspace) && window.shown())
            .find_map(|window| {
                let pictured = thumbnail.picture_of(window.frame())?;
                pictured
                    .contains(point)
                    .then_some((window.id, thumbnail.workspace, pictured))
            })
    }

    fn flying(&self) -> Vec<WindowId> {
        self.flights.iter().map(|flight| flight.id).collect()
    }

    fn index_of(&self, id: Option<WindowId>) -> Option<usize> {
        let id = id?;
        self.places.iter().position(|place| place.id == id)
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
    pub fn toggle_overview(&mut self) {
        if self
            .shell
            .overview
            .as_ref()
            .is_some_and(|overview| overview.active)
        {
            self.close_overview(None);
        } else {
            self.open_overview();
        }
    }

    pub fn open_overview(&mut self) {
        self.start_overview(false);
    }

    pub(crate) fn open_overview_held(&mut self) {
        self.start_overview(true);
    }

    fn start_overview(&mut self, held: bool) {
        if self.locked()
            || self
                .shell
                .overview
                .as_ref()
                .is_some_and(|overview| overview.active)
        {
            return;
        }
        self.end_show_desktop();
        self.hide_scratchpad(true);
        let now = Instant::now();
        let before = self.shell.overview.take();
        let (at, velocity) = before.as_ref().map_or((0.0, 0.0), |overview| {
            (overview.progress(now), overview.shown.velocity(now))
        });
        let speed = self.overview_speed();
        let shown = overview_reopen_shown(at, velocity, held, Spring::SMOOTH.at_speed(speed), now);
        self.shell.overview = Some(Overview {
            active: true,
            places: Vec::new(),
            selected: None,
            pressed: None,
            shown,
            title: None,
            title_window: None,
            title_pill: Id::new(),
            title_shadow: Default::default(),
            dim: Id::new(),
            highlight: Id::new(),
            highlight_rim: Id::new(),
            closer: None,
            close_hovered: false,
            stream_closer: None,
            close_button: Id::new(),
            close_icon: Id::new(),
            close_shadow: Default::default(),
            rim: Animated::at(0.0),
            close_rim: Id::new(),
            closing: None,
            thrown: None,
            views: Vec::new(),
            strip: Vec::new(),
            flights: Vec::new(),
            landing: None,
            under_pointer: None,
            hold: None,
            held: held.then_some(at),
            waiting: None,
            riding: None,
            reduced: self.shell.desktop.animations.reduced,
            laid: false,
        });
        self.lay_out_overview();
        self.select(self.focused());
        self.repoint(InputTime::now());
        self.shortcuts_follow_focus(self.keyboard_focus().as_ref());
        self.shell_actions
            .activate_with("overview", Some(meridian_loop::bus::owned(true)));
        self.tty_refresh_policy();
    }

    /// Closes it, giving the keyboard to the window chosen, if any; the
    /// windows go back to where they are.
    pub fn close_overview(&mut self, chosen: Option<WindowId>) {
        self.close_overview_with(chosen, None);
    }

    fn close_overview_with(&mut self, chosen: Option<WindowId>, release: Option<(f64, f64)>) {
        let now = Instant::now();
        let speed = self.overview_speed();
        let Some(overview) = self
            .shell
            .overview
            .as_mut()
            .filter(|overview| overview.active)
        else {
            return;
        };
        if let Some(held) = overview.held.take() {
            overview.shown = Animated::at(held);
        }
        overview.active = false;
        overview.title_window = overview.selected;
        overview.selected = None;
        overview.pressed = None;
        overview.stream_closer = None;
        overview.flights.clear();
        overview.waiting = None;
        overview.riding = None;
        overview.closing = None;
        overview.thrown = None;
        overview.rim = Animated::at(0.0);
        let spring = Spring::SMOOTH.at_speed(speed);
        overview.shown = match release {
            Some((at, velocity)) => Animated::landing(at, velocity, 0.0, spring, now),
            None => overview.shown.toward(0.0, spring, now),
        };
        if let Some(chosen) = chosen {
            self.focus(Some(chosen));
        }
        self.repoint(InputTime::now());
        self.shortcuts_follow_focus(self.keyboard_focus().as_ref());
        self.shell_actions
            .activate_with("overview", Some(meridian_loop::bus::owned(false)));
        self.tty_refresh_policy();
    }

    pub(crate) fn overview_forget(&mut self, id: WindowId) {
        let Some(overview) = self
            .shell
            .overview
            .as_mut()
            .filter(|overview| overview.active)
        else {
            return;
        };
        if overview.index_of(Some(id)).is_none() {
            return;
        }
        overview.places.retain(|place| place.id != id);
        overview.flights.retain(|flight| flight.id != id);
        overview.closer.take_if(|&mut closer| closer == id);
        if overview.title_window == Some(id) {
            overview.title = None;
            overview.title_window = None;
        }
        if overview
            .closing
            .take_if(|&mut (closing, _)| closing == id)
            .is_some()
        {
            overview.rim = Animated::at(0.0);
        }
        let selected = overview.selected.take().filter(|&selected| selected != id);
        self.lay_out_overview();
        self.select(selected);
    }

    pub(crate) fn overview_hold(&mut self, progress: f64) {
        if let Some(overview) = self
            .shell
            .overview
            .as_mut()
            .filter(|overview| overview.active)
        {
            overview.held = Some(progress.clamp(0.0, 1.0));
        }
    }

    pub(crate) fn overview_let_go(&mut self, open: bool, velocity: f64) {
        let now = Instant::now();
        let speed = self.overview_speed();
        let Some(overview) = self
            .shell
            .overview
            .as_mut()
            .filter(|overview| overview.active)
        else {
            return;
        };
        let at = overview
            .held
            .take()
            .unwrap_or_else(|| overview.shown.value(now));
        let spring = Spring::SMOOTH.at_speed(speed);
        if open {
            overview.shown = Animated::landing(at, velocity, 1.0, spring, now);
        } else {
            self.close_overview_with(None, Some((at, velocity)));
        }
    }

    pub(crate) fn overview_scroll(&mut self, frame: &AxisFrame) {
        let touchpad = matches!(
            frame.source,
            Some(AxisSource::Finger | AxisSource::Continuous)
        );
        if !touchpad {
            self.scroll_workspaces(frame);
            return;
        }
        self.overview_row_move(None, frame.axis.0);
        if frame.stop.0 || frame.stop.1 {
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
        let target = snap(hold.raw, velocity, hold.start, view.last());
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

    pub(crate) fn overview_sync(&mut self) {
        let Some(overview) = self.shell.overview.as_ref() else {
            return;
        };
        let rows: Vec<_> = self
            .shell
            .outputs
            .iter()
            .filter_map(|output| {
                self.shell
                    .workspaces
                    .row(&output.name())
                    .map(|row| (output, row))
            })
            .collect();
        let current = rows.len() == overview.views.len()
            && rows
                .iter()
                .zip(&overview.views)
                .all(|((output, row), view)| {
                    view.output == **output
                        && view.area == output_area(output)
                        && view.ids == row.ids()
                        && view.active == row.active()
                })
            && overview.places.iter().all(|place| {
                self.shell
                    .window(place.id)
                    .is_none_or(|window| window.frame().size == place.laid_from)
            });
        if current {
            return;
        }
        let selected = self
            .shell
            .overview
            .as_mut()
            .and_then(|overview| overview.selected.take());
        self.lay_out_overview();
        self.select(selected);
    }

    pub(crate) fn overview_pressed(&self) -> bool {
        self.shell
            .overview
            .as_ref()
            .is_some_and(|overview| overview.active && overview.pressed.is_some())
    }

    pub(crate) fn overview_active(&self) -> bool {
        self.shell
            .overview
            .as_ref()
            .is_some_and(|overview| overview.active)
    }

    pub(crate) fn overview_hover(&mut self, point: Point<f64, Logical>) {
        self.stream_closer_follows(point);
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
                // Held over a card at the side, it waits there to slide over.
                let over = overview.peek_at(point, now);
                if over != overview.waiting.map(|(workspace, _)| workspace) {
                    overview.waiting = over.map(|workspace| (workspace, now));
                }
                return;
            }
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

    fn stream_closer_follows(&mut self, point: Point<f64, Logical>) {
        let streams = &self.shell.streams;
        let Some(overview) = self.shell.overview.as_mut() else {
            return;
        };
        let over = overview
            .strip
            .iter()
            .filter(|thumbnail| streams.of_workspace(thumbnail.workspace).is_some())
            .find(|thumbnail| {
                thumbnail.frame.contains(point)
                    || stream_close_button(thumbnail.frame).contains(point)
            })
            .map(|thumbnail| thumbnail.workspace);
        if std::mem::replace(&mut overview.stream_closer, over) != over {
            self.queue_frame();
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

    fn withdraw_overview_drag(&mut self, press: Press, point: Point<f64, Logical>) {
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
        let in_view = workspace.is_some_and(|workspace| overview.card_shows(workspace, now));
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
                // Let go on a picture in the strip, it goes from the hand and
                // grows in its place in the card peeking in, if one does.
                let grows = on_strip && in_view;
                self.drop_on_workspace(id, from, workspace, carried, in_view, grows);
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

    fn stream_let_go(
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
            self.drop_on_workspace(id, None, own, carried, true, false);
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

    pub(crate) fn overview_workspace(&mut self, workspace: WorkspaceId) {
        if self.shell.workspaces.is_active(workspace) {
            self.close_overview(None);
            return;
        }
        self.activate_workspace(workspace, None);
        let output = self
            .shell
            .workspaces
            .output_of(workspace)
            .map(str::to_owned);
        let front = output.and_then(|output| self.front_on(&output));
        self.focus(front);
        if let Some(overview) = self.shell.overview.as_mut() {
            overview.selected = None;
            overview.waiting = None;
        }
        self.lay_out_overview();
        self.select(self.focused());
    }

    fn drop_on_workspace(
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
        let target = workspace.unwrap_or(shown);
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

    fn close_dragged(&mut self, id: WindowId, carried: Option<Pose>) {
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

    fn back_from_closing(&mut self, now: Instant) {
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

    fn close_line(&self, point: Point<f64, Logical>) -> Option<f64> {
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

    fn spread_again(&mut self, selected: Option<WindowId>) {
        if let Some(overview) = self.shell.overview.as_mut() {
            overview.selected = None;
        }
        self.lay_out_overview();
        self.select(selected);
    }

    fn start_riding(&mut self, workspace: WorkspaceId, now: Instant) {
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
    fn ride(&mut self, now: Instant) {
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

    pub(crate) fn draw_overview(&mut self) {
        let now = Instant::now();
        let due = self.shell.overview.as_ref().and_then(|overview| {
            let (workspace, since) = overview.waiting?;
            (now.duration_since(since) >= CARRY_WAIT).then_some(workspace)
        });
        if let Some(workspace) = due {
            self.start_riding(workspace, now);
            self.overview_workspace(workspace);
        }
        self.ride(now);
        self.back_from_closing(now);
        if let Some(overview) = self.shell.overview.as_mut()
            && overview.landing(now).is_none()
        {
            overview.landing = None;
        }
        // What is under the pointer is found again as windows move under it
        // without it moving.
        if !self.pointer_away
            && self
                .shell
                .overview
                .as_ref()
                .is_some_and(|overview| overview.pressed.is_none())
        {
            self.overview_hover(self.shell.pointer);
        }
        let Some(mut overview) = self.shell.overview.take_if(|overview| overview.active) else {
            return;
        };
        overview
            .flights
            .retain(|flight| flight.carried || !flight.motion.done(now));
        let flying = overview.flying();
        self.lay_out_strip(&mut overview);
        let icons = self.backend.gpu().assets.theme_icons.taken();
        for thumbnail in &mut overview.strip {
            let stamp = workspace_stamp(&self.shell, thumbnail, &flying, icons);
            if thumbnail.drawn == Some(stamp) {
                continue;
            }
            let scale = thumbnail.output.current_scale();
            let size = thumbnail.frame.size.to_physical(scale).to_i32_round();
            let output = thumbnail.output.clone();
            if self.backend.gpu_mut().draw_workspace_texture(
                &mut self.shell,
                &output,
                thumbnail.workspace,
                &flying,
                size,
                &mut thumbnail.texture,
            ) {
                thumbnail.drawn = Some(stamp);
                thumbnail.element = Id::new();
            }
        }
        self.shell.overview = Some(overview);
    }

    fn lay_out_strip(&self, overview: &mut Overview) {
        let mut old = std::mem::take(&mut overview.strip);
        for output in &self.shell.outputs {
            let Some(row) = self.shell.workspaces.row(&output.name()) else {
                continue;
            };
            let ids = row.ids();
            if ids.len() < 2 {
                continue;
            }
            let frames = strip(usable_area(output), output_area(output).size, ids.len());
            for (&workspace, frame) in ids.iter().zip(frames) {
                let kept = old.iter().position(|thumbnail| {
                    thumbnail.output == *output && thumbnail.workspace == workspace
                });
                overview.strip.push(match kept {
                    Some(index) => WorkspaceThumbnail {
                        frame,
                        ..old.swap_remove(index)
                    },
                    None => WorkspaceThumbnail {
                        output: output.clone(),
                        workspace,
                        frame,
                        texture: None,
                        element: Id::new(),
                        ring: Id::new(),
                        ring_rim: Id::new(),
                        mark: Id::new(),
                        drawn: None,
                    },
                });
            }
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

    fn spread_speed(&self) -> f64 {
        if self.shell.desktop.animations.reduced {
            f64::INFINITY
        } else {
            self.overview_speed()
        }
    }

    pub(crate) fn overview_speed(&self) -> f64 {
        self.shell.desktop.animations.pace()
    }

    fn card_of(&self, output: &Output, strip: bool) -> Rectangle<f64, Logical> {
        let size = output_area(output).size;
        card(
            usable_area(output),
            size,
            strip,
            self.card_bottom_room(output),
        )
    }

    /// How far the cards keep above the foot of `output`, past what layer
    /// surfaces exclude: a margin, and more where the dock's plate reaches
    /// higher, so that it stays outside the cards and a stream's chip under
    /// its card.
    fn card_bottom_room(&self, output: &Output) -> f64 {
        let margin = f64::from(layout::MARGIN);
        let there = crate::layers::map_of(output)
            .layers()
            .any(|layer| layer.namespace() == "dock");
        if self.shell.dock_reach <= 0 || !there || self.shell.overview_hides("dock") {
            return margin;
        }
        let streamed = (self.shell.workspaces.row(&output.name()))
            .is_some_and(|row| row.ordinary() < row.ids().len());
        let gap = if streamed {
            layout::CARD_GAP.max(CHIP_ROOM)
        } else {
            layout::CARD_GAP
        };
        let (area, usable) = (output_area(output), usable_area(output));
        let excluded = (area.loc.y + area.size.h) - (usable.loc.y + usable.size.h);
        margin.max(f64::from(self.shell.dock_reach - excluded) + gap)
    }

    pub(crate) fn dock_reach_request(&mut self, reach: i32) -> crate::control::Response {
        if self.shell.dock_reach != reach {
            self.shell.dock_reach = reach;
            if self.overview_active() {
                self.lay_out_overview();
            }
        }
        crate::control::Response::Done
    }

    fn lay_out_card(
        &self,
        workspace: WorkspaceId,
        windows: Vec<(WindowId, Rectangle<i32, Logical>)>,
        frame: Rectangle<f64, Logical>,
    ) -> (Vec<Spread>, Vec<Spread>) {
        if self.shell.streams.of_workspace(workspace).is_none() {
            return self.spread_over(windows, inside(frame));
        }
        let card = frame.to_i32_round();
        let placed = windows.into_iter().map(|(id, _)| (id, card, 0)).collect();
        (placed, Vec::new())
    }

    fn spread_over(
        &self,
        windows: Vec<(WindowId, Rectangle<i32, Logical>)>,
        area: Rectangle<i32, Logical>,
    ) -> (Vec<Spread>, Vec<Spread>) {
        let (dialogs, windows): (Vec<_>, Vec<_>) = windows
            .into_iter()
            .partition(|&(id, _)| self.attached_to(id).is_some());
        let placed = lay_out(&windows, area);
        let over_parents = dialogs
            .into_iter()
            .filter_map(|(id, dialog)| {
                let parent = self.attached_to(id)?;
                let (_, placed, row) = placed.iter().find(|(placed, ..)| *placed == parent)?;
                let real = self.shell.window(parent)?.frame();
                Some((id, over_placed_parent(dialog, real, *placed), *row))
            })
            .collect();
        (placed, over_parents)
    }

    fn windows_in_card(
        &self,
        workspace: WorkspaceId,
        shown: bool,
        area: Rectangle<i32, Logical>,
    ) -> Vec<(WindowId, Rectangle<i32, Logical>)> {
        self.shell
            .windows
            .iter()
            .filter(|window| {
                if window.sticky {
                    shown
                        && self.shell.shows(window)
                        && area.to_f64().contains(center(window.frame()))
                } else {
                    window.workspace == workspace && window.shown()
                }
            })
            .map(|window| (window.id, window.frame()))
            .collect()
    }

    fn lay_out_overview(&mut self) {
        let now = Instant::now();
        let speed = self.spread_speed();
        let mut laid = Vec::new();
        let mut views = Vec::new();
        for output in &self.shell.outputs {
            let Some(row) = self.shell.workspaces.row(&output.name()) else {
                continue;
            };
            let area = output_area(output);
            let frame = self.card_of(output, row.ids().len() > 1);
            let view = views.len();
            for &workspace in row.ids() {
                let shown = workspace == row.active();
                let windows = self.windows_in_card(workspace, shown, area);
                let first = laid.len();
                let (placed, over_parents) = self.lay_out_card(workspace, windows, frame);
                let group = first..first + placed.len();
                laid.extend(
                    placed
                        .into_iter()
                        .chain(over_parents)
                        .map(|(id, frame, row)| (id, frame, group.clone(), row, workspace, view)),
                );
            }
            let ids = row.ids().to_vec();
            views.push(View::new(output.clone(), ids, row.active(), frame));
        }
        let Some(mut overview) = self.shell.overview.take() else {
            return;
        };
        for view in &mut views {
            if let Some(old) = overview.views.iter().find(|old| old.output == view.output) {
                view.follows(old, now, speed);
            }
        }
        overview.views = views;
        self.lay_out_strip(&mut overview);
        let old = std::mem::take(&mut overview.places);
        for (id, frame, group, row, workspace, view) in laid {
            let Some(window) = self.shell.windows.iter().find(|window| window.id == id) else {
                continue;
            };
            let rest = window.pose(now);
            let to = placed_pose(frame.to_f64());
            let shown = overview.views[view].active == workspace;
            // Windows there when it opens go from where they are as it
            // opens, not by a motion of their own; one let go is where it
            // was let go, in the card it goes to.
            let from = overview
                .flight_pose(id, now, rest)
                .map(|mut pose| {
                    pose.frame.loc.x -= overview.views[view].shift(
                        workspace,
                        overview.progress(now),
                        overview.reduced,
                        now,
                    );
                    pose
                })
                .or_else(|| {
                    old.iter()
                        .find(|place| place.id == id)
                        .map(|place| place.motion.pose(now, rest))
                })
                .unwrap_or(if overview.laid && shown { rest } else { to });
            // A window in the hand stays where the hand has it.
            let to = if overview.dragged() == Some(id) {
                from
            } else {
                to
            };
            overview.places.push(Place {
                id,
                frame,
                laid_from: window.frame().size,
                group,
                row,
                workspace,
                view,
                motion: Motion::new(Kind::Spread, from, Some(to), now, speed),
            });
        }
        overview.laid = true;
        self.shell.overview = Some(overview);
    }

    fn select(&mut self, id: Option<WindowId>) {
        // A window waiting on its modal dialog is picked as the dialog, which
        // stays over it.
        let id = id.map(|mut id| {
            // Bounded, should parents ever be set in a loop.
            for _ in 0..self.shell.windows.len() {
                let Some(dialog) = self
                    .shell
                    .windows
                    .iter()
                    .find(|window| self.attached_to(window.id) == Some(id))
                else {
                    break;
                };
                id = dialog.id;
            }
            id
        });
        let now = Instant::now();
        let speed = self.spread_speed();
        let look = self.shell.desktop.look.clone();
        let Some(overview) = self.shell.overview.as_mut() else {
            return;
        };
        let id = id.filter(|&id| overview.index_of(Some(id)).is_some());
        if id == overview.selected {
            return;
        }
        let previous = std::mem::replace(&mut overview.selected, id);
        let held = overview.dragged();
        for (changed, lifted) in [(previous, false), (id, true)] {
            // A window in the hand stays where the hand has it.
            if changed.is_some() && changed == held {
                continue;
            }
            let Some(index) = overview.index_of(changed) else {
                continue;
            };
            let Some(window) = self
                .shell
                .windows
                .iter()
                .find(|window| Some(window.id) == changed)
            else {
                continue;
            };
            let place = &mut overview.places[index];
            let from = place.motion.pose(now, window.pose(now));
            let frame = if lifted {
                lift(place.frame.to_f64())
            } else {
                place.frame.to_f64()
            };
            place.motion = Motion::new(Kind::Spread, from, Some(placed_pose(frame)), now, speed);
        }
        overview.title_window = id;
        overview.title = id
            .and_then(|id| self.shell.windows.iter().find(|window| window.id == id))
            .map(Window::title)
            .filter(|title| !title.is_empty())
            .map(|title| set_title(&self.shell.typesetter, &title, &look.title_font, WHITE_INK));
    }

    /// Rebuilds the selected overview window's title pill after a window title
    /// or title font change.
    pub(crate) fn refresh_overview_title(&mut self, changed: Option<WindowId>) {
        let selected = match self.shell.overview.as_ref().filter(|o| o.active) {
            Some(overview) => overview.selected,
            None => return,
        };
        let Some(id) = selected.filter(|&id| changed.is_none_or(|c| c == id)) else {
            return;
        };
        let font = self.shell.desktop.look.title_font.clone();
        let title = self
            .shell
            .windows
            .iter()
            .find(|window| window.id == id)
            .map(Window::title)
            .filter(|title| !title.is_empty())
            .map(|title| set_title(&self.shell.typesetter, &title, &font, WHITE_INK));
        if let Some(overview) = self.shell.overview.as_mut() {
            overview.title = title;
        }
    }
}

impl Shell {
    /// Whether the overview hides a layer surface of `namespace` while it
    /// is open: the shell's top bar or dock, or the desktop's icons, when the
    /// settings have it so.
    pub fn overview_hides(&self, namespace: &str) -> bool {
        let behaviour = self.desktop.behaviour;
        match namespace {
            "panel" => behaviour.overview_hides_top_bar,
            "dock" => behaviour.overview_hides_dock,
            crate::layers::DESKTOP_ICONS => !behaviour.overview_shows_desktop_icons,
            _ => false,
        }
    }

    /// How far a layer surface of `namespace` on `output` shows at `now`,
    /// faded out as far as the overview is shown when it hides it.
    pub fn layer_shown(&self, namespace: &str, output: &Output, now: Instant) -> f32 {
        let alpha = self.layer_alpha(namespace, output, now);
        match &self.overview {
            Some(overview) if self.overview_hides(namespace) => {
                (1.0 - overview.progress(now) as f32) * alpha
            }
            _ => alpha,
        }
    }

    /// How far a layer surface of `namespace` on `output` over a fullscreen
    /// window shows at `now`: as far as the overview over the window is
    /// shown, unless it hides it.
    pub fn layer_uncovered(&self, namespace: &str, output: &Output, now: Instant) -> f32 {
        match &self.overview {
            Some(overview) if !self.overview_hides(namespace) => {
                overview.progress(now) as f32 * self.layer_alpha(namespace, output, now)
            }
            _ => 0.0,
        }
    }
}

fn resisted(raw: f64, reach: f64) -> (f64, f64) {
    let (raw, reach) = (raw.max(0.0), reach.max(1.0));
    let follows = reach / (raw + reach);
    (raw * follows, follows * follows)
}

fn hash_wallpaper_and_look(shell: &Shell, hasher: &mut DefaultHasher) {
    let wallpaper = &shell.wallpaper;
    for rgba in [wallpaper.look.primary, wallpaper.look.secondary] {
        rgba.map(f32::to_bits).hash(hasher);
    }
    std::mem::discriminant(&wallpaper.look.shading).hash(hasher);
    std::mem::discriminant(&wallpaper.look.placement).hash(hasher);
    wallpaper.uri.hash(hasher);
    wallpaper
        .picture
        .as_ref()
        .map(|picture| std::sync::Arc::as_ptr(picture) as usize)
        .hash(hasher);
    let look = &shell.desktop.look;
    (
        look.dark,
        look.accent,
        look.corner_scale.to_bits(),
        look.simple_corners,
        look.colored_window_buttons,
        look.surface_tint.to_bits(),
    )
        .hash(hasher);
    look.border
        .map(|border| {
            (
                border.width,
                border.colors.map(|pair| {
                    pair.map(|grad| {
                        (
                            grad.start.map(f32::to_bits),
                            grad.end.map(f32::to_bits),
                            grad.angle.to_bits(),
                        )
                    })
                }),
            )
        })
        .hash(hasher);
}

fn workspace_stamp(
    shell: &Shell,
    thumbnail: &WorkspaceThumbnail,
    flying: &[WindowId],
    icons: u64,
) -> u64 {
    let mut hasher = DefaultHasher::new();
    let size = thumbnail.frame.size;
    let scale = thumbnail.output.current_scale();
    (size.w.to_bits(), size.h.to_bits(), scale.to_bits(), icons).hash(&mut hasher);
    hash_wallpaper_and_look(shell, &mut hasher);
    for window in shell.windows.iter().filter(|window| {
        shell.workspaces.holds(window, thumbnail.workspace)
            && window.shown()
            && !flying.contains(&window.id)
    }) {
        let at = window.frame();
        (window.id, window.commits, window.activated).hash(&mut hasher);
        (at.loc.x, at.loc.y, at.size.w, at.size.h).hash(&mut hasher);
    }
    hasher.finish()
}
fn toward_close(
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

pub fn close_button(frame: Rectangle<f64, Logical>) -> Rectangle<f64, Logical> {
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

type Spread = (WindowId, Rectangle<i32, Logical>, usize);

fn over_placed_parent(
    dialog: Rectangle<i32, Logical>,
    parent: Rectangle<i32, Logical>,
    placed: Rectangle<i32, Logical>,
) -> Rectangle<i32, Logical> {
    let scale = f64::from(placed.size.w) / f64::from(parent.size.w.max(1));
    let offset = (dialog.loc - parent.loc).to_f64().upscale(scale);
    Rectangle::new(
        placed.loc + offset.to_i32_round(),
        dialog.size.to_f64().upscale(scale).to_i32_round(),
    )
}

fn overview_reopen_shown(
    at: f64,
    velocity: f64,
    held: bool,
    spring: Spring,
    now: Instant,
) -> Animated {
    if held {
        Animated::at(at)
    } else {
        Animated::landing(at, velocity, 1.0, spring, now)
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn reopening_mid_close_preserves_closing_velocity_and_fast_flicks_do_not_overshoot() {
        let now = Instant::now();
        let spring = Spring::SMOOTH;
        // Reopening while closing preserves negative closing velocity cleanly.
        let closing = Animated::at(1.0).toward(0.0, spring, now);
        let mid = now + Duration::from_millis(60);
        let mid_pos = closing.value(mid);
        let mid_vel = closing.velocity(mid);
        assert!(mid_vel < -1.0, "expected closing velocity, got {mid_vel}");
        let reopened = overview_reopen_shown(mid_pos, mid_vel, false, spring, mid);
        assert!(
            (reopened.velocity(mid) - mid_vel).abs() < 1e-6,
            "reopen must preserve closing velocity: got {} vs {mid_vel}",
            reopened.velocity(mid)
        );
        assert!(reopened.value(mid + Duration::from_secs(2)) >= 1.0 - 1e-6);

        // Fast opening and closing gesture flicks land within [0.0, 1.0].
        let opening = Animated::landing(0.5, 30.0, 1.0, spring, now);
        let closing_flick = Animated::landing(0.5, -30.0, 0.0, spring, now);
        for step in 0..200 {
            let t = now + Duration::from_millis(step * 5);
            assert!(
                opening.value(t) <= 1.0 + 1e-9,
                "opening flick overshot 1.0: {}",
                opening.value(t)
            );
            assert!(
                closing_flick.value(t) >= -1e-9,
                "closing flick undershot 0.0: {}",
                closing_flick.value(t)
            );
        }
    }

    #[test]
    fn backdrop_and_highlight_follow_dark_and_light_theme() {
        let bits = |rgba: [f32; 4]| rgba.map(f32::to_bits);
        assert_eq!(bits(backdrop_color(true, true)), bits(DIM_COLOR));
        assert_eq!(
            bits(backdrop_color(true, false)),
            bits(crate::settings::BACKDROP)
        );
        assert_eq!(bits(backdrop_color(false, true)), bits(LIGHT_DIM_COLOR));
        assert_eq!(bits(backdrop_color(false, false)), bits(LIGHT_BACKDROP));

        // Light frosted scrim stays translucent and bright (premultiplied rgb <= alpha).
        let light_scrim = backdrop_color(false, true);
        assert!(light_scrim[3] > 0.25 && light_scrim[3] < 0.5);
        assert!(light_scrim[0] > 0.25 && light_scrim[2] <= light_scrim[3]);

        // Light opaque backdrop is bright and fully opaque.
        let light_opaque = backdrop_color(false, false);
        assert!((light_opaque[3] - 1.0).abs() < 1e-6);
        assert!(light_opaque[0] > 0.85 && light_opaque[1] > 0.85 && light_opaque[2] > 0.85);

        assert_eq!(bits(highlight_color(true)), bits(HIGHLIGHT_COLOR));
        assert_eq!(bits(highlight_color(false)), bits(LIGHT_HIGHLIGHT_COLOR));
    }

    #[test]
    fn overview_colors_stay_dark_when_shell_dark_is_enabled_in_light_mode() {
        use crate::settings::Look;
        let bits = |rgba: [f32; 4]| rgba.map(f32::to_bits);

        let light = Look {
            dark: false,
            shell_dark: false,
            ..Look::default()
        };
        let light_shell_dark = Look {
            dark: false,
            shell_dark: true,
            ..Look::default()
        };
        let dark = Look {
            dark: true,
            shell_dark: false,
            ..Look::default()
        };

        assert_eq!(
            bits(backdrop_color(light.shell_is_dark(), true)),
            bits(LIGHT_DIM_COLOR)
        );
        assert_eq!(
            bits(highlight_color(light.shell_is_dark())),
            bits(LIGHT_HIGHLIGHT_COLOR)
        );

        assert_eq!(
            bits(backdrop_color(light_shell_dark.shell_is_dark(), true)),
            bits(DIM_COLOR)
        );
        assert_eq!(
            bits(backdrop_color(light_shell_dark.shell_is_dark(), false)),
            bits(crate::settings::BACKDROP)
        );
        assert_eq!(
            bits(highlight_color(light_shell_dark.shell_is_dark())),
            bits(HIGHLIGHT_COLOR)
        );

        assert_eq!(
            bits(backdrop_color(dark.shell_is_dark(), true)),
            bits(DIM_COLOR)
        );
        assert_eq!(
            bits(highlight_color(dark.shell_is_dark())),
            bits(HIGHLIGHT_COLOR)
        );
    }

    #[test]
    fn thrown_card_snaps_slide_under_reduced_motion_while_fading_prompt() {
        let start = Instant::now();
        let mut thrown = Thrown::new(
            crate::workspaces::SCRATCHPAD,
            (120.0, 500.0),
            (Some(400.0), true),
            (f64::INFINITY, 1.0),
            start,
        );
        assert!(thrown.down.done(start));
        assert_eq!(thrown.down.value(start), 400.0);
        assert!(!thrown.asked.done(start));

        let mid = start + Duration::from_millis(80);
        assert!(thrown.asked.value(mid) > 0.1 && thrown.asked.value(mid) < 1.0);
        thrown.answer(Answer::Keep, (f64::INFINITY, 1.0), mid);
        assert!(thrown.down.done(mid));
        assert_eq!(thrown.down.value(mid), 0.0);
        assert!(!thrown.asked.done(mid));
    }

    #[test]
    fn glass_close_button_lifts_on_hover_and_highlight_tokens_adapt_to_scheme() {
        let frame = Rectangle::new((100.0, 80.0).into(), (400.0, 260.0).into());
        let rest = close_button_area(frame, false, false);
        let hovered = close_button_area(frame, true, false);
        let pressed = close_button_area(frame, true, true);
        assert_eq!(rest, close_button(frame));
        assert!(hovered.size.w > rest.size.w && hovered.size.h > rest.size.h);
        assert!(pressed.size.w < rest.size.w && pressed.size.h < rest.size.h);
        // All three states stay centered on the window's top-right corner.
        for rect in [rest, hovered, pressed] {
            let cx = rect.loc.x + rect.size.w / 2.0;
            let cy = rect.loc.y + rect.size.h / 2.0;
            assert!((cx - (frame.loc.x + frame.size.w)).abs() < 1e-6);
            assert!((cy - frame.loc.y).abs() < 1e-6);
        }
        let dark_rim = glass_highlight_rim(true);
        let light_rim = glass_highlight_rim(false);
        assert!(dark_rim[0] > 0.6 && dark_rim[3] > 0.7);
        assert!(light_rim[0] < 0.2 && light_rim[3] > 0.3);
        assert_ne!(
            glass_highlight_fill(true).map(f32::to_bits),
            glass_highlight_fill(false).map(f32::to_bits)
        );
    }

    #[test]
    fn light_backdrop_is_pure_neutral_without_blue_cast() {
        assert_eq!(
            LIGHT_BACKDROP.map(f32::to_bits),
            [0.933_f32, 0.933, 0.933, 1.0].map(f32::to_bits)
        );
    }

    #[test]
    fn workspace_stamp_changes_on_wallpaper_and_look_updates() {
        use std::sync::Arc;

        use crate::outputs::{Mode, PhysicalProperties, Subpixel};

        let output = Output::new(
            "DP-1".to_owned(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: String::new(),
                model: String::new(),
                serial_number: String::new(),
            },
        );
        let mode = Mode {
            size: (1920, 1080).into(),
            refresh: 60_000,
        };
        output.change_current_state(Some(mode), None, Some(1.0), None);
        let thumbnail = WorkspaceThumbnail {
            output,
            workspace: crate::workspaces::SCRATCHPAD,
            frame: Rectangle::new((0.0, 0.0).into(), (128.0, 72.0).into()),
            texture: None,
            element: Id::new(),
            ring: Id::new(),
            ring_rim: Id::new(),
            mark: Id::new(),
            drawn: None,
        };
        let mut shell = Shell::default();
        let base = workspace_stamp(&shell, &thumbnail, &[], 0);

        shell.wallpaper.look.primary = [0.2, 0.3, 0.4, 1.0];
        let after_color = workspace_stamp(&shell, &thumbnail, &[], 0);
        assert_ne!(
            after_color, base,
            "wallpaper primary change must bust stamp"
        );

        shell.wallpaper.uri = Some("file:///tmp/light.png".to_owned());
        let after_uri = workspace_stamp(&shell, &thumbnail, &[], 0);
        assert_ne!(
            after_uri, after_color,
            "wallpaper uri change must bust stamp"
        );

        shell.wallpaper.picture = Some(Arc::new(crate::wallpaper::Picture::new(
            1,
            1,
            vec![255, 255, 255, 255],
        )));
        let after_pic = workspace_stamp(&shell, &thumbnail, &[], 0);
        assert_ne!(after_pic, after_uri, "decoded picture swap must bust stamp");

        shell.desktop.look.dark = true;
        let after_dark = workspace_stamp(&shell, &thumbnail, &[], 0);
        assert_ne!(after_dark, after_pic, "dark toggle must bust stamp");

        shell.desktop.look.accent = 0xff0000;
        let after_accent = workspace_stamp(&shell, &thumbnail, &[], 0);
        assert_ne!(after_accent, after_dark, "accent change must bust stamp");

        shell.desktop.look.corner_scale = 2.0;
        let after_corner = workspace_stamp(&shell, &thumbnail, &[], 0);
        assert_ne!(
            after_corner, after_accent,
            "corner_scale change must bust stamp"
        );

        shell.desktop.look.simple_corners = true;
        let after_simple = workspace_stamp(&shell, &thumbnail, &[], 0);
        assert_ne!(
            after_simple, after_corner,
            "simple_corners toggle must bust stamp"
        );
    }

    #[test]
    fn title_window_hides_while_dragging_and_persists_during_close_fade() {
        let mut overview = Overview {
            active: true,
            places: Vec::new(),
            selected: Some(WindowId(7)),
            pressed: None,
            shown: Animated::at(1.0),
            title: None,
            title_window: Some(WindowId(7)),
            title_pill: Id::new(),
            title_shadow: Default::default(),
            dim: Id::new(),
            highlight: Id::new(),
            highlight_rim: Id::new(),
            closer: None,
            close_hovered: false,
            stream_closer: None,
            close_button: Id::new(),
            close_icon: Id::new(),
            close_shadow: Default::default(),
            rim: Animated::at(0.0),
            close_rim: Id::new(),
            closing: None,
            thrown: None,
            views: Vec::new(),
            strip: Vec::new(),
            flights: Vec::new(),
            landing: None,
            under_pointer: None,
            hold: None,
            held: None,
            waiting: None,
            riding: None,
            reduced: false,
            laid: true,
        };
        assert_eq!(overview.title_window(), Some(WindowId(7)));

        overview.pressed = Some(Press {
            at: Point::default(),
            window: Some(WindowId(7)),
            from: None,
            dragged: Some(Point::from((40.0, 20.0))),
            closing: None,
            velocity: Point::default(),
            moved: Instant::now(),
            line: None,
            card: None,
            beside: false,
            row: None,
        });
        assert_eq!(
            overview.title_window(),
            None,
            "title pill must hide while dragging a window"
        );

        overview.pressed = None;
        overview.active = false;
        overview.selected = None;
        assert_eq!(
            overview.title_window(),
            Some(WindowId(7)),
            "title pill must remain available to fade out during close"
        );
    }
}
