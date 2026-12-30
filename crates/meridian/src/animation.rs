//! Windows minimizing, coming back and changing shape, and what is gone
//! fading away:
//! where a window shows on its way, as a pose drawn instead of where it is.
//! Input and clients only ever see where windows really are.

use std::{
    f64::consts::{PI, TAU},
    time::{Duration, Instant},
};

pub use meridian_motion::{Animated, MotionStyle, Spring};

use crate::geometry::{Logical, Point, Rectangle};

const DOCKED: f64 = 0.2;
const DEPTH_PEEL_CLOSED_ZOOM: f64 = 0.93;
const STYLED_CLOSED_ZOOM: f64 = 0.90;
const STACK_LIFT_GLIDE_DELAY_SECS: f64 = 0.08;
pub(crate) const ROTATION_SNAP_RAD: f64 = 0.04_f64 * PI / 180.0;

/// Where and how a window shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    /// The frame, titlebar included, in the layout.
    pub frame: Rectangle<f64, Logical>,
    pub alpha: f32,
    /// How far the corners are rounded, from square at 0 to as far as the
    /// window's are at 1.
    pub round: f64,
    /// Clockwise in-plane rotation in radians about the frame center; 0 at rest.
    pub rotation: f64,
}

impl Pose {
    /// A window as it is.
    pub fn at(frame: Rectangle<i32, Logical>, rounded: bool) -> Self {
        Self {
            frame: frame.to_f64(),
            alpha: 1.0,
            round: if rounded { 1.0 } else { 0.0 },
            rotation: 0.0,
        }
    }

    /// Small at the bottom of an output, and unseen: where a window
    /// minimizes to.
    pub fn docked(self, output: Rectangle<i32, Logical>) -> Self {
        let output = output.to_f64();
        let (w, h) = (self.frame.size.w * DOCKED, self.frame.size.h * DOCKED);
        Self {
            frame: Rectangle::new(
                (
                    output.loc.x + (output.size.w - w) / 2.0,
                    output.loc.y + output.size.h - h,
                )
                    .into(),
                (w, h).into(),
            ),
            alpha: 0.0,
            ..self
        }
    }

    /// Slightly smaller about its center and transparent: where a window or
    /// modal dialog appears from and closes toward under `style`.
    pub fn closed(self, style: MotionStyle) -> Self {
        let zoom = match style {
            MotionStyle::DepthPeel => DEPTH_PEEL_CLOSED_ZOOM,
            MotionStyle::MagneticFan | MotionStyle::StackLift => STYLED_CLOSED_ZOOM,
        };
        Self {
            frame: scale_rect_around_center(self.frame, zoom),
            alpha: 0.0,
            ..self
        }
    }

    /// Tucked above its resting frame and transparent: where a window hides
    /// when sent into a closed scratchpad under `style`.
    pub fn scratchpad_hidden(self, style: MotionStyle) -> Self {
        let (scale, lift_y) = match style {
            MotionStyle::DepthPeel => (0.94, -10.0),
            MotionStyle::MagneticFan => (0.91, -26.0),
            MotionStyle::StackLift => (0.96, -20.0),
        };
        let mut frame = scale_rect_around_center(self.frame, scale);
        frame.loc.y += lift_y;
        Self {
            frame,
            alpha: 0.0,
            ..self
        }
    }

    /// Directional exit pose when a window is sent to an inactive workspace
    /// without following (`direction < 0` left, `direction > 0` right).
    pub fn workspace_sent(self, direction: f64, style: MotionStyle) -> Self {
        let dir = if direction > 0.0 {
            1.0
        } else if direction < 0.0 {
            -1.0
        } else {
            0.0
        };
        let (scale, dx, dy) = match style {
            MotionStyle::DepthPeel => (0.92, 96.0 * dir, 0.0),
            MotionStyle::MagneticFan => (0.94, 160.0 * dir, -10.0),
            MotionStyle::StackLift => (0.95, 140.0 * dir, -18.0),
        };
        let mut frame = scale_rect_around_center(self.frame, scale);
        frame.loc.x += dx;
        frame.loc.y += dy;
        Self {
            frame,
            alpha: 0.0,
            ..self
        }
    }

