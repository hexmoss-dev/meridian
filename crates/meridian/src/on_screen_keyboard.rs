//! The on-screen keyboard: the layer surface meridian-keyboard shows its keys
//! on, which appears immediately when opened and fades out when hidden.
//! Visibility is always manual: text-field focus, focus loss, and hardware
//! keyboard presses never open or hide it.
//!
//! A finger inward from either side edge pulls the keys in floating, leading
//! ahead of the finger until the top drag handle centers under it, then
//! tracking 1:1 in X and Y; releasing past a quarter of their width drops
//! them where released (clamped on-screen), while releasing short slides
//! them back out.
//! Dragging floating keys past a side edge slides them out and hides them.
//!
//! When docked along the full bottom edge, the room they take comes off what
//! windows fill and a floating window in use moves up just far enough to keep
//! its text cursor visible. Floating keys take no room and move no window.

use std::{
    sync::atomic::{AtomicI32, Ordering},
    time::{Duration, Instant},
};

use crate::{
    animation::{Kind, Spring},
    control::{Event, Response, Switch},
    geometry::{Logical, Point, Rectangle, Size},
    layers::{Layer, LayerSurface, layer_geometry, map_of, stacked, usable_area},
    outputs::Output,
    shell::output_area,
    state::State,
    window::WindowId,
};
use calloop::{
    RegistrationToken,
    timer::{TimeoutAction, Timer},
};
use wayland_protocols_wlr::layer_shell::v1::server::zwlr_layer_surface_v1::Anchor;
use wayland_server::{Resource, protocol::wl_surface::WlSurface};

use meridian_motion::Animated;

/// The namespace of its layer surface.
pub const NAMESPACE: &str = "keyboard";
const ABOVE_CURSOR: i32 = 16;
/// How long the keys keep a height before windows are fitted to it, so a
/// height dragged is not fitted to frame by frame.
const ROOM_SETTLES: Duration = Duration::from_millis(250);
// Bounds how long PullPhase::Settling waits for meridian-keyboard to commit
// dropped margins after the settling spring finishes.
const PULL_SETTLE_TIMEOUT: Duration = Duration::from_millis(500);
// Matches FLOATING_MARGIN.top (12) + PADDING.top (4) + TOOLBAR_HEIGHT / 2 (18)
// in meridian-keyboard so the top drag handle lands directly under the finger.
const FLOATING_HANDLE_Y: f64 = 34.0;
const PULL_STAY_SHARE: f64 = 0.25;

#[derive(Debug, Default)]
struct KeyboardRoom(AtomicI32);

/// How much of the bottom of `output` the keys take.
pub fn keyboard_room(output: &Output) -> i32 {
    output
        .user_data()
        .get::<KeyboardRoom>()
        .map_or(0, |room| room.0.load(Ordering::Relaxed))
}

#[derive(Debug)]
pub struct OnScreenKeyboard {
    shown: Animated,
    moved: Option<(WindowId, i32)>,
    roomed: Option<Output>,
    settling: Option<(RegistrationToken, i32)>,
    docked: Option<Output>,
    pull: Option<Pull>,
}

#[derive(Debug)]
enum PullPhase {
    Held {
        at: Point<f64, Logical>,
        last: Option<(Point<f64, Logical>, Instant)>,
        velocity: Point<f64, Logical>,
    },
    Settling {
        x: Animated,
        y: Animated,
        origin: Point<i32, Logical>,
        settled_at: Option<Instant>,
    },
    Placed,
    SlidingOut {
        x: Animated,
        y: f64,
    },
}

#[derive(Debug)]
struct Pull {
    output: Output,
    from_left: bool,
    phase: PullPhase,
    floated: bool,
    placed: Option<(i32, i32)>,
    committed_placed: bool,
}

fn pull_lead_x(from_left: bool, at_x: f64, width: f64, area_w: f64, max_x: f64) -> (f64, f64) {
    let came_in = if from_left { at_x } else { area_w - at_x };
    if came_in <= 0.0 {
        let x = if from_left { -width } else { area_w };
        return (x, 0.0);
    }
    let lead = width / 2.0;
    let (offset, gain) = if lead > 0.0 && came_in < lead {
        let u = came_in / lead;
        (came_in + lead * u * (2.0 - u), 1.0 + 2.0 * (1.0 - u))
    } else {
        (came_in + lead, 1.0)
    };
    let raw_x = if from_left {
        -width + offset
    } else {
        area_w - offset
    };
    if from_left && raw_x >= max_x {
        (max_x, 0.0)
    } else if !from_left && raw_x <= 0.0 {
        (0.0, 0.0)
    } else {
        (raw_x, gain)
    }
}

