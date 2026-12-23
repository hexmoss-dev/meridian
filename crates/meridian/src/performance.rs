//! How frames come along: how many a second change the picture, how far
//! apart they are drawn and shown, how many a display showed a refresh
//! late, how much later than they could have been they were shown and how
//! many refreshes went by without one, how long drawing one takes on the
//! CPU and on the GPU, and how long
//! input waits to reach the screen. Shown, when asked, on a card at the top right of every
//! output, under the zones layer surfaces keep, with how long the session
//! has run, what is open in it and what draws it.

use std::{
    cell::Cell,
    collections::VecDeque,
    fmt::Write,
    time::{Duration, Instant},
};

use meridian_text::Font;

use crate::{
    control::FrameNumbers,
    geometry::{Logical, Size},
    overview::{DARK_INK, WHITE_INK},
    render::shadow::SliceIds,
    scene::Id,
    typeset::{Text, Typesetter},
};

const SPAN: Duration = Duration::from_secs(1);
const REFRESH: Duration = Duration::from_millis(250);
/// Input no frame answered within this long is taken to have changed
/// nothing, preventing attribution to a later unrelated change.
const UNANSWERED: Duration = Duration::from_millis(150);
/// The draw most frames take is the longest once the one in this many that
/// took longer are left out.
const MOSTLY_OUT_OF: usize = 10;
/// Consecutive frames that must all take long before a cold start after an
/// idle span draws ahead without waiting for ten frames.
const RUN_FRAMES: usize = 3;
/// Recent frames used to size the scheduling lead so a single outlier spike
/// recovers quickly while repeated heavy frames stay covered.
const RECENT_FRAMES: usize = 24;
const FONT: Font = Font::MONOSPACE.size(10.0);
/// Text inset in the panel, and the panel's room from the usable area's
/// corner; inset and rounded as the control center.
pub const PADDING: f64 = 16.0;
pub const MARGIN: f64 = 16.0;
pub const RADIUS: f64 = 36.0;

#[derive(Debug, Clone, Copy)]
struct CachedDraws {
    valid_from: Instant,
    valid_until: Option<Instant>,
    draws: Draws,
}

#[derive(Debug, Default)]
pub struct Performance {
    pub shown: bool,
    /// The first input since a frame last changed the picture.
    input: Option<Instant>,
    frames: VecDeque<Frame>,
    pub panel: Option<Panel>,
    written: Option<Instant>,
    mostly: Option<Duration>,
    max_took: Option<Duration>,
    scratch: Vec<Duration>,
    cached_draws: Cell<Option<CachedDraws>>,
    non_monotonic_drawn: bool,
}

/// How long the frames that changed the picture over the last second took
/// to draw, the GPU's part with it. A frame is shown only once the GPU is
/// done too, which under load takes longer than the CPU.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Draws {
    /// The longest; none when none did.
    pub longest: Option<Duration>,
    /// The longest among the most recent frames in the span.
    pub recent: Option<Duration>,
    /// The longest once the tenth that took longer are left out: what one
    /// frame long now and then does not change. None with fewer than ten.
    pub mostly: Option<Duration>,
    /// The shortest of the last few frames, once that many have been drawn
    /// within the span: catches a heavy run starting from idle without letting
    /// a one- or two-frame spike trigger drawing ahead.
    pub run: Option<Duration>,
    /// What most frames took the last time frames were drawn, however long
    /// ago: for a frame after a rest, which the second leaves none for.
    pub before: Option<Duration>,
    /// The longest the CPU took of it: how long drawing a frame keeps the
    /// loop from anything else.
    pub drawing: Option<Duration>,
}

impl Draws {
    pub(crate) fn for_lead(self) -> Option<Duration> {
        self.recent.or(self.longest)
    }
}

#[derive(Debug, Clone, Copy)]
struct Frame {
    drawn: Instant,
    drawing: Duration,
    gpu: Option<Duration>,
    ticket: Option<u64>,
    input: Option<Instant>,
    shown: Option<Instant>,
    late: bool,
    hitch: Duration,
    skipped: u32,
}

