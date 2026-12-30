//! Per-overview enter, exit, and gesture-scrub-release channel orchestration
//! across windows, workspace strip thumbnails, and the anchored backdrop veil.

use std::time::Instant;

use crate::{
    animation::{Animated, Spring},
    scene::Id,
    settings::MotionStyle,
    window::WindowId,
};

use super::{
    Overview, Place, WorkspaceThumbnail,
    effect::{
        BackdropPose, Channel, ChannelTiming, Direction, StripPose, backdrop_pose,
        clamp_release_velocity, compose_strip_pose, reduced_timing, scrub_channel, scrub_lift,
        scrub_slope, strip_timing, veil_timing, window_timing,
    },
};

pub(super) type ReopenChannelSnapshot = (Vec<(WindowId, f64, f64, f64, f64)>, Vec<(f64, f64)>);

fn handoff_velocity(finger_velocity: Option<f64>, slope: f64) -> f64 {
    clamp_release_velocity(finger_velocity.unwrap_or(0.0) * slope)
}

fn strip_slot(strip: &[WorkspaceThumbnail], global_idx: usize) -> (usize, usize) {
    let Some(target) = strip.get(global_idx) else {
        return (0, 1);
    };
    let mut local_idx = 0;
    let mut count = 0;
    for (idx, thumb) in strip.iter().enumerate() {
        if thumb.output == target.output {
            if idx < global_idx {
                local_idx += 1;
            }
            count += 1;
        }
    }
    (local_idx, count.max(1))
}

impl Overview {
    pub(super) fn new_open(
        effect: MotionStyle,
        hero: Option<WindowId>,
        shown: Animated,
        veil: Channel,
        held: Option<f64>,
        reduced: bool,
    ) -> Self {
        Self {
            active: true,
            effect,
            direction: Direction::Enter,
            hero,
            places: Vec::new(),
            selected: None,
            pressed: None,
            shown,
            veil,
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
            strip_channels: Vec::new(),
            flights: Vec::new(),
            landing: None,
            under_pointer: None,
            hold: None,
            held,
            waiting: None,
            riding: None,
            reduced,
            laid: false,
            shell_notified: held.is_none(),
        }
    }

    pub(super) fn effective_veil_timing(&self) -> ChannelTiming {
        if self.reduced {
            reduced_timing()
        } else {
            veil_timing(self.effect)
        }
    }

    fn effective_window_timing(&self, direction: Direction, place: &Place) -> ChannelTiming {
        if self.reduced {
            return reduced_timing();
        }
        let stage = self.views[place.view].frame;
        window_timing(
            self.effect,
            direction,
            place.z_norm,
            place.is_hero,
            place.timing_center,
            stage,
        )
    }

    fn effective_strip_timing(
        &self,
        direction: Direction,
        local_idx: usize,
        count: usize,
    ) -> ChannelTiming {
        if self.reduced {
            reduced_timing()
        } else {
            strip_timing(self.effect, direction, local_idx, count)
        }
    }

    /// Whether an interactive gesture is scrubbing the overview.
    pub fn scrubbing(&self) -> bool {
        self.held.is_some()
    }

    pub(super) fn place_channels(&self, place: &Place, now: Instant) -> (f64, f64) {
        if let Some(u) = self.held {
            if self.reduced {
                return (u.clamp(0.0, 1.0), 0.0);
            }
            let timing = self.effective_window_timing(self.direction, place);
            let p = scrub_channel(self.effect, self.direction, u, timing);
            let l = scrub_lift(self.effect, self.direction, u, p);
            return (p, l);
        }
        (place.enter.value(now), place.lift.value(now))
    }

    /// Anchored full-bleed wallpaper breath (`1.0 -> 1.03`) and veil opacities.
    pub fn backdrop_pose(&self, now: Instant) -> BackdropPose {
        let veil = match self.held {
            Some(u) if self.reduced => u.clamp(0.0, 1.0),
            Some(u) => scrub_channel(self.effect, self.direction, u, self.effective_veil_timing()),
            None => self.veil.value(now),
        };
        backdrop_pose(veil, self.reduced)
    }

