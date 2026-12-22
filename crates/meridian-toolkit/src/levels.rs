//! GPU-rendered audio level bars updated in place without rebuilding the view
//! tree, paced by the surface's frame callbacks.

use std::{
    cell::RefCell,
    fmt,
    hash::{Hash, Hasher},
    rc::Rc,
};

use meridian_canvas::{Color, NodeData, Rect, Rectangle};
use meridian_style::Style;

use crate::{
    IntoView, Widget, WidgetLayout, paint,
    tree::Place,
    view::{Kind, Length, Paint, View},
};

/// Maximum bars one [`LevelsHandle`] holds, keeping a meter's canvas nodes
/// well below `meridian_canvas::limits::CHILDREN` even with tracks and peaks.
pub const MAX_LEVEL_BARS: usize = 256;

const DEFAULT_HEIGHT: f32 = 32.0;
const DEFAULT_SPACING: f32 = 3.0;
const DEFAULT_RADIUS: f32 = 2.0;
const DEFAULT_MIN_BAR_HEIGHT: f32 = 2.0;
const PEAK_CAP_HEIGHT: f32 = 2.0;
const PEAK_DECAY_PER_UPDATE: f32 = 0.03;

struct LiveLevels {
    values: Vec<f32>,
    peaks: Vec<f32>,
    on_change: Option<Rc<dyn Fn()>>,
}

/// Handle to update a [`Levels`] meter's bar heights in place without
/// triggering `App::body` or `Component::view` rebuilds.
///
/// Updates wake the surface's draw pass directly and coalesce into one small
/// canvas scene edit per display frame paced by Wayland frame callbacks.
#[derive(Clone)]
pub struct LevelsHandle(Rc<RefCell<LiveLevels>>);

impl PartialEq for LevelsHandle {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for LevelsHandle {}

impl Hash for LevelsHandle {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Rc::as_ptr(&self.0).hash(state);
    }
}

impl fmt::Debug for LevelsHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LevelsHandle")
            .field("bars", &self.0.borrow().values.len())
            .finish()
    }
}

impl LevelsHandle {
    /// Creates a handle for `bar_count` bars (clamped to `1..=MAX_LEVEL_BARS`),
    /// initialized to `0.0`.
    #[must_use]
    pub fn new(bar_count: usize) -> Self {
        let count = bar_count.clamp(1, MAX_LEVEL_BARS);
        Self(Rc::new(RefCell::new(LiveLevels {
            values: vec![0.0; count],
            peaks: vec![0.0; count],
            on_change: None,
        })))
    }

    /// Number of bars managed by this handle.
    #[must_use]
    pub fn bar_count(&self) -> usize {
        self.0.borrow().values.len()
    }

    /// Current bar heights in `0.0..=1.0`.
    #[must_use]
    pub fn values(&self) -> Vec<f32> {
        self.0.borrow().values.clone()
    }

    /// Current peak marker heights in `0.0..=1.0`.
    #[must_use]
    pub fn peaks(&self) -> Vec<f32> {
        self.0.borrow().peaks.clone()
    }

    /// Updates bar heights from `heights` (clamped to `0.0..=1.0`; `NaN` maps
    /// to `0.0`) and steps peak markers. Missing trailing bars fall back to
    /// `0.0`; extra entries past [`Self::bar_count`] are ignored.
    pub fn set(&self, heights: &[f32]) {
        let notify = {
            let mut live = self.0.borrow_mut();
            let mut changed = false;
            for idx in 0..live.values.len() {
                let next = clamp_level(heights.get(idx).copied().unwrap_or(0.0));
                if live.values[idx].to_bits() != next.to_bits() {
                    live.values[idx] = next;
                    changed = true;
                }
                let prev_peak = live.peaks[idx];
                let next_peak = next.max((prev_peak - PEAK_DECAY_PER_UPDATE).max(0.0));
                if prev_peak.to_bits() != next_peak.to_bits() {
                    live.peaks[idx] = next_peak;
                    changed = true;
                }
            }
            changed.then(|| live.on_change.clone()).flatten()
        };
        if let Some(notify) = notify {
            notify();
        }
    }

    /// Sets explicit peak marker heights (clamped to `0.0..=1.0`).
    pub fn set_peaks(&self, peaks: &[f32]) {
        let notify = {
            let mut live = self.0.borrow_mut();
            let mut changed = false;
            for idx in 0..live.peaks.len() {
                let next = clamp_level(peaks.get(idx).copied().unwrap_or(0.0));
                if live.peaks[idx].to_bits() != next.to_bits() {
                    live.peaks[idx] = next;
                    changed = true;
                }
            }
            changed.then(|| live.on_change.clone()).flatten()
        };
        if let Some(notify) = notify {
            notify();
        }
    }

