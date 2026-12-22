//! Docked and floating side panel sizing, including expansion-only
//! content-fitted width for navigation sidebars.

use meridian_text::{Font, Typesetter};

use super::{Node, Shown};
use crate::{
    navigation::EMPTY_STATE_MARKER,
    view::{Axis, Key},
};

/// Minimum shrink delta (in logical pixels) required before a docked
/// content-fitted sidebar springs back on dynamic item removal, ignoring minor
/// control swaps such as an eject button turning into a spinner.
pub(crate) const SIDEBAR_SHRINK_DEADBAND: f32 = 16.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SidePanel {
    pub(crate) share: f32,
    pub(crate) min_width: f32,
    pub(crate) max_width: f32,
    pub(crate) floating_gap: f32,
    pub(crate) start: bool,
    pub(crate) docked: bool,
    pub(crate) shown: bool,
    pub(crate) fit_content: bool,
    pub(crate) fitted_w: f32,
    pub(crate) settled: bool,
    pub(crate) last_total_width: Option<f32>,
    pub(crate) last_needed: Option<f32>,
    pub(crate) last_env: Option<(u32, u32, Option<Key>)>,
    pub(crate) last_search_frozen: bool,
    pub(crate) spring_back_gen: u64,
}

impl SidePanel {
    pub(crate) fn new(
        share: f32,
        bounds: (f32, f32),
        floating_gap: f32,
        start: bool,
        docked: bool,
        shown: bool,
    ) -> Self {
        Self {
            share,
            min_width: bounds.0,
            max_width: bounds.1,
            floating_gap,
            start,
            docked,
            shown,
            fit_content: false,
            fitted_w: bounds.0,
            settled: false,
            last_total_width: None,
            last_needed: None,
            last_env: None,
            last_search_frozen: false,
            spring_back_gen: 0,
        }
    }

    pub(crate) fn fit_content(mut self, enabled: bool) -> Self {
        self.fit_content = enabled;
        self
    }

    pub(crate) fn lays_out_as(self, other: Self) -> bool {
        self.share.to_bits() == other.share.to_bits()
            && self.min_width.to_bits() == other.min_width.to_bits()
            && self.max_width.to_bits() == other.max_width.to_bits()
            && self.floating_gap.to_bits() == other.floating_gap.to_bits()
            && self.start == other.start
            && self.docked == other.docked
            && self.shown == other.shown
            && self.fit_content == other.fit_content
    }

    pub(crate) fn update_from(&mut self, next: Self) {
        let bounds_changed = self.min_width.to_bits() != next.min_width.to_bits()
            || self.max_width.to_bits() != next.max_width.to_bits()
            || self.fit_content != next.fit_content;
        self.share = next.share;
        self.min_width = next.min_width;
        self.max_width = next.max_width;
        self.floating_gap = next.floating_gap;
        self.start = next.start;
        self.docked = next.docked;
        self.shown = next.shown;
        self.fit_content = next.fit_content;
        if bounds_changed {
            self.settled = false;
            self.fitted_w = self.min_width;
            self.last_needed = None;
            self.last_env = None;
            self.last_search_frozen = false;
        }
    }

    pub(crate) fn window_cap(self, total_width: f32) -> f32 {
        (total_width * self.share)
            .clamp(self.min_width, self.max_width)
            .round()
    }

    pub(crate) fn floating_width_for(self, total_width: f32) -> f32 {
        let cap = self.window_cap(total_width);
        cap.min((total_width - self.floating_gap).max(0.0)).round()
    }

    pub(crate) fn width_for(self, total_width: f32) -> f32 {
        if !self.docked {
            return self.floating_width_for(total_width);
        }
        let cap = self.window_cap(total_width);
        if self.fit_content && self.settled {
            self.fitted_w.clamp(self.min_width, cap).round()
        } else {
            cap
        }
    }

    pub(crate) fn needs_relayout<M>(
        &self,
        children: &[Node<M>],
        typesetter: &mut Typesetter,
    ) -> bool {
        if !self.fit_content {
            return false;
        }
        let env_changed = self.last_env.is_some_and(|(ellipsis, row_h, _)| {
            ellipsis != typesetter.ellipsis(&Font::BODY).to_bits()
                || row_h != crate::density::density_metrics().sidebar_row.to_bits()
        });
        if env_changed {
            return true;
        }
        children
            .last()
            .is_some_and(|panel| search_is_frozen(panel) != self.last_search_frozen)
    }

