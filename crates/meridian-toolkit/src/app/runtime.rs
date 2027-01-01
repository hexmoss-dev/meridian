//! The runtime behind a running component, which turns its loop and describes, lays out and draws its surfaces as it changes.

use std::{rc::Rc, time::Instant};

use meridian_style::Style;
use wayland_client::protocol::wl_surface::WlSurface;

use super::{
    Carrying, Component, Context, Heard, Runtime, Shell, Shown, State,
    describe::{describe, leave},
};
use crate::{
    access,
    access::{Asked, Request},
    focus::Clip,
    haptics::Haptic,
    input::Lift,
    sender::Command,
    subscription::{Subscribed, Subscription},
    surface::Showing,
    view::Key,
};

struct RenderPhase1<M> {
    style: Style,
    more: bool,
    wakes: Vec<Instant>,
    told: Vec<M>,
    pending_subscriptions: Option<(Subscribed, Vec<Subscription<M>>)>,
}

struct RenderPhase2 {
    again: bool,
    hid: bool,
    telling: bool,
    needs_flush: bool,
    wake_at: Option<Instant>,
    activate_surface: Option<WlSurface>,
    showing: bool,
}

#[derive(Default)]
pub(super) struct WakeSlot {
    armed: Option<(Instant, meridian_loop::Source)>,
}

impl WakeSlot {
    pub(super) fn arm(
        &mut self,
        deadline: Instant,
        now: Instant,
        on_fire: impl FnOnce() + 'static,
    ) -> bool {
        if self
            .armed
            .as_ref()
            .is_some_and(|(at, _)| *at <= deadline && (*at > now || deadline <= now))
        {
            return false;
        }
        let wait = deadline.saturating_duration_since(now);
        let source = meridian_loop::after(wait, on_fire);
        self.armed = Some((deadline, source));
        true
    }

    pub(super) fn clear(&mut self) {
        self.armed = None;
    }
}

pub(super) fn schedule<C: Component + 'static>(running: &Rc<Runtime<C>>) {
    if running.scheduled.replace(true) {
        return;
    }
    let weak = Rc::downgrade(running);
    meridian_loop::idle(move || {
        if let Some(running) = weak.upgrade() {
            running.scheduled.set(false);
            running.render();
        }
    });
}

fn motion_pace(rendering: &meridian_style::Rendering) -> crate::draw::Pace {
    crate::draw::Pace::from_rendering(rendering)
}

fn apply_window_resize<C: Component>(
    state: &mut State<C>,
    target: Option<Key>,
    width: u32,
    height: u32,
) -> bool {
    let shown = state
        .shown
        .iter_mut()
        .filter(|shown| shown.leaving.is_none())
        .find(|shown| {
            matches!(shown.surface, Shell::Window { .. })
                && target.is_none_or(|key| shown.key == key)
        });
    if let Some(shown) = shown {
        shown.request_window_resize(width, height)
    } else {
        if let Some(key) = target {
            tracing::debug!("no window keyed {key:?} to resize");
        } else {
            tracing::debug!("a component has no window to resize");
        }
        false
    }
}

