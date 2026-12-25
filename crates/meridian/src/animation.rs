//! Windows minimizing, coming back and changing shape, and what is gone
//! fading away:
//! where a window shows on its way, as a pose drawn instead of where it is.
//! Input and clients only ever see where windows really are.

use std::time::Instant;

pub use meridian_motion::{Animated, Spring};

use crate::geometry::{Logical, Point, Rectangle};

const DOCKED: f64 = 0.2;
const DIALOG_ZOOM: f64 = 0.95;

/// Where and how a window shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    /// The frame, titlebar included, in the layout.
    pub frame: Rectangle<f64, Logical>,
    pub alpha: f32,
    /// How far the corners are rounded, from square at 0 to as far as the
    /// window's are at 1.
    pub round: f64,
}

impl Pose {
    /// A window as it is.
    pub fn at(frame: Rectangle<i32, Logical>, rounded: bool) -> Self {
        Self {
            frame: frame.to_f64(),
            alpha: 1.0,
            round: if rounded { 1.0 } else { 0.0 },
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

    /// A little smaller about its middle, and unseen: where a modal dialog
    /// comes from and goes to.
    pub fn shrunk(self) -> Self {
        let frame = self.frame;
        let (w, h) = (frame.size.w * DIALOG_ZOOM, frame.size.h * DIALOG_ZOOM);
        Self {
            frame: Rectangle::new(
                (
                    frame.loc.x + (frame.size.w - w) / 2.0,
                    frame.loc.y + (frame.size.h - h) / 2.0,
                )
                    .into(),
                (w, h).into(),
            ),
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
        let frame = Rectangle::new(
            (
                mix(self.frame.loc.x, to.frame.loc.x, along),
                mix(self.frame.loc.y, to.frame.loc.y, along),
            )
                .into(),
            (
                mix(self.frame.size.w, to.frame.size.w, along),
                mix(self.frame.size.h, to.frame.size.h, along),
            )
                .into(),
        );
        Self {
            frame,
            alpha: mix(f64::from(self.alpha), f64::from(to.alpha), faded) as f32,
            round: mix(self.round, to.round, along),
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
}

impl Kind {
    fn spring(self) -> Spring {
        match self {
            Self::Fade => Spring::QUICK,
            Self::Close | Self::Appear | Self::Resize => Spring::SWIFT,
            Self::Reshape | Self::Spread | Self::Minimize | Self::Restore | Self::Return => {
                Spring::SMOOTH
            }
            Self::Bend | Self::Unbend => Spring::SLOW,
        }
    }
}

/// A window on its way from how it showed to where it goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Motion {
    pub kind: Kind,
    from: Pose,
    to: Option<Pose>,
    along: Animated,
    carried: Option<Carried>,
    shifting: Option<AnimatedRect>,
    calm: bool,
    spring: Spring,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Carried {
    rate: [f64; 4],
    drift: Animated,
}

impl Motion {
    /// Plays at `speed` times the usual pace.
    pub fn new(kind: Kind, from: Pose, to: Option<Pose>, start: Instant, speed: f64) -> Self {
        let spring = kind.spring().at_speed(speed);
        let along = Animated::let_go(0.0, 0.0, 1.0, spring, start);
        Self {
            kind,
            from,
            to,
            along,
            carried: None,
            shifting: None,
            calm: false,
            spring,
        }
    }

    /// Only fades when `reduced`, in the place the window goes to, or comes
    /// from.
    #[must_use]
    pub fn calmed(mut self, reduced: bool) -> Self {
        self.calm = reduced;
        self
    }

    /// Sets out at the `rate` its frame was going at `now`, so that a
    /// window sent elsewhere on its way is not stopped first.
    #[must_use]
    pub fn carrying(mut self, rate: [f64; 4], now: Instant) -> Self {
        if !self.calm && rate.iter().any(|side| side.abs() >= 1.0) {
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

    pub fn done(&self, now: Instant) -> bool {
        self.along.done(now)
            && self.carried.is_none_or(|carried| carried.drift.done(now))
            && self.shifting.is_none_or(|shifting| shifting.done(now))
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
            Kind::Close | Kind::Fade | Kind::Minimize | Kind::Bend | Kind::Return => Pose {
                alpha: alpha(self.from.alpha, to.alpha),
                ..self.from
            },
            Kind::Restore | Kind::Unbend | Kind::Appear => Pose {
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
            | Kind::Appear => along,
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
        pose
    }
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
