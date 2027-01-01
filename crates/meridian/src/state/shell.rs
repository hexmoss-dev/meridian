//! Windows, outputs, and visual shell state rendered by the compositor.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use wayland_server::protocol::wl_surface::WlSurface;

use crate::{
    animation::{Animated, Kind, Motion, Pose, Spring},
    control::Reply,
    cursor::{Cursor, CursorImage},
    curtain::Curtain,
    geometry::{Logical, Point},
    glass::Glass,
    layers::LayerSurface,
    lock::Locked,
    night_light::Warmth,
    outputs::Output,
    overview::{Overview, WorkspaceThumbnail},
    performance::Performance,
    render::snapshot::Snapshot,
    scratchpad::Scratchpad,
    screen_time::ScreenTime,
    settings::Desktop,
    snap_layouts::SnapLayouts,
    switcher::Switcher,
    text_input::TextInput,
    theme_fade::ThemeFade,
    tiling::Snapping,
    wallpaper::{self, Picture},
    window::{Window, WindowId},
    window_sizes::WindowSizes,
    workspaces::Workspaces,
};

/// How long a window fitted above the on-screen keyboard shows as it was,
/// at most, waiting for its client to draw at the new size.
const UNTIL_DRAWN: Duration = Duration::from_secs(1);

/// The windows and outputs, apart from the rest so that rendering can borrow
/// them while the backend is borrowed too.
/// Caps retained style-silent clients so repeated theme changes across long
/// sessions cannot grow `style_silent` without bound.
pub(crate) const MAX_STYLE_SILENT: usize = 256;

