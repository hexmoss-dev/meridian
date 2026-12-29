//! A surface shown, what it is made of, told and drawn as.

use meridian_style::Style;
use meridian_text::Typesetter;

use super::{
    On, Popup, RequestedWindowSize, Role, Shell, Shown, Surface,
    describe::{
        chosen, chosen_for_size, limits_with_request, reconcile_window_resize, resolve_window_size,
        sized,
    },
    glass::{PopupStyles, clear_shown_glass_gauge},
};
use crate::{
    access,
    display::Display,
    draw::Fade,
    input::WindowAsk,
    surface::{KeyboardInteractivity, Parent, Showing, Tint},
    tree::Place,
    view::{Sink, WindowControl},
};

pub(super) struct WindowTold<M> {
    pub(super) told: Vec<M>,
    pub(super) active_changed: bool,
    pub(super) state_changed: bool,
}

impl<M: 'static> Shown<M> {
    pub(super) fn tell_access(&mut self) {
        let Some(window) = &mut self.access else {
            return;
        };
        let (role, name) = self.surface.named();
        let mut popups = Vec::new();
        let mut open = &self.drawn.popups;
        // A popup takes the keyboard from the surface it opens from.
        let mut keyboard = self.drawn.focus.has_keyboard();
        while let Some(popup) = open.last() {
            popups.push((popup.anchor, popup.drawn.focus.focused()));
            keyboard |= popup.drawn.focus.has_keyboard();
            open = &popup.drawn.popups;
        }
        let focus = access::focus_of(self.drawn.focus.focused(), popups);
        let mut origins = Vec::new();
        popup_origins(&self.drawn.popups, 0, (0.0, 0.0), &mut origins);
        let sent = self.drawn.take_sent();
        let told = Some((focus, origins));
        if std::mem::take(&mut self.access_stale) || sent || told != self.access_told {
            let root = &self.root;
            let origins = told.as_ref().map_or(&[][..], |(_, origins)| origins);
            window.update(|| access::tree(root, (role, &name), focus, origins));
            self.access_told = told;
        }
        if self.access_keyboard.replace(keyboard) != Some(keyboard) {
            window.focused(keyboard);
        }
    }

    pub(super) fn covered_told(&mut self) -> Option<M> {
        let tell = self.told_covered.as_ref()?;
        let Shell::Layer { surface, .. } = &self.surface else {
            return None;
        };
        let covered = surface.covered();
        (self.covered != covered).then(|| {
            self.covered = covered;
            tell(covered)
        })
    }

    /// Keeps what is behind a layer measured over all of it while its
    /// component wants to be told, and what it is told of it, as that
    /// changes.
    fn behind_told(&mut self) -> Option<M> {
        let Shell::Layer { surface, .. } = &self.surface else {
            return None;
        };
        let wanted = self.told_behind.as_ref().and_then(|_| surface.size());
        if wanted != self.gauged {
            // Preserve the compositor gauge when adaptive glass already owns it
            // (for example, switching a plateless bar to a glass style).
            if wanted.is_some() || self.glass_gauged.is_none() {
                surface.gauge_rect(wanted.map(|(w, h)| (0.0, 0.0, f64::from(w), f64::from(h))));
            }
            self.gauged = wanted;
            self.behind = None;
        }
        let tell = self.told_behind.as_ref()?;
        let light = surface.behind()?;
        (self.behind != Some(light)).then(|| {
            self.behind = Some(light);
            tell(light as f32 / 255.0)
        })
    }

    pub(super) fn measured_told(&mut self) -> [Option<M>; 2] {
        [self.behind_told(), self.tint_told()]
    }

    fn tint_told(&mut self) -> Option<M> {
        let Shell::Layer { surface, .. } = &self.surface else {
            return None;
        };
        let wanted = self.told_tint.as_ref().and_then(|&(below, _)| {
            let (width, height) = surface.size()?;
            Some((width, height, below))
        });
        if wanted != self.tinting {
            surface.tint(wanted);
            self.tinting = wanted;
            self.tint = None;
        }
        let (_, tell) = self.told_tint.as_ref()?;
        let tint = surface.tinted()?;
        (self.tint != Some(tint)).then(|| {
            self.tint = Some(tint);
            tell(match tint {
                Tint::Window([red, green, blue]) => {
                    Some([red, green, blue, 255].map(|channel| channel as f32 / 255.0))
                }
                Tint::None => None,
            })
        })
    }

    fn went_on(&mut self, display: &Display) -> Option<M> {
        let tell = self.told_output.as_ref()?;
        let Shell::Layer { surface, .. } = &self.surface else {
            return None;
        };
        let name = display.output_name(&surface.output()?)?;
        if self.output.as_ref() == Some(&name) {
            return None;
        }
        self.output = Some(name.clone());
        Some(tell(name))
    }

    fn output_info_told(&mut self, display: &Display) -> Option<M> {
        if self.told_output_info.is_none() && self.runs.output_info.is_none() {
            return None;
        }
        let info = match &self.surface {
            Shell::Window { surface, .. } => {
                surface.output().and_then(|out| display.output_info(&out))
            }
            Shell::Layer { surface, .. } => {
                surface.output().and_then(|out| display.output_info(&out))
            }
            _ => return None,
        };
        if self.active_output == info {
            return None;
        }
        self.active_output.clone_from(&info);
        if let Some(run) = &self.runs.output_info {
            run(info.clone());
        }
        self.told_output_info.as_ref().map(|tell| tell(info))
    }

    pub(super) fn output_told(&mut self, display: &Display) -> impl Iterator<Item = M> + use<M> {
        let went = self.went_on(display);
        let info = self.output_info_told(display);
        went.into_iter().chain(info).chain(self.scale_told())
    }

    fn scale_told(&mut self) -> Option<M> {
        if self.told_scale.is_none() && self.runs.scale.is_none() {
            return None;
        }
        let scale = self.surface.showing().scale();
        if self.scale == Some(scale) {
            return None;
        }
        self.scale = Some(scale);
        if let Some(run) = &self.runs.scale {
            run(scale);
        }
        self.told_scale.as_ref().map(|tell| tell(scale))
    }

    pub(super) fn effective_base_style(&self, style: &Style, unfocused: Option<&Style>) -> Style {
        if let Some(overridden) = self.style_override.as_deref() {
            return *overridden;
        }
        match (&self.surface, unfocused) {
            (Shell::Window { .. }, Some(unfocused_style))
                if self.window_active() == Some(false) =>
            {
                *unfocused_style
            }
            _ => *style,
        }
    }

    pub(super) fn window_active(&self) -> Option<bool> {
        let Shell::Window { surface, .. } = &self.surface else {
            return None;
        };
        Some(self.state.unwrap_or_else(|| surface.state()).active)
    }

    pub(super) fn window_told(&mut self) -> WindowTold<M>
    where
        M: Clone,
    {
        let Shell::Window { surface, .. } = &self.surface else {
            return WindowTold {
                told: Vec::new(),
                active_changed: false,
                state_changed: false,
            };
        };
        let mut told = Vec::new();
        surface.keep_shortcuts(self.told_shortcuts.is_some());
        if let Some(held) = surface.take_shortcuts_taken_back()
            && let Some(taken_back) = &self.told_shortcuts
        {
            told.push(taken_back(held));
        }
        if surface.take_close_asked() {
            if let Some(close) = &self.told_close {
                told.push(close.clone());
            } else if let Some(run) = &self.runs.close {
                run();
            }
        }
        let state = surface.state();
        let mut active_changed = false;
        let mut state_changed = false;
        if self.state != Some(state) {
            active_changed = self.state.is_none_or(|was| was.active != state.active);
            state_changed = true;
            self.state = Some(state);
            if let Some(changed) = &self.told_state {
                told.push(changed(state));
            }
            if let Some(run) = &self.runs.state {
                run(state);
            }
        }
        let bounds = surface.bounds();
        if self.bounds != bounds {
            self.bounds = bounds;
            if let Some(changed) = &self.told_bounds {
                told.push(changed(bounds));
            }
            if let Some(run) = &self.runs.bounds {
                run(bounds);
            }
        }
        if let Some(active) = surface.app_menu_active()
            && self.app_menu_active != Some(active)
        {
            self.app_menu_active = Some(active);
            if let Some(changed) = &self.told_app_menu_active {
                told.push(changed(active));
            }
            if let Some(run) = &self.runs.app_menu_active {
                run(active);
            }
        }
        for item_id in surface.take_app_menu_activations() {
            if let Some(menu) = &self.app_menu
                && !menu.modal_open
                && let Some(sink) = menu.actions.get(&item_id)
            {
                match sink {
                    Sink::Tell(message) => told.push(message.clone()),
                    Sink::Run(run) => run(),
                }
            }
        }
        WindowTold {
            told,
            active_changed,
            state_changed,
        }
    }

    pub(super) fn ask_window(&mut self, display: &Display) {
        let asks = std::mem::take(&mut self.drawn.fingers.asks);
        let Shell::Window { surface, .. } = &self.surface else {
            return;
        };
        if let Some(slot) = &self.app_menu_open
            && let Some(top_item_id) = slot.take()
        {
            surface.open_app_menu(top_item_id, display.key_serial().unwrap_or(0));
        }
        if asks.is_empty() {
            return;
        }
        for ask in asks {
            match ask {
                WindowAsk::Move => {
                    if let Some((seat, serial)) = display.pressed() {
                        surface.start_move(&seat, serial);
                    }
                }
                WindowAsk::Control(WindowControl::Maximize) => surface.toggle_maximized(),
                WindowAsk::Control(WindowControl::Minimize) => surface.minimize(),
                WindowAsk::Menu(x, y) => {
                    if let Some((seat, serial)) = display.pressed() {
                        surface.show_menu(&seat, serial, (x, y));
                    }
                }
            }
        }
        display.flush();
    }

    pub(super) fn copied(&mut self, display: &Display) -> Option<M> {
        let Shell::Copy { surface, copied } = &mut self.surface else {
            return None;
        };
        copied.as_ref()?;
        let result = if surface.asked() {
            surface.take_copied()?
        } else if self.drawn.root.is_some() && self.drawn.pictures.read(display) {
            match surface.copy() {
                Ok(()) => surface.take_copied()?,
                Err(error) => Err(error),
            }
        } else {
            return None;
        };
        copied.take().map(|copied| copied(result))
    }

    pub(super) fn update(&mut self, described: Surface<M>, popup_styles: &PopupStyles) {
        let style_popover = |anchor, root: &mut crate::view::View<M>| {
            root.in_style_defer_popovers(&popup_styles.style_for(anchor));
        };
        self.root
            .update_with_popover_styler(described.root, &mut self.gone, Some(&style_popover));
        self.style_override = described.style_override;
        self.fading = described.fading;
        if !self.drawn_once {
            self.told_shown = described.shown;
        }
        self.told_gone = described.gone;
        self.told_output = described.output;
        self.told_output_info = described.output_info;
        self.told_scale = described.scale;
        self.told_covered = described.covered;
        self.told_behind = described.behind;
        self.told_tint = described.tint;
        self.told_close = described.close;
        self.told_state = described.state;
        self.told_bounds = described.bounds;
        self.told_shortcuts = described.shortcuts;
        self.app_menu = described.app_menu;
        self.told_app_menu_active = described.app_menu_active;
        self.app_menu_open = described.app_menu_open;
        self.runs = described.runs;
        if let Shell::Window { surface, .. } = &self.surface {
            surface.sync_app_menu_snapshot(self.app_menu.as_ref().map(|m| m.snapshot.as_slice()));
        }
        match (&mut self.surface, described.role) {
            (Shell::Layer { options, .. }, Role::Layer(mut layer)) => {
                if described.hidden {
                    layer.keyboard = KeyboardInteractivity::None;
                }
                *options = layer;
            }
            (
                Shell::Window {
                    options,
                    sent,
                    limits,
                    surface,
                    ..
                },
                Role::Window(described),
            ) => {
                if window_commit_options_changed(sent, &described) {
                    surface.mark_uncommitted();
                }
                *options = described;
                *limits = None;
            }
            _ => {}
        }
    }

    pub(super) fn hide(&mut self, hidden: bool, told: &mut Vec<M>) {
        if std::mem::replace(&mut self.hidden, hidden) == hidden {
            return;
        }
        if !hidden {
            self.come_back();
            return;
        }
        self.faded_in = false;
        clear_shown_glass_gauge(self);
        self.drawn
            .fingers
            .cancel_all(&mut self.root, std::time::Instant::now(), told);
        self.drawn.focus.touch_cancelled();
        self.drawn.focus.dismiss_touch();
        self.surface.showing().set_text_loupe(None);
        if let Shell::Layer { surface, .. } = &self.surface {
            surface.let_go();
        }
        let drawn = self.drawn.root.is_some() && !self.surface.closed();
        if self.fading.is_some() && drawn {
            self.leaving = Some(self.drawn.ids.cookie());
        } else if drawn {
            told.extend(self.told_gone.take());
        }
    }

    pub(super) fn come_back(&mut self) {
        self.leaving = None;
        self.fading_out = false;
        self.faded_in = false;
        self.left = false;
        if let Shell::Layer { sent, surface, .. } = &self.surface {
            surface.take_back(sent.passive);
        }
    }

    pub(super) fn request_window_resize(&mut self, width: u32, height: u32) -> bool {
        let Shell::Window {
            requested,
            limits,
            surface,
            ..
        } = &mut self.surface
        else {
            return false;
        };
        if !surface.allows_programmatic_resize() {
            return false;
        }
        *requested = Some(RequestedWindowSize {
            size: (width, height),
            over_serial: surface.configure_serial(),
            resolved: None,
        });
        *limits = None;
        surface.mark_uncommitted();
        true
    }

    fn size(&mut self, typesetter: &mut Typesetter) -> Option<(u32, u32)> {
        Some(match &mut self.surface {
            Shell::Layer {
                options,
                sent,
                surface,
            } => {
                let sizing = sized(options, &mut self.root, typesetter);
                if sizing != *sent {
                    surface.reconfigure(sent, &sizing);
                    *sent = sizing;
                }
                let configured = surface.size()?;
                (
                    if sent.size.0 == 0 {
                        configured.0
                    } else {
                        sent.size.0
                    },
                    if sent.size.1 == 0 {
                        configured.1
                    } else {
                        sent.size.1
                    },
                )
            }
            Shell::Lock { surface, .. } => Showing::size(surface)?,
            Shell::Copy { surface, .. } => surface.sized().0,
            Shell::Window {
                options,
                sent,
                chosen: kept,
                requested,
                limits: cached_limits,
                surface,
            } => {
                let configured = surface.configured();
                let configure_serial = surface.configure_serial();
                let constrained = !surface.allows_programmatic_resize();
                let active_request =
                    reconcile_window_resize(requested, configured, configure_serial, constrained);
                let limits_stale = cached_limits.is_none()
                    || active_request.is_some()
                    || self.root.restless
                    || self.root.holds.live_aspect
                    || self.root.measured.is_empty();
                let (least, most) = if limits_stale {
                    let computed =
                        limits_with_request(options, active_request, &mut self.root, typesetter);
                    *cached_limits = Some(computed);
                    computed
                } else {
                    cached_limits.unwrap_or_else(|| {
                        limits_with_request(options, active_request, &mut self.root, typesetter)
                    })
                };
                if options != sent || self.drawn.size.is_none() {
                    surface.reconfigure(sent, options, least, most);
                    *sent = options.clone();
                } else {
                    surface.set_limits(least, most);
                }
                let configured = configured?;
                // Along an axis left to its view, it takes the room the view
                // takes now, until the compositor or the person sizes it.
                let picked = if let Some(req_size) = active_request {
                    let resolved = chosen_for_size(
                        req_size,
                        options.max_size,
                        least,
                        &mut self.root,
                        typesetter,
                    );
                    *kept = Some(resolved);
                    resolved
                } else if options.size.0 == 0 || options.size.1 == 0 {
                    *kept.insert(chosen(options, least, &mut self.root, typesetter))
                } else {
                    *kept.get_or_insert_with(|| chosen(options, least, &mut self.root, typesetter))
                };
                let effective_configured = if active_request.is_some() {
                    (0, 0)
                } else {
                    configured
                };
                let size = resolve_window_size(
                    effective_configured,
                    picked,
                    least,
                    most,
                    surface.layout_constrained(),
                );
                if let Some(req) = requested.as_mut() {
                    req.resolved = Some(size);
                }
                surface.set_geometry(size);
                let room = surface.frame_room();
                (size.0 + 2 * room, size.1 + 2 * room)
            }
        })
    }

    /// Whether it is drawn now: the compositor showed what it last
    /// committed, it was never drawn, it has something to commit at once,
    /// or keys wait for it. Otherwise the component wakes once the
    /// compositor has shown that, and draws it then.
    pub(super) fn draws_now(&self) -> bool {
        let showing = self.surface.showing();
        if showing.take_frame()
            || !self.drawn_once
            || self.glass_probe.is_ready()
            || self.drawn.has_ready_popup_probe()
            || showing.closed()
            || showing.pending()
            || self.drawn.keys_held()
        {
            return true;
        }
        showing.await_frame();
        false
    }

    pub(super) fn settle_resize_due(
        &mut self,
        typesetter: &mut Typesetter,
        told: &mut Vec<M>,
    ) -> bool {
        if !self.drawn_once || self.surface.closed() || self.hidden || self.leaving.is_some() {
            return false;
        }
        // Check frame pacing before resolving size so unpaced surfaces do not
        // send layer/window reconfigures that would mark them pending.
        if !self.claim_frame() {
            return false;
        }
        let Some(size) = self.size(typesetter) else {
            return false;
        };
        if self.drawn.size.is_none_or(|was| was == size) {
            return false;
        }
        self.pre_layout_at(size, typesetter, told);
        true
    }

    fn claim_frame(&mut self) -> bool {
        if !self.frame_ready && self.draws_now() {
            self.frame_ready = true;
        }
        self.frame_ready
    }

    pub(super) fn take_due(&mut self) -> bool {
        std::mem::take(&mut self.frame_ready) || self.draws_now()
    }

    /// Lays out a newly configured surface without committing edits so window
    /// size, toolbar overflow, and fit callbacks can settle before frame one.
    pub(super) fn pre_layout(&mut self, typesetter: &mut Typesetter, told: &mut Vec<M>) {
        if self.surface.closed() {
            return;
        }
        let Some(size) = self.size(typesetter) else {
            return;
        };
        self.pre_layout_at(size, typesetter, told);
    }

    fn pre_layout_at(&mut self, size: (u32, u32), typesetter: &mut Typesetter, told: &mut Vec<M>) {
        let room = match &self.surface {
            Shell::Window { surface, .. } => surface.frame_room(),
            _ => 0,
        };
        let content = Place {
            x: room as f32,
            y: room as f32,
            width: size.0.saturating_sub(2 * room) as f32,
            height: size.1.saturating_sub(2 * room) as f32,
        };
        self.root.allocate_root(content, typesetter);
        self.root.tell_laid_out(told);
    }

    pub(super) fn draw(
        &mut self,
        display: &Display,
        typesetter: &mut Typesetter,
        base_style: &Style,
        style: &Style,
        now: std::time::Instant,
    ) {
        if self.surface.closed() {
            return;
        }
        let Some(size) = self.size(typesetter) else {
            return;
        };
        let shows = !self.hidden || self.leaving.is_some();
        // A window framed by the toolkit itself shows its view inside the
        // room for its shadow.
        let room = match &self.surface {
            Shell::Window { surface, .. } => surface.frame_room(),
            _ => 0,
        };
        let content = Place {
            x: room as f32,
            y: room as f32,
            width: size.0.saturating_sub(2 * room) as f32,
            height: size.1.saturating_sub(2 * room) as f32,
        };
        if self.try_glass_probe(size, content, base_style, shows, display, typesetter, now) {
            return;
        }
        if shows && self.glass_polarity.measured().is_none() {
            self.glass_polarity.mark_revealed();
        }
        let parent = match &self.surface {
            _ if !shows => None,
            Shell::Layer { surface, .. } => Some(Parent::Layer(surface)),
            Shell::Window { surface, .. } => Some(Parent::Window(surface)),
            Shell::Lock { .. } | Shell::Copy { .. } => None,
        };
        let solid = match &self.surface {
            Shell::Layer { sent, surface, .. }
                if sent.passive && self.leaving.is_none() && !self.hidden =>
            {
                Some(surface)
            }
            _ => None,
        };
        let snap_layout = match &self.surface {
            Shell::Window { surface, .. } => {
                let state = surface.state();
                let current = (state.maximized, state.fullscreen, surface.layout_tiled());
                window_shape_changed(&mut self.drawn.window_shape, current)
            }
            _ => false,
        };
        let snap_on_resize = match &self.surface {
            Shell::Layer { options, .. } => layer_snaps_on_resize(options, self.drawn.size, size),
            _ => true,
        };
        let snap_glass_ink = std::mem::take(&mut self.glass_snap);
        let gauge_active = super::glass::shown_glass_gauge_active(self, base_style);
        let on = On {
            surface: self.surface.showing(),
            parent,
            size,
            content,
            solid,
            shows,
            track_arrivals: false,
            snap_layout,
            snap_on_resize,
            snap_glass_ink,
        };
        let fade = self.fade_for();
        let gauge = self
            .told_behind
            .is_none()
            .then_some(super::drawn::GaugeSync {
                active: gauge_active,
                preserve_polarity: super::glass::preserves_polarity_while_inactive(
                    self, base_style,
                ),
                gauged: &mut self.glass_gauged,
                polarity: &mut self.glass_polarity,
                snap: &mut self.glass_snap,
            });
        let faded = self.drawn.draw_with_gauge(
            on,
            &mut self.root,
            &mut self.gone,
            fade,
            display,
            typesetter,
            (style, base_style),
            gauge,
        );
        if !self.hidden && self.leaving.is_none() && self.drawn.root.is_some() {
            self.faded_in = true;
        }
        if self.leaving.is_some() && !self.fading_out {
            self.fading_out = true;
            self.left = !faded;
        }
    }

    pub(super) fn fade_for(&self) -> Option<Fade> {
        let zoom_pose = |zoom| crate::view::FadePose {
            scale: zoom,
            ..crate::view::FadePose::default()
        };
        match (self.fading, self.leaving) {
            (Some(fading), Some(cookie)) => {
                Some(Fade::Out(fading.spring, cookie, zoom_pose(fading.zoom)))
            }
            (Some(fading), None) if self.hidden => Some(Fade::Gone(zoom_pose(fading.zoom))),
            (Some(fading), None) => (fading.coming && !self.faded_in)
                .then_some(Fade::In(fading.spring, zoom_pose(fading.zoom))),
            (None, _) => None,
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "probe needs configured bounds, style, visibility, display, typesetter, and timestamp"
    )]
    fn try_glass_probe(
        &mut self,
        size: (u32, u32),
        content: Place,
        base_style: &Style,
        shows: bool,
        display: &Display,
        typesetter: &mut Typesetter,
        now: std::time::Instant,
    ) -> bool {
        if !self.glass_probe.needs_check() {
            return false;
        }
        let is_lock = matches!(&self.surface, Shell::Lock { .. });
        let eligible = match &self.surface {
            Shell::Layer { surface, .. } => !surface.covered(),
            Shell::Lock { .. } => true,
            Shell::Window { .. } | Shell::Copy { .. } => false,
        } && super::glass::surface_uses_dynamic_glass(&self.surface, base_style)
            && self.told_behind.is_none()
            && shows
            && self.leaving.is_none()
            && self.surface.showing().supports_gauge();
        if eligible && self.glass_probe.needs_layout() {
            let probe_on = On {
                surface: self.surface.showing(),
                parent: None,
                size,
                content,
                solid: None,
                shows,
                track_arrivals: false,
                snap_layout: false,
                snap_on_resize: false,
                snap_glass_ink: false,
            };
            self.drawn
                .allocate_with_file_pictures(&probe_on, &mut self.root, display, typesetter);
            // A lock surface with an intra-canvas wallpaper image has nothing
            // drawn behind it in the locked session; skip the empty-root probe
            // so the real canvas draws first and its first reading crossfades.
            if is_lock && super::glass::has_intra_canvas_image_behind_glass(&self.root, size) {
                self.glass_probe = super::glass::GlassProbe::Done;
                return false;
            }
        }
        super::glass::probe_step(
            &mut self.glass_probe,
            self.glass_polarity,
            &mut self.glass_gauged,
            &mut self.drawn,
            self.surface.showing(),
            &self.root,
            size,
            eligible,
            now,
        )
    }
}