    /// As large as fits in a dock's icon, keeping its shape, and unseen:
    /// where a window minimizes to when the dock says where its icon is.
    pub fn iconified(self, icon: Rectangle<i32, Logical>) -> Self {
        let icon = icon.to_f64();
        let frame = self.frame;
        let scale = (icon.size.w / frame.size.w.max(1.0)).min(icon.size.h / frame.size.h.max(1.0));
        let (w, h) = (frame.size.w * scale, frame.size.h * scale);
        Self {
            frame: Rectangle::new(
                (
                    icon.loc.x + (icon.size.w - w) / 2.0,
                    icon.loc.y + (icon.size.h - h) / 2.0,
                )
                    .into(),
                (w, h).into(),
            ),
            alpha: 0.0,
            ..self
        }
    }

    /// This much of the way to `to`, in place and in opacity by their own
    /// measures.
    pub fn toward(self, to: Self, along: f64, faded: f64) -> Self {
        let clamped = along.clamp(0.0, 1.0);
        let frame = Rectangle::new(
            (
                mix(self.frame.loc.x, to.frame.loc.x, along),
                mix(self.frame.loc.y, to.frame.loc.y, along),
            )
                .into(),
            (
                mix(self.frame.size.w, to.frame.size.w, along).max(1.0),
                mix(self.frame.size.h, to.frame.size.h, along).max(1.0),
            )
                .into(),
        );
        Self {
            frame,
            alpha: mix(f64::from(self.alpha), f64::from(to.alpha), faded) as f32,
            round: mix(self.round, to.round, clamped),
            rotation: mix(self.rotation, to.rotation, clamped),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A window that is gone, or what a drag throws away, fading where it
    /// was.
    Close,
    /// A menu that is gone, fading where it was, quicker than a window as
    /// it is smaller.
    Fade,
    Minimize,
    Restore,
    /// Maximizing, going fullscreen, tiling and back: from where the window
    /// showed into its new shape, its old picture stretched along and fading
    /// over it.
    Reshape,
    /// A floating window changing its own size: its frame glides on a spring
    /// while its content stays unstretched, revealing new area or tucking away
    /// the previous picture.
    Resize,
    /// Into the overview and out of it.
    Spread,
    /// Minimizing bent down into a dock's icon below, as through a funnel,
    /// and coming back up out of it.
    Bend,
    Unbend,
    /// A drag's icon going back where it was taken from.
    Return,
    /// A modal dialog coming over its parent, growing a little as it fades
    /// in.
    Appear,
    /// A window tucked away into a hidden scratchpad.
    ScratchpadHide,
    /// A window pulled out of the scratchpad onto the active workspace.
    ScratchpadPop,
    /// A window sent to an inactive workspace without following it.
    WorkspaceSend,
}

impl Kind {
    fn spring(self) -> Spring {
        match self {
            Self::Fade => Spring::QUICK,
            Self::Close
            | Self::Appear
            | Self::Resize
            | Self::ScratchpadHide
            | Self::ScratchpadPop
            | Self::WorkspaceSend => Spring::SWIFT,
            Self::Reshape | Self::Spread | Self::Minimize | Self::Restore | Self::Return => {
                Spring::SMOOTH
            }
            Self::Bend | Self::Unbend => Spring::SLOW,
        }
    }

    fn spring_for(self, style: MotionStyle) -> Spring {
        match self {
            // 1:1 self-resizes and opacity-only fades stay critically damped so
            // content never wobbles and opacity never clips past [0, 1].
            Self::Resize | Self::Fade => self.spring().for_style(style).critically_damped(),
            // Magic Lamp stays on its own slow curve independently of MotionStyle.
            Self::Bend | Self::Unbend => self.spring(),
            Self::Appear
            | Self::Close
            | Self::ScratchpadHide
            | Self::ScratchpadPop
            | Self::WorkspaceSend
            | Self::Reshape
            | Self::Spread
            | Self::Minimize
            | Self::Restore
            | Self::Return => self.spring().for_style(style),
        }
    }
}

/// A window on its way from how it showed to where it goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Motion {
    pub kind: Kind,
    from: Pose,
    to: Option<Pose>,
    start: Instant,
    along: Animated,
    lift: Option<Animated>,
    carried: Option<Carried>,
    shifting: Option<AnimatedRect>,
    calm: bool,
    style: MotionStyle,
    spring: Spring,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Carried {
    rate: [f64; 4],
    drift: Animated,
}

impl Motion {
    /// Plays at `speed` times the usual pace using the default [`MotionStyle`].
    pub fn new(kind: Kind, from: Pose, to: Option<Pose>, start: Instant, speed: f64) -> Self {
        Self::new_styled(kind, from, to, MotionStyle::DepthPeel, start, speed)
    }

    /// Plays at `speed` times the usual pace using `style`'s spring and
    /// choreography.
    pub fn new_styled(
        kind: Kind,
        from: Pose,
        to: Option<Pose>,
        style: MotionStyle,
        start: Instant,
        speed: f64,
    ) -> Self {
        let skip_reshape_pop =
            kind == Kind::Reshape && (from.round <= 0.0 || to.is_some_and(|to| to.round <= 0.0));
        let spring = if skip_reshape_pop && style == MotionStyle::StackLift {
            kind.spring_for(style).critically_damped().at_speed(speed)
        } else {
            kind.spring_for(style).at_speed(speed)
        };
        let delay = if skip_reshape_pop {
            Duration::ZERO
        } else {
            stack_lift_glide_delay(kind, style, speed)
        };
        let glide_start = start.checked_add(delay).unwrap_or(start);
        let along = Animated::let_go(0.0, 0.0, 1.0, spring, glide_start);
        let lift = if skip_reshape_pop {
            None
        } else {
            stack_lift_window_impulse(kind, style, speed, start)
        };
        Self {
            kind,
            from,
            to,
            start,
            along,
            lift,
            carried: None,
            shifting: None,
            calm: false,
            style,
            spring,
        }
    }

    /// Only fades when `reduced`, in the place the window goes to, or comes
    /// from.
    #[must_use]
    pub fn calmed(mut self, reduced: bool) -> Self {
        self.calm = reduced;
        if reduced {
            self.lift = None;
            self.spring = self.spring.critically_damped();
            self.along = Animated::let_go(0.0, 0.0, 1.0, self.spring, self.start);
        }
        self
    }

    /// Drops any initial detach delay and lift impulse when interrupting a
    /// motion already in flight so reversals respond immediately without
    /// stacking a second vertical pop onto an elevated pose.
    #[must_use]
    pub fn without_detach(mut self, now: Instant) -> Self {
        if self.along.start() > now {
            self.along = Animated::let_go(0.0, 0.0, 1.0, self.spring, now);
        }
        self.lift = None;
        self
    }

    /// Sets out at the `rate` its frame was going at `now`, so that a
    /// window sent elsewhere on its way is not stopped first.
    #[must_use]
    pub fn carrying(mut self, rate: [f64; 4], now: Instant) -> Self {
        if !self.calm && rate.iter().any(|side| side.abs() >= 1.0) {
            if self.along.start() > now {
                self.along = Animated::let_go(0.0, 0.0, 1.0, self.spring, now);
            }
            self.lift = None;
            self.carried = Some(Carried {
                rate,
                drift: Animated::let_go(0.0, 1.0, 0.0, self.spring, now),
            });
        }
        self
    }

    fn end(&self, now: Instant, here: Pose) -> Pose {
        let to = self.to.unwrap_or(here);
        self.shifting.map_or(to, |shifting| Pose {
            frame: shifting.value(now),
            ..to
        })
    }

    fn invisible_end(&self) -> bool {
        matches!(
            self.kind,
            Kind::Close | Kind::Minimize | Kind::Fade | Kind::ScratchpadHide | Kind::WorkspaceSend
        ) && self.to.is_some_and(|to| to.alpha <= 0.0)
    }

    fn crossed_invisible(&self, now: Instant) -> bool {
        if !self.invisible_end() {
            return false;
        }
        if self.along.value(now) >= 1.0 {
            return true;
        }
        if self.carried.is_some() || self.shifting.is_some() {
            return false;
        }
        let Some(cross) = underdamped_zero_crossing(1.0, 0.0, self.spring)
            .and_then(|dt| self.along.start().checked_add(dt))
        else {
            return false;
        };
        now >= cross
    }

    pub fn done(&self, now: Instant) -> bool {
        if self.crossed_invisible(now) {
            return true;
        }
        let travel_done = self.along.done(now)
            && self.carried.is_none_or(|carried| carried.drift.done(now))
            && self.shifting.is_none_or(|shifting| shifting.done(now));
        if !travel_done {
            return false;
        }
        self.invisible_end() || self.lift.is_none_or(|lift| lift.done(now))
    }

    /// Ends somewhere else, the end moving over to it on `spring`, so that
    /// the window does not jump as far along as it is. The end keeps the
    /// speed it has, and so keeps up with one told to be elsewhere again
    /// each frame.
    pub fn retarget(&mut self, to: Pose, spring: Spring, now: Instant) {
        if let Some(was) = self.to {
            let end = self.shifting.unwrap_or_else(|| AnimatedRect::at(was.frame));
            self.shifting = Some(end.toward(to.frame, spring, now));
        }
        self.to = Some(to);
    }

    /// Moves along with a window dragged by `by` on its way, which would
    /// otherwise trail behind the pointer until it got there.
    pub fn shift(&mut self, by: Point<f64, Logical>) {
        self.from.frame.loc += by;
        if let Some(to) = &mut self.to {
            to.frame.loc += by;
        }
        if let Some(shifting) = &mut self.shifting {
            shifting.shift(by);
        }
    }

    /// Goes back the way it came from as far as it got, and as fast as it
    /// was going, when it bends: a window going into its icon coming back
    /// out of it, or the other way. `here` is the window at rest. True when
    /// it turned.
    pub fn turn_back(&mut self, here: Pose, now: Instant) -> bool {
        let (kind, from, to) = match (self.kind, self.to) {
            (Kind::Bend, Some(_)) => (Kind::Unbend, self.end(now, here), None),
            (Kind::Unbend, _) if !self.along.done(now) => (Kind::Bend, here, Some(self.from)),
            _ => return false,
        };
        let along = Animated::let_go(
            1.0 - self.along.value(now),
            -self.along.velocity(now),
            1.0,
            self.spring,
            now,
        );
        *self = Self {
            kind,
            from,
            to,
            along,
            shifting: None,
            ..*self
        };
        true
    }

    /// How much of the window as it was still shows over it, reshaped.
    pub fn reshaping(&self, now: Instant) -> Option<f64> {
        (self.kind == Kind::Reshape).then(|| 1.0 - self.along.value(now).clamp(0.0, 1.0))
    }

    /// Whether this motion glides window bounds with unstretched 1:1 content.
    pub fn is_resize(&self) -> bool {
        self.kind == Kind::Resize && !self.calm
    }

    /// How far a window bending into its icon is, from 0 as it is to 1 in
    /// the icon, when it is.
    pub fn bent(&self, now: Instant) -> Option<f64> {
        if self.calm {
            return None;
        }
        let along = self.along.value(now).clamp(0.0, 1.0);
        match self.kind {
            Kind::Bend => Some(along),
            Kind::Unbend if !self.along.done(now) => Some(1.0 - along),
            _ => None,
        }
    }

    /// How fast the frame shows going at `now`, in a second: across, down,
    /// wider and taller.
    pub fn rate(&self, now: Instant, here: Pose) -> [f64; 4] {
        if self.calm {
            return [0.0; 4];
        }
        let (from, to) = (self.from.frame, self.end(now, here).frame);
        let going = self.along.velocity(now);
        let mut rate = [
            (to.loc.x - from.loc.x) * going,
            (to.loc.y - from.loc.y) * going,
            (to.size.w - from.size.w) * going,
            (to.size.h - from.size.h) * going,
        ];
        if let Some(shifting) = self.shifting {
            let along = self.along.value(now);
            for (side, shift_rate) in rate.iter_mut().zip(shifting.rate(now)) {
                *side += along * shift_rate;
            }
        }
        if let Some(carried) = self.carried {
            let still = carried.drift.velocity(now);
            for (side, carried) in rate.iter_mut().zip(carried.rate) {
                *side += carried * still;
            }
        }
        rate
    }

    fn faded(&self, to: Pose, along: f64) -> Pose {
        let alpha = |from: f32, to: f32| mix(f64::from(from), f64::from(to), along) as f32;
        match self.kind {
            Kind::Close
            | Kind::Fade
            | Kind::Minimize
            | Kind::Bend
            | Kind::Return
            | Kind::ScratchpadHide
            | Kind::WorkspaceSend => Pose {
                alpha: alpha(self.from.alpha, to.alpha),
                ..self.from
            },
            Kind::Restore | Kind::Unbend | Kind::Appear | Kind::ScratchpadPop => Pose {
                alpha: alpha(self.from.alpha, to.alpha),
                ..to
            },
            Kind::Spread => Pose {
                alpha: alpha(0.0, to.alpha),
                ..to
            },
            Kind::Reshape | Kind::Resize => to,
        }
    }

    /// How the window shows at `now`, given where it is.
    pub fn pose(&self, now: Instant, here: Pose) -> Pose {
        let to = self.end(now, here);
        if self.crossed_invisible(now) {
            return Pose {
                alpha: 0.0,
                rotation: 0.0,
                ..to
            };
        }
        let along = self.along.value(now);
        if self.calm {
            return self.faded(to, along.clamp(0.0, 1.0));
        }
        let faded = match self.kind {
            Kind::Close
            | Kind::Fade
            | Kind::Spread
            | Kind::Reshape
            | Kind::Resize
            | Kind::Appear
            | Kind::ScratchpadHide
            | Kind::ScratchpadPop
            | Kind::WorkspaceSend => along,
            // Fading only once it is small, and seen as soon as it comes.
            Kind::Minimize | Kind::Bend | Kind::Return => smoothstep(0.5, 1.0, along),
            Kind::Restore | Kind::Unbend => smoothstep(0.0, 0.25, along),
        };
        let mut pose = self.from.toward(to, along, faded.clamp(0.0, 1.0));
        if let Some(carried) = self.carried {
            let drifted = carried.drift.value(now);
            let [across, down, wider, taller] = carried.rate.map(|side| side * drifted);
            pose.frame.loc.x += across;
            pose.frame.loc.y += down;
            pose.frame.size.w = (pose.frame.size.w + wider).max(1.0);
            pose.frame.size.h = (pose.frame.size.h + taller).max(1.0);
        }
        apply_window_style(
            self.style,
            self.kind,
            self.from,
            to,
            along,
            self.lift.map_or(0.0, |lift| lift.value(now)),
            &mut pose,
        );
        pose
    }
}

fn stack_lift_glide_delay(kind: Kind, style: MotionStyle, speed: f64) -> Duration {
    if style != MotionStyle::StackLift
        || !speed.is_finite()
        || speed <= 0.0
        || !matches!(kind, Kind::Minimize | Kind::Reshape)
    {
        return Duration::ZERO;
    }
    Duration::try_from_secs_f64(STACK_LIFT_GLIDE_DELAY_SECS / speed.max(0.01))
        .unwrap_or(Duration::ZERO)
}

fn stack_lift_window_impulse(
    kind: Kind,
    style: MotionStyle,
    speed: f64,
    start: Instant,
) -> Option<Animated> {
    if style != MotionStyle::StackLift || !speed.is_finite() || speed <= 0.0 {
        return None;
    }
    let (response, vel) = match kind {
        Kind::Appear | Kind::Close | Kind::ScratchpadPop => (0.22, 59.0),
        Kind::Minimize | Kind::Restore | Kind::Reshape => (0.29, 44.8),
        _ => return None,
    };
    let pace = speed.max(0.01);
    let spring = Spring::new(response).at_speed(pace);
    Some(Animated::let_go(0.0, vel * pace, 0.0, spring, start))
}

fn apply_depth_peel_window(kind: Kind, bell: f64, pose: &mut Pose) {
    let scale = match kind {
        Kind::Minimize | Kind::Restore => 1.0 - 0.05 * bell,
        Kind::ScratchpadPop => 1.0 - 0.03 * bell,
        _ => return,
    };
    pose.frame = scale_rect_around_center(pose.frame, scale);
}

fn apply_stack_lift_window(kind: Kind, from: Pose, to: Pose, lift_val: f64, pose: &mut Pose) {
    let pop = lift_val.max(0.0);
    if pop <= 1e-4 {
        return;
    }
    let unrounded_reshape = kind == Kind::Reshape && (from.round <= 0.0 || to.round <= 0.0);
    if kind == Kind::ScratchpadPop {
        pose.frame = scale_rect_around_center(pose.frame, 1.0 - 0.035 * pop);
        pose.frame.loc.y -= 14.0 * pop;
    } else if !unrounded_reshape {
        pose.frame = scale_rect_around_center(pose.frame, 1.0 + 0.045 * pop);
        pose.frame.loc.y -= 14.0 * pop;
    }
}

fn apply_window_style(
    style: MotionStyle,
    kind: Kind,
    from: Pose,
    to: Pose,
    along: f64,
    lift_val: f64,
    pose: &mut Pose,
) {
    if matches!(
        kind,
        Kind::Resize | Kind::Bend | Kind::Unbend | Kind::Spread | Kind::Fade | Kind::Return
    ) {
        return;
    }
    let bell = (PI * along.clamp(0.0, 1.0)).sin();
    match style {
        MotionStyle::DepthPeel => apply_depth_peel_window(kind, bell, pose),
        MotionStyle::MagneticFan => {
            apply_magnetic_fan_window(kind, from.frame, to.frame, along, bell, pose);
        }
        MotionStyle::StackLift => apply_stack_lift_window(kind, from, to, lift_val, pose),
    }
    let snap_start = along <= 1e-4 && from.rotation.abs() < ROTATION_SNAP_RAD;
    let snap_end = (along - 1.0).abs() <= 1e-4 && to.rotation.abs() < ROTATION_SNAP_RAD;
    if snap_start || snap_end || pose.rotation.abs() < ROTATION_SNAP_RAD {
        pose.rotation = 0.0;
    }
}

fn apply_magnetic_fan_window(
    kind: Kind,
    from: Rectangle<f64, Logical>,
    to: Rectangle<f64, Logical>,
    along: f64,
    bell: f64,
    pose: &mut Pose,
) {
    const MAX_BANK_RAD: f64 = 5.0 * PI / 180.0;
    let dx = (to.loc.x + to.size.w * 0.5) - (from.loc.x + from.size.w * 0.5);
    let bank = match kind {
        Kind::Minimize | Kind::Restore => {
            let dir = if kind == Kind::Minimize { 1.0 } else { -1.0 };
            pose.frame.loc.x += 58.0 * bell * dir;
            pose.frame.loc.y -= 28.0 * bell;
            (3.2 * bell * dir).to_radians()
        }
        Kind::Appear | Kind::Close => {
            let sgn = if kind == Kind::Appear { 1.0 } else { -1.0 };
            pose.frame.loc.y += 18.0
                * if kind == Kind::Appear {
                    1.0 - along
                } else {
                    along
                };
            (1.9 * bell * sgn).to_radians()
        }
        Kind::ScratchpadHide => (-1.8 * bell).to_radians(),
        Kind::ScratchpadPop => {
            pose.frame.loc.y -= 14.0 * bell;
            (1.6 * bell).to_radians()
        }
        Kind::WorkspaceSend => {
            let dir = if dx > 1.0 {
                1.0
            } else if dx < -1.0 {
                -1.0
            } else {
                0.0
            };
            (-2.2 * bell * dir).to_radians()
        }
        Kind::Reshape => {
            let sgn = if dx >= 0.0 { 1.0 } else { -1.0 };
            pose.frame.loc.y -= 16.0 * bell;
            (1.4 * bell * sgn).to_radians()
        }
        _ => 0.0,
    };
    pose.rotation = (pose.rotation + bank).clamp(-MAX_BANK_RAD, MAX_BANK_RAD);
}

pub(crate) fn underdamped_zero_crossing(x0: f64, v0: f64, spring: Spring) -> Option<Duration> {
    let zeta = spring.damping;
    if !spring.response.is_finite()
        || spring.response <= 0.0
        || zeta <= 0.0
        || zeta >= 0.999
        || !x0.is_finite()
        || !v0.is_finite()
        || x0 <= 0.0
    {
        return None;
    }
    let omega = TAU / spring.response;
    let omega_d = omega * (1.0 - zeta * zeta).max(1e-6).sqrt();
    let b = (v0 + zeta * omega * x0) / omega_d;
    let theta = x0.atan2(-b);
    Duration::try_from_secs_f64(theta / omega_d).ok()
}

pub(crate) fn scale_rect_around(
    rect: Rectangle<f64, Logical>,
    pivot: Point<f64, Logical>,
    scale: f64,
) -> Rectangle<f64, Logical> {
    let x = pivot.x + (rect.loc.x - pivot.x) * scale;
    let y = pivot.y + (rect.loc.y - pivot.y) * scale;
    let end_x = pivot.x + (rect.loc.x + rect.size.w - pivot.x) * scale;
    let end_y = pivot.y + (rect.loc.y + rect.size.h - pivot.y) * scale;
    Rectangle::new(
        (x, y).into(),
        ((end_x - x).max(1.0), (end_y - y).max(1.0)).into(),
    )
}

pub(crate) fn scale_rect_around_center(
    rect: Rectangle<f64, Logical>,
    scale: f64,
) -> Rectangle<f64, Logical> {
    let w = (rect.size.w * scale).max(1.0);
    let h = (rect.size.h * scale).max(1.0);
    Rectangle::new(
        (
            rect.loc.x + (rect.size.w - w) * 0.5,
            rect.loc.y + (rect.size.h - h) * 0.5,
        )
            .into(),
        (w, h).into(),
    )
}

/// A rectangle on its way to where it was last sent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnimatedRect([Animated; 4]);

impl AnimatedRect {
    pub fn at(rect: Rectangle<f64, Logical>) -> Self {
        Self(Self::parts(rect).map(Animated::at))
    }

    /// Sent to `rect` from wherever it is, keeping the speed it has.
    #[must_use]
    pub fn toward(self, rect: Rectangle<f64, Logical>, spring: Spring, now: Instant) -> Self {
        let mut parts = self.0;
        for (part, to) in parts.iter_mut().zip(Self::parts(rect)) {
            *part = part.toward(to, spring, now);
        }
        Self(parts)
    }

    pub fn value(&self, now: Instant) -> Rectangle<f64, Logical> {
        let [x, y, w, h] = self.0.map(|part| part.value(now));
        Rectangle::new((x, y).into(), (w, h).into())
    }

    pub fn done(&self, now: Instant) -> bool {
        self.0.iter().all(|part| part.done(now))
    }

    /// How fast it goes at `now`, in a second: across, down, wider and
    /// taller.
    pub fn rate(&self, now: Instant) -> [f64; 4] {
        self.0.map(|part| part.velocity(now))
    }

    pub fn shift(&mut self, by: Point<f64, Logical>) {
        self.0[0] = self.0[0].shifted(by.x);
        self.0[1] = self.0[1].shifted(by.y);
    }

    fn parts(rect: Rectangle<f64, Logical>) -> [f64; 4] {
        [rect.loc.x, rect.loc.y, rect.size.w, rect.size.h]
    }
}

pub(crate) fn mix(from: f64, to: f64, along: f64) -> f64 {
    from + (to - from) * along
}

pub(crate) fn smoothstep(from: f64, to: f64, value: f64) -> f64 {
    let t = ((value - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests;