#[derive(Debug, Default)]
pub struct Shell {
    /// Bottom to top.
    pub windows: Vec<Window>,
    /// Windows gone, still fading out, bottom to top.
    pub closing: Vec<Closing>,
    /// Menus and icons of drags gone, fading out, bottom to top.
    pub leaving: Vec<Leaving>,
    /// Mapped windows, most recently focused first; minimized ones at the
    /// back.
    pub focus_order: Vec<WindowId>,
    /// Left to right.
    pub outputs: Vec<Output>,
    /// Outputs in the layout turned dark.
    pub unlit: Vec<Output>,
    /// Layer surfaces kept on the primary display, while no display is on.
    pub unplaced_layers: Vec<LayerSurface>,
    /// While a locker holds the session, nothing else is shown or reached.
    pub locked: Option<Locked>,
    /// The display a stream shows the session on, the only one that shows it
    /// while there is one.
    pub stream_display: Option<Output>,
    /// Other machines' displays streamed here, each on a workspace of its own.
    pub streams: crate::stream_workspaces::Streams,
    /// Where the pointer is, in the layout.
    pub pointer: Point<f64, Logical>,
    /// Pointer shown on lit physical monitors while a stream holds the session.
    pub pc_pointer: Option<PcPointer>,
    /// What a client drags, drawn at the pointer, or at the finger carrying
    /// the drag while one does.
    pub drag_icon: Option<DragIcon>,
    pub drag_finger: Option<(u32, Point<f64, Logical>)>,
    /// X11 menus and tooltips shown, bottom to top, drawn over the windows
    /// where they put themselves.
    pub x11_menus: Vec<crate::xwayland::X11Window>,
    /// Apps' text fields and the input method typing into them.
    pub text_input: TextInput,
    /// The wallpaper as drawn, and the URI of the picture wanted, which
    /// takes its place once decoded.
    pub wallpaper: wallpaper::Shown,
    pub picture_uri: Option<String>,
    /// The wallpaper as it was, fading into the one it changed to.
    pub wallpaper_fade: Option<wallpaper::Fade>,
    pub desktop: Desktop,
    /// Whether any active window rule sets a per-app refresh-rate cap.
    pub has_refresh_cap_rules: bool,
    pub workspaces: Workspaces,
    pub scratchpad: Scratchpad,
    /// The windows spread out to pick one from, and while they go back.
    pub overview: Option<Overview>,
    /// Retained workspace strip thumbnails kept across overview close/reopen.
    pub(crate) overview_strip_cache: Vec<WorkspaceThumbnail>,
    /// The button turning the display held by the rotation lock once.
    pub rotate_button: crate::sensors::rotation::RotateButton,
    /// How far the dock's plate at rest reaches up from the bottom of its
    /// output, as the dock tells: none while it is not there.
    pub dock_reach: i32,
    /// Surfaces with glass, whether or not any of them is glass now.
    pub glazed: Vec<WlSurface>,
    /// Surfaces given a canvas, whether or not they still have it.
    pub canvases: Vec<WlSurface>,
    /// Windows currently captured by an active image-copy picture session.
    pub captured_windows: Vec<WindowId>,
    /// Commits of canvases that show held back until their icons are drawn.
    pub unready_canvases: Vec<crate::canvas::Unready>,
    pub cursor: Cursor,
    /// A window held against an output's edge, and where it goes dropped.
    pub snapping: Option<Snapping>,
    /// The pointer on a maximize button, and the layouts under it; and
    /// those let go of, fading out.
    pub snap_layouts: Option<SnapLayouts>,
    pub snap_layouts_leaving: Option<SnapLayouts>,
    /// Alt+Tab's row of windows, while its modifiers are held; and the one
    /// let go of, fading out.
    pub switcher: Option<Switcher>,
    pub switcher_leaving: Option<Switcher>,
    pub on_screen_keyboard: crate::on_screen_keyboard::OnScreenKeyboard,
    /// The bar brought in over a fullscreen window, while it shows.
    pub bar_reveal: Option<crate::bar_reveal::BarReveal>,
    pub text_loupe: crate::text_loupe::TextLoupe,
    pub color_loupe: crate::render::CardIds,
    pub screen_loupe: crate::screen_loupe::ScreenLoupe,
    /// The arrow a finger going back from a side draws.
    /// The outputs as they were before the look changed, fading away.
    pub theme_fade: Option<ThemeFade>,
    /// Live spring for `desktop.look.corner_scale` across corner-size changes.
    pub corner_scale: Option<Animated>,
    /// Clients that did not draw during the last change of style, until
    /// they draw during one.
    pub style_silent: Vec<wayland_server::backend::ClientId>,
    /// Black over everything, as the session starts, comes back or ends.
    pub curtain: Option<Curtain>,
    /// The displays dimmed before they turn off when idle.
    pub idle_dim: Option<crate::idle_dim::IdleDim>,
    pub performance: Performance,
    /// Sets the text of Meridian's own titles and cards.
    pub typesetter: crate::typeset::Typesetter,
    pub screen_time: ScreenTime,
    pub window_sizes: WindowSizes,
    pub(crate) terminal_apps: crate::swallowing::TerminalCache,
    pub disk: crate::disk::Disk,
    pub warmth: Warmth,
    /// Where a game that locked the pointer wants it once it lets go, in
    /// the layout.
    pub pointer_hint: Option<(WlSurface, Point<f64, Logical>)>,
    /// What is being picked, and who asked for it.
    pub pick: Option<(crate::picking::Pick, Option<Reply>)>,
    /// Mid-flight frame velocity carried from an interrupted motion into a
    /// held reshape once the client commits at the new size.
    pub(crate) reshape_rates: Vec<(WindowId, [f64; 4])>,
    pub(super) next_window: u32,
}

#[derive(Debug, Clone)]
pub struct PcPointer {
    pub location: Point<f64, Logical>,
    pub image: crate::cursor::CursorImage,
}

#[derive(Debug)]
pub struct DragIcon {
    pub surface: WlSurface,
    /// From the pointer to the surface, moved as the client attaches its
    /// buffers with an offset.
    pub offset: Point<i32, Logical>,
    /// Where the pointer took it from, which it goes back to when nothing
    /// takes the drag; nowhere when what nothing takes is thrown away.
    pub home: Option<Point<f64, Logical>>,
}

/// A surface that is gone, a menu or the icon of a drag, as it showed last.
#[derive(Debug)]
pub struct Leaving {
    pub snapshot: Snapshot,
    pub motion: Motion,
    /// Its surface's glass, which fades with it, and where the surface is
    /// in the snapshot.
    pub glass: Option<(Glass, Point<i32, Logical>)>,
    /// The window it was a menu of, which it stays right over; over
    /// everything otherwise.
    pub over: Option<WindowId>,
    /// The surface it was a menu from: another menu from there showing
    /// takes its place at once, as a menu bar's do.
    pub menu_of: Option<WlSurface>,
}

