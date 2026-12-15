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

const DAY_SECS: u64 = 86_400;
const WEEK_SECS: u64 = 604_800;
const DAY_RESOLUTION: u32 = 120;
const WEEK_RESOLUTION: u32 = 168;
const DAY_MAX_GAP_SECS: u64 = 3_600;
const WEEK_MAX_GAP_SECS: u64 = 21_600;

const PLOT_HEIGHT: f32 = 140.0;
const CARD_PADDING: f32 = 14.0;
const Y_AXIS_WIDTH: f32 = 36.0;
const AXIS_GAP: f32 = 8.0;
const STROKE_WIDTH: f32 = 2.0;
const GRID_WIDTH: f32 = 1.0;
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

    pub(crate) const fn resolution(self) -> u32 {
        match self {
            Self::Day => DAY_RESOLUTION,
            Self::Week => WEEK_RESOLUTION,
        }
    }

    pub(crate) const fn max_gap_secs(self) -> u64 {
        match self {
            Self::Day => DAY_MAX_GAP_SECS,
            Self::Week => WEEK_MAX_GAP_SECS,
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
        let y = (1.0 - sample.percentage / 100.0).clamp(0.0, 1.0);
        (x as f32, y)
    }
}

pub(crate) fn now_unix() -> u64 {
    u64::try_from(jiff::Timestamp::now().as_second()).unwrap_or(0)
}

pub(crate) fn sanitize(mut raw: Vec<(u32, f64, u32)>, range: HistoryRange, now: u64) -> History {
    let window_end = now;
    let window_start = window_end.saturating_sub(range.timespan_secs());
    raw.truncate(MAX_HISTORY_SAMPLES);
    raw.sort_unstable_by_key(|&(time, ..)| time);

    let mut runs: Vec<Vec<Sample>> = Vec::new();
    let mut current: Vec<Sample> = Vec::new();
    let mut gap_pending = false;

    for (time, value, state) in raw {
        if state == STATE_UNKNOWN {
            gap_pending = true;
            continue;
        }
        let time = u64::from(time);
        if time == 0 || time < window_start || !value.is_finite() {
            continue;
        }
        let sample = Sample {
            time,
            percentage: value.clamp(0.0, 100.0) as f32,
            charging: matches!(state, STATE_CHARGING | STATE_FULLY_CHARGED),
        };
        push_sample(
            &mut runs,
            &mut current,
            sample,
            gap_pending,
            range.max_gap_secs(),
        );
        gap_pending = false;
    }
    if !current.is_empty() {
        runs.push(current);
    }

    History {
        range,
        window_start,
        window_end,
        runs,
    }
}

fn push_sample(
    runs: &mut Vec<Vec<Sample>>,
    current: &mut Vec<Sample>,
    sample: Sample,
    gap_pending: bool,
    max_gap: u64,
) {
    let Some(last) = current.last_mut() else {
        current.push(sample);
        return;
    };
    if sample.time == last.time {
        *last = sample;
        return;
    }
    if gap_pending || sample.time.saturating_sub(last.time) > max_gap {
        runs.push(std::mem::take(current));
    }
    current.push(sample);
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

fn hovered_sample(
    history: &History,
    placed: Option<Placed>,
    pointer: Option<(f32, f32)>,
) -> Option<Sample> {
    let rect = placed?;
    let (x, _) = pointer?;
    if rect.width <= 0.0 {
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

    if let Some(sample) = hovered {
        append_hover_layers(&mut layers, history, placed, sample);
    }
    overlay(layers).into()
}

fn gridlines() -> View<Shown> {
    let segments = [
        Segment::Move(0.0, 0.0),
        Segment::Line(1.0, 0.0),
        Segment::Move(0.0, 0.5),
        Segment::Line(1.0, 0.5),
        Segment::Move(0.0, 1.0),
        Segment::Line(1.0, 1.0),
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
        segments.push(Segment::Move(first_x, 1.0));
        segments.push(Segment::Line(first_x, first_y));
        for &(px, py) in &points[1..] {
            segments.push(Segment::Line(px, py));
        }
        segments.push(Segment::Line(last_x, 1.0));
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
            [Segment::Move(hx, 0.0), Segment::Line(hx, 1.0)],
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
        HistoryRange::Week => {
            let steps = 6u64;
            (0..=steps)
                .map(|step| {
                    if step == steps {
                        tr!("today")
                    } else {
                        let ts = history.window_start + span * step / steps;
                        format_weekday_tick(ts)
                    }
                })
                .collect()
        }
    }
}

fn format_clock_tick(unix_secs: u64, clock: meridian_time::Clock) -> String {
    let Ok(timestamp) = jiff::Timestamp::from_second(i64::try_from(unix_secs).unwrap_or(0)) else {
        return String::new();
    };
    let local = timestamp.to_zoned_datetime(jiff::tz::TimeZone::system());
    meridian_time::time(local.time(), clock, false)
}

fn format_weekday_tick(unix_secs: u64) -> String {
    let Ok(timestamp) = jiff::Timestamp::from_second(i64::try_from(unix_secs).unwrap_or(0)) else {
        return String::new();
    };
    let local = timestamp.to_zoned_datetime(jiff::tz::TimeZone::system());
    meridian_time::date(local.date(), Written::ShortWeekday)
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
            (99_400, 0.0, STATE_UNKNOWN),
            (99_300, -5.0, 2),
            (99_000, 50.0, 2),
        ];

        let history = sanitize(raw, HistoryRange::Day, now);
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
        let now = 200_000;
        let raw = vec![
            (190_000, 80.0, 2),
            (190_600, 78.0, 2),
            // 2-hour shutdown gap exceeds DAY_MAX_GAP_SECS (3,600 s).
            (197_800, 76.0, 2),
            (198_400, 74.0, 2),
        ];

        let history = sanitize(raw, HistoryRange::Day, now);
        assert_eq!(history.runs().len(), 2);
        assert_eq!(history.runs()[0].len(), 2);
        assert_eq!(history.runs()[1].len(), 2);
    }

    #[test]
    fn sanitize_bounds_oversized_input_to_max_samples() {
        let now = 500_000;
        let raw: Vec<(u32, f64, u32)> = (0..(MAX_HISTORY_SAMPLES + 500))
            .map(|i| ((now as u32).saturating_sub((i as u32) * 10), 65.0, 2))
            .collect();

        let history = sanitize(raw, HistoryRange::Day, now);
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

        let history = sanitize(raw, HistoryRange::Day, now);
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
        let history = sanitize(raw, HistoryRange::Day, now);

        let mid = history.nearest(0.5).expect("middle sample");
        assert_eq!(mid.time, 56_800);
        assert!((mid.percentage - 60.0).abs() < f32::EPSILON);
        assert!(mid.charging);
    }
}