    /// Per-thumbnail unfurl or fan transform for `global_idx` in `self.strip`.
    pub fn strip_thumbnail_pose(&self, global_idx: usize, now: Instant) -> StripPose {
        let (local_idx, count) = strip_slot(&self.strip, global_idx);
        let tp = match self.held {
            Some(u) if self.reduced => u.clamp(0.0, 1.0),
            Some(u) => scrub_channel(
                self.effect,
                self.direction,
                u,
                self.effective_strip_timing(self.direction, local_idx, count),
            ),
            None => self
                .strip_channels
                .get(global_idx)
                .map_or_else(|| self.progress(now), |channel| channel.value(now)),
        };
        compose_strip_pose(self.effect, local_idx, count, tp, self.reduced)
    }

    fn is_hero_layer(&self, id: WindowId) -> bool {
        if self.hero == Some(id) {
            return true;
        }
        let hero_synced = self.hero.is_some_and(|hero| {
            self.places
                .iter()
                .any(|place| place.id == hero && place.is_hero)
        });
        hero_synced
            && self
                .places
                .iter()
                .any(|place| place.id == id && place.is_hero)
    }

    /// Stacking priority tier for `order_windows` (lower draws in front).
    pub fn window_layer_rank(&self, id: WindowId, now: Instant) -> u8 {
        if self.above(id, now) {
            return 0;
        }
        let exiting = !self.active || self.direction == Direction::Exit;
        let hero = self.is_hero_layer(id);
        if exiting {
            if hero {
                return if self.effect == MotionStyle::StackLift {
                    1
                } else {
                    2
                };
            }
            return 3;
        }
        if self.open_still(now) {
            if self.selected() == Some(id) {
                return 2;
            }
            return 3;
        }
        if hero {
            return 2;
        }
        3
    }

    pub(super) fn snapshot_reopen_channels(&self, now: Instant) -> ReopenChannelSnapshot {
        let places = self
            .places
            .iter()
            .map(|place| {
                (
                    place.id,
                    place.enter.value(now),
                    place.enter.velocity(now),
                    place.lift.value(now),
                    place.lift.velocity(now),
                )
            })
            .collect();
        let strip = self
            .strip_channels
            .iter()
            .map(|channel| (channel.value(now), channel.velocity(now)))
            .collect();
        (places, strip)
    }

    pub(super) fn launch_enter_channels(
        &mut self,
        prior_places: &[(WindowId, f64, f64, f64, f64)],
        prior_strip: &[(f64, f64)],
        (at, velocity): (f64, f64),
        speed: f64,
        now: Instant,
    ) {
        let held = self.held.is_some();
        let reduced = self.reduced;
        let effect = self.effect;
        for place in &mut self.places {
            let prior = prior_places.iter().find(|&&(id, ..)| id == place.id);
            let (from_p, vel_p, from_l, vel_l) = prior
                .map_or((at, velocity, 0.0, 0.0), |&(_, p, vp, l, vl)| {
                    (p, vp, l, vl)
                });
            if held {
                place.enter = Channel::at(from_p, now);
                place.lift = Channel::at(0.0, now);
                continue;
            }
            let timing = if reduced {
                reduced_timing()
            } else {
                let stage = self.views[place.view].frame;
                window_timing(
                    effect,
                    Direction::Enter,
                    place.z_norm,
                    place.is_hero,
                    place.timing_center,
                    stage,
                )
            };
            place.enter = Channel::landing(from_p, vel_p, 1.0, timing, speed, now);
            place.lift = enter_lift_channel(effect, reduced, (from_p, from_l, vel_l), speed, now);
        }
        self.launch_strip_channels(
            prior_strip,
            (at, velocity),
            1.0,
            Direction::Enter,
            1.0,
            speed,
            now,
        );
    }

