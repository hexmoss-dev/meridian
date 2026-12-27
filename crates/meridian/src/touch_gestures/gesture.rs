use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use calloop::RegistrationToken;

use crate::{
    geometry::{Logical, Point, Rectangle},
    outputs::Output,
    seat::events::InputTime,
};

pub(super) const BAND: f64 = 20.0;
/// Side-edge strip for pulling out the on-screen keyboard so edge scrollbars
/// are not held back by edge-pull detection.
pub(super) const KEYS_EDGE_BAND: f64 = 12.0;
/// Bottom bezel capture strip used while an Always-visible bottom dock is shown
/// so touches and drags on dock icons are not intercepted.
pub(super) const BEZEL_BAND: f64 = 8.0;
/// How far a finger on the edge goes before it is known what it does:
/// past how far a tap may stray.
pub(crate) const DECIDING: f64 = 12.0;
const SWIPE_DECIDING: f64 = 16.0;
const PINCH_DECIDING: f64 = 24.0;
const PINCH_SCALE_DECIDING: f64 = 0.14;
const PINCH_DOMINANCE: f64 = 1.5;
const PINCH_MAX_COHERENCE: f64 = 0.80;
pub(super) const RESTING: Duration = Duration::from_millis(300);
/// Grace window for a second finger to land before delivering a first touch.
const HOLD_FIRST: Duration = Duration::from_millis(35);
const HOLD_SECOND: Duration = Duration::from_millis(45);
const HOLD_THIRD: Duration = Duration::from_millis(55);
const HOLD_FOURTH: Duration = Duration::from_millis(65);
const HOLD_MAX_DESKTOP: Duration = Duration::from_millis(80);
const HOLD_MAX_STREAM: Duration = Duration::from_millis(150);
const MULTI_EARLY_FLUSH: f64 = 24.0;
const MULTI_SINGLE_FLUSH: f64 = 36.0;
/// Caps queued touch events during an edge rest or multi-finger grace window
/// (at 240 Hz over 300 ms, 128 entries hold full motion without unbounded growth).
const MAX_BUFFERED_EVENTS: usize = 128;
/// Bounds for the hidden-dock pull zone scaled to actual dock reach.
pub(super) const DOCK_ZONE_MIN: f64 = 48.0;
pub(super) const DOCK_ZONE_MAX: f64 = 120.0;
pub(super) const DOCK_ZONE_FALLBACK: f64 = 80.0;
/// Minimum share of the dock pull zone required at release to commit a dock reveal.
pub(super) const DOCK_REVEAL_SHARE: f64 = 0.35;
/// Minimum share of the top bar height required for edge haptic feedback.
pub(super) const BAR_REVEAL_SHARE: f64 = 0.35;
/// How long a first bottom-edge swipe over a fullscreen window stays armed
/// for a second swipe to act, matching the top bar's reveal window.
pub(super) const FULLSCREEN_BOTTOM_REVEALED: Duration = Duration::from_secs(3);

pub(super) fn on_edge(area: Rectangle<f64, Logical>, edge: Edge, at: Point<f64, Logical>) -> bool {
    on_edge_within(area, edge, at, BAND)
}

pub(super) fn on_edge_within(
    area: Rectangle<f64, Logical>,
    edge: Edge,
    at: Point<f64, Logical>,
    band: f64,
) -> bool {
    let (from_edge, along, start, span) = match edge {
        Edge::Bottom => (
            area.loc.y + area.size.h - at.y,
            at.x,
            area.loc.x,
            area.size.w,
        ),
        Edge::Top => (at.y - area.loc.y, at.x, area.loc.x, area.size.w),
        Edge::Left => (at.x - area.loc.x, at.y, area.loc.y, area.size.h),
        Edge::Right => (
            area.loc.x + area.size.w - at.x,
            at.y,
            area.loc.y,
            area.size.h,
        ),
    };
    (0.0..band).contains(&from_edge) && (start..=start + span).contains(&along)
}

pub(super) fn decided_origin(
    start: Point<f64, Logical>,
    at: Point<f64, Logical>,
) -> Point<f64, Logical> {
    let moved = at - start;
    let dist = moved.x.hypot(moved.y);
    if dist <= 0.0 {
        return start;
    }
    let share = (DECIDING / dist).min(1.0);
    Point::from((start.x + moved.x * share, start.y + moved.y * share))
}

