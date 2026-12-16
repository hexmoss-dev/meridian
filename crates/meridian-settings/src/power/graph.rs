use meridian_locale::tr;
use meridian_time::Written;
use meridian_toolkit::{
    Align, Font, Insets, Paint, Placed, Segment, Toggle, Trace, View, Widget, WidgetInput,
    WidgetLayout, WidgetLook, card_list, column, empty, label, overlay, paint, path, pixel_path,
    row, style::DIM, toggle_group,
};

use crate::{rows::clock_format, window::Message as Shown};

use super::Message;

// Bounds allocations from UPower GetHistory replies; 4,096 covers a week at ~2.5 min resolution.
pub(crate) const MAX_HISTORY_SAMPLES: usize = 4_096;

const STATE_UNKNOWN: u32 = 0;
const STATE_CHARGING: u32 = 1;
const STATE_FULLY_CHARGED: u32 = 4;
const STATE_PENDING_CHARGE: u32 = 5;

const DAY_SECS: u64 = 86_400;
const WEEK_SECS: u64 = 604_800;
const DAY_LOOKBACK_SECS: u64 = 12 * 3_600;
const WEEK_LOOKBACK_SECS: u64 = DAY_SECS;
// Keeps 12 min buckets across 36 h and 1 h buckets across 8 d when fetching pre-window anchors.
const DAY_QUERY_RESOLUTION: u32 = 180;
const WEEK_QUERY_RESOLUTION: u32 = 192;
// UPower only records a charge sample on 1% steps or state changes; standby drain
// and charge-limit holds routinely span 12-16 h in 24 h view and ~24 h in 7 d view.
const DAY_MAX_GAP_SECS: u64 = 18 * 3_600;
const WEEK_MAX_GAP_SECS: u64 = 36 * 3_600;
// Daemon restarts, reboots, and brief suspends emit (time, 0, 0) sentinels across
// seconds to minutes; split only when elapsed time represents a powered-off gap.
const DAY_SENTINEL_SPLIT_SECS: u64 = 30 * 60;
const WEEK_SENTINEL_SPLIT_SECS: u64 = 2 * 3_600;

const PLOT_HEIGHT: f32 = 140.0;
// Aligns the 100% and 0% gridlines with the vertical centers of the y-axis labels
// and leaves room for the stroke width so 100% peaks never overshoot the top guide.
const PLOT_INSET_Y: f32 = 8.0;
const GRID_TOP_Y: f32 = PLOT_INSET_Y / PLOT_HEIGHT;
const GRID_BOT_Y: f32 = 1.0 - GRID_TOP_Y;
const CURVE_TOP_Y: f32 = GRID_TOP_Y + (STROKE_WIDTH / 2.0) / PLOT_HEIGHT;
const CURVE_BOT_Y: f32 = GRID_BOT_Y - (STROKE_WIDTH / 2.0) / PLOT_HEIGHT;
const CARD_PADDING: f32 = 14.0;
const Y_AXIS_WIDTH: f32 = 36.0;
const AXIS_GAP: f32 = 8.0;
const STROKE_WIDTH: f32 = 2.0;
const GRID_WIDTH: f32 = 1.0;
const ISOLATED_DOT_RADIUS: f32 = 2.5;
const HOVER_DOT_RADIUS: f32 = 4.0;
const LEGEND_DOT: f32 = 8.0;
const CHARGING_FILL_OPACITY: f32 = 0.16;
const DISCHARGING_FILL_OPACITY: f32 = 0.14;
const GRID_OPACITY: f32 = 0.10;
const HOVER_LINE_OPACITY: f32 = 0.25;
// Standard cubic Bezier approximation factor for a 90-degree circular arc: 4/3 * (sqrt(2) - 1).
const CIRCLE_KAPPA: f32 = 0.552_284_8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HistoryRange {
    #[default]
    Day,
    Week,
}

impl HistoryRange {
    pub(crate) const fn timespan_secs(self) -> u64 {
        match self {
            Self::Day => DAY_SECS,
            Self::Week => WEEK_SECS,
        }
    }

    pub(crate) const fn query_timespan_secs(self) -> u64 {
        match self {
            Self::Day => DAY_SECS + DAY_LOOKBACK_SECS,
            Self::Week => WEEK_SECS + WEEK_LOOKBACK_SECS,
        }
    }

    pub(crate) const fn query_resolution(self) -> u32 {
        match self {
            Self::Day => DAY_QUERY_RESOLUTION,
            Self::Week => WEEK_QUERY_RESOLUTION,
        }
    }

    pub(crate) const fn max_gap_secs(self) -> u64 {
        match self {
            Self::Day => DAY_MAX_GAP_SECS,
            Self::Week => WEEK_MAX_GAP_SECS,
        }
    }

    const fn sentinel_split_secs(self) -> u64 {
        match self {
            Self::Day => DAY_SENTINEL_SPLIT_SECS,
            Self::Week => WEEK_SENTINEL_SPLIT_SECS,
        }
    }

