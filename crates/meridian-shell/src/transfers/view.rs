use std::f32::consts::FRAC_PI_2;

use meridian_locale::tr;
use meridian_toolkit::{
    Align, Axis, Font, Insets, Paint, Segment, Trace, View, Widget, WidgetInput, WidgetLayout,
    WidgetLook, button, column, icon, icon_button, label, overlay, paint, path, progress, row,
    scroll, spinner, style::DIM,
};

use super::{Summary, Transfer, TransferKey, TransferState};

pub(super) const CARD_MIN_WIDTH: f32 = 300.0;
pub(super) const CARD_MAX_WIDTH: f32 = 360.0;
const LIST_MAX_HEIGHT: f32 = 320.0;
const TILE_RATIO: f32 = 52.0 / 64.0;
const RING_TRACK_ALPHA: f32 = 0.28;
pub(super) const RING_INSET: f32 = 0.16;
pub(super) const RING_STROKE_RATIO: f32 = 0.08;
pub(super) const ICON_RATIO: f32 = 0.40;
/// Intrinsic layout size of `meridian_toolkit::spinner()`.
const SPINNER_INTRINSIC: f32 = 16.0;
pub(super) const BADGE_MIN: f32 = 16.0;
const BADGE_BORDER: f32 = 1.5;
const BADGE_PADDING: Insets = Insets {
    top: 1.0,
    right: 5.0,
    bottom: 1.0,
    left: 5.0,
};
pub(super) const TILE_ACCENT: Paint = Paint::styled(|style| Paint::Color(style.accent.button));
pub(super) const TILE_ON_ACCENT: Paint = Paint::Color([1.0; 4]);

pub fn tooltip(summary: &Summary) -> String {
    let base = match summary.active {
        0 | 1 => tr!("transfers"),
        count => tr!("count-transfer", count = count),
    };
    let pct = summary
        .progress
        .map(|fraction| (fraction.clamp(0.0, 1.0) * 100.0).round() as u32);
    match (summary.paused, pct) {
        (true, Some(pct)) => format!("{base} · {} · {pct}%", tr!("paused")),
        (true, None) => format!("{base} · {}", tr!("paused")),
        (false, Some(pct)) => format!("{base} · {pct}%"),
        (false, None) => base,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct TilePalette {
    pub(super) background: Paint,
    pub(super) foreground: Paint,
}

pub(super) fn tile_palette(summary: &Summary) -> TilePalette {
    if summary.waiting {
        TilePalette {
            background: paint::WARNING,
            foreground: paint::ON_WARNING,
        }
    } else if summary.failed && summary.active == 0 {
        TilePalette {
            background: paint::ERROR,
            foreground: paint::ON_ERROR,
        }
    } else {
        TilePalette {
            background: TILE_ACCENT,
            foreground: TILE_ON_ACCENT,
        }
    }
}

pub(super) fn tile_size(size: f32) -> f32 {
    (size * TILE_RATIO).round()
}

fn count_badge<M: 'static>(count: usize) -> View<M> {
    overlay![
        label(count.to_string())
            .font(Font::SMALL.bold().tabular())
            .margin(BADGE_PADDING)
            .align(Align::Center, Align::Center)
    ]
    .min_size(BADGE_MIN, BADGE_MIN)
    .radius(meridian_toolkit::style::control_radius(BADGE_MIN))
    .background(TILE_ACCENT)
    .foreground(TILE_ON_ACCENT)
    .border(BADGE_BORDER, paint::CARD)
    .align(Align::End, Align::End)
    .into()
}

pub(super) fn tile_spinner_scale(icon_size: f32) -> f32 {
    (icon_size / SPINNER_INTRINSIC).min(1.0)
}

pub(super) fn tile_center<M: 'static>(summary: &Summary, icon_size: f32) -> View<M> {
    if summary.paused {
        icon("media-playback-pause-symbolic", icon_size)
            .align(Align::Center, Align::Center)
            .into()
    } else if summary.progress.is_none() && summary.active > 0 {
        let spin = spinner()
            .min_size(icon_size, icon_size)
            .align(Align::Center, Align::Center);
        let scale = tile_spinner_scale(icon_size);
        if scale < 1.0 { spin.scale(scale) } else { spin }
    } else {
        icon("file-transfer-symbolic", icon_size)
            .align(Align::Center, Align::Center)
            .into()
    }
}

