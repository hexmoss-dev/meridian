use std::time::{Duration, Instant};

use meridian_canvas::NodeId;

use super::popup::popover;
use crate::{
    app::{Drawn, Heard, KeysHeld},
    focus::{self, Clip},
    input,
    seat::Input,
    surface::Showing,
    tree::Node,
    view::{Finger, Keysym},
};

/// Delay before hovering a submenu trigger row opens its cascading popup.
const SUBMENU_OPEN_DELAY: Duration = Duration::from_millis(120);
/// Grace window keeping a submenu open while the pointer moves diagonally
/// toward it across adjacent parent rows.
const SUBMENU_CLOSE_DELAY: Duration = Duration::from_millis(260);
/// Vertical forgiveness margin around a child submenu's facing edge for the
/// safe-triangle hover corridor.
const SAFE_TRIANGLE_PAD: f32 = 8.0;

impl Drawn {
    pub(super) fn open_pressed<M: Clone + 'static>(&mut self, root: &mut Node<M>) -> bool {
        let mut any = false;
        let opened_fingers = std::mem::take(&mut self.fingers.pressed.opened);
        let opened_focus = std::mem::take(&mut self.focus.pressed.opened);
        let context_menus: Vec<_> = std::mem::take(&mut self.fingers.pressed.context_menus)
            .into_iter()
            .chain(std::mem::take(&mut self.focus.pressed.context_menus))
            .collect();
        let style = self.style;
        let touch_inline = self.fingers.touch_active();
        self.with_active_style(|| {
            for id in opened_fingers {
                any |= if touch_inline {
                    root.open_popover_for_touch(id)
                } else {
                    root.open_popover(id, false)
                };
            }
            for id in opened_focus {
                any |= root.open_popover(id, true);
            }
            for menu in context_menus {
                any |= if menu.builtin_text {
                    root.open_text_context_menu(menu, &self.text_actions, style.as_ref())
                } else {
                    root.open_context_menu(menu)
                };
            }
        });
        for (id, page) in std::mem::take(&mut self.fingers.pressed.switches)
            .into_iter()
            .chain(std::mem::take(&mut self.focus.pressed.switches))
        {
            any |= root.switch_stack(id, page);
        }
        for id in std::mem::take(&mut self.fingers.pressed.toggles_reveal)
            .into_iter()
            .chain(std::mem::take(&mut self.focus.pressed.toggles_reveal))
        {
            any |= root.toggle_reveal(id);
        }
        for id in std::mem::take(&mut self.fingers.pressed.toggles_expand)
            .into_iter()
            .chain(std::mem::take(&mut self.focus.pressed.toggles_expand))
        {
            any |= root.toggle_expand(id);
        }
        any
    }

    fn record_clip<M>(&mut self, clip: Option<Clip>, heard: &mut Heard<'_, M>) {
        if let Some(Clip::Paste(id)) = clip {
            self.pasting = Some(id);
        }
        heard.clips.extend(clip);
        heard
            .clips
            .extend(self.focus.take_primary().map(Clip::Primary));
    }

    fn route_touch_text<M: Clone>(
        &mut self,
        (input, at): (&Input, Instant),
        root: &mut Node<M>,
        heard: &mut Heard<'_, M>,
    ) -> focus::TouchConsume {
        let style = self.style.as_ref();
        match *input {
            Input::Down {
                by: finger @ Finger::Touch(_),
                x,
                y,
                ..
            } => {
                let consumed =
                    self.focus
                        .touch_down(root, finger, (x, y), at, heard.typesetter, style);
                heard.felt.extend(self.focus.take_touch_felt());
                heard
                    .clips
                    .extend(self.focus.take_primary().map(Clip::Primary));
                consumed
            }
            Input::Moved {
                by: finger @ Finger::Touch(_),
                x,
                y,
            } => {
                let consumed = self
                    .focus
                    .touch_moved(root, finger, (x, y), heard.typesetter);
                heard
                    .clips
                    .extend(self.focus.take_primary().map(Clip::Primary));
                consumed
            }
            Input::Up {
                by: finger @ Finger::Touch(_),
            } => {
                let (consumed, clip) =
                    self.focus
                        .touch_up(root, finger, at, heard.typesetter, style, heard.told);
                self.record_clip(clip, heard);
                consumed
            }
            Input::Cancelled => {
                self.focus.touch_cancelled();
                focus::TouchConsume::PassThrough
            }
            Input::Scroll { .. } => {
                self.focus.on_scroll();
                focus::TouchConsume::PassThrough
            }
            _ => focus::TouchConsume::PassThrough,
        }
    }

    pub(super) fn route<M: Clone>(
        &mut self,
        (input, at): (&Input, Instant),
        root: &mut Node<M>,
        heard: &mut Heard<'_, M>,
    ) {
        let typesetter = &mut *heard.typesetter;
        match input {
            Input::Focused(on) => {
                self.focus.keyboard(*on);
                if !*on {
                    self.dismiss_ungrabbed(root, heard.told);
                }
            }
            Input::Key(keystroke) => {
                let clip = self.focus.key(root, keystroke, typesetter, heard.told);
                if let Some(Clip::Paste(id)) = clip {
                    self.pasting = Some(id);
                }
                heard.clips.extend(clip);
                heard
                    .clips
                    .extend(self.focus.take_primary().map(Clip::Primary));
            }
            Input::Pasted(pasted) => {
                if let Some(id) = self.pasting.take() {
                    self.focus.paste(root, id, pasted, heard.told);
                }
            }
            Input::Typing(object) => {
                self.text_input.entered(root, object.clone(), typesetter);
            }
            Input::Composed { composed, current } => {
                if !self
                    .text_input
                    .deliver_custom(root, &self.focus, composed.clone(), *current)
                {
                    self.text_input.composed(*current);
                    self.focus.compose(root, composed.clone(), heard.told);
                }
            }
            &Input::Down { by, x, y, keys } => {
                self.pasting = None;
                if self.focus.pressed(
                    root,
                    (x, y),
                    by == Finger::Pointer,
                    keys.shift,
                    at,
                    typesetter,
                ) {
                    self.text_input.pressed();
                }
                heard
                    .clips
                    .extend(self.focus.take_primary().map(Clip::Primary));
            }
            &Input::Moved {
                by: Finger::Pointer,
                x,
                y,
            } => {
                self.focus.pointed(root, (x, y), typesetter);
                heard
                    .clips
                    .extend(self.focus.take_primary().map(Clip::Primary));
            }
            Input::Up { by } => {
                self.closed_by_press = false;
                if *by == Finger::Pointer {
                    self.focus.let_go();
                }
            }
            Input::Cancelled => {
                self.closed_by_press = false;
            }
            Input::Left => self.focus.let_go(),
            Input::DragData(carry) => {
                *heard.taking = Some(self.fingers.carried(root, carry, heard.now, heard.told));
            }
            _ => {}
        }
    }

    fn open_secondary<M: Clone>(&mut self, root: &Node<M>, (x, y): (f32, f32), told: &mut Vec<M>) {
        self.focus.dismiss_touch();
        match input::secondary(root, x, y) {
            Some(input::Secondary::Tell(message)) => told.push(message),
            Some(input::Secondary::Menu(id, local)) => {
                self.fingers
                    .pressed
                    .context_menus
                    .push(input::ContextMenuOpen {
                        id,
                        local,
                        keyed: false,
                        touch: None,
                        builtin_text: false,
                    });
            }
            Some(input::Secondary::TextMenu(id, local)) => {
                self.focus.focus_silent(id);
                self.fingers
                    .pressed
                    .context_menus
                    .push(input::ContextMenuOpen {
                        id,
                        local,
                        keyed: false,
                        touch: None,
                        builtin_text: true,
                    });
            }
            None => {}
        }
    }

    pub(super) fn route_pointer_buttons<M: Clone>(
        &mut self,
        input: &Input,
        root: &mut Node<M>,
        heard: &mut Heard<'_, M>,
    ) {
        if self.fingers.direct_consumed {
            return;
        }
        match *input {
            Input::Secondary { x, y } => {
                self.open_secondary(root, (x, y), heard.told);
                self.fingers.secondary_on_window(root, (x, y));
            }
            // The secondary button closing a menu opens the one under
            // it, as it would have with none open.
            Input::SecondaryUp { x, y } => {
                if std::mem::take(&mut self.closed_by_press) {
                    self.open_secondary(root, (x, y), heard.told);
                }
            }
            Input::Middle { x, y } => {
                if let Some(message) = input::middle(root, (x, y)) {
                    heard.told.push(message);
                } else if let Some(id) = self.focus.middle_pressed(root, (x, y), heard.typesetter) {
                    self.text_input.pressed();
                    self.pasting = Some(id);
                    heard.clips.push(Clip::PastePrimary(id));
                }
            }
            _ => {}
        }
    }

    pub(in crate::app) fn take<M: Clone + 'static>(
        &mut self,
        surface: &dyn Showing,
        (root, gone): (&mut Node<M>, &mut Vec<Node<M>>),
        escaped: Option<&M>,
        is_submenu: bool,
        heard: &mut Heard<'_, M>,
    ) -> Vec<u32> {
        let settled = surface.take_settled();
        for &cookie in &settled {
            root.settle(cookie, gone, heard.told);
        }
        self.closing_popups.retain(|closing| {
            !closing.surface.closed() && !closing.surface.take_settled().contains(&closing.cookie)
        });
        self.picked = false;
        self.escaped = false;
        // Told before the input that follows, which may open another.
        let mut owned = Vec::new();
        for popup in &mut self.popups {
            if popup.surface.closed() && !popup.dismissed {
                popup.dismissed = true;
                match popover(root, popup.anchor) {
                    Some(popover) if popover.options.owned => owned.push(popup.anchor),
                    Some(popover) => heard.told.extend(popover.options.dismissed.clone()),
                    None => {}
                }
            }
        }
        for anchor in owned {
            self.close(root, anchor, heard.told);
        }
        let mut inputs = self.keys_to_menu(surface.take_input()).into_iter();
        let drawn_for_keys = std::mem::take(&mut self.keys) == KeysHeld::Drawn;
        self.fingers
            .set_defer_hover_on_leave(self.has_open_popover(root));
        while let Some((input, at)) = inputs.next() {
            if matches!(input, Input::Key(_) | Input::Composed { .. })
                && !drawn_for_keys
                && focus::awaits_drawing(root)
            {
                surface.put_back(std::iter::once((input, at)).chain(inputs).collect());
                self.keys = KeysHeld::ForDrawing;
                break;
            }
            let telling = heard.told.len();
            let Some(closed) = self.menu_bar(root, &input, heard.told) else {
                continue;
            };
            if closed.is_empty() {
                self.dispatch_surface_input(
                    surface,
                    root,
                    (&input, at),
                    (telling, escaped, is_submenu),
                    heard,
                );
            } else {
                self.closed_by_press = matches!(input, Input::Secondary { .. });
                let _ = self.fingers.rest(root, &input, heard.now);
                // A press on another view that opens a menu goes on to that
                // one's at once, as on a menu bar; one on the view whose
                // menu it closed only closes it.
                if let Input::Down {
                    by: Finger::Pointer,
                    x,
                    y,
                    ..
                } = input
                {
                    heard.told.extend(
                        input::other_menu(root, (x, y), &closed, crate::view::MenuTrigger::Click)
                            .map(|(_, pressed)| pressed),
                    );
                }
            }
            // What comes after input the component is told of, or that
            // opened a popover, goes to its views as they are once it has
            // changed them, as a key typed after Enter moved the focus.
            let opened = self.open_pressed(root);
            if (heard.told.len() > telling || opened) && inputs.len() > 0 {
                surface.put_back(inputs.collect());
                *heard.more = true;
                break;
            }
        }
        self.finish_input_turn(surface, root, heard);
        settled
    }

    fn dispatch_surface_input<M: Clone + 'static>(
        &mut self,
        surface: &dyn Showing,
        root: &mut Node<M>,
        (input, at): (&Input, Instant),
        (telling, escaped, is_submenu): (usize, Option<&M>, bool),
        heard: &mut Heard<'_, M>,
    ) {
        if self.route_touch_text((input, at), root, heard) != focus::TouchConsume::PassThrough {
            return;
        }
        if let Input::Down { x, y, .. } | Input::Secondary { x, y } | Input::Middle { x, y } =
            *input
        {
            input::pressed_within(root, input::Frame::SURFACE, (x, y), heard.told);
        }
        if let Input::Key(keystroke) = input
            && self
                .fingers
                .cancel_drag_on_key(root, keystroke, (at, heard.now), heard.told)
        {
            return;
        }
        self.route((input, at), root, heard);
        if let Input::Key(keystroke) = input
            && heard.told.len() == telling
            && closes_menu_key(
                keystroke,
                is_submenu,
                !self.focus.pressed.switches.is_empty(),
            )
        {
            self.escaped = true;
            heard.told.extend(escaped.cloned());
        }
        self.submenu_hover_input(root, input, heard.now, heard.told);
        let mut lifts = Vec::new();
        let _ = self
            .fingers
            .take(root, input, at, heard.now, heard.told, &mut lifts);
        self.sync_deferred_popups(root, input, !lifts.is_empty(), heard.told);
        self.route_pointer_buttons(input, root, heard);
        let origin = surface.wl_surface();
        heard
            .lifts
            .extend(lifts.into_iter().map(|lift| (lift, origin.clone())));
        self.picked |= std::mem::take(&mut self.fingers.pressed.picked)
            | std::mem::take(&mut self.focus.pressed.picked);
    }

    fn finish_input_turn<M: Clone + 'static>(
        &mut self,
        surface: &dyn Showing,
        root: &mut Node<M>,
        heard: &mut Heard<'_, M>,
    ) {
        let held = self.fingers.tick(root, heard.now, heard.told);
        let selecting = self
            .focus
            .tick(root, heard.now, heard.typesetter, heard.told);
        if let Some(finger) = self.focus.take_cancelled_finger() {
            self.fingers.cancel_finger(finger);
        }
        self.submenu_hover_tick(root, heard.now, heard.told, heard.wakes);
        let _ = self.open_pressed(root);
        heard.wakes.extend(held);
        heard.wakes.extend(selecting);
        heard
            .clips
            .extend(self.focus.take_primary().map(Clip::Primary));
        heard.felt.append(&mut self.fingers.felt);
        heard.felt.extend(self.focus.take_touch_felt());
        self.fingers.set_defer_hover_on_leave(false);
        self.take_popups(root, heard);
        let hovered_anchor = self.hovered_popup_anchor(root);
        let _ = self
            .fingers
            .sync_popup_hover(root, hovered_anchor, heard.told);
        self.drain_text_actions(root, heard);
        surface.set_text_loupe(self.focus.text_loupe());
    }

    fn drain_text_actions<M: Clone>(&mut self, root: &mut Node<M>, heard: &mut Heard<'_, M>) {
        let actions = std::mem::take(&mut *self.text_actions.borrow_mut());
        for (id, action) in actions {
            let clip = self.focus.perform_text_action(root, id, action, heard.told);
            if let Some(Clip::Paste(target)) = clip {
                self.pasting = Some(target);
            }
            heard.clips.extend(clip);
            heard
                .clips
                .extend(self.focus.take_primary().map(Clip::Primary));
        }
    }

    fn submenu_hover_input<M: Clone>(
        &mut self,
        root: &mut Node<M>,
        input: &Input,
        now: Instant,
        told: &mut Vec<M>,
    ) {
        match *input {
            Input::Left => {
                // Pointer may have entered the open child submenu; keep it open.
                self.submenu_hover.pending_open = None;
                self.submenu_hover.pending_close = None;
            }
            Input::Moved {
                by: Finger::Pointer,
                x,
                y,
            } => {
                if !root.holds.submenu
                    && self.popups.is_empty()
                    && self.submenu_hover.pending_open.is_none()
                    && self.submenu_hover.pending_close.is_none()
                {
                    return;
                }
                let open_sub = self.popups.iter().find_map(|popup| {
                    if popup.dismissed {
                        return None;
                    }
                    let is_sub = popover(root, popup.anchor).is_some_and(|p| p.options.submenu);
                    is_sub.then_some((popup.anchor, popup.surface.placed()))
                });
                let hit = input::submenu_anchor(root, (x, y));
                let in_triangle = open_sub.and_then(|(_, placed)| {
                    let prev = self.submenu_hover.last_pointer?;
                    let (px, py, pw, ph) = placed?;
                    let rect = (
                        px as f32 + self.content_origin.0,
                        py as f32 + self.content_origin.1,
                        pw as f32,
                        ph as f32,
                    );
                    Some(in_safe_triangle(prev, (x, y), rect))
                }) == Some(true);
                match (hit, open_sub) {
                    (Some(anchor), Some((open_anchor, _))) if anchor == open_anchor => {
                        self.submenu_hover.pending_open = None;
                        self.submenu_hover.pending_close = None;
                    }
                    (Some(next_anchor), Some((open_anchor, _))) => {
                        if in_triangle {
                            if self.submenu_hover.pending_open.map(|(id, _)| id)
                                != Some(next_anchor)
                            {
                                let until = now + SUBMENU_CLOSE_DELAY;
                                self.submenu_hover.pending_open = Some((next_anchor, until));
                                self.submenu_hover.pending_close = Some((open_anchor, until));
                            }
                        } else {
                            self.submenu_hover.pending_open = None;
                            self.submenu_hover.pending_close = None;
                            self.close(root, open_anchor, told);
                            self.with_active_style(|| {
                                root.open_popover(next_anchor, false);
                            });
                        }
                    }
                    (Some(next_anchor), None) => {
                        self.submenu_hover.pending_close = None;
                        if self.submenu_hover.pending_open.map(|(id, _)| id) != Some(next_anchor) {
                            let until = now + SUBMENU_OPEN_DELAY;
                            self.submenu_hover.pending_open = Some((next_anchor, until));
                        }
                    }
                    (None, Some((open_anchor, _))) => {
                        self.submenu_hover.pending_open = None;
                        if in_triangle {
                            if self.submenu_hover.pending_close.is_none() {
                                let until = now + SUBMENU_CLOSE_DELAY;
                                self.submenu_hover.pending_close = Some((open_anchor, until));
                            }
                        } else {
                            self.submenu_hover.pending_close = None;
                            self.close(root, open_anchor, told);
                        }
                    }
                    (None, None) => {
                        self.submenu_hover.pending_open = None;
                        self.submenu_hover.pending_close = None;
                    }
                }
                self.submenu_hover.last_pointer = Some((x, y));
            }
            _ => {}
        }
    }

    fn submenu_hover_tick<M: Clone>(
        &mut self,
        root: &mut Node<M>,
        now: Instant,
        told: &mut Vec<M>,
        wakes: &mut Vec<Instant>,
    ) {
        if let Some((anchor, until)) = self.submenu_hover.pending_close {
            if now >= until {
                self.submenu_hover.pending_close = None;
                self.close(root, anchor, told);
            } else {
                wakes.push(until);
            }
        }
        if let Some((anchor, until)) = self.submenu_hover.pending_open {
            if now >= until {
                self.submenu_hover.pending_open = None;
                let others: Vec<NodeId> = self
                    .popups
                    .iter()
                    .filter(|p| {
                        p.anchor != anchor
                            && popover(root, p.anchor).is_some_and(|pop| pop.options.submenu)
                    })
                    .map(|p| p.anchor)
                    .collect();
                for other in others {
                    self.close(root, other, told);
                }
                self.with_active_style(|| {
                    root.open_popover(anchor, false);
                });
            } else {
                wakes.push(until);
            }
        }
    }
}