impl Pull {
    fn held_motion(
        &self,
        at: Point<f64, Logical>,
        size: Size<i32, Logical>,
        area: Size<i32, Logical>,
    ) -> (Point<f64, Logical>, Point<f64, Logical>) {
        let (width, height) = (f64::from(size.w), f64::from(size.h));
        let area_w = f64::from(area.w);
        let max_x = f64::from((area.w - size.w).max(0));
        let max_y = f64::from((area.h - size.h).max(0));
        let (x, gain_x) = pull_lead_x(self.from_left, at.x, width, area_w, max_x);
        let handle_y = FLOATING_HANDLE_Y.min(height / 2.0);
        let raw_y = at.y - handle_y;
        let (y, gain_y) = if raw_y <= 0.0 {
            (0.0, 0.0)
        } else if raw_y >= max_y {
            (max_y, 0.0)
        } else {
            (raw_y, 1.0)
        };
        (Point::from((x, y)), Point::from((gain_x, gain_y)))
    }

    fn held_pos(
        &self,
        at: Point<f64, Logical>,
        size: Size<i32, Logical>,
        area: Size<i32, Logical>,
    ) -> Point<f64, Logical> {
        self.held_motion(at, size, area).0
    }

    fn sliding_out(&self) -> bool {
        matches!(self.phase, PullPhase::SlidingOut { .. })
    }

    fn animating(&self, now: Instant) -> bool {
        match &self.phase {
            PullPhase::Settling { x, y, .. } => !x.done(now) || !y.done(now),
            PullPhase::SlidingOut { x, .. } => !x.done(now),
            PullPhase::Held { .. } | PullPhase::Placed => false,
        }
    }

    fn is_settled(&self, now: Instant) -> bool {
        let PullPhase::Settling {
            x, y, settled_at, ..
        } = &self.phase
        else {
            return false;
        };
        x.done(now)
            && y.done(now)
            && (self.committed_placed
                || settled_at.is_some_and(|since| now.duration_since(since) >= PULL_SETTLE_TIMEOUT))
    }

    fn draw_pos(
        &self,
        place: Rectangle<i32, Logical>,
        area: Size<i32, Logical>,
        now: Instant,
    ) -> Point<f64, Logical> {
        if self.is_settled(now) {
            return place.loc.to_f64();
        }
        match &self.phase {
            PullPhase::Held { at, .. } => self.held_pos(*at, place.size, area),
            PullPhase::Settling { x, y, .. } => Point::from((x.value(now), y.value(now))),
            PullPhase::Placed => place.loc.to_f64(),
            PullPhase::SlidingOut { x, y } => Point::from((x.value(now), *y)),
        }
    }
    fn release(
        &mut self,
        place: Rectangle<i32, Logical>,
        area: Size<i32, Logical>,
        cancelled: bool,
        settle_spring: Spring,
        dismiss_spring: Spring,
    ) {
        let PullPhase::Held { at, velocity, .. } = self.phase else {
            return;
        };
        let came_in = if self.from_left {
            at.x
        } else {
            f64::from(area.w) - at.x
        };
        let stays = !cancelled && came_in >= f64::from(place.size.w) * PULL_STAY_SHARE;
        let (draw, gain) = self.held_motion(at, place.size, area);
        let draw_velocity = Point::<f64, Logical>::from((velocity.x * gain.x, velocity.y * gain.y));
        let now = Instant::now();
        if stays {
            let final_left = (draw.x.round() as i32).clamp(0, (area.w - place.size.w).max(0));
            let final_top = (draw.y.round() as i32).clamp(0, (area.h - place.size.h).max(0));
            let final_bottom = (area.h - final_top - place.size.h).max(0);
            self.placed = Some((final_left, final_bottom));
            self.committed_placed = place.loc.x == final_left && place.loc.y == final_top;
            self.phase = PullPhase::Settling {
                x: Animated::landing(
                    draw.x,
                    draw_velocity.x,
                    f64::from(final_left),
                    settle_spring,
                    now,
                ),
                y: Animated::landing(
                    draw.y,
                    draw_velocity.y,
                    f64::from(final_top),
                    settle_spring,
                    now,
                ),
                origin: place.loc,
                settled_at: None,
            };
        } else {
            let out_x = f64::from(if self.from_left {
                -place.size.w
            } else {
                area.w
            });
            self.placed = None;
            self.committed_placed = false;
            self.phase = PullPhase::SlidingOut {
                x: Animated::landing(draw.x, draw_velocity.x, out_x, dismiss_spring, now),
                y: draw.y,
            };
        }
    }
}

