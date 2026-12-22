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
mod tests;