/// A window that is gone, as it showed last.
#[derive(Debug)]
pub struct Closing {
    /// Window that produced this snapshot, so resurfacing it clears any stale
    /// exit snapshot before both could draw together.
    pub window: Option<WindowId>,
    pub snapshot: Snapshot,
    pub motion: Motion,
    /// The window it stays under; on top of all when none, or once that
    /// one is gone too.
    pub under: Option<WindowId>,
    /// Of a window kept out of captures, which leave it out.
    pub kept_out: bool,
}

impl Shell {
    pub fn new(desktop: Desktop) -> Self {
        let mut workspaces = Workspaces::default();
        workspaces.tidy(desktop.workspaces, |_| false);
        let mut cursor = Cursor::default();
        cursor.set_theme(&desktop.look.cursor_theme, desktop.look.cursor_size);
        cursor.set_reduced_motion(desktop.animations.reduced || !desktop.animations.enabled);
        let has_refresh_cap_rules = desktop
            .window_rules
            .iter()
            .any(|rule| rule.refresh_cap.is_some());
        Self {
            wallpaper: wallpaper::Shown {
                look: desktop.look.wallpaper.clone(),
                ..wallpaper::Shown::default()
            },
            desktop,
            has_refresh_cap_rules,
            workspaces,
            scratchpad: Scratchpad::default(),
            cursor,
            ..Self::default()
        }
    }

    /// A motion starting now, when animations are on.
    pub fn motion(&self, kind: Kind, from: Pose, to: Option<Pose>) -> Option<Motion> {
        self.motion_at(kind, from, to, Instant::now())
    }

    /// A motion starting at `now`, when animations are on.
    pub fn motion_at(
        &self,
        kind: Kind,
        from: Pose,
        to: Option<Pose>,
        now: Instant,
    ) -> Option<Motion> {
        self.desktop.animations.enabled.then(|| {
            Motion::new_styled(
                kind,
                from,
                to,
                self.desktop.animations.effective_style(),
                now,
                self.desktop.animations.speed,
            )
            .calmed(self.desktop.animations.reduced)
        })
    }

    pub(crate) fn set_reshape_rate(&mut self, id: WindowId, rate: Option<[f64; 4]>) {
        self.reshape_rates.retain(|(other, _)| *other != id);
        if let Some(rate) = rate {
            self.reshape_rates.push((id, rate));
        }
    }

    pub(crate) fn reshape_rate(&self, id: WindowId) -> Option<[f64; 4]> {
        self.reshape_rates
            .iter()
            .find(|(other, _)| *other == id)
            .map(|&(_, rate)| rate)
    }

    pub(crate) fn take_reshape_rate(&mut self, id: WindowId) -> Option<[f64; 4]> {
        let index = self
            .reshape_rates
            .iter()
            .position(|(other, _)| *other == id)?;
        Some(self.reshape_rates.swap_remove(index).1)
    }

    /// Live animated corner scale while a corner-size spring is in flight.
    pub fn live_corner_scale(&self, now: Instant) -> Option<f32> {
        self.corner_scale
            .filter(|scale| !scale.done(now))
            .map(|scale| scale.value(now).max(0.0) as f32)
    }

    /// Current corner scale, smoothly animated across appearance changes.
    pub fn corner_scale(&self, now: Instant) -> f32 {
        self.live_corner_scale(now)
            .unwrap_or(self.desktop.look.corner_scale)
    }

    /// Whether anything is still on its way.
    pub fn animating(&self) -> bool {
        self.moving(Self::canvases_animating)
    }

    /// Earliest wakeup for overlays waiting out a delayed-show threshold or
    /// windows held waiting for a client commit.
    pub fn next_show_at(&self, now: Instant) -> Option<Instant> {
        let switcher = self
            .switcher
            .as_ref()
            .and_then(|switcher| switcher.shows_at(now));
        let layouts = self
            .snap_layouts
            .as_ref()
            .and_then(|layouts| layouts.shows_at(now));
        let keyboard = self.on_screen_keyboard.probe_due(now);
        let held = self
            .windows
            .iter()
            .flat_map(|window| [window.until_drawn, window.reshape_from])
            .flatten()
            .map(|(_, since)| since + UNTIL_DRAWN)
            .min();
        let canvas = self.hidden_canvas_settles_at();
        [switcher, layouts, keyboard, held, canvas]
            .into_iter()
            .flatten()
            .min()
    }