pub fn tile<M: 'static>(summary: &Summary, size: f32) -> View<M> {
    let palette = tile_palette(summary);
    let inner = tile_size(size);
    let stroke = (inner * RING_STROKE_RATIO).clamp(2.0, 5.0);
    let icon_size = (inner * ICON_RATIO).round();
    let track = path(
        arc_segments(1.0, RING_INSET),
        Trace::Line(stroke, Paint::Foreground(RING_TRACK_ALPHA)),
    )
    .min_size(inner, inner);
    let mut tile_layers: Vec<View<M>> = vec![track.into()];
    if let Some(fraction) = summary.progress
        && fraction > 0.005
    {
        let arc = path(
            arc_segments(fraction, RING_INSET),
            Trace::Line(stroke, Paint::Foreground(1.0)),
        )
        .min_size(inner, inner);
        tile_layers.push(arc.into());
    }
    tile_layers.push(tile_center(summary, icon_size));
    let body = overlay(tile_layers)
        .min_size(inner, inner)
        .radius(meridian_toolkit::style::control_radius(inner))
        .background(palette.background)
        .foreground(palette.foreground)
        .align(Align::Center, Align::Center);
    let mut layers: Vec<View<M>> = vec![body.into()];
    if summary.active > 1 {
        layers.push(count_badge(summary.active));
    }
    overlay(layers).min_size(size, size).into()
}

pub fn card<M: Clone + 'static>(
    entries: &[Transfer],
    on_pause: impl Fn(TransferKey) -> M + 'static,
    on_resume: impl Fn(TransferKey) -> M + 'static,
    on_cancel: impl Fn(TransferKey) -> M + 'static,
    on_open: impl Fn(TransferKey) -> M + 'static,
) -> View<M> {
    let openable = entries.iter().find(|entry| entry.can_open);
    let mut header_parts: Vec<View<M>> = vec![
        label(tr!("transfers"))
            .font(Font::HEADING)
            .align(Align::Start, Align::Center)
            .expand_width()
            .into(),
    ];
    if let Some(first) = openable {
        header_parts.push(
            button(tr!("open"))
                .flat()
                .small()
                .on_press(on_open(first.key.clone()))
                .into(),
        );
    }
    let rows: Vec<View<M>> = entries
        .iter()
        .map(|entry| transfer_row(entry, &on_pause, &on_resume, &on_cancel, &on_open))
        .collect();
    let list = scroll(Axis::Down, column(rows).spacing(8.0)).max_content_size(LIST_MAX_HEIGHT);
    column![row(header_parts).spacing(8.0), list]
        .spacing(10.0)
        .min_size(CARD_MIN_WIDTH, 0.0)
        .max_width(CARD_MAX_WIDTH)
        .into()
}

fn transfer_row<M: Clone + 'static>(
    entry: &Transfer,
    on_pause: &impl Fn(TransferKey) -> M,
    on_resume: &impl Fn(TransferKey) -> M,
    on_cancel: &impl Fn(TransferKey) -> M,
    on_open: &impl Fn(TransferKey) -> M,
) -> View<M> {
    let mut heading: Vec<View<M>> = vec![
        label(&entry.title)
            .font(Font::HEADING)
            .ellipsize()
            .align(Align::Start, Align::Center)
            .expand_width()
            .into(),
    ];
    heading.extend(row_actions(entry, on_pause, on_resume, on_cancel));
    let mut lines: Vec<View<M>> = vec![row(heading).spacing(8.0).into(), transfer_meter(entry)];
    if !entry.detail.is_empty() {
        lines.push(
            label(&entry.detail)
                .font(Font::SMALL)
                .opacity(DIM)
                .ellipsize()
                .align(Align::Start, Align::Center)
                .expand_width()
                .into(),
        );
    }
    let row_view = overlay![column(lines).spacing(6.0).margin(Insets::all(6.0))]
        .radius(10.0)
        .key(("transfer", entry.key.sender.clone(), entry.key.id.clone()));
    if entry.can_open {
        row_view
            .hover_background(paint::LIST_ROW_HOVER)
            .on_press(on_open(entry.key.clone()))
            .into()
    } else {
        row_view.into()
    }
}