    /// Resolves the rendered panel width for `total_width` and updates
    /// expansion-only content-fit state. Returns `(panel_w, spring_back)` where
    /// `spring_back` is true when a stationary dynamic removal crossed
    /// [`SIDEBAR_SHRINK_DEADBAND`].
    pub(crate) fn resolve_width<M>(
        &mut self,
        panel_node: &mut Node<M>,
        total_width: f32,
        typesetter: &mut Typesetter,
    ) -> (f32, bool) {
        if !self.fit_content {
            return (self.width_for(total_width), false);
        }

        let window_cap = self.window_cap(total_width);
        let delta = self.last_total_width.map_or(0.0, |prev| total_width - prev);
        self.last_total_width = Some(total_width);

        let (rows_node, search_frozen) = locate_sidebar_rows(panel_node);
        self.last_search_frozen = search_frozen;
        if contains_lazy(rows_node) {
            self.fitted_w = window_cap;
            self.settled = true;
            return (self.rendered_width(total_width, window_cap), false);
        }

        let empty_only = is_only_empty_state(rows_node);
        let env = (
            typesetter.ellipsis(&Font::BODY).to_bits(),
            crate::density::density_metrics().sidebar_row.to_bits(),
            rows_structural_key(rows_node),
        );
        let measured = if !search_frozen && !empty_only {
            let width = measure_ignoring_empty_state(rows_node, typesetter).ceil();
            (width > 0.0).then_some(width)
        } else {
            None
        };
        let needed = match measured {
            Some(width) => {
                self.last_needed = Some(width);
                width
            }
            None => self.last_needed.unwrap_or(self.min_width),
        };

        let spring_back = self.step_fitted_width(
            needed,
            window_cap,
            delta,
            env,
            FitGuards {
                measured: measured.is_some(),
                search_frozen,
                empty_only,
            },
        );
        (self.rendered_width(total_width, self.fitted_w), spring_back)
    }

    fn rendered_width(self, total_width: f32, docked_width: f32) -> f32 {
        if self.docked {
            docked_width
        } else {
            self.floating_width_for(total_width)
        }
    }

    fn step_fitted_width(
        &mut self,
        needed: f32,
        window_cap: f32,
        delta: f32,
        env: (u32, u32, Option<Key>),
        guards: FitGuards,
    ) -> bool {
        let env_changed = if guards.search_frozen {
            false
        } else {
            let changed = self.settled && self.last_env.is_some_and(|was| was != env);
            if self.settled {
                self.last_env = Some(env);
            }
            changed
        };

        let target = needed.clamp(self.min_width, window_cap).round();
        let mut spring_back = false;

        if !self.settled {
            self.fitted_w = target;
            if guards.measured {
                self.settled = true;
                self.last_env = Some(env);
            }
        } else if !guards.search_frozen && env_changed {
            self.fitted_w = target;
        } else if delta > 0.5 {
            if !guards.search_frozen && target > self.fitted_w {
                self.fitted_w = (self.fitted_w + delta).min(target).round();
            }
        } else if delta < -0.5 {
            self.fitted_w = self.fitted_w.min(window_cap).round();
        } else if !guards.search_frozen
            && !guards.empty_only
            && self.docked
            && self.shown
            && self.fitted_w - target > SIDEBAR_SHRINK_DEADBAND
        {
            self.fitted_w = target;
            self.spring_back_gen = self.spring_back_gen.wrapping_add(1);
            spring_back = true;
        }

        self.fitted_w = self.fitted_w.clamp(self.min_width, window_cap).round();
        spring_back
    }
}

#[derive(Clone, Copy)]
struct FitGuards {
    measured: bool,
    search_frozen: bool,
    empty_only: bool,
}

fn is_panel_box<M>(panel_node: &Node<M>) -> bool {
    matches!(panel_node.shown, Shown::Overlay)
        && panel_node
            .children
            .last()
            .is_some_and(|child| child.key == Some(Key::of("sidebar-divider")))
        && panel_node.children.first().is_some_and(|column| {
            matches!(
                column.shown,
                Shown::Boxed {
                    axis: Axis::Down,
                    ..
                }
            ) && !column.children.is_empty()
        })
}

