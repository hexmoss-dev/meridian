//! The displays: which are in the layout, where, at what mode, scale and
//! turn, and which are lit. Windows follow the displays they are on.

pub mod gamma;
pub mod management;
mod output;
pub mod power;
mod wl_output;
mod xdg_output;

use std::time::{Duration, Instant};

use calloop::timer::{TimeoutAction, Timer};
use tracing::info;
use wayland_protocols::wp::content_type::v1::server::wp_content_type_v1::Type;

use crate::{
    backend::Backend,
    content_type::content_of,
    geometry::{Logical, Physical, Point, Raw, Rectangle, Size, Transform},
    layers::{map_of, zones_leave},
    settings::{
        displays::{Identity, Kept, kept_in, layout_for},
        eight_bit, hdr_peak,
    },
    shell::output_area,
    state::State,
    tiling::Fit,
    window::{Window, WindowId, center},
};

pub(crate) use self::wl_output::bindings_generation as wl_output_generation;
pub use self::{
    output::{Mode, Output, PhysicalProperties, Subpixel, WeakOutput},
    xdg_output::create_global,
};

const DEFAULT_REFRESH: i32 = 60_000;

const GLOBAL_LINGER: Duration = Duration::from_secs(10);

/// How long a window filling its display may go without drawing before its
/// display stops following it with VRR.
const STILL: Duration = Duration::from_secs(1);

/// A display the backend drives, in the layout or not.
#[derive(Debug)]
pub struct Head {
    pub output: Output,
    /// Its refresh rate is to follow what is drawn, when the settings say
    /// so for what it shows.
    pub variable_refresh_rate: bool,
    /// Its refresh rate follows what is drawn.
    pub refresh_following: bool,
}

/// What a display is asked to become; what is left out stays as it is.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Change {
    pub mode: Option<Mode>,
    pub position: Option<Point<i32, Logical>>,
    pub transform: Option<Transform>,
    pub scale: Option<f64>,
    /// Whether the refresh rate follows what is drawn.
    pub variable_refresh_rate: Option<bool>,
}