impl Default for OnScreenKeyboard {
    fn default() -> Self {
        Self {
            shown: Animated::at(0.0),
            moved: None,
            roomed: None,
            settling: None,
            docked: None,
            pull: None,
        }
    }
}

impl OnScreenKeyboard {
    /// Whether the keys are up: shown, and not sliding out.
    pub fn up(&self) -> bool {
        self.shown.target() > 0.0 && !self.pull.as_ref().is_some_and(Pull::sliding_out)
    }

    pub fn animating(&self, now: Instant) -> bool {
        !self.shown.done(now) || self.pull.as_ref().is_some_and(|pull| pull.animating(now))
    }

    /// How far from their committed place the keys' `surface` on `output` are
    /// drawn at `now`, in logical pixels; none while pulled in from a side edge
    /// before they lay out floating.
    pub fn slid(
        &self,
        surface: &LayerSurface,
        output: &Output,
        now: Instant,
    ) -> Option<Point<f64, Logical>> {
        let Some(pull) = self.pull.as_ref().filter(|pull| pull.output == *output) else {
            return Some(Point::from((0.0, 0.0)));
        };
        if docked(surface) {
            return None;
        }
        let place = layer_geometry(surface)?;
        let area = output_area(&pull.output).size;
        let draw = pull.draw_pos(place, area, now);
        Some(Point::from((
            draw.x - f64::from(place.loc.x),
            draw.y - f64::from(place.loc.y),
        )))
    }

    /// Reconciles an active edge-pull against the committed keyboard layer.
    pub(crate) fn reconcile_pull(
        &mut self,
        is_docked: bool,
        geometry: Option<Rectangle<i32, Logical>>,
        now: Instant,
    ) {
        let Some(pull) = &mut self.pull else {
            return;
        };
        if is_docked {
            if pull.floated && !pull.sliding_out() {
                self.pull = None;
            }
            return;
        }
        pull.floated = true;
        if let (Some((left, bottom)), Some(place)) = (pull.placed, geometry) {
            let area = output_area(&pull.output).size;
            let top = (area.h - bottom - place.size.h).max(0);
            let moved_from_origin = matches!(
                pull.phase,
                PullPhase::Settling { origin, .. } if place.loc != origin
            );
            if (place.loc.x == left && place.loc.y == top) || moved_from_origin {
                pull.committed_placed = true;
            }
        }
        if pull.is_settled(now) {
            pull.placed = None;
            pull.phase = PullPhase::Placed;
        }
    }

    /// Lets go of keys pulled in once they are gone, or settles placed keys
    /// once their surface has committed the dropped margins.
    pub fn finish(&mut self, now: Instant) {
        let Some(pull) = &mut self.pull else {
            return;
        };
        match &mut pull.phase {
            PullPhase::SlidingOut { x, .. } if x.done(now) => {
                self.shown = Animated::at(0.0);
                self.pull = None;
            }
            PullPhase::Settling {
                x, y, settled_at, ..
            } if x.done(now) && y.done(now) => {
                let since = *settled_at.get_or_insert(now);
                if pull.committed_placed || now.duration_since(since) >= PULL_SETTLE_TIMEOUT {
                    pull.placed = None;
                    pull.phase = PullPhase::Placed;
                }
            }
            _ if self.shown.target() == 0.0 && self.shown.done(now) => {
                self.pull = None;
            }
            _ => {}
        }
    }

    /// How far it shows at `now`, fading out as it goes down.
    pub fn alpha(&self, now: Instant) -> f32 {
        self.shown.value(now).clamp(0.0, 1.0) as f32
    }

    /// Whether the keys are up docked on `output`, where the dock gives
    /// them its place.
    pub fn docked_on(&self, output: &Output) -> bool {
        self.up() && self.docked.as_ref() == Some(output)
    }

    /// How far the dock on `output` shows at `now`: not at all under keys
    /// docked there, coming back as they fade out.
    pub fn dock_alpha(&self, output: &Output, now: Instant) -> f32 {
        if self.docked.as_ref() == Some(output) {
            1.0 - self.alpha(now)
        } else {
            1.0
        }
    }
}

/// Docked along the full bottom edge of its display (false when floating).
pub fn docked(surface: &LayerSurface) -> bool {
    surface
        .asked()
        .anchor
        .contains(Anchor::Left | Anchor::Right)
}

fn set_room(output: &Output, height: i32) {
    output.user_data().insert_if_missing(KeyboardRoom::default);
    let changed = output
        .user_data()
        .get::<KeyboardRoom>()
        .is_some_and(|room| room.0.swap(height, Ordering::Relaxed) != height);
    if changed {
        map_of(output).arrange(output);
    }
}