    /// Whether anything is still on its way to rest; not what goes on
    /// until its client ends it, as a caret blinks or a spinner turns.
    pub fn settling(&self) -> bool {
        self.moving(Self::canvases_settling)
            || self
                .windows
                .iter()
                .any(|window| window.until_drawn.is_some() || window.reshape_from.is_some())
    }

    fn moving(&self, canvases: fn(&Self) -> bool) -> bool {
        let now = Instant::now();
        !self.closing.is_empty()
            || !self.leaving.is_empty()
            || self.workspaces.sliding()
            || self
                .overview
                .as_ref()
                .is_some_and(|overview| overview.animating(now))
            || self.windows.iter().any(|window| {
                window.motion.is_some()
                    || !window.in_use.done(now)
                    || !window.dimmed.done(now)
                    || window.buttons.iter().any(|button| !button.done(now))
            })
            || self
                .snapping
                .as_ref()
                .is_some_and(|snapping| !snapping.settled(now))
            || [&self.switcher, &self.switcher_leaving]
                .into_iter()
                .flatten()
                .any(|switcher| switcher.animating(now))
            || [&self.snap_layouts, &self.snap_layouts_leaving]
                .into_iter()
                .flatten()
                .any(|layouts| layouts.animating(now))
            || self.on_screen_keyboard.animating(now)
            || self.bar_moving(now)
            || self.text_loupe.animating(now)
            || self.screen_loupe.animating(now)
            || canvases(self)
            || self.theme_fade.is_some()
            || self.corner_scale.is_some_and(|scale| !scale.done(now))
            || self.curtain.is_some()
            || self.idle_dim.as_ref().is_some_and(|dim| dim.moving(now))
            || self.wallpaper_fade.is_some()
            || self
                .locked
                .as_ref()
                .is_some_and(|locked| locked.coming(now))
    }

    pub(crate) fn output_bounds(&self) -> crate::geometry::Rectangle<i32, Logical> {
        self.outputs
            .iter()
            .map(crate::shell::output_area)
            .reduce(crate::geometry::Rectangle::merge)
            .unwrap_or_default()
    }

    /// Draws the wallpaper as set, with the picture at `uri`, fading into
    /// it when it is drawn otherwise than before.
    pub fn show_wallpaper(&mut self, uri: Option<String>, picture: Option<Arc<Picture>>) {
        let shown = wallpaper::Shown {
            look: self.desktop.look.wallpaper.clone(),
            uri,
            picture,
        };
        // Under a picture of the outputs held for it, it changes at once and
        // fades in with the rest as the picture does.
        let held = self
            .theme_fade
            .as_ref()
            .is_some_and(|fade| fade.holding(Instant::now()));
        let reloading_same = self.wallpaper.uri == shown.uri
            && self.wallpaper.look.draws_as(&shown.look)
            && shown.picture.is_some()
            && self
                .wallpaper
                .picture
                .as_ref()
                .is_some_and(|picture| !picture.has_pixels());
        if !shown.draws_as(&self.wallpaper) && !held && !reloading_same {
            self.wallpaper_fade = wallpaper::Fade::new(Instant::now(), self.desktop.animations);
        }
        self.wallpaper = shown;
    }

    /// Whether the picture wanted is still being decoded.
    pub fn decoding_wallpaper(&self) -> bool {
        self.picture_uri != self.wallpaper.uri
    }

    /// Dims the windows a modal dialog blocks, and clears those none does
    /// any more.
    pub fn dim_blocked(&mut self, now: Instant) {
        let spring = self.desktop.animations.spring_calm(Spring::QUICK);
        let blocked: Vec<bool> = self
            .windows
            .iter()
            .map(|window| self.modal_child(window.id).is_some())
            .collect();
        for (window, blocked) in self.windows.iter_mut().zip(blocked) {
            let dimmed = f64::from(u8::from(blocked));
            if (window.dimmed.target() - dimmed).abs() > f64::EPSILON {
                window.dimmed = window.dimmed.toward(dimmed, spring, now);
            }
        }
    }

