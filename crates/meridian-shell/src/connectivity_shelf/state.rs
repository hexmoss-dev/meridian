//! Reveal, dwell, suppression, and auto-hide grace state machine for the
//! Connectivity Shelf.

use std::time::Duration;

use meridian_config::groups;

/// Delay before an unhovered, unheld shelf auto-hides after pointer hover or drag reveal.
pub(crate) const AUTO_HIDE_GRACE: Duration = Duration::from_millis(1450);
/// Auto-hide grace for incoming-activity reveals so touch users without
/// pointer hover have time to notice and tap the shelf before it closes.
pub(crate) const INCOMING_AUTO_HIDE_GRACE: Duration = Duration::from_secs(5);
/// Centered horizontal span on the top bar that triggers shelf reveal.
pub(crate) const SENSOR_WIDTH: f32 = 240.0;
/// Top-edge vertical band thickness for plain pointer hover dwell.
pub(crate) const SENSOR_HEIGHT: f32 = 3.0;

pub(crate) fn in_top_center_edge(output_width: f32, top_offset: f32, x: f32, y: f32) -> bool {
    output_width > 0.0
        && y >= top_offset
        && y <= top_offset + SENSOR_HEIGHT
        && (x - output_width * 0.5).abs() <= SENSOR_WIDTH * 0.5
}