/// Why the displays were not set up as asked.
#[derive(Debug, thiserror::Error)]
pub enum ConfigureError {
    #[error("{0} is gone")]
    Gone(String),
    #[error("{name} cannot show {width}x{height}")]
    Size {
        name: String,
        width: i32,
        height: i32,
    },
    #[error("{name} cannot be scaled by {scale}")]
    Scale { name: String, scale: f64 },
    #[error("{0} has no variable refresh rate")]
    NoVariableRefreshRate(String),
    #[error("{name} cannot show that mode: {source:#}")]
    Mode {
        name: String,
        #[source]
        source: anyhow::Error,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Setting {
    Enabled(Change),
    Disabled,
}

impl State {
    /// Makes an output of the given size and refresh rate in millihertz, or
    /// default ones, to the right of the others, named `name` or as the
    /// backend numbers them.
    pub fn add_output(
        &mut self,
        size: Option<Size<i32, Physical>>,
        refresh: Option<i32>,
        name: Option<&str>,
    ) -> anyhow::Result<Output> {
        let output = self.backend.add_output(size, refresh, name)?;
        self.output_plugged(&output);
        Ok(output)
    }

    /// Takes an output away, as unplugging it does.
    pub fn remove_output(&mut self, output: &Output) -> anyhow::Result<()> {
        self.backend.remove_output(output)?;
        self.output_unplugged(output);
        Ok(())
    }

    pub(crate) fn output_plugged(&mut self, output: &Output) {
        let x = self
            .shell
            .outputs
            .iter()
            .map(|placed| {
                let area = output_area(placed);
                area.loc.x + area.size.w
            })
            .max()
            .unwrap_or(0);
        let scale = output
            .current_mode()
            .map(|mode| starting_scale(mode.size, output.physical_properties().size));
        output.change_current_state(None, None, scale, Some((x, 0).into()));
        info!(name = output.name(), "output added");
        // A window on another compositor is shown as that one paces it.
        let nested = matches!(self.backend, Backend::Nested(_));
        self.protocols.heads.push(Head {
            output: output.clone(),
            variable_refresh_rate: nested,
            refresh_following: nested,
        });
        if self.stream_monitor_plugged(output) {
            self.publish_outputs();
            return;
        }
        let was_empty = self.shell.outputs.is_empty();
        self.enable(output);
        self.rehome_layers();
        self.rescue_orphaned_windows(output, was_empty);
        self.shell.pointer = self.clamp_to_layout(self.shell.pointer);
        self.repoint(crate::seat::events::InputTime::now());
        self.load_wallpaper();
        self.fit_lock();
        self.publish_outputs();
        self.lid_outputs_changed();
        self.queue_frame();
    }

    fn rescue_orphaned_windows(&mut self, target: &Output, was_empty: bool) {
        let orphaned: Vec<WindowId> = self
            .shell
            .windows
            .iter()
            .filter(|window| {
                window.filling().is_some_and(|on| !self.enabled(on))
                    || !self.shell.outputs.iter().any(|enabled| {
                        output_area(enabled)
                            .to_f64()
                            .contains(center(window.frame()))
                    })
            })
            .map(|window| window.id)
            .collect();
        let relocated = !orphaned.is_empty();
        for id in orphaned {
            self.relocate_window_to(id, None, target);
        }
        if was_empty || relocated {
            self.update_keyboard_focus();
            self.overview_sync();
        }
    }

    pub(crate) fn output_unplugged(&mut self, output: &Output) {
        if let Err(error) = self.configure_outputs(vec![(output.clone(), Setting::Disabled)], false)
        {
            tracing::warn!("{} did not leave the layout: {error}", output.name());
        }
        crate::render::wallpaper::forget(output);
        self.backend.gpu_mut().forget_output(&output.name());
        self.shell
            .overview_strip_cache
            .retain(|thumbnail| thumbnail.output != *output);
        if let Some(fade) = self.shell.theme_fade.as_mut() {
            fade.pictures.retain(|picture| picture.output != *output);
        }
        self.protocols.heads.retain(|head| head.output != *output);
        self.stream_monitor_unplugged(output);
        info!(name = output.name(), "output removed");
        self.restore_layout();
        self.publish_outputs();
        self.lid_outputs_changed();
    }

    pub(crate) fn restore_layout(&mut self) {
        if self.shell.stream_display.is_some() {
            return;
        }
        let connected: Vec<Identity> = self
            .protocols
            .heads
            .iter()
            .map(|head| identity(&head.output))
            .collect();
        let Some(layout) = layout_for(&self.shell.desktop.layouts, &connected).cloned() else {
            return;
        };
        let mut settings: Vec<(Output, Setting)> = self
            .protocols
            .heads
            .iter()
            .filter_map(|head| {
                let kept = kept_in(&layout, &identity(&head.output))?;
                let mut setting = kept_setting(&head.output, kept);
                // Kept for a display that may no longer have it.
                if let Setting::Enabled(change) = &mut setting
                    && self.backend.has_variable_refresh_rate(&head.output)
                {
                    change.variable_refresh_rate = Some(kept.variable_refresh_rate);
                }
                Some((head.output.clone(), setting))
            })
            .collect();
        self.apply_clamshell_to_layout(&mut settings);
        if let Err(error) = self.configure_outputs(settings, false) {
            tracing::warn!("the displays cannot be set up as they were kept: {error}");
        }
        self.restore_hdr();
    }

    pub(crate) fn restore_hdr(&mut self) {
        let connected: Vec<Identity> = self
            .protocols
            .heads
            .iter()
            .map(|head| identity(&head.output))
            .collect();
        let Some(layout) = layout_for(&self.shell.desktop.layouts, &connected).cloned() else {
            return;
        };
        if !self.backend.showing() {
            return;
        }
        let outputs: Vec<Output> = self
            .protocols
            .heads
            .iter()
            .map(|head| head.output.clone())
            .collect();
        for output in outputs {
            let Some(kept) = kept_in(&layout, &identity(&output)) else {
                continue;
            };
            if self.backend.hdr(&output) == Some(!kept.hdr)
                && let Err(error) = self.switch_hdr(&output, kept.hdr)
            {
                tracing::warn!("{} keeps its dynamic range: {error}", output.name());
            }
        }
        self.hdr_refresh();
    }

    pub(crate) fn switch_hdr(&mut self, output: &Output, on: bool) -> anyhow::Result<()> {
        if !on && self.backend.hdr(output) != Some(true) {
            return Ok(());
        }
        let held_eight_bit = eight_bit::is_held(&self.shell.desktop.eight_bit, &identity(output));
        let name = output.name();
        apply_hdr_switch(
            &mut self.backend,
            &name,
            on,
            held_eight_bit,
            |backend, enable| backend.set_hdr(output, enable),
            |backend, enable| backend.set_ten_bit(output, enable),
        )?;
        self.queue_frame();
        Ok(())
    }

    pub(crate) fn follow_hdr_levels(&mut self) {
        let desktop = &self.shell.desktop;
        if let Some(white) = desktop.sdr_brightness {
            let peaks = &desktop.hdr_peaks;
            self.backend
                .set_hdr_levels(white, |output| hdr_peak::peak_of(peaks, &identity(output)));
        }
        self.queue_frame();
        self.hdr_refresh();
    }

    /// Shows 10 bits a color channel on each display that can, but those
    /// held to 8. A display already at its depth is set again all the same,
    /// for the link to it, which another session may have left otherwise.
    /// The login screen leaves the link as it finds it.
    pub(crate) fn restore_ten_bit(&mut self) {
        if !self.runtime.sets_depth || !self.backend.showing() {
            return;
        }
        let outputs: Vec<Output> = self
            .protocols
            .heads
            .iter()
            .map(|head| head.output.clone())
            .collect();
        for output in outputs {
            let Some(on) = self.backend.ten_bit(&output) else {
                continue;
            };
            // HDR holds it to 10.
            let wanted = self.backend.hdr(&output) == Some(true)
                || !eight_bit::is_held(&self.shell.desktop.eight_bit, &identity(&output));
            match self.backend.set_ten_bit(&output, wanted) {
                Ok(()) if wanted != on => {
                    info!(name = output.name(), ten_bit = wanted, "colour depth");
                    self.queue_frame();
                }
                Ok(()) => {}
                Err(error) => tracing::warn!("{} keeps its colour depth: {error}", output.name()),
            }
        }
        self.hdr_refresh();
    }

    /// The display kept as the primary one, while it is in the layout.
    pub fn primary_output(&self) -> Option<Output> {
        let connected: Vec<Identity> = self
            .protocols
            .heads
            .iter()
            .map(|head| identity(&head.output))
            .collect();
        let layout = layout_for(&self.shell.desktop.layouts, &connected)?;
        self.shell
            .outputs
            .iter()
            .find(|output| kept_in(layout, &identity(output)).is_some_and(|kept| kept.primary))
            .cloned()
    }

    /// Whether an output is in the layout.
    pub fn enabled(&self, output: &Output) -> bool {
        self.shell.outputs.contains(output)
    }

    /// Checks the settings asked of the displays and, unless only testing,
    /// takes them up, with the windows following.
    ///
    /// # Errors
    /// What is wrong with a setting, when nothing is changed; or what the
    /// backend could not take up.
    pub(crate) fn configure_outputs(
        &mut self,
        mut settings: Vec<(Output, Setting)>,
        test_only: bool,
    ) -> Result<(), ConfigureError> {
        self.validate_output_settings(&mut settings)?;
        if test_only {
            return Ok(());
        }
        // Where each window is, to follow its display wherever it goes.
        let homes: Vec<(WindowId, Option<Home>)> = self
            .shell
            .windows
            .iter()
            .map(|window| {
                let home = self.home_of(window);
                (
                    window.id,
                    home.map(|home| (home.clone(), zones_leave(&home))),
                )
            })
            .collect();
        let before_outputs = self.snapshot_output_bounds();
        self.apply_backend_modes(&settings, &homes, &before_outputs)?;
        let mut transform_changed = false;
        for (output, setting) in settings {
            match setting {
                Setting::Disabled => self.disable(&output),
                Setting::Enabled(change) => {
                    if change
                        .transform
                        .is_some_and(|transform| transform != output.current_transform())
                    {
                        transform_changed = true;
                    }
                    output.change_current_state(
                        change.mode,
                        change.transform,
                        change.scale,
                        change.position,
                    );
                    if let Some(wanted) = change.variable_refresh_rate
                        && let Some(head) = self
                            .protocols
                            .heads
                            .iter_mut()
                            .find(|head| head.output == output)
                    {
                        head.variable_refresh_rate = wanted;
                    }
                    self.enable(&output);
                }
            }
        }
        if transform_changed {
            self.backend.forget_contents();
        }
        self.outputs_changed(&homes, &before_outputs);
        self.publish_outputs();
        Ok(())
    }

    fn validate_output_settings(
        &self,
        settings: &mut [(Output, Setting)],
    ) -> Result<(), ConfigureError> {
        for (output, setting) in settings {
            let name = output.name();
            if !self
                .protocols
                .heads
                .iter()
                .any(|head| head.output == *output)
            {
                return Err(ConfigureError::Gone(name));
            }
            let Setting::Enabled(change) = setting else {
                continue;
            };
            if let Some(mode) = &mut change.mode {
                if mode.size.w <= 0 || mode.size.h <= 0 || mode.refresh < 0 {
                    return Err(ConfigureError::Size {
                        name,
                        width: mode.size.w,
                        height: mode.size.h,
                    });
                }
                // A rate left unsaid is the usual one.
                if mode.refresh == 0 {
                    mode.refresh = DEFAULT_REFRESH;
                }
                if output.current_mode() != Some(*mode) {
                    self.backend.check_mode(output, *mode).map_err(|source| {
                        ConfigureError::Mode {
                            name: name.clone(),
                            source,
                        }
                    })?;
                }
            }
            if let Some(scale) = change.scale
                && !(scale.is_finite() && (0.25..=10.0).contains(&scale))
            {
                return Err(ConfigureError::Scale { name, scale });
            }
            if change.variable_refresh_rate == Some(true)
                && !self.backend.has_variable_refresh_rate(output)
            {
                return Err(ConfigureError::NoVariableRefreshRate(name));
            }
        }
        Ok(())
    }

    fn apply_backend_modes(
        &mut self,
        settings: &[(Output, Setting)],
        homes: &[(WindowId, Option<Home>)],
        before_outputs: &[OutputBounds],
    ) -> Result<(), ConfigureError> {
        let mut applied: Vec<(Output, Option<Mode>, Mode)> = Vec::new();
        for (output, setting) in settings {
            let Setting::Enabled(change) = setting else {
                continue;
            };
            let Some(mode) = change.mode else {
                continue;
            };
            let previous = output.current_mode();
            if previous == Some(mode) {
                continue;
            }
            if let Err(source) = self.backend.set_mode(output, mode) {
                let mut desynced = false;
                for (rolled, old_mode, new_mode) in applied.into_iter().rev() {
                    let restored = old_mode
                        .is_some_and(|old_mode| self.backend.set_mode(&rolled, old_mode).is_ok());
                    if !restored {
                        rolled.change_current_state(Some(new_mode), None, None, None);
                        desynced = true;
                    }
                }
                if desynced {
                    self.outputs_changed(homes, before_outputs);
                    self.publish_outputs();
                }
                return Err(ConfigureError::Mode {
                    name: output.name(),
                    source,
                });
            }
            applied.push((output.clone(), previous, mode));
        }
        Ok(())
    }

    /// Lets the refresh rate of each display that is to have it follow
    /// what is drawn: all the time, or, as the settings have it by default,
    /// while a window fills the display, so the desktop itself refreshes at
    /// a steady rate. A window that says it shows still pictures is left
    /// at the steady rate too: drawn seldom, some panels flicker as their
    /// refresh rate drops.
    ///
    /// Only the window in front counts, and not under the overview or the
    /// lock: the desktop drawn on demand under VRR swings between the panel's
    /// lowest rate and its highest, which flickers. For the same reason a
    /// window that has not drawn for [`STILL`] is not followed until it
    /// draws again. Answers when to look again.
    pub(crate) fn follow_refresh_rates(&mut self, now: Instant) -> Option<Instant> {
        let always = self.shell.desktop.variable_refresh_rate_always;
        let mut again: Option<Instant> = None;
        for index in 0..self.protocols.heads.len() {
            let head = &self.protocols.heads[index];
            let output = head.output.clone();
            let still_at = self
                .shell
                .refresh_follows(&output)
                .filter(|window| content_of(window.wl_surface()) != Type::Photo)
                .map(|window| window.committed + STILL);
            let drawing = still_at.filter(|&at| now < at);
            let wanted = head.variable_refresh_rate && self.enabled(&output);
            let on = wanted && (always || drawing.is_some());
            if wanted
                && !always
                && let Some(at) = drawing
            {
                again = Some(again.map_or(at, |again| again.min(at)));
            }
            let actual_vrr = self.backend.variable_refresh_rate(&output);
            let awaits_frame = self.backend.awaits_frame_on(&output);
            let (changed, queue_followup) = update_refresh_following(
                &mut self.protocols.heads[index].refresh_following,
                actual_vrr,
                on,
                awaits_frame,
                |enable| self.backend.use_variable_refresh_rate(&output, enable),
            );
            if changed {
                let following = self.protocols.heads[index].refresh_following;
                info!(name = output.name(), following, "refresh rate");
            }
            if queue_followup {
                self.queue_frame();
            }
        }
        again
    }

    pub(crate) fn sync_refresh_following(&mut self) {
        for head in &mut self.protocols.heads {
            if let Some(following) = self.backend.variable_refresh_rate(&head.output)
                && head.refresh_following != following
            {
                head.refresh_following = following;
                info!(name = head.output.name(), following, "refresh rate");
            }
        }
    }

    pub(crate) fn follows_refresh(&self, output: &Output) -> bool {
        self.protocols
            .heads
            .iter()
            .any(|head| head.output == *output && head.refresh_following)
    }

    pub(crate) fn home_of(&self, window: &Window) -> Option<Output> {
        window
            .filling()
            .cloned()
            .or_else(|| self.output_at(center(window.frame())))
    }

    fn enable(&mut self, output: &Output) {
        if !self.shell.outputs.contains(output) {
            self.shell.outputs.push(output.clone());
            self.workspaces_attach(output);
        }
        if self
            .protocols
            .heads
            .iter()
            .any(|head| head.output == *output)
        {
            wl_output::advertise(&self.display, output);
        }
        self.reconsider_accelerometer();
    }

    fn disable(&mut self, output: &Output) {
        let was_in = self.enabled(output);
        self.shell.outputs.retain(|other| other != output);
        if was_in {
            self.workspaces_detach(output);
        }
        self.clear_bar_reveal(output);
        self.shell
            .switcher
            .take_if(|switcher| switcher.output == *output);
        self.shell
            .switcher_leaving
            .take_if(|switcher| switcher.output == *output);
        self.shell
            .overview_strip_cache
            .retain(|thumbnail| thumbnail.output != *output);
        self.shell.unlit.retain(|other| other != output);
        self.reconsider_accelerometer();
        self.power_gone(output);
        self.gamma_gone(output);
        self.lock_output_gone(output);
        self.unplace_layers(output);
        let Some(global) = wl_output::withdraw(output) else {
            return;
        };
        self.display.disable_global::<Self>(global.clone());
        let removed = self.loop_handle.insert_source(
            Timer::from_duration(GLOBAL_LINGER),
            move |_, (), state| {
                state.display.remove_global::<Self>(global.clone());
                TimeoutAction::Drop
            },
        );
        if let Err(error) = removed {
            tracing::warn!("the global of {} stays: {error}", output.name());
        }
    }

    fn snapshot_output_bounds(&self) -> Vec<OutputBounds> {
        self.shell
            .outputs
            .iter()
            .map(|output| (output.clone(), output_area(output), zones_leave(output)))
            .collect()
    }

    fn rehome_layer_maps(&mut self) {
        if let Some(home) = self.panel_output() {
            let mut moving = std::mem::take(&mut self.shell.unplaced_layers);
            for output in self.shell.outputs.clone() {
                if output == home {
                    continue;
                }
                let leaving: Vec<_> = {
                    let mut map = map_of(&output);
                    let leaving: Vec<_> = map
                        .layers()
                        .filter(|layer| layer.on_primary())
                        .cloned()
                        .collect();
                    for layer in &leaving {
                        map.unmap(layer, &output);
                    }
                    leaving
                };
                for layer in &leaving {
                    self.dismiss_popups_of(layer.wl_surface());
                }
                moving.extend(leaving);
            }
            if !moving.is_empty() {
                let mut map = map_of(&home);
                for layer in moving.iter().filter(|layer| layer.alive()) {
                    map.map(layer, &home);
                }
            }
        }
        for output in self.shell.outputs.clone() {
            map_of(&output).arrange(&output);
        }
    }

    fn clear_stale_snap_overlays(&mut self, before_outputs: &[OutputBounds]) {
        let outputs = &self.shell.outputs;
        let stale = |output: &Output| {
            !outputs.contains(output)
                || before_outputs
                    .iter()
                    .find(|(other, _, _)| other == output)
                    .is_none_or(|(_, area, zone)| {
                        *area != output_area(output) || *zone != zones_leave(output)
                    })
        };
        self.shell
            .snapping
            .take_if(|snapping| stale(&snapping.output));
        if self
            .shell
            .snap_layouts
            .as_ref()
            .is_some_and(|layouts| stale(&layouts.output))
        {
            self.shell.snap_layouts = None;
        }
        self.shell
            .snap_layouts_leaving
            .take_if(|layouts| stale(&layouts.output));
    }

    fn clamp_frame_to_zone(
        window: &Window,
        size: Size<i32, Logical>,
        zone: Size<i32, Logical>,
        titlebar: i32,
    ) -> Size<i32, Logical> {
        if size.w <= zone.w && size.h <= zone.h {
            return size;
        }
        let content = Size::from((
            size.w.min(zone.w.max(1)).max(1),
            (size.h.min(zone.h.max(1)) - titlebar).max(1),
        ));
        let content = window.within_limits(content);
        Size::from((content.w.max(1), content.h.max(1) + titlebar))
    }

    pub(crate) fn relocate_window_to(
        &mut self,
        id: WindowId,
        from: Option<Rectangle<i32, Logical>>,
        target: &Output,
    ) {
        let to = zones_leave(target);
        let Some((frame, was_fitted)) = self
            .shell
            .window(id)
            .map(|window| (window.frame(), window.fitted()))
        else {
            return;
        };
        let on_any_output = self
            .shell
            .outputs
            .iter()
            .any(|output| output_area(output).to_f64().contains(center(frame)));
        let from = from.filter(|&from| from != to);
        let relocated = from.is_some() || !on_any_output;
        let clamped_content = relocated
            .then(|| self.apply_relocated_geometry(id, frame, from, to))
            .flatten();
        if let Some(window) = self.shell.window_mut(id) {
            window.move_fit_to(target);
        }
        let bounds_changed = self.update_window_bounds(id);
        let caps_changed = self.sync_window_capabilities(id);
        self.finish_relocated_window(
            id,
            target,
            was_fitted,
            clamped_content,
            bounds_changed || caps_changed,
        );
    }

    fn apply_relocated_geometry(
        &mut self,
        id: WindowId,
        frame: Rectangle<i32, Logical>,
        from: Option<Rectangle<i32, Logical>>,
        to: Rectangle<i32, Logical>,
    ) -> Option<Size<i32, Logical>> {
        let window = self.shell.window_mut(id)?;
        let titlebar = window.titlebar_height();
        let clamped = if window.fitted() {
            None
        } else {
            let next = Self::clamp_frame_to_zone(window, frame.size, to.size, titlebar);
            (next != frame.size).then(|| Size::from((next.w.max(1), (next.h - titlebar).max(1))))
        };
        let carried_size =
            clamped.map_or(frame.size, |size| Size::from((size.w, size.h + titlebar)));
        window.location = match from {
            Some(from) => carried(frame.loc, carried_size, from, to),
            None => to.loc,
        };
        if let Some(mut floating) = window.floating {
            let framed_bar = window.framed_titlebar_height();
            floating.size = Self::clamp_frame_to_zone(window, floating.size, to.size, framed_bar);
            floating.loc = match from {
                Some(from) => carried(floating.loc, floating.size, from, to),
                None => to.loc,
            };
            window.floating = Some(floating);
        }
        clamped
    }

    fn finish_relocated_window(
        &mut self,
        id: WindowId,
        target: &Output,
        was_fitted: bool,
        clamped_content: Option<Size<i32, Logical>>,
        meta_changed: bool,
    ) {
        let fit_invalid = self
            .shell
            .window(id)
            .is_some_and(|window| match window.fit {
                Fit::Maximized { .. } => !self.can_maximize_window(window, Some(target)),
                Fit::Tiled { tile, .. } => !self.can_tile_window(window, target, tile),
                Fit::Floating => false,
            });
        if fit_invalid {
            let fullscreen = self
                .shell
                .window(id)
                .and_then(|window| window.fullscreen_on.clone());
            self.arrange(id, Fit::Floating, fullscreen);
        } else if was_fitted {
            self.refit(id);
        } else if let Some(content) = clamped_content {
            if let Some(window) = self.shell.window(id) {
                window.ask_size(Some(content));
                if window.configured() {
                    window.configure();
                }
            }
        } else if meta_changed
            && let Some(window) = self.shell.window(id).filter(|window| window.configured())
        {
            window.configure();
        }
    }

    fn outputs_changed(
        &mut self,
        homes: &[(WindowId, Option<Home>)],
        before_outputs: &[OutputBounds],
    ) {
        self.rehome_layer_maps();
        self.clear_stale_snap_overlays(before_outputs);
        self.fit_lock();
        self.load_wallpaper();
        self.eis_outputs_changed();
        self.input_capture_outputs_changed();
        let Some(first) = self.shell.outputs.first().cloned() else {
            self.shell.pointer = self.clamp_to_layout(self.shell.pointer);
            self.repoint(crate::seat::events::InputTime::now());
            self.update_keyboard_focus();
            self.overview_sync();
            self.queue_frame();
            return;
        };
        for (id, home) in homes {
            let staying = home
                .as_ref()
                .map(|(home, _)| home)
                .filter(|home| self.enabled(home))
                .cloned();
            let target = staying.unwrap_or_else(|| first.clone());
            let from = home.as_ref().map(|&(_, from)| from);
            self.relocate_window_to(*id, from, &target);
        }
        self.shell.pointer = self.clamp_to_layout(self.shell.pointer);
        self.repoint(crate::seat::events::InputTime::now());
        self.update_keyboard_focus();
        self.overview_sync();
        self.queue_frame();
    }
}

fn update_refresh_following(
    head_following: &mut bool,
    actual_vrr: Option<bool>,
    wanted_on: bool,
    awaits_frame: bool,
    use_vrr: impl FnOnce(bool) -> bool,
) -> (bool, bool) {
    let before = *head_following;
    if let Some(actual) = actual_vrr {
        *head_following = actual;
    }
    let applied = wanted_on != *head_following && use_vrr(wanted_on);
    if applied {
        *head_following = wanted_on;
    }
    (*head_following != before, applied && awaits_frame)
}

fn apply_hdr_switch<T>(
    target: &mut T,
    name: &str,
    on: bool,
    held_eight_bit: bool,
    set_hdr: impl FnOnce(&mut T, bool) -> anyhow::Result<()>,
    set_ten_bit: impl FnOnce(&mut T, bool) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    set_hdr(target, on)?;
    info!(name, hdr = on, "dynamic range");
    if !on
        && held_eight_bit
        && let Err(error) = set_ten_bit(target, false)
    {
        tracing::warn!("{name} keeps 10 bits after leaving HDR: {error}");
    }
    Ok(())
}

type Home = (Output, Rectangle<i32, Logical>);
type OutputBounds = (Output, Rectangle<i32, Logical>, Rectangle<i32, Logical>);

pub(crate) fn carried(
    loc: Point<i32, Logical>,
    size: Size<i32, Logical>,
    from: Rectangle<i32, Logical>,
    to: Rectangle<i32, Logical>,
) -> Point<i32, Logical> {
    let offset = loc - from.loc;
    Point::from((
        to.loc.x + offset.x.clamp(0, (to.size.w - size.w).max(0)),
        to.loc.y + offset.y.clamp(0, (to.size.h - size.h).max(0)),
    ))
}

fn identity(output: &Output) -> Identity {
    let properties = output.physical_properties();
    Identity {
        connector: output.name(),
        make: properties.make,
        model: properties.model,
        serial: properties.serial_number,
    }
}

fn starting_scale(pixels: Size<i32, Physical>, millimetres: Size<i32, Raw>) -> f64 {
    const DENSE: f64 = 192.0;
    const MIN_ROOM: i32 = 1200;
    let (width, height) = (millimetres.w, millimetres.h);
    // Projectors and televisions give their shape here, not their size.
    let shape_only = matches!(
        (width.max(height), width.min(height)),
        (16, 9 | 10) | (160, 90 | 100) | (1600, 900 | 1000)
    );
    if width <= 0 || height <= 0 || shape_only || pixels.w.min(pixels.h) < MIN_ROOM {
        return 1.0;
    }
    let per_inch =
        |pixels: i32, millimetres: i32| f64::from(pixels) * 25.4 / f64::from(millimetres);
    if per_inch(pixels.w, width) >= DENSE && per_inch(pixels.h, height) >= DENSE {
        2.0
    } else {
        1.0
    }
}

fn kept_setting(output: &Output, kept: &Kept) -> Setting {
    if !kept.enabled {
        return Setting::Disabled;
    }
    let size = Size::from((kept.width, kept.height));
    let mode = (kept.width > 0 && kept.height > 0).then(|| {
        output
            .modes()
            .into_iter()
            .find(|mode| mode.size == size && (kept.refresh == 0 || mode.refresh == kept.refresh))
            .unwrap_or(Mode {
                size,
                refresh: kept.refresh,
            })
    });
    let transform = Transform::of_wire(kept.transform);
    Setting::Enabled(Change {
        mode,
        position: Some((kept.x, kept.y).into()),
        transform: Some(transform),
        scale: Some(kept.scale),
        variable_refresh_rate: None,
    })
}

#[cfg(test)]
pub(crate) mod tests;