    pub(crate) fn keep_silent(&mut self, fade: Option<ThemeFade>) {
        for client in fade.into_iter().flat_map(ThemeFade::silent) {
            if !self.style_silent.contains(&client) {
                self.style_silent.push(client);
            }
        }
        if self.style_silent.len() > MAX_STYLE_SILENT {
            let excess = self.style_silent.len() - MAX_STYLE_SILENT;
            self.style_silent.drain(..excess);
        }
    }

    pub(crate) fn prune_style_silent(
        &mut self,
        mut alive: impl FnMut(&wayland_server::backend::ClientId) -> bool,
    ) {
        self.style_silent.retain(|id| alive(id));
    }

    /// Drops every cached GPU texture, snapshot, and staging buffer held by the
    /// shell so the old Vulkan device can be released before recovery.
    pub(crate) fn drop_gpu_caches(&mut self) {
        self.closing.clear();
        self.leaving.clear();
        let fade = self.theme_fade.take();
        self.keep_silent(fade);
        self.cursor.drop_gpu_caches();
        if let CursorImage::Surface(surface) = &self.cursor.status {
            crate::scene::drop_gpu_caches(surface);
        }
        if let Some(picture) = &self.wallpaper.picture {
            let _ = picture.staged();
        }
        if let Some(overview) = &mut self.overview {
            overview.drop_gpu_caches();
        }
        self.overview_strip_cache.clear();
        if let Some(switcher) = &mut self.switcher {
            switcher.drop_gpu_caches();
        }
        if let Some(switcher) = &mut self.switcher_leaving {
            switcher.drop_gpu_caches();
        }
        self.drop_surface_caches();
    }

    fn drop_surface_caches(&mut self) {
        for window in &mut self.windows {
            window.lamp = None;
            window.reshaped = None;
            window.resized = None;
            drop_surface_and_popups(window.wl_surface());
        }
        for output in self
            .outputs
            .iter()
            .chain(&self.unlit)
            .chain(&self.stream_display)
        {
            crate::render::wallpaper::forget(output);
            for layer in crate::layers::map_of(output).layers() {
                drop_surface_and_popups(layer.wl_surface());
            }
        }
        for layer in &self.unplaced_layers {
            drop_surface_and_popups(layer.wl_surface());
        }
        if let Some(locked) = &self.locked {
            for surface in locked.surfaces() {
                drop_surface_and_popups(surface);
            }
        }
        if let Some(icon) = &self.drag_icon {
            drop_surface_and_popups(&icon.surface);
        }
        for menu in &self.x11_menus {
            if let Some(surface) = menu.wl_surface() {
                drop_surface_and_popups(&surface);
            }
        }
        for popup in self.text_input.popups() {
            drop_surface_and_popups(&popup.surface);
        }
        for surface in self.canvases.iter().chain(&self.glazed) {
            crate::scene::drop_gpu_caches(surface);
        }
    }