/// Whether a layer surface shows over the lock screen: the on-screen
/// keyboard, to type the password with, when it is Meridian's own.
pub fn over_lock(surface: &LayerSurface) -> bool {
    surface.namespace() == NAMESPACE
        && surface
            .wl_surface()
            .client()
            .is_some_and(|client| crate::security::unsandboxed(&client))
}

impl State {
    pub(crate) fn keyboard_layer(&self) -> Option<LayerSurface> {
        self.shell.outputs.iter().find_map(|output| {
            stacked(&map_of(output), Layer::Overlay)
                .into_iter()
                .find(|layer| layer.namespace() == NAMESPACE)
        })
    }

    pub(crate) fn show_on_screen_keyboard(&mut self, up: bool) {
        let keyboard = &self.shell.on_screen_keyboard;
        if keyboard.up() == up || up && self.keyboard_layer().is_none() {
            return;
        }
        if !up && self.slide_keys_out() {
            self.queue_frame();
            return;
        }
        if up {
            let keyboard = &mut self.shell.on_screen_keyboard;
            keyboard.pull.take_if(|pull| pull.sliding_out());
            keyboard.shown = Animated::at(1.0);
            self.move_out_of_the_way();
            let place = self.keys_place();
            self.make_room(place);
        } else {
            let spring = self.shell.desktop.animations.spring(Spring::SWIFT);
            let keyboard = &mut self.shell.on_screen_keyboard;
            keyboard.shown = keyboard.shown.toward(0.0, spring, Instant::now());
            self.make_room(None);
            self.move_back();
        }
        self.queue_frame();
    }

    fn keyboard_output(&self) -> Option<(Output, LayerSurface)> {
        self.shell.outputs.iter().find_map(|output| {
            let layer = stacked(&map_of(output), Layer::Overlay)
                .into_iter()
                .find(|layer| layer.namespace() == NAMESPACE)?;
            Some((output.clone(), layer))
        })
    }

    fn slide_keys_out(&mut self) -> bool {
        let Some((output, layer)) = self.keyboard_output() else {
            return false;
        };
        let (Some(place), area) = (layer_geometry(&layer), output_area(&output).size) else {
            return false;
        };
        let (left, right) = (place.loc.x < 0, place.loc.x + place.size.w > area.w);
        if docked(&layer) || left == right {
            return false;
        }
        let out_x = f64::from(if left { -place.size.w } else { area.w });
        let spring = self.shell.desktop.animations.travel(Spring::SWIFT);
        self.shell.on_screen_keyboard.pull = Some(Pull {
            output,
            from_left: left,
            phase: PullPhase::SlidingOut {
                x: Animated::at(f64::from(place.loc.x)).toward(out_x, spring, Instant::now()),
                y: f64::from(place.loc.y),
            },
            floated: true,
            placed: None,
            committed_placed: false,
        });
        true
    }

    pub(crate) fn keys_pull_begin(
        &mut self,
        output: Output,
        from_left: bool,
        at: Point<f64, Logical>,
    ) {
        self.shell.on_screen_keyboard.pull = Some(Pull {
            output,
            from_left,
            phase: PullPhase::Held {
                at,
                last: Some((at, Instant::now())),
                velocity: Point::from((0.0, 0.0)),
            },
            floated: false,
            placed: None,
            committed_placed: false,
        });
        self.show_on_screen_keyboard(true);
    }

    pub(crate) fn keys_pull_follow(&mut self, at: Point<f64, Logical>) {
        let Some(pull) = self.shell.on_screen_keyboard.pull.as_mut() else {
            return;
        };
        if let PullPhase::Held {
            at: held,
            last,
            velocity,
        } = &mut pull.phase
        {
            let now = Instant::now();
            if let Some((prev, prev_time)) = *last {
                let dt = now.duration_since(prev_time).as_secs_f64();
                if dt > 0.001 {
                    let (vx, vy) = ((at.x - prev.x) / dt, (at.y - prev.y) / dt);
                    *velocity =
                        Point::from((velocity.x * 0.4 + vx * 0.6, velocity.y * 0.4 + vy * 0.6));
                }
            }
            *held = at;
            *last = Some((at, now));
            self.queue_frame();
        }
    }

    pub(crate) fn keys_pull_let_go(&mut self, cancelled: bool) {
        let layer = self.keyboard_layer();
        let settle_spring = self.shell.desktop.animations.travel(Spring::QUICK);
        let dismiss_spring = self.shell.desktop.animations.travel(Spring::SWIFT);
        let Some(pull) = self.shell.on_screen_keyboard.pull.as_mut() else {
            return;
        };
        if !matches!(pull.phase, PullPhase::Held { .. }) {
            return;
        }
        let area = output_area(&pull.output).size;
        let floating = layer.filter(|layer| !docked(layer));
        let Some(place) = floating.as_ref().and_then(layer_geometry) else {
            // Gone before they were laid out floating, they never showed.
            pull.phase = PullPhase::SlidingOut {
                x: Animated::at(0.0),
                y: 0.0,
            };
            self.queue_frame();
            return;
        };
        pull.release(place, area, cancelled, settle_spring, dismiss_spring);
        self.queue_frame();
    }