pub(super) fn away_from(
    edge: Edge,
    start: Point<f64, Logical>,
    at: Point<f64, Logical>,
) -> (f64, f64) {
    match edge {
        Edge::Bottom => (start.y - at.y, at.x - start.x),
        Edge::Top => (at.y - start.y, at.x - start.x),
        Edge::Left => (at.x - start.x, at.y - start.y),
        Edge::Right => (start.x - at.x, at.y - start.y),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Edge {
    Bottom,
    Top,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct PendingEdge {
    pub(super) edge: Edge,
    pub(super) keys: bool,
}

#[derive(Debug, Clone, Copy)]
pub(super) enum BufferedEvent {
    Down {
        id: u32,
        at: Point<f64, Logical>,
        time: InputTime,
    },
    Motion {
        id: u32,
        at: Point<f64, Logical>,
        time: InputTime,
    },
}

impl BufferedEvent {
    pub(super) fn id(self) -> u32 {
        match self {
            Self::Down { id, .. } | Self::Motion { id, .. } => id,
        }
    }
}

#[derive(Debug)]
pub(crate) struct PendingTouch {
    pub(super) events: Vec<BufferedEvent>,
    pub(super) starts: HashMap<u32, Point<f64, Logical>>,
    pub(super) first_down: Instant,
    pub(super) timer: Option<RegistrationToken>,
    pub(super) generation: u64,
    pub(super) edge: Option<PendingEdge>,
    pub(super) target_fingers: usize,
    pub(super) whole: bool,
    pub(super) output: Option<Output>,
}

impl PendingTouch {
    pub(super) fn push_motion(&mut self, id: u32, at: Point<f64, Logical>, time: InputTime) {
        if self.events.len() >= MAX_BUFFERED_EVENTS
            && let Some(BufferedEvent::Motion {
                at: last_at,
                time: last_time,
                ..
            }) = self.events.iter_mut().rev().find(
                |event| matches!(event, BufferedEvent::Motion { id: slot, .. } if *slot == id),
            )
        {
            *last_at = at;
            *last_time = time;
            return;
        }
        self.events.push(BufferedEvent::Motion { id, at, time });
    }

    pub(super) fn should_early_flush(&self, places: &HashMap<u32, Point<f64, Logical>>) -> bool {
        if self.starts.len() == 1 {
            let Some((&id, &start)) = self.starts.iter().next() else {
                return false;
            };
            return places
                .get(&id)
                .is_some_and(|&at| (at.x - start.x).hypot(at.y - start.y) >= DECIDING);
        }
        let mut sum = Point::from((0.0, 0.0));
        let mut max_single: f64 = 0.0;
        let mut count = 0usize;
        for (&id, &start) in &self.starts {
            let Some(&at) = places.get(&id) else {
                continue;
            };
            let delta = at - start;
            sum += delta;
            max_single = max_single.max(delta.x.hypot(delta.y));
            count += 1;
        }
        if count == 0 {
            return false;
        }
        let mean = (sum.x / count as f64).hypot(sum.y / count as f64);
        mean >= MULTI_EARLY_FLUSH || max_single >= MULTI_SINGLE_FLUSH
    }
}

pub(super) fn hold_deadline(
    first_down: Instant,
    now: Instant,
    count: usize,
    whole: bool,
) -> Instant {
    let (step, cap) = if whole {
        let step = match count {
            0 | 1 => HOLD_FIRST,
            2 => HOLD_SECOND,
            3 => HOLD_THIRD,
            _ => HOLD_FOURTH,
        };
        (step, HOLD_MAX_STREAM)
    } else {
        let step = if count <= 1 { HOLD_FIRST } else { HOLD_SECOND };
        (step, HOLD_MAX_DESKTOP)
    };
    (now + step).min(first_down + cap)
}

#[derive(Debug)]
pub(crate) struct FingersGesture {
    pub(super) middle: Point<f64, Logical>,
    pub(super) moved: Point<f64, Logical>,
    pub(super) spread: f64,
    pub(super) scale: f64,
    pub(super) doing: Option<Doing>,
    pub(super) min_fingers: usize,
    pub(super) allow_pinch: bool,
    pub(super) output: Option<Output>,
    pub(super) starts: HashMap<u32, Point<f64, Logical>>,
}

impl FingersGesture {
    fn new(
        places: &HashMap<u32, Point<f64, Logical>>,
        min_fingers: usize,
        allow_pinch: bool,
        output: Option<Output>,
    ) -> Self {
        Self {
            middle: middle(places),
            moved: Point::from((0.0, 0.0)),
            spread: spread(places),
            scale: 1.0,
            doing: None,
            min_fingers,
            allow_pinch,
            output,
            starts: places.clone(),
        }
    }

    pub(super) fn recount(&mut self, places: &HashMap<u32, Point<f64, Logical>>) {
        self.middle = middle(places);
        self.spread = spread(places) / self.scale;
        if self.doing.is_none() {
            self.starts.retain(|id, _| places.contains_key(id));
            for (&id, &at) in places {
                self.starts.entry(id).or_insert(at);
            }
        }
    }

    pub(super) fn coherence(&self, places: &HashMap<u32, Point<f64, Logical>>) -> f64 {
        let mut sum_vec = Point::from((0.0, 0.0));
        let mut sum_len = 0.0;
        for (&id, &start) in &self.starts {
            let Some(&at) = places.get(&id) else {
                continue;
            };
            let delta = at - start;
            sum_vec += delta;
            sum_len += delta.x.hypot(delta.y);
        }
        if sum_len < 1e-6 {
            return 1.0;
        }
        (sum_vec.x.hypot(sum_vec.y) / sum_len).clamp(0.0, 1.0)
    }
}

pub(super) fn classify_fingers(
    went: f64,
    pinched: f64,
    scale: f64,
    coherence: f64,
    allow_pinch: bool,
) -> Option<Doing> {
    if !allow_pinch {
        return (went >= SWIPE_DECIDING).then_some(Doing::Swipe);
    }
    let is_pinch = pinched >= PINCH_DECIDING
        && (scale - 1.0).abs() >= PINCH_SCALE_DECIDING
        && pinched >= PINCH_DOMINANCE * went
        && coherence <= PINCH_MAX_COHERENCE;
    if is_pinch {
        return Some(Doing::Pinch);
    }
    if went >= SWIPE_DECIDING && (went >= pinched || went >= PINCH_DECIDING) {
        return Some(Doing::Swipe);
    }
    None
}

#[derive(Debug)]
pub(crate) enum TouchGesture {
    Pending(PendingTouch),
    Keys {
        finger: u32,
        output: Output,
    },
    Rising {
        finger: u32,
        edge: Edge,
        start: Point<f64, Logical>,
        output: Output,
        zone: f64,
        rise: f64,
        dock: bool,
        fullscreen_guard: bool,
    },
    Lowering {
        finger: u32,
        start: Point<f64, Logical>,
        output: Output,
        height: f64,
        felt: bool,
    },
    Spent,
    Standing {
        finger: u32,
        at: Point<f64, Logical>,
        dock_risen: bool,
    },
    Fingers(FingersGesture),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Doing {
    Swipe,
    Pinch,
}

pub(super) struct FingersStep {
    pub(super) was: Option<Doing>,
    pub(super) doing: Option<Doing>,
    pub(super) output: Option<Output>,
    pub(super) delta: Point<f64, Logical>,
    pub(super) moved: Point<f64, Logical>,
    pub(super) scale: f64,
    pub(super) time: InputTime,
}

impl TouchGesture {
    pub(super) fn holds(&self, id: u32, places: &HashMap<u32, Point<f64, Logical>>) -> bool {
        match self {
            Self::Pending(pending) => pending.starts.contains_key(&id),
            Self::Rising { finger, .. }
            | Self::Lowering { finger, .. }
            | Self::Keys { finger, .. }
            | Self::Standing { finger, .. } => *finger == id,
            Self::Spent => true,
            Self::Fingers(_) => places.contains_key(&id),
        }
    }
}

pub(super) fn middle(places: &HashMap<u32, Point<f64, Logical>>) -> Point<f64, Logical> {
    let count = places.len().max(1) as f64;
    let sum = places
        .values()
        .fold(Point::from((0.0, 0.0)), |sum, &at| sum + at);
    Point::from((sum.x / count, sum.y / count))
}

pub(super) fn spread(places: &HashMap<u32, Point<f64, Logical>>) -> f64 {
    let middle = middle(places);
    let sum: f64 = places
        .values()
        .map(|at| (at.x - middle.x).hypot(at.y - middle.y))
        .sum();
    (sum / places.len().max(1) as f64).max(1.0)
}

impl TouchGesture {
    pub(super) fn fingers(
        places: &HashMap<u32, Point<f64, Logical>>,
        min_fingers: usize,
        allow_pinch: bool,
        output: Option<Output>,
    ) -> Self {
        Self::Fingers(FingersGesture::new(
            places,
            min_fingers,
            allow_pinch,
            output,
        ))
    }
}
