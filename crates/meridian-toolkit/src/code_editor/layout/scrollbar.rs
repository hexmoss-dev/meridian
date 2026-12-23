//! Scrollbar track geometry, viewport metrics, and caret reveal scrolling for
//! [`super::LineLayoutCache`].

use super::{PAD_Y, TEXT_PAD_LEFT};
use crate::{
    tree::{BAR_REACH, BAR_ROOM, BAR_SHORTEST, BAR_SLIM},
    view::Axis,
};

const WRAP_PAD_RIGHT: f32 = 4.0;
const SCROLLBAR_GUTTER: f32 = BAR_ROOM + BAR_SLIM + TEXT_PAD_LEFT;

pub(crate) fn has_vertical_scrollbar(
    total_height: f32,
    viewport_height: f32,
    top_inset: f32,
    bottom_inset: f32,
) -> bool {
    (total_height - viewport_height).max(0.0) > 0.5
        && (viewport_height - top_inset - bottom_inset) > BAR_SHORTEST
}

pub(crate) fn has_horizontal_scrollbar(
    max_scroll_x: f32,
    text_width: f32,
    word_wrap: bool,
) -> bool {
    !word_wrap && max_scroll_x > 0.5 && text_width > BAR_SHORTEST
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ScrollbarTrack {
    pub(crate) axis: Axis,
    pub(crate) track_start: f32,
    pub(crate) track_len: f32,
    pub(crate) thumb_start: f32,
    pub(crate) thumb_len: f32,
    pub(crate) max_scroll: f32,
}

impl ScrollbarTrack {
    pub(crate) fn vertical(metrics: ViewportMetrics, scroll_y: f32) -> Option<Self> {
        if !has_vertical_scrollbar(
            metrics.total_height,
            metrics.height,
            metrics.top_inset,
            metrics.bottom_inset,
        ) {
            return None;
        }
        let track_start = metrics.top_inset + BAR_ROOM;
        let track_len =
            (metrics.height - metrics.top_inset - metrics.bottom_inset - BAR_ROOM * 2.0).max(1.0);
        let ratio = (metrics.height / metrics.total_height.max(1.0)).clamp(0.0, 1.0);
        let thumb_len = (track_len * ratio).clamp(BAR_SHORTEST.min(track_len), track_len);
        let travel = (track_len - thumb_len).max(0.0);
        let thumb_start = track_start + travel * (scroll_y / metrics.max_scroll_y).clamp(0.0, 1.0);
        Some(Self {
            axis: Axis::Down,
            track_start,
            track_len,
            thumb_start,
            thumb_len,
            max_scroll: metrics.max_scroll_y,
        })
    }

    pub(crate) fn horizontal(
        metrics: ViewportMetrics,
        scroll_x: f32,
        word_wrap: bool,
    ) -> Option<Self> {
        if !has_horizontal_scrollbar(metrics.max_scroll_x, metrics.text_width, word_wrap) {
            return None;
        }
        let track_start = metrics.gutter_width + BAR_ROOM;
        let track_len = (metrics.text_width - BAR_ROOM * 2.0).max(1.0);
        let total_w = metrics.text_width + metrics.max_scroll_x;
        let ratio = (metrics.text_width / total_w.max(1.0)).clamp(0.0, 1.0);
        let thumb_len = (track_len * ratio).clamp(BAR_SHORTEST.min(track_len), track_len);
        let travel = (track_len - thumb_len).max(0.0);
        let thumb_start = track_start + travel * (scroll_x / metrics.max_scroll_x).clamp(0.0, 1.0);
        Some(Self {
            axis: Axis::Across,
            track_start,
            track_len,
            thumb_start,
            thumb_len,
            max_scroll: metrics.max_scroll_x,
        })
    }

    pub(crate) fn travel(self) -> f32 {
        (self.track_len - self.thumb_len).max(0.0)
    }

    pub(crate) fn thumb_ratio(self) -> f32 {
        if self.max_scroll > 0.0 {
            self.travel() / self.max_scroll
        } else {
            0.0
        }
    }

    pub(crate) fn on_thumb(self, along: f32) -> bool {
        along >= self.thumb_start - BAR_ROOM && along < self.thumb_start + self.thumb_len + BAR_ROOM
    }

    pub(crate) fn offset_for_track_click(self, along: f32) -> f32 {
        let travel = self.travel();
        if travel <= 0.0 || self.max_scroll <= 0.0 {
            return 0.0;
        }
        let frac = ((along - self.track_start - self.thumb_len * 0.5) / travel).clamp(0.0, 1.0);
        frac * self.max_scroll
    }
}

pub(crate) fn scrollbar_at(
    metrics: ViewportMetrics,
    scroll: (f32, f32),
    word_wrap: bool,
    local: (f32, f32),
) -> Option<ScrollbarTrack> {
    let vbar = ScrollbarTrack::vertical(metrics, scroll.1);
    let v_end = (metrics.height - metrics.bottom_inset).max(metrics.top_inset);
    if let Some(track) = vbar
        && local.0 >= (metrics.width - BAR_REACH).max(0.0)
        && local.0 < metrics.width
        && local.1 >= metrics.top_inset
        && local.1 < v_end
    {
        return Some(track);
    }
    let hbar = ScrollbarTrack::horizontal(metrics, scroll.0, word_wrap)?;
    let h_right = if vbar.is_some() {
        (metrics.width - BAR_REACH).max(metrics.gutter_width)
    } else {
        metrics.width
    };
    let h_bottom = (metrics.height - metrics.bottom_inset).max(0.0);
    if local.1 >= (h_bottom - BAR_REACH).max(0.0)
        && local.1 < h_bottom
        && local.0 >= metrics.gutter_width
        && local.0 < h_right
    {
        return Some(hbar);
    }
    None
}

pub(super) fn text_width_for(width: f32, text_x: f32, word_wrap: bool, vbar_reserved: bool) -> f32 {
    let right_pad = if word_wrap && vbar_reserved {
        SCROLLBAR_GUTTER
    } else {
        WRAP_PAD_RIGHT
    };
    (width - text_x - right_pad).max(1.0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum RevealCaret {
    #[default]
    None,
    EnsureVisible,
    Center,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ViewportMetrics {
    pub(crate) width: f32,
    pub(crate) height: f32,
    pub(crate) top_inset: f32,
    pub(crate) bottom_inset: f32,
    pub(crate) gutter_width: f32,
    pub(crate) text_x: f32,
    pub(crate) text_width: f32,
    pub(crate) line_height: f32,
    pub(crate) total_height: f32,
    pub(crate) max_scroll_x: f32,
    pub(crate) max_scroll_y: f32,
}

impl ViewportMetrics {
    pub(crate) fn pad_top(self) -> f32 {
        PAD_Y + self.top_inset
    }

    pub(crate) fn pad_bottom(self) -> f32 {
        PAD_Y + self.bottom_inset
    }
}

pub(crate) fn reveal_scroll_targets(
    scroll: (f32, f32),
    caret: (f32, f32, f32),
    metrics: ViewportMetrics,
    reveal: RevealCaret,
    word_wrap: bool,
) -> (f32, f32) {
    let (mut sx, mut sy) = (
        scroll.0.clamp(0.0, metrics.max_scroll_x),
        scroll.1.clamp(0.0, metrics.max_scroll_y),
    );
    if word_wrap {
        sx = 0.0;
    }
    let (caret_x, caret_y, caret_h) = caret;
    let pad_top = metrics.pad_top();
    let pad_bottom = metrics.pad_bottom();
    match reveal {
        RevealCaret::None => return (sx, sy),
        RevealCaret::Center => {
            let center_y = (metrics.height + metrics.top_inset - metrics.bottom_inset) * 0.5;
            sy = (caret_y + caret_h * 0.5 - center_y).clamp(0.0, metrics.max_scroll_y);
        }
        RevealCaret::EnsureVisible => {
            if caret_y < sy + pad_top {
                sy = (caret_y - pad_top).max(0.0);
            } else if caret_y + caret_h > sy + metrics.height - pad_bottom {
                sy = (caret_y + caret_h - metrics.height + pad_bottom)
                    .clamp(0.0, metrics.max_scroll_y);
            }
        }
    }
    if !word_wrap {
        let right_margin = 16.0_f32.min(metrics.text_width * 0.25);
        if caret_x < sx {
            sx = caret_x.max(0.0);
        } else if caret_x + right_margin > sx + metrics.text_width {
            sx = (caret_x + right_margin - metrics.text_width).clamp(0.0, metrics.max_scroll_x);
        }
    }
    (sx, sy)
}