fn search_area_frozen<M>(content: &Node<M>) -> bool {
    content.key == Some(Key::of("sidebar-search-area"))
        && content
            .children
            .iter()
            .find(|child| child.key == Some(Key::of("sidebar-search")))
            .is_some_and(sidebar_search_active)
}

fn search_is_frozen<M>(panel_node: &Node<M>) -> bool {
    let content = if is_panel_box(panel_node) {
        let column = &panel_node.children[0];
        &column.children[column.children.len() - 1]
    } else {
        panel_node
    };
    search_area_frozen(content)
}

fn locate_sidebar_rows<M>(panel_node: &mut Node<M>) -> (&mut Node<M>, bool) {
    // `build_panel_box` wraps `column![..top, content]` and `sidebar-divider`
    // in an overlay; unwrap to `content` so `panel-top` never inflates width.
    let content = if is_panel_box(panel_node) {
        let column = &mut panel_node.children[0];
        let last_index = column.children.len() - 1;
        &mut column.children[last_index]
    } else {
        panel_node
    };

    if content.key == Some(Key::of("sidebar-search-area")) && !content.children.is_empty() {
        let search_frozen = search_area_frozen(content);
        return (&mut content.children[0], search_frozen);
    }

    (content, false)
}

fn sidebar_search_active<M>(node: &Node<M>) -> bool {
    if node.touched.focused || node.touched.holds_focus || node.touched.typing {
        return true;
    }
    if let Shown::Entry(field) = &node.shown
        && !field.text.as_str().is_empty()
    {
        return true;
    }
    node.children
        .iter()
        .any(|child| node.shown.shows(child) && sidebar_search_active(child))
}

fn contains_lazy<M>(node: &Node<M>) -> bool {
    if matches!(node.shown, Shown::LazyList(_) | Shown::LazyGrid(_)) {
        return true;
    }
    node.children
        .iter()
        .any(|child| node.shown.shows(child) && contains_lazy(child))
}

fn is_empty_state_node<M>(node: &Node<M>) -> bool {
    node.children
        .first()
        .is_some_and(|first| first.key == Some(Key::of(EMPTY_STATE_MARKER)))
}

fn contains_any_empty_state<M>(node: &Node<M>) -> bool {
    if is_empty_state_node(node) {
        return true;
    }
    node.children
        .iter()
        .any(|child| node.shown.shows(child) && contains_any_empty_state(child))
}

fn is_only_empty_state<M>(node: &Node<M>) -> bool {
    if is_empty_state_node(node) {
        return true;
    }
    if !matches!(
        node.shown,
        Shown::Overlay | Shown::Scroll(_) | Shown::Boxed { .. } | Shown::Stack { .. }
    ) {
        return false;
    }
    let mut saw_visible = false;
    for child in &node.children {
        if !node.shown.shows(child) || matches!(child.shown, Shown::Empty) {
            continue;
        }
        saw_visible = true;
        if !is_only_empty_state(child) {
            return false;
        }
    }
    saw_visible
}

fn measure_ignoring_empty_state<M>(node: &mut Node<M>, typesetter: &mut Typesetter) -> f32 {
    if !contains_any_empty_state(node) {
        return node.measure(Axis::Across, None, typesetter).1;
    }
    if is_empty_state_node(node) {
        return 0.0;
    }
    let extra = node.layout.padding.along(Axis::Across) + node.layout.margin.along(Axis::Across);
    match &node.shown {
        Shown::Overlay
        | Shown::Scroll(_)
        | Shown::Boxed {
            axis: Axis::Down, ..
        }
        | Shown::Stack { .. } => {
            let mut widest = 0.0_f32;
            for at in 0..node.children.len() {
                if !node.shown.shows(&node.children[at]) {
                    continue;
                }
                let child_w = measure_ignoring_empty_state(&mut node.children[at], typesetter);
                widest = widest.max(child_w);
            }
            if widest > 0.0 { widest + extra } else { 0.0 }
        }
        _ => node.measure(Axis::Across, None, typesetter).1,
    }
}

fn rows_structural_key<M>(rows_node: &Node<M>) -> Option<Key> {
    if rows_node.key == Some(Key::of("sidebar-search-body"))
        && let Some(inner) = rows_node.children.first()
    {
        return inner.key;
    }
    rows_node.key
}