pub(crate) fn in_top_center_drag(output_width: f32, x: f32) -> bool {
    output_width > 0.0 && (x - output_width * 0.5).abs() <= SENSOR_WIDTH * 0.5
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ShelfConfig {
    pub(crate) enabled: bool,
    pub(crate) hover_edge: bool,
    pub(crate) auto_show: bool,
    pub(crate) dwell_ms: u32,
}

impl From<&groups::Connectivity> for ShelfConfig {
    fn from(config: &groups::Connectivity) -> Self {
        Self {
            enabled: config.enabled,
            hover_edge: config.shelf_hover_edge,
            auto_show: config.shelf_auto_show,
            dwell_ms: config.shelf_dwell_ms,
        }
    }
}

impl Default for ShelfConfig {
    fn default() -> Self {
        Self::from(&groups::Connectivity::default())
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ShelfSuppression {
    pub(crate) fullscreen: bool,
    pub(crate) overview: bool,
    pub(crate) bar_menu_open: bool,
    pub(crate) window_drag_active: bool,
    pub(crate) dnd: bool,
    pub(crate) locked: bool,
}

impl ShelfSuppression {
    pub(crate) const fn blocks_dwell(self) -> bool {
        self.fullscreen
            || self.overview
            || self.bar_menu_open
            || self.window_drag_active
            || self.locked
    }

    pub(crate) const fn blocks_auto_show(self) -> bool {
        self.fullscreen || self.overview || self.dnd || self.locked
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShelfTimer {
    Dwell(Duration),
    HideGrace(Duration),
    CancelDwell,
    CancelHideGrace,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ShelfTransition {
    pub(crate) changed: bool,
    pub(crate) opened: bool,
    pub(crate) timers: Vec<ShelfTimer>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ShelfStateMachine {
    config: ShelfConfig,
    suppression: ShelfSuppression,
    open: bool,
    auto_hide_grace: Option<Duration>,
    sensor_hovered: bool,
    plate_hovered: bool,
    drag_over_plate: bool,
    dragging_out: bool,
    context_menu_open: bool,
    has_pending_ask: bool,
    dwell_pending: bool,
    queued_incoming: usize,
}

impl ShelfStateMachine {
    pub(crate) fn new(config: ShelfConfig) -> Self {
        Self {
            config,
            ..Self::default()
        }
    }

    pub(crate) const fn is_open(&self) -> bool {
        self.open
    }

    #[cfg(test)]
    pub(crate) const fn queued_incoming(&self) -> usize {
        self.queued_incoming
    }

    pub(crate) const fn is_held_open(&self) -> bool {
        self.plate_hovered
            || self.drag_over_plate
            || self.dragging_out
            || self.context_menu_open
            || self.has_pending_ask
    }

    pub(crate) fn set_config(&mut self, config: ShelfConfig) -> ShelfTransition {
        let mut transition = ShelfTransition::default();
        if self.config == config {
            return transition;
        }
        self.config = config;
        transition.changed = true;
        if !self.config.enabled {
            self.reset_dormant(&mut transition);
            return transition;
        }
        if !self.config.hover_edge && self.dwell_pending {
            self.dwell_pending = false;
            transition.timers.push(ShelfTimer::CancelDwell);
        }
        if !self.config.auto_show && self.queued_incoming > 0 {
            self.queued_incoming = 0;
        }
        transition
    }

    pub(crate) fn set_suppression(&mut self, suppression: ShelfSuppression) -> ShelfTransition {
        let mut transition = ShelfTransition::default();
        if self.suppression == suppression {
            return transition;
        }
        let entered_fullscreen = !self.suppression.fullscreen && suppression.fullscreen;
        self.suppression = suppression;
        if self.suppression.blocks_dwell() && self.dwell_pending {
            self.dwell_pending = false;
            transition.timers.push(ShelfTimer::CancelDwell);
        }
        if self.suppression.locked || self.suppression.overview || entered_fullscreen {
            if self.open {
                self.close_internal(&mut transition);
            }
            return transition;
        }
        if self.queued_incoming > 0
            && self.config.enabled
            && self.config.auto_show
            && !self.suppression.blocks_auto_show()
        {
            self.queued_incoming = 0;
            self.open_internal(&mut transition, Some(INCOMING_AUTO_HIDE_GRACE));
        }
        transition
    }

    pub(crate) fn sensor_drag_enter(&mut self) -> ShelfTransition {
        let mut transition = ShelfTransition::default();
        if !self.config.enabled || self.suppression.locked || self.suppression.overview || self.open
        {
            return transition;
        }
        self.open_internal(&mut transition, Some(AUTO_HIDE_GRACE));
        transition
    }

    pub(crate) fn sensor_drag_leave(&mut self) -> ShelfTransition {
        let mut transition = ShelfTransition::default();
        self.maybe_schedule_hide(&mut transition);
        transition
    }

    pub(crate) fn sensor_hover(&mut self, hovered: bool) -> ShelfTransition {
        let mut transition = ShelfTransition::default();
        if !hovered {
            self.sensor_hovered = false;
            if self.dwell_pending {
                self.dwell_pending = false;
                transition.timers.push(ShelfTimer::CancelDwell);
            }
            return transition;
        }
        if !self.config.enabled
            || !self.config.hover_edge
            || self.open
            || self.suppression.blocks_dwell()
        {
            return transition;
        }
        self.sensor_hovered = true;
        if self.config.dwell_ms == 0 {
            self.open_internal(&mut transition, Some(AUTO_HIDE_GRACE));
        } else {
            self.dwell_pending = true;
            transition
                .timers
                .push(ShelfTimer::Dwell(Duration::from_millis(u64::from(
                    self.config.dwell_ms,
                ))));
        }
        transition
    }

    pub(crate) fn dwell_elapsed(&mut self) -> ShelfTransition {
        let mut transition = ShelfTransition::default();
        if !self.dwell_pending {
            return transition;
        }
        self.dwell_pending = false;
        if self.sensor_hovered
            && !self.open
            && self.config.enabled
            && self.config.hover_edge
            && !self.suppression.blocks_dwell()
        {
            self.open_internal(&mut transition, Some(AUTO_HIDE_GRACE));
        }
        transition
    }

    pub(crate) fn incoming_activity(&mut self) -> ShelfTransition {
        let mut transition = ShelfTransition::default();
        if !self.config.enabled || !self.config.auto_show {
            return transition;
        }
        if self.suppression.blocks_auto_show() {
            self.queued_incoming = self.queued_incoming.saturating_add(1);
            transition.changed = true;
            return transition;
        }
        self.open_internal(&mut transition, Some(INCOMING_AUTO_HIDE_GRACE));
        transition
    }

    pub(crate) fn toggle(&mut self) -> ShelfTransition {
        let mut transition = ShelfTransition::default();
        if !self.config.enabled || self.suppression.locked || self.suppression.overview {
            return transition;
        }
        if self.open {
            self.close_internal(&mut transition);
        } else {
            self.open_internal(&mut transition, None);
        }
        transition
    }

    pub(crate) fn open(&mut self) -> ShelfTransition {
        let mut transition = ShelfTransition::default();
        if !self.config.enabled || self.suppression.locked || self.suppression.overview {
            return transition;
        }
        self.open_internal(&mut transition, None);
        transition
    }

    pub(crate) fn close(&mut self) -> ShelfTransition {
        let mut transition = ShelfTransition::default();
        self.close_internal(&mut transition);
        transition
    }

    pub(crate) fn set_plate_hovered(&mut self, hovered: bool) -> ShelfTransition {
        let mut transition = ShelfTransition::default();
        self.plate_hovered = hovered;
        self.sync_hold_timers(&mut transition);
        transition
    }

    pub(crate) fn touch_interacted(&mut self) -> ShelfTransition {
        let mut transition = ShelfTransition::default();
        if self.open && self.auto_hide_grace.is_some() && !self.plate_hovered {
            self.auto_hide_grace = None;
            transition.timers.push(ShelfTimer::CancelHideGrace);
        }
        transition
    }

    pub(crate) fn set_plate_drag_over(&mut self, over: bool) -> ShelfTransition {
        let mut transition = ShelfTransition::default();
        self.drag_over_plate = over;
        self.sync_hold_timers(&mut transition);
        transition
    }

    pub(crate) fn set_dragging_out(&mut self, dragging: bool) -> ShelfTransition {
        let mut transition = ShelfTransition::default();
        self.dragging_out = dragging;
        self.sync_hold_timers(&mut transition);
        transition
    }

    pub(crate) fn set_context_menu_open(&mut self, open: bool) -> ShelfTransition {
        let mut transition = ShelfTransition::default();
        self.context_menu_open = open;
        self.sync_hold_timers(&mut transition);
        transition
    }

    pub(crate) fn set_has_pending_ask(&mut self, pending: bool) -> ShelfTransition {
        let mut transition = ShelfTransition::default();
        if self.has_pending_ask == pending {
            return transition;
        }
        self.has_pending_ask = pending;
        self.sync_hold_timers(&mut transition);
        transition
    }

    pub(crate) fn hide_grace_elapsed(&mut self) -> ShelfTransition {
        let mut transition = ShelfTransition::default();
        if self.open && self.auto_hide_grace.is_some() && !self.is_held_open() {
            self.close_internal(&mut transition);
        }
        transition
    }

    fn open_internal(
        &mut self,
        transition: &mut ShelfTransition,
        auto_hide_grace: Option<Duration>,
    ) {
        self.sensor_hovered = false;
        if self.dwell_pending {
            self.dwell_pending = false;
            transition.timers.push(ShelfTimer::CancelDwell);
        }
        if self.queued_incoming > 0 {
            self.queued_incoming = 0;
            transition.changed = true;
        }
        if self.open {
            self.auto_hide_grace = match (self.auto_hide_grace, auto_hide_grace) {
                // Explicit open() promotes an auto-shown shelf to pinned;
                // incoming activity never downgrades a manually opened shelf.
                (_, None) | (None, _) => None,
                (Some(current), Some(requested)) => Some(current.max(requested)),
            };
        } else {
            self.open = true;
            self.auto_hide_grace = auto_hide_grace;
            transition.changed = true;
            transition.opened = true;
        }
        match self.auto_hide_grace {
            Some(grace) if !self.is_held_open() => {
                transition.timers.push(ShelfTimer::HideGrace(grace));
            }
            _ => {
                transition.timers.push(ShelfTimer::CancelHideGrace);
            }
        }
    }

    fn close_internal(&mut self, transition: &mut ShelfTransition) {
        if self.open {
            self.open = false;
            transition.changed = true;
        }
        self.auto_hide_grace = None;
        self.sensor_hovered = false;
        self.dwell_pending = false;
        self.plate_hovered = false;
        self.drag_over_plate = false;
        self.dragging_out = false;
        self.context_menu_open = false;
        transition.timers.push(ShelfTimer::CancelDwell);
        transition.timers.push(ShelfTimer::CancelHideGrace);
    }

    fn reset_dormant(&mut self, transition: &mut ShelfTransition) {
        self.open = false;
        self.auto_hide_grace = None;
        self.sensor_hovered = false;
        self.plate_hovered = false;
        self.drag_over_plate = false;
        self.dragging_out = false;
        self.context_menu_open = false;
        self.dwell_pending = false;
        self.queued_incoming = 0;
        transition.timers.push(ShelfTimer::CancelDwell);
        transition.timers.push(ShelfTimer::CancelHideGrace);
    }

    fn sync_hold_timers(&self, transition: &mut ShelfTransition) {
        let Some(grace) = self.auto_hide_grace else {
            return;
        };
        if !self.open {
            return;
        }
        if self.is_held_open() {
            transition.timers.push(ShelfTimer::CancelHideGrace);
        } else {
            transition.timers.push(ShelfTimer::HideGrace(grace));
        }
    }

    fn maybe_schedule_hide(&self, transition: &mut ShelfTransition) {
        if let Some(grace) = self.auto_hide_grace
            && self.open
            && !self.is_held_open()
        {
            transition.timers.push(ShelfTimer::HideGrace(grace));
        }
    }
}