    /// Resets peak markers down to the current bar heights.
    pub fn reset_peaks(&self) {
        let notify = {
            let mut live = self.0.borrow_mut();
            let mut changed = false;
            for idx in 0..live.peaks.len() {
                let value = live.values[idx];
                if live.peaks[idx].to_bits() != value.to_bits() {
                    live.peaks[idx] = value;
                    changed = true;
                }
            }
            changed.then(|| live.on_change.clone()).flatten()
        };
        if let Some(notify) = notify {
            notify();
        }
    }

    /// Resets all bar heights and peak markers to `0.0`.
    pub fn clear(&self) {
        let notify = {
            let live = &mut *self.0.borrow_mut();
            let mut changed = false;
            for slot in live.values.iter_mut().chain(live.peaks.iter_mut()) {
                if slot.to_bits() != 0.0f32.to_bits() {
                    *slot = 0.0;
                    changed = true;
                }
            }
            changed.then(|| live.on_change.clone()).flatten()
        };
        if let Some(notify) = notify {
            notify();
        }
    }

    pub(crate) fn bind(&self, notify: Rc<dyn Fn()>) {
        self.0.borrow_mut().on_change = Some(notify);
    }

    fn snapshot(&self) -> (Vec<f32>, Vec<f32>) {
        let live = self.0.borrow();
        (live.values.clone(), live.peaks.clone())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LevelsSpec {
    pub(crate) handle: LevelsHandle,
    pub(crate) spacing: f32,
    pub(crate) radius: f32,
    pub(crate) min_bar_height: f32,
    pub(crate) color: Paint,
    pub(crate) track_color: Option<Paint>,
    pub(crate) peak_markers: bool,
    pub(crate) peak_color: Paint,
}

impl LevelsSpec {
    pub(crate) fn in_style(&mut self, style: &Style) {
        self.color = self.color.in_style(style);
        if let Some(track) = &mut self.track_color {
            *track = track.in_style(style);
        }
        self.peak_color = self.peak_color.in_style(style);
    }
}

/// GPU-drawn vertical bar meter or spectrum view created by [`levels`].
#[must_use]
pub struct Levels<M>(View<M>);

/// Creates a GPU-drawn vertical bar meter bound to `handle`.
///
/// Bar heights update via [`LevelsHandle::set`] without rebuilding the
/// application's view tree.
#[track_caller]
pub fn levels<M>(handle: &LevelsHandle) -> Levels<M> {
    let spec = LevelsSpec {
        handle: handle.clone(),
        spacing: DEFAULT_SPACING,
        radius: DEFAULT_RADIUS,
        min_bar_height: DEFAULT_MIN_BAR_HEIGHT,
        color: paint::ACCENT,
        track_color: Some(Paint::Foreground(0.10)),
        peak_markers: false,
        peak_color: Paint::Foreground(0.85),
    };
    Levels(
        crate::view::view_of(Kind::Levels(Box::new(spec)))
            .min_size(0.0, DEFAULT_HEIGHT)
            .expand_width(),
    )
}

impl<M> Levels<M> {
    fn edit_spec(mut self, edit: impl FnOnce(&mut LevelsSpec)) -> Self {
        if let Kind::Levels(spec) = &mut self.0.kind {
            edit(spec);
        }
        self
    }

    /// Horizontal gap between adjacent bars in logical pixels.
    pub fn spacing(self, spacing: impl Into<Length>) -> Self {
        let gap = spacing.into().0.max(0.0);
        self.edit_spec(|spec| spec.spacing = gap)
    }

    /// Bar fill paint (defaults to [`paint::ACCENT`]).
    pub fn color(self, color: impl Into<Paint>) -> Self {
        let paint = color.into();
        self.edit_spec(|spec| spec.color = paint)
    }

    /// Background bar track paint (defaults to faint foreground tint).
    pub fn track_color(self, color: impl Into<Paint>) -> Self {
        let paint = color.into();
        self.edit_spec(|spec| spec.track_color = Some(paint))
    }

    /// Hides the background tracks behind bars.
    pub fn no_track(self) -> Self {
        self.edit_spec(|spec| spec.track_color = None)
    }

    /// Draws peak-hold indicator caps above each bar when `show` is `true`.
    pub fn peak_markers(self, show: bool) -> Self {
        self.edit_spec(|spec| spec.peak_markers = show)
    }

    /// Paint used for peak-hold caps when [`Self::peak_markers`] is enabled.
    pub fn peak_color(self, color: impl Into<Paint>) -> Self {
        let paint = color.into();
        self.edit_spec(|spec| spec.peak_color = paint)
    }

    /// Corner radius of each bar in logical pixels (clamped to half the bar width).
    pub fn radius(self, radius: impl Into<Length>) -> Self {
        let corner = radius.into().0.max(0.0);
        self.edit_spec(|spec| spec.radius = corner)
    }

    /// Minimum drawn height for a silent (`0.0`) bar in logical pixels.
    pub fn min_bar_height(self, height: impl Into<Length>) -> Self {
        let min_h = height.into().0.max(0.0);
        self.edit_spec(|spec| spec.min_bar_height = min_h)
    }
}

impl<M> From<Levels<M>> for View<M> {
    fn from(widget: Levels<M>) -> Self {
        widget.0
    }
}

impl<M> IntoView<M> for Levels<M> {}

impl<M> Widget for Levels<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self(change(self.0))
    }
}