impl<C: Component + 'static> Runtime<C> {
    fn follow_choices(&self, state: &mut State<C>, refresh_session: bool) {
        if refresh_session {
            self.session_choices.set(self.session.choices());
        }
        let choices = state.component.choices(self.session_choices.get());
        let style_changed = if choices == self.applied_choices.get() {
            false
        } else {
            self.applied_choices.set(choices);
            let style = Style::new(choices);
            let changed = self.style.replace(style) != style;
            if changed {
                state.described = false;
            }
            changed
        };
        if style_changed || refresh_session {
            let rendering = self.session.rendering();
            self.motion_pace.set(motion_pace(&rendering));
            let style = self.style.get();
            self.display.follow_rendering(
                &rendering,
                crate::view::widget::material::surface_glass(&style, meridian_style::Tier::Card)
                    .fill,
                &choices,
            );
        }
    }

    fn restyle(&self, state: &mut State<C>) {
        self.follow_choices(state, true);
        let clock_24h = self.session.clock_24h();
        if self.clock_24h.replace(clock_24h) != clock_24h {
            state.described = false;
        }
        let (interface, scale) = self.session.text();
        let monospace = self.session.monospace_font();
        if state
            .typesetter
            .follow_session_fonts(&interface, &monospace, scale)
        {
            for shown in &mut state.shown {
                shown.root.retypeset();
            }
            state.described = false;
        }
    }

    fn render(self: &Rc<Self>) {
        struct Rendering(Rc<std::cell::Cell<bool>>);
        impl Drop for Rendering {
            fn drop(&mut self) {
                self.0.set(false);
            }
        }
        self.rendering.set(true);
        let _rendering = Rendering(Rc::clone(&self.rendering));
        let now = Instant::now();
        let phase1 = self.update_and_describe(now);
        if let Some((mut subscribed, listed)) = phase1.pending_subscriptions {
            subscribed.follow(listed, &self.sender);
            self.state.borrow_mut().subscribed = subscribed;
        }
        let phase2 = self.draw_and_collect(&phase1.style, now, phase1.wakes, phase1.told);
        self.sync_wake(phase2.wake_at);
        if phase2.needs_flush {
            self.display.flush();
        }
        self.display.redraw_due();
        self.finish_drawn(phase2.activate_surface, phase2.showing);
        if phase2.again || phase1.more || phase2.hid || phase2.telling {
            schedule(self);
        }
    }

    fn update_and_describe(&self, now: Instant) -> RenderPhase1<C::Message> {
        let state = &mut *self.state.borrow_mut();
        let (messages, mut wakes, more) = self.take_input_turn(state, now);
        let mut changed = state.component.poll_internal();
        for message in messages {
            changed |= state.component.update_changed(message);
        }
        changed |= state.component.poll_internal();
        if changed {
            state.described = false;
        }
        if self.restyled.take() {
            self.restyle(state);
        } else if !state.described {
            self.follow_choices(state, false);
        }
        let style = self.style.get();
        let unfocused = super::unfocused_app_style(self.applied_choices.get());
        for shown in &mut state.shown {
            let base = shown.effective_base_style(&style, unfocused.as_deref());
            let (redescribe, glass_wake) = super::glass::poll_shown_glass(shown, &base, now);
            if redescribe {
                state.described = false;
            }
            wakes.extend(glass_wake);
        }
        let mut told = Vec::new();
        let mut pending_listed = if state.described {
            None
        } else {
            let (listed, made) = self.describe_and_bind(state, &style, &mut told);
            let listed = if made {
                self.settle_initial_configure(state, &style, &mut told, listed)
            } else {
                listed
            };
            Some(listed)
        };
        self.apply_resize_commands(state);
        if let Some(listed) = self.settle_resized_surfaces(state, &style, &mut told) {
            pending_listed = Some(listed);
        }
        let pending_subscriptions = pending_listed.map(|listed| {
            let subscribed = std::mem::replace(&mut state.subscribed, Subscribed::new());
            (subscribed, listed)
        });
        RenderPhase1 {
            style,
            more,
            wakes,
            told,
            pending_subscriptions,
        }
    }

    fn draw_and_collect(
        &self,
        style: &Style,
        now: Instant,
        wakes: Vec<Instant>,
        mut told: Vec<C::Message>,
    ) -> RenderPhase2 {
        let state = &mut *self.state.borrow_mut();
        let mut needs_flush = self.command(state);
        let motion_pace = self.motion_pace.get();
        for carrying in state
            .carrying
            .iter_mut()
            .filter(|carrying| carrying.lifted.answered())
        {
            carrying.drawn.set_pace(motion_pace);
            carrying.follow(&mut state.typesetter);
            carrying.draw(&self.display, &mut state.typesetter, style);
        }
        let (again, draw_flush) = self.draw_due(state, style, now, &mut told);
        needs_flush |= draw_flush;
        // After drawing, which marks what the pointer is on, and with the
        // views as the component last described them.
        let expiry = expire(state, now, &mut told);
        let probe_wake = super::glass::next_probe_wake(&state.shown);
        let wake_at = wakes.into_iter().chain(expiry).chain(probe_wake).min();
        let hid = leave(&mut state.shown, &mut told);
        let (activate_surface, showing) = drawn_snapshot(&state.shown);
        let telling = !told.is_empty();
        state.told.append(&mut told);
        RenderPhase2 {
            again,
            hid,
            telling,
            needs_flush,
            wake_at,
            activate_surface,
            showing,
        }
    }

    fn take_input_turn(
        &self,
        state: &mut State<C>,
        now: Instant,
    ) -> (Vec<C::Message>, Vec<Instant>, bool) {
        let mut messages = std::mem::take(&mut state.told);
        let mut wakes = Vec::new();
        let mut clips = Vec::new();
        let mut lifts = Vec::new();
        let mut taking = None;
        let mut more = false;
        let mut felt = Vec::new();
        if self.restyled.get() {
            self.motion_pace.set(motion_pace(&self.session.rendering()));
        }
        let motion_pace = self.motion_pace.get();
        for shown in &mut state.shown {
            shown.drawn.set_pace(motion_pace);
            let mut heard = Heard {
                now,
                typesetter: &mut state.typesetter,
                told: &mut messages,
                wakes: &mut wakes,
                clips: &mut clips,
                lifts: &mut lifts,
                taking: &mut taking,
                more: &mut more,
                felt: &mut felt,
            };
            let settled = shown.drawn.take(
                shown.surface.showing(),
                (&mut shown.root, &mut shown.gone),
                None,
                false,
                &mut heard,
            );
            shown.root.tell_scroll_past_top(&mut messages);
            shown.left |= shown
                .leaving
                .is_some_and(|cookie| settled.contains(&cookie));
            shown.ask_window(&self.display);
            let win = shown.window_told();
            if win.active_changed && self.style.get().glass_apps_active_only {
                state.described = false;
            }
            messages.extend(win.told);
            if win.state_changed {
                shown.settle_resize_due(&mut state.typesetter, &mut messages);
            }
            if shown.leaving.is_none() && !shown.hidden {
                messages.extend(shown.measured_told().into_iter().flatten());
            }
        }
        leave(&mut state.shown, &mut messages);
        if let Some(taken) = taking {
            self.display.take_carried(taken);
        }
        self.carry(state, lifts, more, &mut messages);
        self.ask_display(clips, felt);
        // Taken after what the fingers did, which comes first.
        messages.append(&mut self.inbox.borrow_mut());
        (messages, wakes, more)
    }

    fn apply_initial_messages(&self, state: &mut State<C>, initial: &mut Vec<C::Message>) -> bool {
        let mut changed = state.component.poll_internal();
        for message in initial.drain(..) {
            changed |= state.component.update_changed(message);
        }
        let inbox = std::mem::take(&mut *self.inbox.borrow_mut());
        for message in inbox {
            changed |= state.component.update_changed(message);
        }
        changed |= state.component.poll_internal();
        changed
    }

    fn collect_initial_surface_state(
        &self,
        state: &mut State<C>,
        initial: &mut Vec<C::Message>,
    ) -> bool {
        for shown in &mut state.shown {
            if !shown.drawn_once && !shown.surface.closed() {
                let win = shown.window_told();
                if win.active_changed && self.style.get().glass_apps_active_only {
                    state.described = false;
                }
                initial.extend(win.told);
                initial.extend(shown.output_told(&self.display));
            }
        }
        self.apply_initial_messages(state, initial) || !state.described
    }

    fn settle_initial_configure(
        &self,
        state: &mut State<C>,
        style: &Style,
        told: &mut Vec<C::Message>,
        mut listed: Vec<Subscription<C::Message>>,
    ) -> Vec<Subscription<C::Message>> {
        // Settle post-roundtrip configure state, capabilities, output/scale, and
        // initial layout feedback before frame one commits so window controls and
        // toolbar pills start in their final layout without a frame-two jump.
        for _ in 0..4 {
            let mut initial = Vec::new();
            if self.collect_initial_surface_state(state, &mut initial) {
                self.apply_resize_commands(state);
                (listed, _) = self.describe_and_bind(state, style, told);
                continue;
            }
            for shown in &mut state.shown {
                if !shown.drawn_once && !shown.surface.closed() {
                    shown.pre_layout(&mut state.typesetter, &mut initial);
                }
            }
            let messages_changed = self.apply_initial_messages(state, &mut initial);
            let resized = self.apply_resize_commands(state);
            if !messages_changed && !resized {
                break;
            }
            if messages_changed {
                (listed, _) = self.describe_and_bind(state, style, told);
            }
        }
        listed
    }

    fn settle_resized_surfaces(
        &self,
        state: &mut State<C>,
        style: &Style,
        told: &mut Vec<C::Message>,
    ) -> Option<Vec<Subscription<C::Message>>> {
        // Settle size, breakpoint, and toolbar overflow feedback for resized
        // surfaces that commit this turn so frame one matches the resized
        // geometry instead of committing stale chrome.
        let mut listed = None;
        for _ in 0..4 {
            let mut resize_told = Vec::new();
            let mut settled_any = false;
            for shown in &mut state.shown {
                settled_any |= shown.settle_resize_due(&mut state.typesetter, &mut resize_told);
            }
            if !settled_any {
                break;
            }
            let messages_changed = self.apply_initial_messages(state, &mut resize_told);
            let resized = self.apply_resize_commands(state);
            if !messages_changed && !resized {
                break;
            }
            if messages_changed {
                let (next_listed, made) = self.describe_and_bind(state, style, told);
                listed = Some(if made {
                    self.settle_initial_configure(state, style, told, next_listed)
                } else {
                    next_listed
                });
            }
        }
        listed
    }

    fn style_described_surfaces(
        shown: &[super::Shown<C::Message>],
        style: &Style,
        unfocused: Option<&Style>,
        surfaces: &mut [super::Surface<C::Message>],
    ) {
        for surface in surfaces {
            let existing = shown
                .iter()
                .find(|entry| entry.key == surface.key && entry.leaving.is_none());
            let base = if let Some(overridden) = surface.style_override.as_deref() {
                *overridden
            } else if matches!(surface.role, super::Role::Window(_))
                && existing.and_then(super::Shown::window_active) == Some(false)
            {
                *unfocused.unwrap_or(style)
            } else {
                *style
            };
            let dynamic = match surface.role {
                super::Role::Layer(_) | super::Role::Lock(..) => base.glass,
                super::Role::Window(_) => base.app_glass(),
                super::Role::Copy(..) => false,
            };
            if dynamic {
                let effective =
                    existing.map_or(base, |entry| entry.glass_polarity.style_for(&base));
                surface.in_style_defer_popovers(&effective);
            } else {
                surface.in_style(&base);
            }
        }
    }

    fn bind_shown_handles(&self, shown: &super::Shown<C::Message>) {
        if !shown.root.holds.handles {
            return;
        }
        let pushed = Rc::clone(&shown.access_pushed);
        let active = shown.access.as_ref().map(access::Window::active);
        let rendering = Rc::clone(&self.rendering);
        let sender = self.sender.clone();
        let on_access: Rc<dyn Fn()> = Rc::new(move || {
            if !active
                .as_ref()
                .is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Acquire))
            {
                return;
            }
            pushed.set(true);
            if !rendering.get() {
                sender.wake();
            }
        });
        let handle_pushed = Rc::clone(&shown.handle_pushed);
        let rendering = Rc::clone(&self.rendering);
        let sender = self.sender.clone();
        let on_widget: Rc<dyn Fn()> = Rc::new(move || {
            handle_pushed.set(true);
            if !rendering.get() {
                sender.wake();
            }
        });
        access::bind_handles(&shown.root, &on_access, &on_widget);
    }

    fn describe_and_bind(
        &self,
        state: &mut State<C>,
        style: &Style,
        told: &mut Vec<C::Message>,
    ) -> (Vec<Subscription<C::Message>>, bool) {
        state.described = true;
        crate::density::describing(style);
        let unfocused = super::unfocused_app_style(self.applied_choices.get());
        let cx = Context::of(style)
            .with_unfocused_style(unfocused.clone())
            .with_clock_24h(self.clock_24h.get());
        let mut surfaces = state.component.view(&cx);
        Self::style_described_surfaces(&state.shown, style, unfocused.as_deref(), &mut surfaces);
        let made = describe(
            &self.display,
            &self.asked,
            &mut state.shown,
            surfaces,
            style,
            &mut state.typesetter,
            told,
        );
        for shown in &state.shown {
            self.bind_shown_handles(shown);
        }
        (state.component.subscriptions(&cx), made)
    }

    fn apply_resize_commands(&self, state: &mut State<C>) -> bool {
        let mut resizes = Vec::new();
        self.sender
            .asks()
            .commands
            .borrow_mut()
            .retain(|command| match command {
                Command::Resize(width, height) => {
                    resizes.push((None, *width, *height));
                    false
                }
                Command::ResizeWindow(key, width, height) => {
                    resizes.push((Some(*key), *width, *height));
                    false
                }
                _ => true,
            });
        let mut applied = false;
        for (target, width, height) in resizes {
            applied |= apply_window_resize(state, target, width, height);
        }
        applied
    }

    fn command(&self, state: &mut State<C>) -> bool {
        let mut needs_flush = false;
        let commands = std::mem::take(&mut *self.sender.asks().commands.borrow_mut());
        for command in commands {
            if let Command::Resize(width, height) = command {
                needs_flush |= apply_window_resize(state, None, width, height);
                continue;
            }
            if let Command::ResizeWindow(key, width, height) = command {
                needs_flush |= apply_window_resize(state, Some(key), width, height);
                continue;
            }
            let mut shown = state
                .shown
                .iter_mut()
                .filter(|shown| shown.leaving.is_none());
            match command {
                Command::Focus(key, typing) => {
                    if !shown.any(|shown| shown.root.ask_focus_keyed(key, typing)) {
                        tracing::debug!("no view keyed {key:?} to focus");
                    }
                }
                Command::Reveal(key, centered) => {
                    if !shown.any(|shown| shown.root.reveal_keyed(key, centered)) {
                        tracing::debug!("no view keyed {key:?} to bring into sight");
                    }
                }
                Command::Open(uri) => {
                    let not_opened = self.sender.asks().not_opened.borrow().clone();
                    Command::open(&self.display, &uri, not_opened);
                }
                Command::OpenIn(app_id, uri) => {
                    let not_opened = self.sender.asks().not_opened.borrow().clone();
                    Command::open_in(&self.display, &app_id, &uri, not_opened);
                }
                Command::CarryWindow(key) => {
                    let window = shown.find_map(|shown| match &shown.surface {
                        Shell::Window { surface, .. } if shown.key == key => Some(surface),
                        _ => None,
                    });
                    let carrying = state.carrying.last_mut().filter(|carrying| {
                        carrying.lifted.carries_windows() && !carrying.lifted.ended()
                    });
                    if let (Some(window), Some(carrying)) = (window, carrying) {
                        let (x, y) = carrying.lifting.from;
                        carrying
                            .lifted
                            .carry(window.toplevel(), (x.round() as i32, y.round() as i32));
                        carrying.carried_window = Some(key);
                        needs_flush = true;
                    }
                }
                Command::Fullscreen(fullscreen) => {
                    let window = shown.find_map(|shown| match &shown.surface {
                        Shell::Window { surface, .. } => Some(surface),
                        _ => None,
                    });
                    if let Some(window) = window {
                        window.set_fullscreen(fullscreen);
                        needs_flush = true;
                    } else {
                        tracing::warn!("a component has no window to make fullscreen");
                    }
                }
                Command::Resize(..) | Command::ResizeWindow(..) => {}
                Command::Bell => {
                    let surface = shown.find_map(|shown| match &shown.surface {
                        Shell::Window { surface, .. } => Some(surface.wl_surface()),
                        _ => None,
                    });
                    self.display.ring_bell(surface);
                }
                Command::Activate(token) => {
                    if let Some(surface) = shown.find_map(|shown| match &shown.surface {
                        Shell::Window { surface, .. } => Some(surface.wl_surface()),
                        _ => None,
                    }) {
                        self.display
                            .activate((!token.is_empty()).then_some(token), surface);
                    }
                }
                Command::ActivateWindow(key, token) => {
                    if let Some(surface) = shown.find_map(|shown| match &shown.surface {
                        Shell::Window { surface, .. } if shown.key == key => {
                            Some(surface.wl_surface())
                        }
                        _ => None,
                    }) {
                        self.display
                            .activate((!token.is_empty()).then_some(token), surface);
                    }
                }
                Command::CopyText(text) => self.display.copy(text),
                Command::CopyImage(image) => self.display.copy_image(image.mime, image.bytes),
                Command::ReadClipboardText(done) => self.display.read_clipboard_text(done),
                Command::ReadClipboardImage(done) => self.display.read_clipboard_image(done),
                Command::ReadClipboardFiles(done) => self.display.read_clipboard_files(done),
            }
        }
        needs_flush
    }

    fn tell_shown_after_draw(
        &self,
        shown: &mut super::Shown<C::Message>,
        typesetter: &mut meridian_text::Typesetter,
        draws: bool,
        told: &mut Vec<C::Message>,
    ) -> (bool, bool) {
        if shown.leaving.is_some() || shown.hidden {
            return (false, false);
        }
        let mut again = false;
        let mut needs_flush = false;
        if draws {
            again |= shown.drawn.tell_focus(&mut shown.root, told);
            shown.root.tell_laid_out(told);
            shown.drawn.tell_settled(&mut shown.root, told);
            again |= shown.drawn.sync_popup_hover_tree(&mut shown.root, told);
        }
        told.extend(shown.output_told(&self.display));
        told.extend(shown.covered_told());
        if draws {
            shown.handle_pushed.set(false);
            if shown.access_pushed.replace(false) {
                shown.access_stale = true;
            }
            shown.tell_access();
            return (again, false);
        }
        if shown.handle_pushed.replace(false) {
            shown
                .surface
                .showing()
                .want_cursor(shown.drawn.fingers.cursor(&shown.root));
            needs_flush |=
                shown
                    .drawn
                    .text_input
                    .tell(&mut shown.root, &shown.drawn.focus, typesetter);
        }
        if shown.access_pushed.replace(false) {
            shown.access_stale = true;
            shown.tell_access();
        }
        (again, needs_flush)
    }

    /// Draws each surface the compositor showed what it last committed, the
    /// rest once it has, telling the component in `told` what came of it:
    /// whether input is to be taken again, the focus moved since it was
    /// marked or keys held for drawing.
    fn draw_due(
        &self,
        state: &mut State<C>,
        style: &Style,
        now: Instant,
        told: &mut Vec<C::Message>,
    ) -> (bool, bool) {
        let mut again = false;
        let mut needs_flush = false;
        let unfocused = super::unfocused_app_style(self.applied_choices.get());
        for shown in &mut state.shown {
            let held = shown.drawn.keys_held();
            let draws = shown.take_due();
            let base_for_shown = shown.effective_base_style(style, unfocused.as_deref());
            if draws {
                let shown_style =
                    if super::glass::surface_uses_dynamic_glass(&shown.surface, &base_for_shown) {
                        shown.glass_polarity.style_for(&base_for_shown)
                    } else {
                        base_for_shown
                    };
                shown.draw(
                    &self.display,
                    &mut state.typesetter,
                    &base_for_shown,
                    &shown_style,
                    now,
                );
                again |= held && !shown.drawn.keys_held();
                if !shown.drawn_once && shown.drawn.root.is_some() {
                    shown.drawn_once = true;
                    told.extend(shown.told_shown.take());
                }
            }
            told.extend(shown.copied(&self.display));
            let (surface_again, surface_flush) =
                self.tell_shown_after_draw(shown, &mut state.typesetter, draws, told);
            super::glass::sync_shown_glass_gauge(shown, &base_for_shown);
            if shown.leaving.is_none() && !shown.hidden {
                told.extend(shown.measured_told().into_iter().flatten());
            }
            again |= surface_again;
            needs_flush |= surface_flush;
        }
        (again, needs_flush)
    }

    fn finish_drawn(&self, activate_surface: Option<WlSurface>, showing: bool) {
        self.display.show_cursors();
        if let Some(surface) = activate_surface
            && let Some(present) = self.presenting.take()
        {
            self.display.activate(present.token, &surface);
        }
        if self.showing.replace(showing) != showing {
            let callback = self.on_showing.borrow_mut().take();
            if let Some(changed) = callback {
                changed(showing);
                let mut slot = self.on_showing.borrow_mut();
                if slot.is_none() {
                    *slot = Some(changed);
                }
            }
        }
    }

    fn carry(
        &self,
        state: &mut State<C>,
        lifts: Vec<(Lift<C::Message>, WlSurface)>,
        more: bool,
        messages: &mut Vec<C::Message>,
    ) {
        let reduced_motion = self.motion_pace.get().snaps_spatial();
        for (lift, origin) in lifts {
            match Carrying::lift(
                &self.display,
                lift,
                &origin,
                &mut state.typesetter,
                reduced_motion,
            ) {
                Ok(carrying) => state.carrying.push(carrying),
                Err(ended) => messages.extend(ended),
            }
        }
        // Turned down after it was taken up, as it may be let go of in the
        // same breath; and ended only once the input heard before the end
        // is taken, which may be the press let go of as it was turned down.
        let (ended, carrying) = std::mem::take(&mut state.carrying)
            .into_iter()
            .partition::<Vec<_>, _>(|carrying| {
                carrying.turned_down.get()
                    || carrying.lifted.escaped()
                    || (!more && carrying.lifted.ended())
            });
        state.carrying = carrying;
        for carrying in ended {
            if carrying.turned_down.get() || carrying.lifted.escaped() {
                messages.extend(carrying.refused);
                self.display.cancel(carrying.lifted);
            } else {
                // Where no window went along, one is made once it is let
                // go of where nothing takes it.
                if !carrying.lifted.carries_windows() && carrying.lifted.went_nowhere() {
                    messages.extend(carrying.detach);
                }
                messages.extend(carrying.ended);
            }
        }
        for carrying in &mut state.carrying {
            let shown = |key: Key| {
                state
                    .shown
                    .iter()
                    .any(|shown| shown.key == key && shown.leaving.is_none())
            };
            if carrying.carried_window.is_some_and(|key| !shown(key)) {
                carrying.carried_window = None;
                carrying.detached = false;
            }
            let lifted = &carrying.lifted;
            if !carrying.detached
                && lifted.carries_windows()
                && lifted.answered()
                && !lifted.over_own()
                && !lifted.ended()
                && let Some(detach) = carrying.detach.clone()
            {
                carrying.detached = true;
                messages.push(detach);
            }
        }
    }

    pub(super) fn accessed(self: &Rc<Self>, key: Key, request: Request) {
        if let Request::Act(request) = request {
            let mut state = self.state.borrow_mut();
            let Some(shown) = state
                .shown
                .iter_mut()
                .find(|shown| shown.key == key && shown.leaving.is_none())
            else {
                return;
            };
            match access::act(&mut shown.root, &request) {
                Some(Asked::Told(messages)) => self.inbox.borrow_mut().extend(messages),
                Some(Asked::Ran) => {}
                Some(Asked::PickedRan(anchor)) => {
                    let inbox = &mut *self.inbox.borrow_mut();
                    shown.drawn.close(&mut shown.root, anchor, inbox);
                }
                Some(Asked::Focus(id)) => shown.drawn.focus.focus_on(id),
                Some(Asked::Open(id, told)) => {
                    self.inbox.borrow_mut().extend(told);
                    shown.drawn.with_active_style(|| {
                        shown.root.open_popover(id, false);
                    });
                }
                Some(Asked::Switch(id, page)) => {
                    shown.root.switch_stack(id, page);
                }
                Some(Asked::ToggleReveal(id)) => {
                    shown.root.toggle_reveal(id);
                }
                Some(Asked::ToggleExpand(id)) => {
                    shown.root.toggle_expand(id);
                }
                Some(Asked::Picked(message, anchor)) => {
                    let inbox = &mut *self.inbox.borrow_mut();
                    inbox.push(message);
                    shown.drawn.close(&mut shown.root, anchor, inbox);
                }
                None => return,
            }
        }
        // A tree asked for goes to the adapter as the surfaces are drawn.
        if let Some(shown) = self
            .state
            .borrow_mut()
            .shown
            .iter_mut()
            .find(|shown| shown.key == key)
        {
            shown.access_stale = true;
        }
        schedule(self);
    }

    fn ask_display(&self, clips: Vec<Clip>, felt: Vec<Haptic>) {
        for clip in clips {
            match clip {
                Clip::Paste(_) => self.display.paste(),
                Clip::PastePrimary(_) => self.display.paste_primary(),
                Clip::Copy(text) => self.display.copy(text),
                Clip::Primary(text) => self.display.copy_primary(text),
            }
        }
        for feel in felt {
            self.display.feel(feel);
        }
    }

    fn sync_wake(self: &Rc<Self>, next: Option<Instant>) {
        let mut slot = self.next_wake.borrow_mut();
        let Some(then) = next else {
            slot.clear();
            return;
        };
        let weak = Rc::downgrade(self);
        slot.arm(then, Instant::now(), move || {
            if let Some(running) = weak.upgrade() {
                running.next_wake.borrow_mut().clear();
                schedule(&running);
            }
        });
    }
}

fn drawn_snapshot<M>(shown: &[Shown<M>]) -> (Option<WlSurface>, bool) {
    let activate = shown
        .iter()
        .find(|shown| {
            shown.leaving.is_none()
                && !shown.hidden
                && matches!(shown.surface, Shell::Window { .. })
        })
        .map(|window| window.surface.showing().wl_surface().clone());
    let showing = shown
        .iter()
        .any(|shown| shown.leaving.is_none() && !shown.hidden);
    (activate, showing)
}

fn expire<C: Component>(
    state: &mut State<C>,
    now: Instant,
    told: &mut Vec<C::Message>,
) -> Option<Instant> {
    let blinks_until = (state.shown.iter())
        .filter_map(|shown| shown.drawn.blinks_until())
        .min();
    (state.shown.iter_mut())
        .filter_map(|shown| shown.root.expire(now, told))
        .chain(blinks_until)
        .min()
}

#[cfg(test)]
mod tests;