    pub(super) fn launch_exit_channels(
        &mut self,
        exit_hero_ids: &[WindowId],
        scrubbed: Option<f64>,
        finger_velocity: Option<f64>,
        speed: f64,
        now: Instant,
    ) {
        let prev_dir = self.direction;
        let delay_scale = scrubbed.map_or(1.0, |u| u.clamp(0.0, 1.0));
        let (veil_from, veil_vel) = self.snapshot_veil(prev_dir, scrubbed, finger_velocity, now);
        let prior_strip = self.snapshot_strip(prev_dir, scrubbed, finger_velocity, now);
        let prior_places = self.snapshot_places(prev_dir, scrubbed, finger_velocity, now);

        self.direction = Direction::Exit;
        let reduced = self.reduced;
        let effect = self.effect;
        self.veil = Channel::landing(
            veil_from,
            veil_vel,
            0.0,
            self.effective_veil_timing(),
            speed,
            now,
        );
        for (place, (from_p, vel_p, from_l, vel_l)) in self.places.iter_mut().zip(prior_places) {
            place.is_hero = exit_hero_ids.contains(&place.id);
            let mut timing = if reduced {
                reduced_timing()
            } else {
                let stage = self.views[place.view].frame;
                window_timing(
                    effect,
                    Direction::Exit,
                    place.z_norm,
                    place.is_hero,
                    place.timing_center,
                    stage,
                )
            };
            timing.delay *= delay_scale;
            place.enter = Channel::landing(from_p, vel_p, 0.0, timing, speed, now);
            place.lift = settle_lift_channel(from_l, vel_l, 0.28, speed, now);
        }
        self.launch_strip_channels(
            &prior_strip,
            (veil_from, veil_vel),
            0.0,
            Direction::Exit,
            delay_scale,
            speed,
            now,
        );
    }

    pub(super) fn launch_release_open_channels(
        &mut self,
        scrubbed: Option<f64>,
        finger_velocity: f64,
        speed: f64,
        now: Instant,
    ) {
        let Some(u) = scrubbed else {
            return;
        };
        let prev_dir = self.direction;
        let delay_scale = (1.0 - u).clamp(0.0, 1.0);
        let (veil_from, veil_vel) =
            self.snapshot_veil(prev_dir, Some(u), Some(finger_velocity), now);
        let prior_strip = self.snapshot_strip(prev_dir, Some(u), Some(finger_velocity), now);
        let prior_places = self.snapshot_places(prev_dir, Some(u), Some(finger_velocity), now);

        self.direction = Direction::Enter;
        let reduced = self.reduced;
        let effect = self.effect;
        self.veil = Channel::landing(
            veil_from,
            veil_vel,
            1.0,
            self.effective_veil_timing(),
            speed,
            now,
        );
        for (place, (from_p, vel_p, from_l, _)) in self.places.iter_mut().zip(prior_places) {
            let mut timing = if reduced {
                reduced_timing()
            } else {
                let stage = self.views[place.view].frame;
                window_timing(
                    effect,
                    Direction::Enter,
                    place.z_norm,
                    place.is_hero,
                    place.timing_center,
                    stage,
                )
            };
            timing.delay *= delay_scale;
            place.enter = Channel::landing(from_p, vel_p, 1.0, timing, speed, now);
            place.lift = settle_lift_channel(from_l, 0.0, 0.32, speed, now);
        }
        self.launch_strip_channels(
            &prior_strip,
            (veil_from, veil_vel),
            1.0,
            Direction::Enter,
            delay_scale,
            speed,
            now,
        );
    }

    fn snapshot_veil(
        &self,
        prev_dir: Direction,
        scrubbed: Option<f64>,
        finger_velocity: Option<f64>,
        now: Instant,
    ) -> (f64, f64) {
        match scrubbed {
            Some(u) if self.reduced => (u.clamp(0.0, 1.0), handoff_velocity(finger_velocity, 1.0)),
            Some(u) => {
                let timing = self.effective_veil_timing();
                (
                    scrub_channel(self.effect, prev_dir, u, timing),
                    handoff_velocity(
                        finger_velocity,
                        scrub_slope(self.effect, prev_dir, u, timing),
                    ),
                )
            }
            None => (self.veil.value(now), self.veil.velocity(now)),
        }
    }