    fn keys_place(&self) -> Option<(Output, i32)> {
        if self.shell.on_screen_keyboard.pull.is_some() {
            return None;
        }
        self.shell.outputs.iter().find_map(|output| {
            let map = map_of(output);
            let layer = map
                .layers()
                .find(|layer| layer.namespace() == NAMESPACE && docked(layer))?;
            Some((output.clone(), layer_geometry(layer)?.size.h))
        })
    }

    pub(crate) fn keyboard_committed(&mut self) {
        let layer = self.keyboard_layer();
        let is_docked = layer.as_ref().is_some_and(docked);
        let geometry = layer.as_ref().and_then(layer_geometry);
        let now = Instant::now();
        self.shell
            .on_screen_keyboard
            .reconcile_pull(is_docked, geometry, now);
        let keyboard = &self.shell.on_screen_keyboard;
        if !keyboard.up() || keyboard.animating(now) {
            return;
        }
        let place = self.keys_place();
        let roomed = keyboard
            .roomed
            .as_ref()
            .map(|output| (output, keyboard_room(output)));
        if roomed == place.as_ref().map(|(output, height)| (output, *height)) {
            return;
        }
        let same_output = roomed
            .as_ref()
            .zip(place.as_ref())
            .is_some_and(|((prev, _), (next, _))| *prev == next);
        let Some(height) = place.as_ref().map(|(_, height)| *height) else {
            self.cancel_settling();
            self.move_back();
            self.make_room(None);
            self.queue_frame();
            return;
        };
        if !same_output {
            self.cancel_settling();
            self.move_out_of_the_way();
            self.make_room(place);
            self.queue_frame();
            return;
        }
        self.settle_room(height, place);
    }

    fn settle_room(&mut self, height: i32, place: Option<(Output, i32)>) {
        // Committed again only as it is drawn, it keeps the wait it started.
        match self.shell.on_screen_keyboard.settling.take() {
            Some((waiting, settling)) if settling == height => {
                self.shell.on_screen_keyboard.settling = Some((waiting, settling));
                return;
            }
            Some((waiting, _)) => self.loop_handle.remove(waiting),
            None => {}
        }
        let timer = self.loop_handle.insert_source(
            Timer::from_duration(ROOM_SETTLES),
            |_, (), state: &mut State| {
                state.shell.on_screen_keyboard.settling = None;
                if state.shell.on_screen_keyboard.up() {
                    let place = state.keys_place();
                    state.make_room(place);
                }
                TimeoutAction::Drop
            },
        );
        match timer {
            Ok(waiting) => self.shell.on_screen_keyboard.settling = Some((waiting, height)),
            Err(error) => {
                tracing::warn!("the keys' height does not settle: {error}");
                self.make_room(place);
            }
        }
    }

    fn cancel_settling(&mut self) {
        if let Some((waiting, _)) = self.shell.on_screen_keyboard.settling.take() {
            self.loop_handle.remove(waiting);
        }
    }

    fn move_out_of_the_way(&mut self) {
        let Some(id) = self.focused() else {
            return;
        };
        let Some((output, height)) = self.keys_place() else {
            return;
        };
        // A window filling its display is fitted above the keys instead.
        let Some(window) = self.shell.window(id).filter(|window| !window.fitted()) else {
            return;
        };
        // The keys up for a field of another app, as the shell's Search,
        // are not the window's to make room for.
        let app = |surface: &WlSurface| surface.client().map(|client| client.id());
        if self
            .shell
            .text_input
            .field_surface()
            .is_some_and(|field| app(field) != app(window.wl_surface()))
        {
            return;
        }
        let area = output_area(&output);
        let keys_top = area.loc.y + area.size.h - height;
        let frame = window.frame();
        let (top, bottom) = self
            .shell
            .text_input
            .cursor()
            .filter(|(surface, _)| surface == window.wl_surface())
            .and_then(|(surface, cursor)| {
                let at = self.shell.surface_origin(&surface)? + cursor.loc;
                Some((at.y, at.y + cursor.size.h + ABOVE_CURSOR))
            })
            .unwrap_or((frame.loc.y, frame.loc.y + frame.size.h));
        let highest = (top - usable_area(&output).loc.y).max(0);
        let offset = (bottom - keys_top).clamp(0, highest);
        if offset == 0 {
            return;
        }
        self.move_window_by(id, -offset);
        self.shell.on_screen_keyboard.moved = Some((id, offset));
    }