fn clamp_level(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn bar_geometry(width: f32, count: usize, spacing: f32) -> (f32, f32) {
    let gaps = count.saturating_sub(1) as f32;
    let max_gap = if gaps > 0.0 {
        ((width - count as f32) / gaps).max(0.0)
    } else {
        0.0
    };
    let effective_gap = spacing.max(0.0).min(max_gap);
    let bar_width = ((width - effective_gap * gaps) / count as f32).max(1.0);
    (bar_width, effective_gap)
}

fn solid_rect(rect: Rect, radius: f32, color: Color) -> NodeData {
    NodeData::Rectangle(Rectangle {
        rect,
        radii: [radius; 4],
        color,
        bottom: None,
        border: None,
    })
}

struct BarPalette {
    bar_width: f32,
    gap: f32,
    height: f32,
    corner: f32,
    min_h: f32,
    cap_h: f32,
    bar_color: Color,
    track_color: Option<Color>,
    peak_markers: bool,
    peak_color: Color,
}

fn push_bar_nodes(
    nodes: &mut Vec<NodeData>,
    palette: &BarPalette,
    idx: usize,
    value: f32,
    peak: f32,
) {
    let x = idx as f32 * (palette.bar_width + palette.gap);
    if let Some(track) = palette.track_color {
        nodes.push(solid_rect(
            Rect {
                x,
                y: 0.0,
                width: palette.bar_width,
                height: palette.height,
            },
            palette.corner,
            track,
        ));
    }
    let bar_h =
        (palette.min_h + (palette.height - palette.min_h) * value).clamp(0.0, palette.height);
    nodes.push(solid_rect(
        Rect {
            x,
            y: palette.height - bar_h,
            width: palette.bar_width,
            height: bar_h,
        },
        palette.corner.min(bar_h * 0.5),
        palette.bar_color,
    ));
    if palette.peak_markers {
        // Keep peak node count fixed so scene edits update nodes in place
        // without destroying or relisting group children.
        let color = if peak > 0.001 {
            palette.peak_color
        } else {
            [
                palette.peak_color[0],
                palette.peak_color[1],
                palette.peak_color[2],
                0.0,
            ]
        };
        let peak_y =
            (palette.height - peak * palette.height).clamp(0.0, palette.height - palette.cap_h);
        nodes.push(solid_rect(
            Rect {
                x,
                y: peak_y,
                width: palette.bar_width,
                height: palette.cap_h,
            },
            palette.corner.min(palette.cap_h * 0.5),
            color,
        ));
    }
}

pub(crate) fn levels_nodes(spec: &LevelsSpec, place: Place, foreground: Color) -> Vec<NodeData> {
    if place.width <= 0.0 || place.height <= 0.0 {
        return Vec::new();
    }
    let (values, peaks) = spec.handle.snapshot();
    if values.is_empty() {
        return Vec::new();
    }
    let (bar_width, gap) = bar_geometry(place.width, values.len(), spec.spacing);
    let track_color = spec.track_color.map(|paint| paint.over(foreground));
    let palette = BarPalette {
        bar_width,
        gap,
        height: place.height,
        corner: spec.radius.min(bar_width * 0.5),
        min_h: spec.min_bar_height.clamp(0.0, place.height),
        cap_h: PEAK_CAP_HEIGHT.min(place.height),
        bar_color: spec.color.over(foreground),
        track_color,
        peak_markers: spec.peak_markers,
        peak_color: spec.peak_color.over(foreground),
    };
    let per_bar = 1 + usize::from(track_color.is_some()) + usize::from(spec.peak_markers);
    let mut nodes = Vec::with_capacity(values.len() * per_bar);
    for (idx, (&value, &peak)) in values.iter().zip(peaks.iter()).enumerate() {
        push_bar_nodes(&mut nodes, &palette, idx, value, peak);
    }
    nodes
}

#[cfg(test)]
mod tests;