    /// Lets go of what has played to its end.
    pub fn finish_animations(&mut self, now: Instant) {
        self.closing.retain(|closing| !closing.motion.done(now));
        self.leaving.retain(|leaving| !leaving.motion.done(now));
        if let Some(finished) = self.overview.take_if(|overview| overview.over(now)) {
            self.overview_strip_cache = finished.strip;
        }
        if self
            .theme_fade
            .as_ref()
            .is_some_and(|fade| fade.alpha(now).is_none())
        {
            let gone = self.theme_fade.take();
            self.keep_silent(gone);
        }
        self.curtain.take_if(|curtain| curtain.gone(now));
        self.idle_dim.take_if(|dim| dim.gone(now));
        self.on_screen_keyboard.finish(now);
        self.wallpaper_fade
            .take_if(|fade| fade.alpha(now).is_none());
        let switcher_shown = self
            .switcher
            .as_ref()
            .is_some_and(|switcher| switcher.shown(now));
        self.switcher_leaving
            .take_if(|switcher| switcher_shown || !switcher.animating(now));
        let layouts_shown = self
            .snap_layouts
            .as_ref()
            .is_some_and(|layouts| layouts.shown(now));
        self.snap_layouts_leaving
            .take_if(|layouts| layouts_shown || !layouts.animating(now));
        self.snap_layouts.take_if(|layouts| {
            !self
                .windows
                .iter()
                .any(|window| window.id == layouts.window)
        });
        let mut held = Vec::new();
        for window in &mut self.windows {
            window.motion.take_if(|motion| motion.done(now));
            if !window.minimized || window.motion.is_none() {
                window.minimize_front = false;
            }
            // A client that never draws at the size asked shows as it is.
            window
                .until_drawn
                .take_if(|(_, since)| now.duration_since(*since) >= UNTIL_DRAWN);
            // Asked no new size, or never drawing at it, it reshapes as it is.
            if window.reshape_from.is_some_and(|(_, since)| {
                window.drawn_as_asked() || now.duration_since(since) >= UNTIL_DRAWN
            }) {
                held.push(window.id);
            }
            if window.reshape_from.is_none()
                && window
                    .motion
                    .is_none_or(|motion| motion.reshaping(now).is_none())
            {
                window.reshaped = None;
            }
            if window.motion.is_none_or(|motion| !motion.is_resize()) {
                window.resized = None;
            }
            if window
                .motion
                .is_none_or(|motion| motion.bent(now).is_none())
            {
                window.lamp = None;
            }
        }
        for id in held {
            self.play_held_reshape(id);
        }
        self.reshape_rates.retain(|(id, _)| {
            self.windows
                .iter()
                .any(|window| window.id == *id && window.reshape_from.is_some())
        });
    }

    /// Plays the reshape a window was held for, from where it showed.
    pub fn play_held_reshape(&mut self, id: WindowId) {
        let Some((from, _)) = self.window_mut(id).and_then(|window| {
            window.pending_reshape = None;
            window.reshape_from.take()
        }) else {
            self.take_reshape_rate(id);
            return;
        };
        let rate = self.take_reshape_rate(id);
        let target_unrounded = self
            .window(id)
            .is_some_and(|window| window.target_pose().round <= 0.0);
        let now = Instant::now();
        let motion = self
            .motion_at(Kind::Reshape, from, None, now)
            .map(|motion| match rate {
                Some(rate) => motion.without_detach(now).carrying(rate, now),
                None if target_unrounded => motion.without_detach(now),
                None => motion,
            });
        if let Some(window) = self.window_mut(id) {
            window.motion = motion;
        }
    }

    pub fn next_window_id(&mut self) -> WindowId {
        self.next_window += 1;
        WindowId(self.next_window)
    }

    /// Whether a window is on screen and takes input: shown, on the
    /// workspace its display shows.
    pub fn shows(&self, window: &Window) -> bool {
        window.shown() && self.workspaces.shows(window)
    }

    pub fn window(&self, id: WindowId) -> Option<&Window> {
        self.windows.iter().find(|window| window.id == id)
    }

    pub fn window_mut(&mut self, id: WindowId) -> Option<&mut Window> {
        self.windows.iter_mut().find(|window| window.id == id)
    }

    /// The mapped, visible modal dialog blocking a window, if any.
    pub fn modal_child(&self, id: WindowId) -> Option<WindowId> {
        let parent = self.window(id)?.wl_surface();
        self.windows
            .iter()
            .find(|window| {
                window.mapped
                    && !window.minimized
                    && window.modal()
                    && window.parent().as_ref() == Some(parent)
            })
            .map(|window| window.id)
    }

    pub(crate) fn modal_child_any(&self, id: WindowId) -> Option<WindowId> {
        let parent = self.window(id)?.wl_surface();
        self.windows
            .iter()
            .find(|window| {
                window.mapped && window.modal() && window.parent().as_ref() == Some(parent)
            })
            .map(|window| window.id)
    }

    pub fn window_by_surface(&self, surface: &WlSurface) -> Option<&Window> {
        self.windows
            .iter()
            .find(|window| window.wl_surface() == surface)
    }
}

fn drop_surface_and_popups(root: &WlSurface) {
    crate::scene::drop_gpu_caches(root);
    for (popup, _) in crate::xdg::popups_of(root) {
        crate::scene::drop_gpu_caches(popup.wl_surface());
    }
}

#[cfg(test)]
mod tests;