fn row_actions<M: Clone + 'static>(
    entry: &Transfer,
    on_pause: &impl Fn(TransferKey) -> M,
    on_resume: &impl Fn(TransferKey) -> M,
    on_cancel: &impl Fn(TransferKey) -> M,
) -> Vec<View<M>> {
    let mut buttons = Vec::new();
    if entry.pausable && entry.state == TransferState::Running {
        buttons.push(
            icon_button("media-playback-pause-symbolic", tr!("pause"))
                .flat()
                .small()
                .on_press(on_pause(entry.key.clone()))
                .into(),
        );
    } else if entry.pausable && entry.state == TransferState::Paused {
        buttons.push(
            icon_button("media-playback-start-symbolic", tr!("resume"))
                .flat()
                .small()
                .on_press(on_resume(entry.key.clone()))
                .into(),
        );
    }
    if entry.cancellable && entry.state.is_active() {
        buttons.push(
            icon_button("process-stop-symbolic", tr!("cancel"))
                .flat()
                .small()
                .on_press(on_cancel(entry.key.clone()))
                .into(),
        );
    }
    buttons
}

fn transfer_meter<M: 'static>(entry: &Transfer) -> View<M> {
    match entry.state {
        TransferState::Running => match entry.progress {
            Some(fraction) => progress(paint::ACCENT, fraction),
            None => spinner().align(Align::Start, Align::Center),
        },
        TransferState::Waiting => match entry.progress {
            Some(fraction) => progress(paint::WARNING_TEXT, fraction),
            None => spinner().align(Align::Start, Align::Center),
        },
        TransferState::Paused => match entry.progress {
            Some(fraction) => progress(Paint::Foreground(DIM), fraction),
            None => icon("media-playback-pause-symbolic", 16.0)
                .opacity(DIM)
                .align(Align::Start, Align::Center)
                .into(),
        },
        TransferState::Done => progress(paint::ACCENT, 1.0),
        TransferState::Cancelled => icon("action-unavailable-symbolic", 16.0)
            .opacity(DIM)
            .align(Align::Start, Align::Center)
            .into(),
        TransferState::Failed => icon("dialog-error-symbolic", 16.0)
            .foreground(paint::ERROR_TEXT)
            .align(Align::Start, Align::Center)
            .into(),
    }
}

/// Normalized cubic-Bezier circular arc starting at 12 o'clock clockwise.
pub(crate) fn arc_segments(fraction: f32, inset: f32) -> Vec<Segment> {
    let fraction = fraction.clamp(0.0, 1.0);
    if fraction <= 0.0 {
        return Vec::new();
    }
    let radius = 0.5 - inset;
    let center = 0.5;
    let total = fraction * std::f32::consts::TAU;
    let pieces = ((total / FRAC_PI_2).ceil() as usize).clamp(1, 4);
    let step = total / pieces as f32;
    let handle = (4.0 / 3.0) * (step / 4.0).tan();
    let point = |angle: f32| (center + radius * angle.cos(), center + radius * angle.sin());
    let start_angle = -FRAC_PI_2;
    let (sx, sy) = point(start_angle);
    let mut segments = Vec::with_capacity(pieces + 2);
    segments.push(Segment::Move(sx, sy));
    for idx in 0..pieces {
        let a0 = start_angle + idx as f32 * step;
        let a1 = a0 + step;
        let (x0, y0) = point(a0);
        let (x1, y1) = point(a1);
        let c1x = x0 - radius * handle * a0.sin();
        let c1y = y0 + radius * handle * a0.cos();
        let c2x = x1 + radius * handle * a1.sin();
        let c2y = y1 - radius * handle * a1.cos();
        segments.push(Segment::Cubic(c1x, c1y, c2x, c2y, x1, y1));
    }
    if fraction >= 1.0 {
        segments.push(Segment::Close);
    }
    segments
}