impl Frame {
    fn took(&self) -> Duration {
        self.drawing + self.gpu.unwrap_or_default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Summary {
    frames: usize,
    apart: (Duration, Duration),
    flips: Option<(Duration, Duration)>,
    late: usize,
    hitch: Duration,
    skipped: u32,
    drawing: (Duration, Duration),
    gpu: Option<(Duration, Duration)>,
    input: Option<(Duration, Duration)>,
}

/// The session the numbers are of.
#[derive(Debug, Clone, PartialEq)]
pub struct Session {
    /// Which renderer draws it, on what GPU.
    pub renderer: String,
    pub up: Duration,
    pub windows: usize,
    pub clients: usize,
}

/// The numbers as text, in the style's ink, for the GPU to lay on a card.
#[derive(Debug)]
pub struct Panel {
    pub text: Text,
    /// Premultiplied.
    pub ink: [f32; 4],
    pub ids: PanelIds,
}

/// The elements of the card, kept as the numbers change.
#[derive(Debug, Clone)]
pub struct PanelIds {
    pub tint: Id,
    pub rim: Id,
    pub shadow: SliceIds,
}

impl PanelIds {
    fn new() -> Self {
        Self {
            tint: Id::new(),
            rim: Id::new(),
            shadow: std::array::from_fn(|_| Id::new()),
        }
    }
}

impl Panel {
    /// The card, its text inset.
    pub fn card_size(&self) -> Size<f64, Logical> {
        Size::from((
            self.text.size.w.ceil() + 2.0 * PADDING,
            self.text.size.h.ceil() + 2.0 * PADDING,
        ))
    }
}

impl Performance {
    pub fn input_seen(&mut self, at: Instant) {
        self.input.get_or_insert(at);
    }

    /// The GPU finished the run with timeline `ticket` in `time`: paired
    /// with the frame that submitted it so multiple runs finishing together
    /// do not double-count onto a single frame.
    pub fn gpu_run(&mut self, ticket: u64, time: Duration) {
        let index = self
            .frames
            .iter()
            .position(|frame| frame.ticket == Some(ticket))
            .or_else(|| {
                // An offscreen pass submitted just before a display frame
                // belongs to that frame, or to an unticketed backend's frame.
                self.frames.iter().position(|frame| {
                    frame.gpu.is_none() && frame.ticket.is_none_or(|frame_t| frame_t >= ticket)
                })
            });
        if let Some(index) = index {
            *self.frames[index].gpu.get_or_insert_default() += time;
            self.recompute_mostly();
        }
    }

    fn recompute_mostly(&mut self) {
        self.cached_draws.set(None);
        self.scratch.clear();
        self.scratch.extend(self.frames.iter().map(Frame::took));
        self.max_took = self.scratch.iter().copied().max();
        let left_out = self.scratch.len() / MOSTLY_OUT_OF;
        let span = (left_out > 0).then(|| {
            *self
                .scratch
                .select_nth_unstable_by(left_out, |a, b| b.cmp(a))
                .1
        });
        let recent = (self.frames.len() >= MOSTLY_OUT_OF).then(|| {
            let skip = self.frames.len() - MOSTLY_OUT_OF;
            let mut tail = [Duration::ZERO; MOSTLY_OUT_OF];
            for (slot, frame) in tail.iter_mut().zip(self.frames.iter().skip(skip)) {
                *slot = frame.took();
            }
            *tail.select_nth_unstable_by(1, |a, b| b.cmp(a)).1
        });
        self.mostly = span.zip(recent).map(|(a, b)| a.max(b));
    }

    /// A frame drawn from `started` to `ended`, which `changed` the picture
    /// or did not, recording the GPU timeline `ticket` of its display run.
    pub fn drawn(&mut self, started: Instant, ended: Instant, changed: bool, ticket: Option<u64>) {
        if !changed {
            return;
        }
        let input = self
            .input
            .take()
            .filter(|&input| ended.saturating_duration_since(input) <= UNANSWERED);
        if self.frames.back().is_some_and(|last| ended < last.drawn) {
            self.non_monotonic_drawn = true;
        }
        self.frames.push_back(Frame {
            drawn: ended,
            drawing: ended.saturating_duration_since(started),
            gpu: None,
            ticket,
            input,
            shown: None,
            late: false,
            hitch: Duration::ZERO,
            skipped: 0,
        });
        while self
            .frames
            .front()
            .is_some_and(|frame| ended.saturating_duration_since(frame.drawn) > SPAN)
        {
            self.frames.pop_front();
        }
        self.recompute_mostly();
    }

    /// A display showed the frame whose drawing for it ended at `drawn` at
    /// `at`, `late` when a refresh or more after the one it was drawn for,
    /// and with `hitch`, how much later than it could have been and the
    /// refreshes that went by without it, when that was half a period or
    /// more. The frame after it may have been drawn already.
    pub fn shown(
        &mut self,
        drawn: Instant,
        at: Instant,
        late: bool,
        hitch: Option<(Duration, u32)>,
    ) {
        if let Some(frame) = self
            .frames
            .iter_mut()
            .find(|frame| frame.drawn >= drawn)
            .filter(|frame| frame.shown.is_none())
        {
            frame.shown = Some(at);
            frame.late = late;
            (frame.hitch, frame.skipped) = hitch.unwrap_or_default();
        }
    }

    pub fn draws(&self, now: Instant) -> Draws {
        if let Some(cached) = self.cached_draws.get()
            && now >= cached.valid_from
            && cached.valid_until.is_none_or(|until| now <= until)
        {
            return cached.draws;
        }
        let mut longest: Option<Duration> = None;
        let mut recent: Option<Duration> = None;
        let mut recent_seen = 0usize;
        let mut drawing: Option<Duration> = None;
        let mut run_min: Option<Duration> = None;
        let mut completed_seen = 0usize;
        let mut oldest_in_span: Option<Instant> = None;
        for frame in self.frames.iter().rev() {
            let expired = now.saturating_duration_since(frame.drawn) > SPAN;
            if expired && !self.non_monotonic_drawn {
                break;
            }
            if expired {
                continue;
            }
            let took = frame.took();
            longest = Some(longest.map_or(took, |best| best.max(took)));
            if recent_seen < RECENT_FRAMES {
                recent = Some(recent.map_or(took, |best| best.max(took)));
                recent_seen += 1;
            }
            drawing = Some(drawing.map_or(frame.drawing, |best| best.max(frame.drawing)));
            oldest_in_span =
                Some(oldest_in_span.map_or(frame.drawn, |oldest| oldest.min(frame.drawn)));
            if completed_seen < RUN_FRAMES && (frame.ticket.is_none() || frame.gpu.is_some()) {
                run_min = Some(run_min.map_or(took, |best| best.min(took)));
                completed_seen += 1;
            }
        }
        let draws = Draws {
            longest,
            recent,
            mostly: self
                .mostly
                .zip(longest)
                .map(|(mostly, longest)| mostly.min(longest)),
            run: if completed_seen >= RUN_FRAMES {
                run_min
            } else {
                None
            },
            before: self.mostly.or(self.max_took),
            drawing,
        };
        let valid_until = oldest_in_span.and_then(|oldest| oldest.checked_add(SPAN));
        self.cached_draws.set(Some(CachedDraws {
            valid_from: now,
            valid_until,
            draws,
        }));
        draws
    }

    /// Writes the numbers down again, now and then, while shown, dark on a
    /// light style.
    pub fn write(
        &mut self,
        typesetter: &Typesetter,
        now: Instant,
        dark: bool,
        session: impl FnOnce() -> Session,
    ) {
        if !self.shown {
            self.panel = None;
            self.written = None;
            return;
        }
        if self
            .written
            .is_some_and(|written| now.saturating_duration_since(written) < REFRESH)
        {
            return;
        }
        self.written = Some(now);
        let text = describe(&self.summary(now), &session());
        let ids = self
            .panel
            .take()
            .map_or_else(PanelIds::new, |panel| panel.ids);
        let ink = if dark { WHITE_INK } else { DARK_INK };
        self.panel = Some(Panel {
            text: typesetter.set(&text, &FONT, None),
            ink,
            ids,
        });
    }

    /// The numbers over the last second.
    pub fn numbers(&self, now: Instant) -> FrameNumbers {
        let summary = self.summary(now);
        FrameNumbers {
            frames: summary.frames,
            drawing: summary.drawing,
            gpu: summary.gpu,
            input: summary.input,
            late: summary.late,
            hitch: summary.hitch,
            skipped: summary.skipped,
        }
    }

    fn summary(&self, now: Instant) -> Summary {
        let frames: Vec<&Frame> = self
            .frames
            .iter()
            .filter(|frame| now.saturating_duration_since(frame.drawn) <= SPAN)
            .collect();
        let apart: Vec<Duration> = frames
            .windows(2)
            .map(|pair| pair[1].drawn.saturating_duration_since(pair[0].drawn))
            .collect();
        let shown: Vec<Instant> = frames.iter().filter_map(|frame| frame.shown).collect();
        let flips: Vec<Duration> = shown
            .windows(2)
            .map(|pair| pair[1].saturating_duration_since(pair[0]))
            .collect();
        let drawing: Vec<Duration> = frames.iter().map(|frame| frame.drawing).collect();
        let gpu: Vec<Duration> = frames.iter().filter_map(|frame| frame.gpu).collect();
        let input: Vec<Duration> = frames
            .iter()
            .filter_map(|frame| {
                let at = frame.shown.unwrap_or(frame.drawn);
                Some(at.saturating_duration_since(frame.input?))
            })
            .collect();
        Summary {
            frames: frames.len(),
            apart: spread(&apart),
            flips: (!flips.is_empty()).then(|| spread(&flips)),
            late: frames.iter().filter(|frame| frame.late).count(),
            hitch: frames.iter().map(|frame| frame.hitch).sum(),
            skipped: frames.iter().map(|frame| frame.skipped).sum(),
            drawing: spread(&drawing),
            gpu: (!gpu.is_empty()).then(|| spread(&gpu)),
            input: (!input.is_empty()).then(|| spread(&input)),
        }
    }
}

fn spread(durations: &[Duration]) -> (Duration, Duration) {
    let count = u32::try_from(durations.len()).unwrap_or(u32::MAX).max(1);
    let total: Duration = durations.iter().sum();
    let most = durations.iter().max().copied().unwrap_or_default();
    (total / count, most)
}

fn describe(summary: &Summary, session: &Session) -> String {
    let ms = |duration: Duration| duration.as_secs_f64() * 1000.0;
    let mut text = format!("{} fps", summary.frames);
    let rows = [
        ("frame", Some(summary.apart)),
        ("shown", summary.flips),
        ("draw ", Some(summary.drawing)),
        ("gpu  ", summary.gpu),
        ("input", summary.input),
    ];
    for (label, spread) in rows {
        match spread {
            Some((average, most)) => {
                let _ = write!(
                    text,
                    "\n{label} {:5.1} ms  max {:5.1}",
                    ms(average),
                    ms(most)
                );
            }
            None => {
                let _ = write!(text, "\n{label}     -");
            }
        }
    }
    let _ = write!(text, "\nlate  {:5}", summary.late);
    let _ = write!(
        text,
        "\nhitch {:5.1} ms/s  skipped {}",
        ms(summary.hitch),
        summary.skipped
    );
    let up = session.up.as_secs();
    let _ = write!(
        text,
        "\n\nup    {}:{:02}:{:02}\nwindows {:3}\nclients {:3}\n{}",
        up / 3600,
        up / 60 % 60,
        up % 60,
        session.windows,
        session.clients,
        session.renderer
    );
    text
}

#[cfg(test)]
mod tests;