    fn move_back(&mut self) {
        let Some((id, offset)) = self.shell.on_screen_keyboard.moved.take() else {
            return;
        };
        if self.shell.window(id).is_some_and(|window| !window.fitted()) {
            self.move_window_by(id, offset);
        }
    }

    fn move_window_by(&mut self, id: WindowId, dy: i32) {
        let now = Instant::now();
        let Some(window) = self.shell.window(id) else {
            return;
        };
        let from = window.pose(now);
        let floating = window.floating;
        let Some(window) = self.shell.window_mut(id) else {
            return;
        };
        window.location += Point::from((0, dy));
        if let Some(mut floating) = floating.filter(|_| !window.fitted()) {
            floating.loc.y += dy;
            window.floating = Some(floating);
        }
        let to = window.target_pose();
        let motion = self.shell.motion(Kind::Reshape, from, Some(to));
        if let Some(window) = self.shell.window_mut(id) {
            window.set_out(motion.as_ref());
        }
    }

    fn make_room(&mut self, room: Option<(Output, i32)>) {
        let before = self.shell.on_screen_keyboard.roomed.take();
        if let Some(output) = &before {
            set_room(output, 0);
        }
        if let Some((output, height)) = &room {
            set_room(output, *height);
            self.shell.on_screen_keyboard.roomed = Some(output.clone());
            self.shell.on_screen_keyboard.docked = Some(output.clone());
        } else if self.shell.on_screen_keyboard.up() {
            self.shell.on_screen_keyboard.docked = None;
        }
        let outputs: Vec<Output> = before
            .into_iter()
            .chain(room.map(|(output, _)| output))
            .collect();
        let filling: Vec<WindowId> = self
            .shell
            .windows
            .iter()
            .filter(|window| {
                window
                    .filling()
                    .is_some_and(|output| outputs.contains(output))
            })
            .map(|window| window.id)
            .collect();
        for id in filling {
            self.refit_when_drawn(id);
        }
    }

    pub(crate) fn keyboard_gone(&mut self) {
        self.shell.on_screen_keyboard.shown = Animated::at(0.0);
        self.shell.on_screen_keyboard.pull = None;
        self.make_room(None);
        self.move_back();
    }

    pub(crate) fn on_screen_keyboard_event(&self) -> Event {
        let keyboard = &self.shell.on_screen_keyboard;
        let roomed = keyboard
            .roomed
            .as_ref()
            .filter(|_| keyboard.up())
            .map(|output| (output.name(), keyboard_room(output)));
        Event::OnScreenKeyboard {
            shown: keyboard.up(),
            available: self.keyboard_layer().is_some(),
            height: roomed.as_ref().map_or(0, |(_, height)| *height),
            output: roomed.map(|(output, _)| output),
            floating: keyboard.pull.is_some(),
            placed: keyboard
                .pull
                .as_ref()
                .filter(|_| keyboard.up())
                .and_then(|pull| pull.placed),
        }
    }

    pub(crate) fn on_screen_keyboard_matches(&self, event: &Event) -> bool {
        let Event::OnScreenKeyboard {
            shown,
            available,
            height,
            output,
            floating,
            placed,
        } = event
        else {
            return false;
        };
        let keyboard = &self.shell.on_screen_keyboard;
        let now_shown = keyboard.up();
        let roomed = keyboard.roomed.as_ref().filter(|_| now_shown);
        let same_output = match (output.as_deref(), roomed) {
            (Some(told_name), Some(now_output)) => now_output.has_name(told_name),
            (None, None) => true,
            _ => false,
        };
        let now_placed = keyboard
            .pull
            .as_ref()
            .filter(|_| now_shown)
            .and_then(|pull| pull.placed);
        *shown == now_shown
            && *available == self.keyboard_layer().is_some()
            && *height == roomed.map_or(0, keyboard_room)
            && same_output
            && *floating == keyboard.pull.is_some()
            && *placed == now_placed
    }