pub(super) fn in_safe_triangle(
    prev: (f32, f32),
    curr: (f32, f32),
    (cx, cy, cw, ch): (f32, f32, f32, f32),
) -> bool {
    let edge_x = if cx >= prev.0 {
        cx
    } else if cx + cw <= prev.0 {
        cx + cw
    } else {
        return false;
    };
    if (curr.0 - prev.0) * (edge_x - prev.0) <= 0.0 {
        return false;
    }
    let a = (edge_x, cy - SAFE_TRIANGLE_PAD);
    let b = (edge_x, cy + ch + SAFE_TRIANGLE_PAD);
    let cross = |p1: (f32, f32), p2: (f32, f32), p3: (f32, f32)| {
        (p1.0 - p3.0) * (p2.1 - p3.1) - (p2.0 - p3.0) * (p1.1 - p3.1)
    };
    let d1 = cross(curr, prev, a);
    let d2 = cross(curr, a, b);
    let d3 = cross(curr, b, prev);
    let has_neg = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
    let has_pos = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
    !(has_neg && has_pos)
}

fn closes_menu_key(keystroke: &crate::view::Keystroke, is_submenu: bool, switched: bool) -> bool {
    if !keystroke.pressed {
        return false;
    }
    if keystroke.keysym == Keysym::Escape {
        return true;
    }
    is_submenu
        && keystroke.keysym == Keysym::Left
        && !keystroke.modifiers.control
        && !keystroke.modifiers.alt
        && !keystroke.modifiers.logo
        && !switched
}