type WindowShape = (bool, bool, bool);

fn window_shape_changed(previous: &mut Option<WindowShape>, current: WindowShape) -> bool {
    previous.replace(current).is_some_and(|was| was != current)
}

fn window_commit_options_changed(
    was: &crate::surface::WindowOptions,
    now: &crate::surface::WindowOptions,
) -> bool {
    was.corners != now.corners
        || was.resizable != now.resizable
        || was.min_size != now.min_size
        || was.max_size != now.max_size
        || (!now.resizable && was.size != now.size)
}

fn layer_snaps_on_resize(
    options: &crate::surface::LayerOptions,
    previous: Option<(u32, u32)>,
    size: (u32, u32),
) -> bool {
    let Some(was) = previous else {
        return false;
    };
    let content_width = options.size.0 == 0
        && !options
            .anchor
            .contains(crate::surface::Anchor::Left | crate::surface::Anchor::Right);
    let content_height = options.size.1 == 0
        && !options
            .anchor
            .contains(crate::surface::Anchor::Top | crate::surface::Anchor::Bottom);
    (was.0 != size.0 && !content_width) || (was.1 != size.1 && !content_height)
}

fn popup_origins(
    popups: &[Popup],
    space: u32,
    card: (f32, f32),
    origins: &mut Vec<(u32, (f32, f32))>,
) {
    for popup in popups {
        let (Some((x, y, _, _)), Some((room, _, _))) = (popup.surface.placed(), popup.shaped)
        else {
            continue;
        };
        let at = (card.0 + x as f32, card.1 + y as f32);
        let inner = access::popup_space(space, Some(popup.anchor));
        origins.push((inner, (at.0 - room.left as f32, at.1 - room.top as f32)));
        popup_origins(&popup.drawn.popups, inner, at, origins);
    }
}

#[cfg(test)]
mod tests;