    pub(crate) fn on_screen_keyboard_request(&mut self, switch: Option<Switch>) -> Response {
        if let Some(switch) = switch {
            let up = self.shell.on_screen_keyboard.up();
            self.show_on_screen_keyboard(switch.apply(up));
        }
        Response::OnScreenKeyboard {
            shown: self.shell.on_screen_keyboard.up(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outputs::{Mode, PhysicalProperties, Subpixel};

    fn test_output(width: i32, height: i32) -> Output {
        let output = Output::new(
            "DSI-1".to_owned(),
            PhysicalProperties {
                size: Size::from((0, 0)),
                subpixel: Subpixel::Unknown,
                make: String::new(),
                model: String::new(),
                serial_number: String::new(),
            },
        );
        let mode = Mode {
            size: Size::from((width, height)),
            refresh: 60_000,
        };
        output.change_current_state(Some(mode), None, None, Some(Point::from((0, 0))));
        output
    }

    fn settling_keyboard(
        output: &Output,
        origin: Point<i32, Logical>,
        size: Size<i32, Logical>,
    ) -> OnScreenKeyboard {
        let area = output_area(output).size;
        let mut pull = Pull {
            output: output.clone(),
            from_left: true,
            phase: PullPhase::Held {
                at: Point::from((500.0, 260.0)),
                last: None,
                velocity: Point::from((0.0, 0.0)),
            },
            floated: true,
            placed: None,
            committed_placed: false,
        };
        let place = Rectangle::new(origin, size);
        pull.release(place, area, false, Spring::QUICK, Spring::SWIFT);
        assert!(matches!(pull.phase, PullPhase::Settling { .. }));
        OnScreenKeyboard {
            shown: Animated::at(1.0),
            pull: Some(pull),
            ..OnScreenKeyboard::default()
        }
    }

    #[test]
    fn pull_settling_completes_when_client_commits_slightly_clamped_position() {
        let output = test_output(1200, 800);
        let size = Size::from((300, 160));
        let origin = Point::from((450, 580));
        let mut osk = settling_keyboard(&output, origin, size);
        let (target_left, target_bottom) =
            osk.pull.as_ref().and_then(|p| p.placed).expect("placed");
        let target_top = 800 - target_bottom - size.h;

        // Client clamps position by 1 px differently than target (e.g. extra row / edge clamp).
        let clamped = Rectangle::new(Point::from((target_left + 1, target_top)), size);
        let after_spring = Instant::now() + Duration::from_secs(5);
        osk.reconcile_pull(false, Some(clamped), after_spring);
        osk.finish(after_spring);

        assert!(
            matches!(osk.pull.as_ref().map(|p| &p.phase), Some(PullPhase::Placed)),
            "clamped commit must leave PullPhase::Settling so subsequent drags work"
        );
    }

    #[test]
    fn pull_settling_unwedges_via_timeout_when_client_skips_apply_placed() {
        let output = test_output(1200, 800);
        let size = Size::from((300, 160));
        let origin = Point::from((450, 580));
        let mut osk = settling_keyboard(&output, origin, size);

        // First finish after spring ends (client never applied placement).
        let spring_done = Instant::now() + Duration::from_secs(5);
        // A stale commit at the pre-release origin must not prematurely clear Settling.
        osk.reconcile_pull(false, Some(Rectangle::new(origin, size)), spring_done);
        osk.finish(spring_done);
        assert!(
            matches!(
                osk.pull.as_ref().map(|p| &p.phase),
                Some(PullPhase::Settling { .. })
            ),
            "stale origin commit must hold Settling during grace window"
        );
        // After the settle grace window, Settling must transition to Placed without wedging.
        let past_timeout = spring_done + Duration::from_millis(600);
        osk.finish(past_timeout);

        assert!(
            matches!(osk.pull.as_ref().map(|p| &p.phase), Some(PullPhase::Placed)),
            "skipped apply_placed must not wedge PullPhase::Settling indefinitely"
        );
    }

    #[test]
    fn edge_pull_leads_ahead_of_finger_and_centers_drag_handle_c1_smoothly() {
        let output = test_output(1440, 900);
        let area = output_area(&output).size;
        let size = Size::from((600, 300));
        let lead = f64::from(size.w) / 2.0;
        let handle_y = 34.0;

        for from_left in [true, false] {
            let pull = Pull {
                output: output.clone(),
                from_left,
                phase: PullPhase::Placed,
                floated: true,
                placed: None,
                committed_placed: false,
            };
            let at = |came_in: f64, y: f64| {
                let x = if from_left {
                    came_in
                } else {
                    f64::from(area.w) - came_in
                };
                Point::from((x, y))
            };

            let start = pull.held_pos(at(0.0, 260.0), size, area);
            let expected_start_x = if from_left {
                -f64::from(size.w)
            } else {
                f64::from(area.w)
            };
            assert!((start.x - expected_start_x).abs() < 1e-6, "{start:?}");
            assert!((start.y - (260.0 - handle_y)).abs() < 1e-6, "{start:?}");

            // Quarter width inward: keyboard leads ahead of finger (62.5% revealed).
            let mid = pull.held_pos(at(lead / 2.0, 260.0), size, area);
            let revealed = if from_left {
                mid.x + f64::from(size.w)
            } else {
                f64::from(area.w) - mid.x
            };
            assert!(
                (revealed - 0.625 * f64::from(size.w)).abs() < 1e-6,
                "from_left={from_left}: revealed={revealed}"
            );

            // At lead = width/2 and beyond, horizontal center and drag handle track finger 1:1.
            let joined = pull.held_pos(at(lead, 260.0), size, area);
            let finger_at_lead = at(lead, 260.0);
            assert!(
                ((joined.x + f64::from(size.w) / 2.0) - finger_at_lead.x).abs() < 1e-6,
                "from_left={from_left}: {joined:?}"
            );
            assert!(
                ((joined.y + handle_y) - finger_at_lead.y).abs() < 1e-6,
                "from_left={from_left}: {joined:?}"
            );

            // C1 continuity across came_in == lead: derivative matches 1.0 on both sides.
            let eps = 1e-3;
            let before = pull.held_pos(at(lead - eps, 260.0), size, area);
            let after = pull.held_pos(at(lead + eps, 260.0), size, area);
            let sign = if from_left { 1.0 } else { -1.0 };
            let slope_before = sign * (joined.x - before.x) / eps;
            let slope_after = sign * (after.x - joined.x) / eps;
            assert!(
                (slope_before - 1.0).abs() < 1e-3 && (slope_after - 1.0).abs() < 1e-6,
                "from_left={from_left}: slopes=({slope_before}, {slope_after})"
            );
        }
    }

    #[test]
    fn edge_pull_release_uses_drawn_velocity_and_quarter_width_threshold() {
        let output = test_output(1200, 800);
        let area = output_area(&output).size;
        let size = Size::from((300, 160));
        let place = Rectangle::new(Point::from((450, 580)), size);

        // Quarter width inward stays and clamps left margin to 0.
        let mut stay = Pull {
            output: output.clone(),
            from_left: true,
            phase: PullPhase::Held {
                at: Point::from((75.0, 220.0)),
                last: None,
                velocity: Point::from((400.0, 0.0)),
            },
            floated: true,
            placed: None,
            committed_placed: false,
        };
        stay.release(place, area, false, Spring::QUICK, Spring::SWIFT);
        assert!(
            matches!(stay.phase, PullPhase::Settling { .. }),
            "quarter-width pull should stay"
        );
        assert_eq!(stay.placed, Some((0, 800 - (220 - 34) - size.h)));

        // Below quarter width dismisses with drawn velocity scaled by lead gain (2.2x at u = 0.4).
        let mut dismiss = Pull {
            output,
            from_left: true,
            phase: PullPhase::Held {
                at: Point::from((60.0, 220.0)),
                last: None,
                velocity: Point::from((-400.0, 0.0)),
            },
            floated: true,
            placed: None,
            committed_placed: false,
        };
        let draw_start = dismiss.held_pos(Point::from((60.0, 220.0)), size, area);
        dismiss.release(place, area, false, Spring::QUICK, Spring::SWIFT);
        let PullPhase::SlidingOut { x, .. } = &dismiss.phase else {
            panic!("expected SlidingOut below quarter-width threshold");
        };
        let now = Instant::now();
        let sample_at = now + Duration::from_millis(16);
        let actual_step = draw_start.x - x.value(sample_at);
        let raw_vel_step = draw_start.x
            - Animated::landing(draw_start.x, -400.0, -f64::from(size.w), Spring::SWIFT, now)
                .value(sample_at);
        assert!(
            actual_step > raw_vel_step + 4.0,
            "dismiss spring should carry drawn velocity, not raw finger velocity: actual={actual_step}, raw={raw_vel_step}"
        );
    }

    #[test]
    fn edge_pull_release_snaps_under_reduced_motion() {
        let reduced = crate::settings::Animations {
            reduced: true,
            ..crate::settings::Animations::default()
        };
        let output = test_output(1200, 800);
        let area = output_area(&output).size;
        let size = Size::from((300, 160));
        let place = Rectangle::new(Point::from((450, 580)), size);
        let mut pull = Pull {
            output,
            from_left: true,
            phase: PullPhase::Held {
                at: Point::from((60.0, 220.0)),
                last: None,
                velocity: Point::from((-400.0, 0.0)),
            },
            floated: true,
            placed: None,
            committed_placed: false,
        };
        pull.release(
            place,
            area,
            false,
            reduced.travel(Spring::QUICK),
            reduced.travel(Spring::SWIFT),
        );
        let PullPhase::SlidingOut { x, .. } = &pull.phase else {
            panic!("expected SlidingOut");
        };
        assert!(x.done(Instant::now()));
    }
}