    fn snapshot_strip(
        &self,
        prev_dir: Direction,
        scrubbed: Option<f64>,
        finger_velocity: Option<f64>,
        now: Instant,
    ) -> Vec<(f64, f64)> {
        (0..self.strip.len())
            .map(|global_idx| match scrubbed {
                Some(u) if self.reduced => {
                    (u.clamp(0.0, 1.0), handoff_velocity(finger_velocity, 1.0))
                }
                Some(u) => {
                    let (local_idx, count) = strip_slot(&self.strip, global_idx);
                    let timing = self.effective_strip_timing(prev_dir, local_idx, count);
                    (
                        scrub_channel(self.effect, prev_dir, u, timing),
                        handoff_velocity(
                            finger_velocity,
                            scrub_slope(self.effect, prev_dir, u, timing),
                        ),
                    )
                }
                None => self
                    .strip_channels
                    .get(global_idx)
                    .map_or((self.progress(now), 0.0), |ch| {
                        (ch.value(now), ch.velocity(now))
                    }),
            })
            .collect()
    }

    fn snapshot_places(
        &self,
        prev_dir: Direction,
        scrubbed: Option<f64>,
        finger_velocity: Option<f64>,
        now: Instant,
    ) -> Vec<(f64, f64, f64, f64)> {
        self.places
            .iter()
            .map(|place| match scrubbed {
                Some(u) if self.reduced => (
                    u.clamp(0.0, 1.0),
                    handoff_velocity(finger_velocity, 1.0),
                    0.0,
                    0.0,
                ),
                Some(u) => {
                    let timing = self.effective_window_timing(prev_dir, place);
                    let p = scrub_channel(self.effect, prev_dir, u, timing);
                    let vp = handoff_velocity(
                        finger_velocity,
                        scrub_slope(self.effect, prev_dir, u, timing),
                    );
                    let l = scrub_lift(self.effect, prev_dir, u, p);
                    (p, vp, l, 0.0)
                }
                None => (
                    place.enter.value(now),
                    place.enter.velocity(now),
                    place.lift.value(now),
                    place.lift.velocity(now),
                ),
            })
            .collect()
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "launches per-thumbnail workspace strip channels for enter, exit, or scrub release"
    )]
    fn launch_strip_channels(
        &mut self,
        prior_strip: &[(f64, f64)],
        fallback: (f64, f64),
        target: f64,
        direction: Direction,
        delay_scale: f64,
        speed: f64,
        now: Instant,
    ) {
        let held = self.held.is_some();
        self.strip_channels = (0..self.strip.len())
            .map(|global_idx| {
                let (from, vel) = prior_strip.get(global_idx).copied().unwrap_or(fallback);
                if held {
                    return Channel::at(from, now);
                }
                let (local_idx, count) = strip_slot(&self.strip, global_idx);
                let mut timing = self.effective_strip_timing(direction, local_idx, count);
                timing.delay *= delay_scale;
                Channel::landing(from, vel, target, timing, speed, now)
            })
            .collect();
    }
}

fn enter_lift_channel(
    effect: MotionStyle,
    reduced: bool,
    (from_p, from_l, vel_l): (f64, f64, f64),
    speed: f64,
    now: Instant,
) -> Channel {
    if effect == MotionStyle::StackLift && !reduced && from_p < 0.25 {
        Channel::stack_lift_impulse(speed, now)
    } else {
        settle_lift_channel(from_l, vel_l, 0.65, speed, now)
    }
}

fn settle_lift_channel(from: f64, vel: f64, response: f64, speed: f64, now: Instant) -> Channel {
    if from.abs() > 1e-4 || vel.abs() > 1e-4 {
        Channel::landing(
            from,
            vel,
            0.0,
            ChannelTiming {
                delay: 0.0,
                spring: Spring::damped(response, 1.0),
            },
            speed,
            now,
        )
    } else {
        Channel::at(0.0, now)
    }
}