    const fn index(self) -> usize {
        match self {
            Self::Day => 0,
            Self::Week => 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Sample {
    pub(crate) time: u64,
    pub(crate) percentage: f32,
    pub(crate) charging: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct History {
    range: HistoryRange,
    window_start: u64,
    window_end: u64,
    runs: Vec<Vec<Sample>>,
}

impl History {
    pub(crate) fn empty(range: HistoryRange, now: u64) -> Self {
        Self {
            range,
            window_start: now.saturating_sub(range.timespan_secs()),
            window_end: now,
            runs: Vec::new(),
        }
    }

    pub(crate) fn point_count(&self) -> usize {
        self.runs.iter().map(Vec::len).sum()
    }

    pub(crate) fn has_data(&self) -> bool {
        self.point_count() >= 2
    }

    #[cfg(test)]
    pub(crate) fn runs(&self) -> &[Vec<Sample>] {
        &self.runs
    }

    pub(crate) fn nearest(&self, fraction: f32) -> Option<Sample> {
        let span = self.window_end.saturating_sub(self.window_start);
        if span == 0 || !self.has_data() {
            return None;
        }
        let target = self.window_start + (f64::from(fraction.clamp(0.0, 1.0)) * span as f64) as u64;
        self.runs
            .iter()
            .flatten()
            .copied()
            .min_by_key(|sample| sample.time.abs_diff(target))
    }

    fn normalized(&self, sample: Sample) -> (f32, f32) {
        let span = self.window_end.saturating_sub(self.window_start).max(1) as f64;
        let x = ((sample.time.saturating_sub(self.window_start) as f64) / span).clamp(0.0, 1.0);
        let t = (1.0 - sample.percentage / 100.0).clamp(0.0, 1.0);
        let y = CURVE_TOP_Y + t * (CURVE_BOT_Y - CURVE_TOP_Y);
        (x as f32, y)
    }
}

pub(crate) fn now_unix() -> u64 {
    u64::try_from(jiff::Timestamp::now().as_second()).unwrap_or(0)
}

#[derive(Clone, Copy)]
enum TimeEntry {
    Valid { value: f64, state: u32 },
    Sentinel,
    Ignore,
}

fn pick_time_entry(entries: &[(u32, f64, u32)]) -> TimeEntry {
    let mut best: Option<(f64, u32)> = None;
    let mut saw_sentinel = false;
    for &(_, value, state) in entries {
        if state == STATE_UNKNOWN && (!value.is_finite() || value <= 0.0) {
            saw_sentinel = true;
            continue;
        }
        if !value.is_finite() {
            continue;
        }
        let prefers_new =
            best.is_none_or(|(_, prev)| prev == STATE_UNKNOWN || state != STATE_UNKNOWN);
        if prefers_new {
            best = Some((value, state));
        }
    }
    if let Some((value, state)) = best {
        TimeEntry::Valid { value, state }
    } else if saw_sentinel {
        TimeEntry::Sentinel
    } else {
        TimeEntry::Ignore
    }
}

fn charging_for(state: u32, prev_charging: bool, split: bool) -> bool {
    if state == STATE_UNKNOWN {
        !split && prev_charging
    } else {
        matches!(
            state,
            STATE_CHARGING | STATE_FULLY_CHARGED | STATE_PENDING_CHARGE
        )
    }
}

struct Sanitizer {
    window_start: u64,
    max_gap: u64,
    sentinel_split: u64,
    pre_window: Option<Sample>,
    runs: Vec<Vec<Sample>>,
    current: Vec<Sample>,
    gap_pending: bool,
}

impl Sanitizer {
    fn new(window_start: u64, range: HistoryRange) -> Self {
        Self {
            window_start,
            max_gap: range.max_gap_secs(),
            sentinel_split: range.sentinel_split_secs(),
            pre_window: None,
            runs: Vec::new(),
            current: Vec::new(),
            gap_pending: false,
        }
    }

    fn should_split(&self, prev_time: u64, next_time: u64) -> bool {
        let gap = next_time.saturating_sub(prev_time);
        gap > self.max_gap || (self.gap_pending && gap >= self.sentinel_split)
    }

    fn feed(&mut self, time: u64, entry: TimeEntry) {
        match entry {
            TimeEntry::Ignore => {}
            TimeEntry::Sentinel => self.gap_pending = true,
            TimeEntry::Valid { value, state } if time < self.window_start => {
                let split = self
                    .pre_window
                    .is_some_and(|pre| self.should_split(pre.time, time));
                let prev_charging = self.pre_window.is_some_and(|pre| pre.charging);
                self.pre_window = Some(Sample {
                    time,
                    percentage: value.clamp(0.0, 100.0) as f32,
                    charging: charging_for(state, prev_charging, split),
                });
                self.gap_pending = false;
            }
            TimeEntry::Valid { value, state } => {
                self.push_in_window(time, value, state);
            }
        }
    }

    fn push_in_window(&mut self, time: u64, value: f64, state: u32) {
        if self.runs.is_empty() && self.current.is_empty() {
            self.maybe_anchor_left(time, value);
        }
        if let Some(last) = self.current.last_mut()
            && time == last.time
        {
            let charging = charging_for(state, last.charging, false);
            *last = Sample {
                time,
                percentage: value.clamp(0.0, 100.0) as f32,
                charging,
            };
            self.gap_pending = false;
            return;
        }
        let split = self
            .current
            .last()
            .is_some_and(|last| self.should_split(last.time, time));
        let prev_charging = self.current.last().is_some_and(|last| last.charging);
        let sample = Sample {
            time,
            percentage: value.clamp(0.0, 100.0) as f32,
            charging: charging_for(state, prev_charging, split),
        };
        if split {
            self.runs.push(std::mem::take(&mut self.current));
        }
        self.current.push(sample);
        self.gap_pending = false;
    }

    fn maybe_anchor_left(&mut self, first_time: u64, first_value: f64) {
        let Some(pre) = self.pre_window.take() else {
            return;
        };
        if first_time <= self.window_start || self.should_split(pre.time, first_time) {
            return;
        }
        let span = (first_time - pre.time) as f64;
        let elapsed = (self.window_start - pre.time) as f64;
        let target = first_value.clamp(0.0, 100.0);
        let pct = (f64::from(pre.percentage)
            + (target - f64::from(pre.percentage)) * (elapsed / span))
            .clamp(0.0, 100.0) as f32;
        self.current.push(Sample {
            time: self.window_start,
            percentage: pct,
            charging: pre.charging,
        });
        self.gap_pending = false;
    }

    fn append_live(&mut self, now: u64, live: Option<(f64, u32)>) {
        let Some((value, state)) = live else {
            return;
        };
        if !value.is_finite() || (state == STATE_UNKNOWN && value <= 0.0) {
            return;
        }
        let has_prior =
            !self.current.is_empty() || !self.runs.is_empty() || self.pre_window.is_some();
        if !has_prior || self.current.last().is_some_and(|last| now <= last.time) {
            return;
        }
        self.push_in_window(now, value, state);
    }

    fn finish(mut self) -> Vec<Vec<Sample>> {
        if !self.current.is_empty() {
            self.runs.push(self.current);
        }
        self.runs
    }
}

pub(crate) fn sanitize(
    mut raw: Vec<(u32, f64, u32)>,
    range: HistoryRange,
    now: u64,
    live: Option<(f64, u32)>,
) -> History {
    let window_end = now;
    let window_start = window_end.saturating_sub(range.timespan_secs());
    raw.sort_unstable_by_key(|&(time, ..)| std::cmp::Reverse(time));
    raw.truncate(MAX_HISTORY_SAMPLES);
    raw.reverse();

    let mut sanitizer = Sanitizer::new(window_start, range);
    for group in raw.chunk_by(|a, b| a.0 == b.0) {
        let time = u64::from(group[0].0);
        if time == 0 {
            continue;
        }
        sanitizer.feed(time, pick_time_entry(group));
    }
    sanitizer.append_live(window_end, live);

    History {
        range,
        window_start,
        window_end,
        runs: sanitizer.finish(),
    }
}

#[derive(Debug, PartialEq)]
struct StyledPolyline {
    charging: bool,
    points: Vec<(f32, f32)>,
}

fn styled_polylines(history: &History) -> Vec<StyledPolyline> {
    let mut polylines = Vec::new();
    for run in &history.runs {
        if run.len() >= 2 {
            append_run_polylines(history, run, &mut polylines);
        }
    }
    polylines
}

fn append_run_polylines(history: &History, run: &[Sample], polylines: &mut Vec<StyledPolyline>) {
    let mut active: Option<StyledPolyline> = None;
    for pair in run.windows(2) {
        let start = history.normalized(pair[0]);
        let end = history.normalized(pair[1]);
        let charging = pair[1].charging;
        if let Some(line) = active.as_mut()
            && line.charging == charging
        {
            line.points.push(end);
            continue;
        }
        if let Some(finished) = active.take() {
            polylines.push(finished);
        }
        active = Some(StyledPolyline {
            charging,
            points: vec![start, end],
        });
    }
    if let Some(finished) = active {
        polylines.push(finished);
    }
}

pub(crate) fn view(
    history: &History,
    range: HistoryRange,
    placed: Option<Placed>,
    pointer: Option<(f32, f32)>,
) -> View<Shown> {
    let hovered = hovered_sample(history, placed, pointer);
    let content = column![
        header(range, hovered),
        plot_row(history, placed, hovered),
        x_axis(history),
    ]
    .spacing(10.0)
    .margin(Insets::all(CARD_PADDING));
    card_list([content]).into()
}

pub(crate) fn hovered_sample(
    history: &History,
    placed: Option<Placed>,
    pointer: Option<(f32, f32)>,
) -> Option<Sample> {
    let rect = placed?;
    let (x, y) = pointer?;
    if rect.width <= 0.0
        || rect.height <= 0.0
        || x < rect.x
        || x > rect.x + rect.width
        || y < rect.y
        || y > rect.y + rect.height
    {
        return None;
    }
    let fraction = ((x - rect.x) / rect.width).clamp(0.0, 1.0);
    history.nearest(fraction)
}

fn header(range: HistoryRange, hovered: Option<Sample>) -> View<Shown> {
    let left: View<Shown> = match hovered {
        Some(sample) => label(format!(
            "{}% · {}",
            sample.percentage.round() as u32,
            format_hover_time(sample.time, range)
        ))
        .font(Font::SMALL)
        .align(Align::Start, Align::Center)
        .expand_width()
        .key("hover-readout")
        .into(),
        None => row![
            legend_item(paint::SUCCESS, tr!("charging")),
            legend_item(paint::ACCENT, tr!("discharging")),
        ]
        .spacing(12.0)
        .align(Align::Start, Align::Center)
        .expand_width()
        .key("legend")
        .into(),
    };
    let selector = toggle_group(
        [
            Toggle::custom(
                label(tr!("history-24-hours")).font(Font::SMALL),
                Shown::Power(Message::HistoryRange(HistoryRange::Day)),
            ),
            Toggle::custom(
                label(tr!("history-7-days")).font(Font::SMALL),
                Shown::Power(Message::HistoryRange(HistoryRange::Week)),
            ),
        ],
        Some(range.index()),
    )
    .key("history-range");
    row![left, selector]
        .spacing(12.0)
        .align(Align::Fill, Align::Center)
        .into()
}

fn legend_item(color: Paint, text: String) -> View<Shown> {
    let dot = empty()
        .min_size(LEGEND_DOT, LEGEND_DOT)
        .radius(LEGEND_DOT / 2.0)
        .background(color)
        .align(Align::Center, Align::Center);
    row![
        dot,
        label(text)
            .font(Font::SMALL)
            .opacity(DIM)
            .align(Align::Start, Align::Center),
    ]
    .spacing(6.0)
    .align(Align::Start, Align::Center)
    .into()
}

fn plot_row(history: &History, placed: Option<Placed>, hovered: Option<Sample>) -> View<Shown> {
    let y_axis = overlay![
        label("100%")
            .font(Font::SMALL)
            .opacity(DIM)
            .align(Align::End, Align::Start),
        label("50%")
            .font(Font::SMALL)
            .opacity(DIM)
            .align(Align::End, Align::Center),
        label("0%")
            .font(Font::SMALL)
            .opacity(DIM)
            .align(Align::End, Align::End),
    ]
    .min_size(Y_AXIS_WIDTH, PLOT_HEIGHT);

    let plot = plot_canvas(history, placed, hovered)
        .min_size(0.0, PLOT_HEIGHT)
        .expand_width()
        .on_placed(|rect| Shown::Power(Message::GraphPlaced(rect)))
        .on_pointer(|at| Shown::Power(Message::GraphPointer(at)))
        .key("history-plot");

    row![y_axis, plot].spacing(AXIS_GAP).into()
}

fn plot_canvas(history: &History, placed: Option<Placed>, hovered: Option<Sample>) -> View<Shown> {
    let mut layers: Vec<View<Shown>> = vec![gridlines()];
    if !history.has_data() {
        layers.push(
            label(tr!("not-enough-history-yet"))
                .font(Font::SMALL)
                .opacity(DIM)
                .align(Align::Center, Align::Center)
                .key("history-empty")
                .into(),
        );
        return overlay(layers).into();
    }

    for line in styled_polylines(history) {
        let (stroke_paint, fill_paint) = if line.charging {
            (
                paint::SUCCESS,
                paint::SUCCESS.opacity(CHARGING_FILL_OPACITY),
            )
        } else {
            (
                paint::ACCENT,
                paint::ACCENT.opacity(DISCHARGING_FILL_OPACITY),
            )
        };
        layers.push(path(fill_segments(&line.points), Trace::Fill(fill_paint)).into());
        layers.push(
            path(
                stroke_segments(&line.points),
                Trace::Line(STROKE_WIDTH, stroke_paint),
            )
            .into(),
        );
    }

    append_isolated_dots(&mut layers, history, placed);

    if let Some(sample) = hovered {
        append_hover_layers(&mut layers, history, placed, sample);
    }
    overlay(layers).into()
}

fn append_isolated_dots(layers: &mut Vec<View<Shown>>, history: &History, placed: Option<Placed>) {
    let Some(rect) = placed else {
        return;
    };
    if rect.width <= 0.0 || rect.height <= 0.0 {
        return;
    }
    for run in &history.runs {
        if let [sample] = run.as_slice() {
            let (dx, dy) = history.normalized(*sample);
            let dot_paint = if sample.charging {
                paint::SUCCESS
            } else {
                paint::ACCENT
            };
            layers.push(
                pixel_path(
                    circle_segments(dx * rect.width, dy * rect.height, ISOLATED_DOT_RADIUS),
                    Trace::Fill(dot_paint),
                )
                .into(),
            );
        }
    }
}

fn gridlines() -> View<Shown> {
    let segments = [
        Segment::Move(0.0, GRID_TOP_Y),
        Segment::Line(1.0, GRID_TOP_Y),
        Segment::Move(0.0, 0.5),
        Segment::Line(1.0, 0.5),
        Segment::Move(0.0, GRID_BOT_Y),
        Segment::Line(1.0, GRID_BOT_Y),
    ];
    path(
        segments,
        Trace::Line(GRID_WIDTH, Paint::Foreground(GRID_OPACITY)),
    )
    .into()
}

fn stroke_segments(points: &[(f32, f32)]) -> Vec<Segment> {
    let mut segments = Vec::with_capacity(points.len());
    if let Some(&(x, y)) = points.first() {
        segments.push(Segment::Move(x, y));
        for &(px, py) in &points[1..] {
            segments.push(Segment::Line(px, py));
        }
    }
    segments
}

fn fill_segments(points: &[(f32, f32)]) -> Vec<Segment> {
    let mut segments = Vec::with_capacity(points.len() + 3);
    if let (Some(&(first_x, first_y)), Some(&(last_x, _))) = (points.first(), points.last()) {
        segments.push(Segment::Move(first_x, GRID_BOT_Y));
        segments.push(Segment::Line(first_x, first_y));
        for &(px, py) in &points[1..] {
            segments.push(Segment::Line(px, py));
        }
        segments.push(Segment::Line(last_x, GRID_BOT_Y));
        segments.push(Segment::Close);
    }
    segments
}

fn append_hover_layers(
    layers: &mut Vec<View<Shown>>,
    history: &History,
    placed: Option<Placed>,
    sample: Sample,
) {
    let (hx, hy) = history.normalized(sample);
    layers.push(
        path(
            [Segment::Move(hx, GRID_TOP_Y), Segment::Line(hx, GRID_BOT_Y)],
            Trace::Line(GRID_WIDTH, Paint::Foreground(HOVER_LINE_OPACITY)),
        )
        .into(),
    );
    if let Some(rect) = placed
        && rect.width > 0.0
        && rect.height > 0.0
    {
        let dot_paint = if sample.charging {
            paint::SUCCESS
        } else {
            paint::ACCENT
        };
        layers.push(
            pixel_path(
                circle_segments(hx * rect.width, hy * rect.height, HOVER_DOT_RADIUS),
                Trace::Fill(dot_paint),
            )
            .into(),
        );
    }
}

fn circle_segments(cx: f32, cy: f32, r: f32) -> [Segment; 6] {
    let k = r * CIRCLE_KAPPA;
    [
        Segment::Move(cx, cy - r),
        Segment::Cubic(cx + k, cy - r, cx + r, cy - k, cx + r, cy),
        Segment::Cubic(cx + r, cy + k, cx + k, cy + r, cx, cy + r),
        Segment::Cubic(cx - k, cy + r, cx - r, cy + k, cx - r, cy),
        Segment::Cubic(cx - r, cy - k, cx - k, cy - r, cx, cy - r),
        Segment::Close,
    ]
}

fn x_axis(history: &History) -> View<Shown> {
    let labels = axis_labels(history);
    let count = labels.len();
    let ticks = labels.into_iter().enumerate().map(|(index, text)| {
        let align = if index == 0 {
            Align::Start
        } else if index + 1 == count {
            Align::End
        } else {
            Align::Center
        };
        label(text)
            .font(Font::SMALL)
            .opacity(DIM)
            .align(align, Align::Center)
            .expand_width()
    });
    row(ticks)
        .margin(Insets {
            left: Y_AXIS_WIDTH + AXIS_GAP,
            ..Insets::default()
        })
        .into()
}

fn axis_labels(history: &History) -> Vec<String> {
    let span = history.window_end.saturating_sub(history.window_start);
    match history.range {
        HistoryRange::Day => {
            let clock = clock_format();
            let steps = 4u64;
            (0..=steps)
                .map(|step| {
                    if step == steps {
                        tr!("history-now")
                    } else {
                        let ts = history.window_start + span * step / steps;
                        format_clock_tick(ts, clock)
                    }
                })
                .collect()
        }
        HistoryRange::Week => week_axis_labels(history.window_end, &jiff::tz::TimeZone::system()),
    }
}

fn week_axis_labels(window_end: u64, tz: &jiff::tz::TimeZone) -> Vec<String> {
    let Ok(timestamp) = jiff::Timestamp::from_second(i64::try_from(window_end).unwrap_or(0)) else {
        return Vec::new();
    };
    let end_date = timestamp.to_zoned_datetime(tz.clone()).date();
    let days = 7i64;
    (0..=days)
        .map(|step| {
            if step == days {
                tr!("today")
            } else {
                let date = end_date
                    .checked_sub(jiff::Span::new().days(days - step))
                    .unwrap_or(end_date);
                meridian_time::date(date, Written::ShortWeekday)
            }
        })
        .collect()
}

fn format_clock_tick(unix_secs: u64, clock: meridian_time::Clock) -> String {
    let Ok(timestamp) = jiff::Timestamp::from_second(i64::try_from(unix_secs).unwrap_or(0)) else {
        return String::new();
    };
    let local = timestamp.to_zoned_datetime(jiff::tz::TimeZone::system());
    meridian_time::time(local.time(), clock, false)
}

fn format_hover_time(unix_secs: u64, range: HistoryRange) -> String {
    let Ok(timestamp) = jiff::Timestamp::from_second(i64::try_from(unix_secs).unwrap_or(0)) else {
        return String::new();
    };
    let local = timestamp.to_zoned_datetime(jiff::tz::TimeZone::system());
    let clock = clock_format();
    match range {
        HistoryRange::Day => meridian_time::time(local.time(), clock, false),
        HistoryRange::Week => {
            meridian_time::date_time(local.datetime(), Written::ShortWeekday, clock)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_filters_sentinels_and_non_finite_and_clamps_percentages() {
        let now = 100_000;
        let raw = vec![
            (99_900, 120.0, STATE_CHARGING),
            (99_600, f64::NAN, 2),
            (99_500, f64::INFINITY, 2),
            (97_000, 0.0, STATE_UNKNOWN),
            (96_300, -5.0, 2),
            (96_000, 50.0, 2),
        ];

        let history = sanitize(raw, HistoryRange::Day, now, None);
        assert_eq!(history.runs().len(), 2);
        assert_eq!(history.runs()[0].len(), 2);
        assert!((history.runs()[0][0].percentage - 50.0).abs() < f32::EPSILON);
        assert!(history.runs()[0][1].percentage.abs() < f32::EPSILON);
        assert!(!history.runs()[0][1].charging);

        assert_eq!(history.runs()[1].len(), 1);
        assert!((history.runs()[1][0].percentage - 100.0).abs() < f32::EPSILON);
        assert!(history.runs()[1][0].charging);
    }

    #[test]
    fn sanitize_splits_runs_across_time_gaps() {
        let now = 300_000;
        let raw = vec![
            (220_000, 80.0, 2),
            (220_600, 78.0, 2),
            // 20-hour powered-off gap exceeds DAY_MAX_GAP_SECS (18 h).
            (292_600, 76.0, 2),
            (293_200, 74.0, 2),
        ];

        let history = sanitize(raw, HistoryRange::Day, now, None);
        assert_eq!(history.runs().len(), 2);
        assert_eq!(history.runs()[0].len(), 2);
        assert_eq!(history.runs()[1].len(), 2);

        let week_now = 1_000_000;
        let week_raw = vec![
            (600_000, 90.0, 2),
            (603_600, 88.0, 2),
            // 40-hour powered-off gap exceeds WEEK_MAX_GAP_SECS (36 h).
            (747_600, 85.0, 2),
            (751_200, 83.0, 2),
        ];
        let week_history = sanitize(week_raw, HistoryRange::Week, week_now, None);
        assert_eq!(week_history.runs().len(), 2);
    }

    #[test]
    fn sanitize_day_history_keeps_standby_gaps_and_same_second_restart_continuous() {
        let now = 1_797_340_561;
        let raw = vec![
            (1_797_340_561, 77.0, 2),
            (1_797_340_082, 78.0, 2),
            (1_797_331_851, 79.0, 2),
            (1_797_331_606, 80.0, 1),
            (1_797_331_556, 79.0, 1),
            (1_797_331_441, 78.0, 1),
            (1_797_331_345, 77.0, 1),
            (1_797_331_273, 76.0, 1),
            (1_797_331_219, 75.0, 1),
            (1_797_331_146, 74.0, 1),
            (1_797_330_772, 73.0, 2),
            (1_797_330_338, 74.0, 2),
            (1_797_329_940, 75.0, 2),
            (1_797_329_573, 76.0, 2),
            (1_797_329_073, 77.0, 2),
            (1_797_328_734, 78.0, 2),
            (1_797_316_305, 79.0, 2),
            (1_797_315_229, 80.0, 2),
            (1_797_315_103, 79.0, 2),
            (1_797_315_103, 0.0, 0),
            (1_797_314_492, 77.0, 2),
            (1_797_314_362, 78.0, 2),
            (1_797_282_566, 79.0, 2),
            (1_797_282_373, 80.0, 1),
            (1_797_282_331, 79.0, 1),
            (1_797_282_205, 78.0, 1),
            (1_797_282_121, 77.0, 1),
            (1_797_282_037, 76.0, 1),
            (1_797_281_953, 75.0, 1),
            (1_797_281_881, 74.0, 1),
            (1_797_281_787, 73.0, 1),
            (1_797_281_713, 72.0, 1),
            (1_797_281_617, 71.0, 1),
            (1_797_281_533, 70.0, 1),
            (1_797_281_449, 69.0, 1),
            (1_797_281_365, 68.0, 1),
            (1_797_281_280, 67.0, 1),
            (1_797_281_197, 66.0, 1),
            (1_797_281_082, 65.0, 1),
            (1_797_281_029, 64.0, 1),
            (1_797_280_915, 63.0, 1),
            (1_797_280_860, 62.0, 1),
            (1_797_280_747, 61.0, 1),
            (1_797_280_692, 60.0, 1),
            (1_797_280_579, 59.0, 1),
            (1_797_280_482, 58.0, 1),
            (1_797_280_410, 57.0, 1),
            (1_797_280_314, 56.0, 1),
            (1_797_280_241, 55.0, 1),
            (1_797_280_145, 54.0, 1),
            (1_797_280_062, 53.0, 1),
            (1_797_279_977, 52.0, 1),
            (1_797_279_882, 51.0, 1),
            (1_797_279_850, 50.0, 1),
            (1_797_278_170, 49.0, 2),
            (1_797_277_939, 50.0, 2),
            (1_797_277_347, 51.0, 2),
            (1_797_275_104, 52.0, 2),
            (1_797_266_468, 53.0, 2),
            (1_797_266_010, 54.0, 2),
            (1_797_265_754, 55.0, 2),
            (1_797_265_457, 56.0, 2),
            (1_797_265_223, 57.0, 2),
            (1_797_264_961, 58.0, 2),
            (1_797_264_639, 59.0, 2),
            (1_797_264_395, 60.0, 2),
            (1_797_264_105, 61.0, 2),
            (1_797_263_750, 62.0, 2),
            (1_797_263_296, 63.0, 2),
            (1_797_263_196, 64.0, 2),
        ];

        let history = sanitize(raw, HistoryRange::Day, now, None);
        assert_eq!(history.runs().len(), 1);
        assert_eq!(history.point_count(), 69);
        assert_eq!(history.runs()[0].first().unwrap().time, 1_797_263_196);
        assert_eq!(history.runs()[0].last().unwrap().time, 1_797_340_561);
        assert_eq!(styled_polylines(&history).len(), 5);
    }

    #[test]
    fn sanitize_week_history_keeps_nonzero_unknown_bucket_and_pending_charge() {
        let now = 1_797_340_561;
        let raw = vec![
            (1_797_340_561, 77.0, STATE_UNKNOWN),
            (1_797_340_082, 78.0, 2),
            (1_797_331_851, 79.0, 2),
            (1_797_331_369, 80.0, STATE_PENDING_CHARGE),
            (1_797_329_738, 75.5, 2),
            (1_797_316_305, 79.0, 2),
            (1_797_315_229, 80.0, 2),
            (1_797_315_103, 79.0, 2),
            (1_797_315_103, 0.0, STATE_UNKNOWN),
            (1_797_314_427, 77.5, 2),
            (1_797_282_566, 79.0, 2),
            (1_797_282_373, 80.0, STATE_CHARGING),
            (1_797_147_939, 91.5, 2),
            (1_797_105_925, 99.0, 2),
            (1_797_098_186, 100.0, STATE_CHARGING),
            (1_796_971_701, 69.5, 2),
            (1_796_895_446, 77.0, 2),
            (1_796_887_305, 78.0, 2),
            (1_796_885_453, 79.0, 2),
            (1_796_838_880, 84.0, 2),
            (1_796_807_371, 93.0, 2),
        ];

        let history = sanitize(raw, HistoryRange::Week, now, None);
        // The 11.7 h, 12.9 h, and 21.2 h standby gaps stay in one run; the 37.3 h gap splits.
        assert_eq!(history.runs().len(), 2);
        assert_eq!(history.runs()[0].len(), 9);
        assert_eq!(history.runs()[0].first().unwrap().time, 1_796_807_371);
        assert_eq!(history.runs()[0].last().unwrap().time, 1_797_147_939);

        let recent = &history.runs()[1];
        assert_eq!(recent.len(), 11);
        let newest = recent.last().unwrap();
        assert_eq!(newest.time, 1_797_340_561);
        assert!((newest.percentage - 77.0).abs() < f32::EPSILON);
        assert!(!newest.charging);
        let pending = recent.iter().find(|s| s.time == 1_797_331_369).unwrap();
        assert!(pending.charging);
    }

    #[test]
    fn isolated_single_point_run_appends_dot_layer() {
        let now = 100_000;
        let raw = vec![
            (99_900, 80.0, STATE_CHARGING),
            (97_000, 0.0, STATE_UNKNOWN),
            (96_300, 60.0, 2),
            (96_000, 65.0, 2),
        ];
        let history = sanitize(raw, HistoryRange::Day, now, None);
        assert_eq!(history.runs().len(), 2);
        assert_eq!(history.runs()[1].len(), 1);
        let placed = Some(Placed {
            x: 0.0,
            y: 0.0,
            width: 400.0,
            height: PLOT_HEIGHT,
        });
        let mut layers = Vec::new();
        append_isolated_dots(&mut layers, &history, placed);
        assert_eq!(layers.len(), 1);
    }

    #[test]
    fn normalized_curve_stays_within_gridlines_at_extremes() {
        let history = History::empty(HistoryRange::Day, 100_000);
        let (_, y_full) = history.normalized(Sample {
            time: 100_000,
            percentage: 100.0,
            charging: true,
        });
        let (_, y_mid) = history.normalized(Sample {
            time: 50_000,
            percentage: 50.0,
            charging: false,
        });
        let (_, y_empty) = history.normalized(Sample {
            time: 13_600,
            percentage: 0.0,
            charging: false,
        });
        let half_stroke = (STROKE_WIDTH / 2.0) / PLOT_HEIGHT;
        assert!(y_full - half_stroke >= GRID_TOP_Y - 1e-6);
        assert!((y_mid - 0.5).abs() < 1e-6);
        assert!(y_empty + half_stroke <= GRID_BOT_Y + 1e-6);
    }

    #[test]
    fn week_axis_lists_seven_consecutive_weekdays_without_skipping() {
        let tz = jiff::tz::TimeZone::get("UTC").unwrap();
        // Tuesday, 2026-12-15 13:34:00 UTC -> 7 prior days Tue..Mon + Today.
        let labels = week_axis_labels(1_797_341_640, &tz);
        assert_eq!(labels.len(), 8);
        assert_eq!(labels.last().unwrap(), &tr!("today"));
        let weekdays = &labels[..7];
        let unique: std::collections::HashSet<&String> = weekdays.iter().collect();
        assert_eq!(
            unique.len(),
            7,
            "weekdays must not skip or repeat: {weekdays:?}"
        );

        // Crosses the 2026-03-08 spring-forward DST boundary in America/New_York.
        let dst_tz = jiff::tz::TimeZone::get("America/New_York").unwrap();
        let dst_labels = week_axis_labels(1_773_169_200, &dst_tz);
        assert_eq!(dst_labels.len(), 8);
        let dst_unique: std::collections::HashSet<&String> = dst_labels[..7].iter().collect();
        assert_eq!(
            dst_unique.len(),
            7,
            "DST boundary must not skip or repeat weekdays: {:?}",
            &dst_labels[..7]
        );
    }

    #[test]
    fn sanitize_bounds_oversized_input_to_max_samples() {
        let now = 500_000;
        let raw: Vec<(u32, f64, u32)> = (0..(MAX_HISTORY_SAMPLES + 500))
            .map(|i| ((now as u32).saturating_sub((i as u32) * 10), 65.0, 2))
            .collect();

        let history = sanitize(raw, HistoryRange::Day, now, None);
        assert!(history.point_count() <= MAX_HISTORY_SAMPLES);
        assert_eq!(history.point_count(), MAX_HISTORY_SAMPLES);
    }

    #[test]
    fn styled_polylines_separate_charging_and_discharging_continuously() {
        let now = 100_000;
        let raw = vec![
            (96_000, 60.0, 2),
            (96_600, 50.0, 2),
            (97_200, 70.0, STATE_CHARGING),
            (97_800, 100.0, STATE_FULLY_CHARGED),
            (98_400, 95.0, 2),
        ];

        let history = sanitize(raw, HistoryRange::Day, now, None);
        let lines = styled_polylines(&history);
        assert_eq!(lines.len(), 3);
        assert!(!lines[0].charging);
        assert_eq!(lines[0].points.len(), 2);
        assert!(lines[1].charging);
        assert_eq!(lines[1].points.len(), 3);
        assert!(!lines[2].charging);
        assert_eq!(lines[2].points.len(), 2);
        // Shared boundary points keep transitions continuous without visual breaks.
        assert_eq!(lines[0].points.last(), lines[1].points.first());
        assert_eq!(lines[1].points.last(), lines[2].points.first());
    }

    #[test]
    fn nearest_returns_closest_sample_in_window() {
        let now = 100_000;
        let raw = vec![
            (13_600, 20.0, 2),
            (56_800, 60.0, STATE_CHARGING),
            (100_000, 95.0, 2),
        ];
        let history = sanitize(raw, HistoryRange::Day, now, None);

        let mid = history.nearest(0.5).expect("middle sample");
        assert_eq!(mid.time, 56_800);
        assert!((mid.percentage - 60.0).abs() < f32::EPSILON);
        assert!(mid.charging);
    }

    #[test]
    fn sanitize_keeps_short_sentinel_continuous() {
        let now = 100_000;
        let raw = vec![
            (99_000, 70.0, 2),
            (99_120, 0.0, STATE_UNKNOWN),
            (99_125, 69.0, 2),
            (99_600, 68.0, 2),
        ];

        let history = sanitize(raw, HistoryRange::Day, now, None);
        assert_eq!(history.runs().len(), 1);
        assert_eq!(history.point_count(), 3);
    }

    #[test]
    fn sanitize_keeps_newest_samples_when_ascending_input_exceeds_limit() {
        let now = 500_000;
        let count = MAX_HISTORY_SAMPLES + 500;
        let start = (now as u32) - (count as u32 - 1) * 10;
        let raw: Vec<(u32, f64, u32)> = (0..count)
            .map(|i| (start + (i as u32) * 10, 65.0, 2))
            .collect();

        let history = sanitize(raw, HistoryRange::Day, now, None);
        assert_eq!(history.point_count(), MAX_HISTORY_SAMPLES);
        assert_eq!(
            history
                .runs()
                .last()
                .and_then(|run| run.last())
                .unwrap()
                .time,
            now
        );
    }

    #[test]
    fn sanitize_keeps_twelve_hour_standby_continuous_in_day_view() {
        let now = 1_797_414_048;
        let raw = vec![
            (1_797_363_486, 45.0, 2),
            (1_797_363_727, 44.0, 2),
            // 12 h 12 min overnight standby drop of 2% with no sentinel.
            (1_797_407_641, 42.0, 2),
            (1_797_407_715, 41.0, 2),
        ];

        let history = sanitize(raw, HistoryRange::Day, now, None);
        assert_eq!(history.runs().len(), 1);
        assert_eq!(history.point_count(), 4);
    }

    #[test]
    fn sanitize_anchors_left_edge_from_pre_window_sample() {
        let now = 200_000;
        let window_start = now - DAY_SECS;
        let raw = vec![
            ((window_start - 3_600) as u32, 80.0, 2),
            ((window_start + 3_600) as u32, 70.0, 2),
            ((window_start + 7_200) as u32, 65.0, 2),
        ];

        let history = sanitize(raw, HistoryRange::Day, now, None);
        assert_eq!(history.runs().len(), 1);
        let first = history.runs()[0].first().expect("left-edge anchor");
        assert_eq!(first.time, window_start);
        assert!((first.percentage - 75.0).abs() < 0.01);
        assert!(!first.charging);
    }

    #[test]
    fn sanitize_does_not_anchor_left_edge_across_powered_off_sentinel() {
        let now = 200_000;
        let window_start = now - DAY_SECS;
        let raw = vec![
            ((window_start - 3_600) as u32, 80.0, 2),
            ((window_start - 600) as u32, 0.0, STATE_UNKNOWN),
            ((window_start + 3_600) as u32, 70.0, 2),
            ((window_start + 7_200) as u32, 65.0, 2),
        ];

        let history = sanitize(raw, HistoryRange::Day, now, None);
        assert_eq!(history.runs().len(), 1);
        assert_eq!(history.runs()[0][0].time, window_start + 3_600);
    }

    #[test]
    fn sanitize_extends_right_edge_to_now_with_live_charge() {
        let now = 200_000;
        let raw = vec![
            ((now - 14_400) as u32, 75.0, STATE_CHARGING),
            ((now - 10_800) as u32, 80.0, STATE_PENDING_CHARGE),
        ];

        let history = sanitize(
            raw,
            HistoryRange::Day,
            now,
            Some((80.0, STATE_PENDING_CHARGE)),
        );
        assert_eq!(history.runs().len(), 1);
        assert_eq!(history.runs()[0].len(), 3);
        let last = history.runs()[0].last().expect("live trailing sample");
        assert_eq!(last.time, now);
        assert!((last.percentage - 80.0).abs() < f32::EPSILON);
        assert!(last.charging);
    }

    #[test]
    fn sanitize_ignores_live_charge_when_history_is_empty() {
        let now = 200_000;
        let history = sanitize(Vec::new(), HistoryRange::Day, now, Some((80.0, 2)));
        assert!(!history.has_data());
        assert_eq!(history.point_count(), 0);
    }

    #[test]
    fn sanitize_week_sentinel_splits_only_above_threshold() {
        let now = 1_000_000;
        let short_raw = vec![
            (900_000, 80.0, 2),
            (901_800, 0.0, STATE_UNKNOWN),
            (903_600, 78.0, 2),
        ];
        let short = sanitize(short_raw, HistoryRange::Week, now, None);
        assert_eq!(short.runs().len(), 1);

        let long_raw = vec![
            (900_000, 80.0, 2),
            (905_000, 0.0, STATE_UNKNOWN),
            (910_800, 78.0, 2),
        ];
        let long = sanitize(long_raw, HistoryRange::Week, now, None);
        assert_eq!(long.runs().len(), 2);
    }
}
