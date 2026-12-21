//! What a surface last drew, its laid-out views and what they take.

use std::time::{Duration, Instant};

/// Delay before hovering a submenu trigger row opens its cascading popup.
const SUBMENU_OPEN_DELAY: Duration = Duration::from_millis(120);
/// Grace window keeping a submenu open while the pointer moves diagonally
/// toward it across adjacent parent rows.
const SUBMENU_CLOSE_DELAY: Duration = Duration::from_millis(260);
/// Vertical forgiveness margin around a child submenu's facing edge for the
/// safe-triangle hover corridor.
const SAFE_TRIANGLE_PAD: f32 = 8.0;

use meridian_canvas::{Animation, Channel, Curve, Edit, NodeId};
use meridian_motion::Spring;
use meridian_style::Style;
use meridian_text::Typesetter;
use wayland_client::Proxy;

use super::{ClosingPopup, Drawn, Heard, KeysHeld, On, Popup, describe::placement};
use crate::{
    controls,
    display::Display,
    draw::{DrawMode, Drawing, Fade, Pictures as _},
    focus,
    focus::Clip,
    input,
    input::Frame,
    seat::Input,
    surface::{Bounds, Parent, Placement, PopupSurface, Room, Showing},
    tree::{Node, Place, Popover, Rest},
    view::{Finger, Keysym, Placed},
};

impl Drawn {
    pub(super) fn set_pace(&mut self, pace: crate::draw::Pace) {
        self.fingers.set_pace(pace);
        for popup in &mut self.popups {
            popup.drawn.set_pace(pace);
        }
    }

    fn dismiss_matching<M: Clone>(
        &mut self,
        root: &mut Node<M>,
        told: &mut Vec<M>,
        matches: impl Fn(&Popup) -> bool,
    ) -> Vec<NodeId> {
        let mut anchors = Vec::new();
        let mut owned = Vec::new();
        for popup in self
            .popups
            .iter_mut()
            .filter(|popup| !popup.dismissed && matches(popup))
        {
            let Some(popover) = popover(root, popup.anchor) else {
                continue;
            };
            if popover.options.owned {
                owned.push(popup.anchor);
            } else if let Some(dismissed) = popover.options.dismissed.clone() {
                popup.dismissed = true;
                told.push(dismissed);
                anchors.push(popup.anchor);
            }
        }
        for anchor in owned {
            if self.close(root, anchor, told) {
                anchors.push(anchor);
            }
        }
        anchors
    }

    fn dismiss_ungrabbed<M: Clone>(&mut self, root: &mut Node<M>, told: &mut Vec<M>) {
        self.dismiss_matching(root, told, |popup| {
            !popup.grabs && (popup.interactive || popup.deferred_touch.is_some())
        });
    }

    fn sync_deferred_popups<M: Clone>(
        &mut self,
        root: &mut Node<M>,
        input: &Input,
        starting_drag: bool,
        told: &mut Vec<M>,
    ) {
        let cancelled = matches!(input, Input::Cancelled);
        let mut teardown = Vec::new();
        for popup in &self.popups {
            let Some(finger) = popup.deferred_touch else {
                continue;
            };
            if starting_drag || cancelled || self.fingers.moved_away(finger) {
                teardown.push(popup.anchor);
            }
        }
        for anchor in teardown {
            if let Some(popover) = popover(root, anchor) {
                if popover.options.owned {
                    root.close_popover_at(anchor, told);
                } else if let Some(dismissed) = popover.options.dismissed.clone() {
                    told.push(dismissed);
                }
            }
            if let Some(at) = self.popups.iter().position(|popup| popup.anchor == anchor) {
                drop(self.popups.remove(at));
            }
        }
        if let Input::Up { by } = *input {
            for popup in &mut self.popups {
                if !popup.dismissed
                    && popup.deferred_touch == Some(by)
                    && !self.fingers.is_pressed(by)
                {
                    popup.deferred_touch = None;
                    popup.interactive = true;
                    popup.surface.register_menu();
                }
            }
        }
    }

    fn dismiss<M: Clone>(&mut self, root: &mut Node<M>, told: &mut Vec<M>) -> Vec<NodeId> {
        self.dismiss_matching(root, told, |_| true)
    }

    fn retire_popup(&mut self, mut popup: Popup) {
        popup.surface.unregister_menu();
        // Grabbing xdg_popups hold a Wayland seat grab until destroyed; keeping
        // one alive while fading swallows parent input and breaks grab stacking
        // when another menu opens. Only passive popups fade out client-side.
        if popup.own_drawn
            && !popup.grabs
            && !popup.surface.closed()
            && let Some(root) = popup.drawn.root
        {
            let mut children = std::mem::take(&mut popup.drawn.closing_popups);
            for child in std::mem::take(&mut popup.drawn.popups) {
                popup.drawn.retire_popup(child);
            }
            children.append(&mut popup.drawn.closing_popups);
            let cookie = popup.drawn.ids.cookie();
            if let Some((around, size, false)) = popup.shaped {
                popup.surface.shape(around, size, true);
            }
            let response = Spring::QUICK.response as f32;
            popup.surface.edit(&[Edit::Animate(Animation {
                node: root,
                channel: Channel::Opacity,
                target: [0.0; 4],
                velocity: None,
                curve: Curve::Spring { response },
                cookie,
            })]);
            self.closing_popups.push(ClosingPopup {
                cookie,
                _children: children,
                surface: popup.surface,
            });
        }
    }

    pub(super) fn close<M: Clone>(
        &mut self,
        root: &mut Node<M>,
        anchor: NodeId,
        told: &mut Vec<M>,
    ) -> bool {
        if !root.close_popover_at(anchor, told) {
            return false;
        }
        if let Some(at) = self.popups.iter().position(|popup| popup.anchor == anchor) {
            let popup = self.popups.remove(at);
            self.retire_popup(popup);
        }
        true
    }

    pub(super) fn with_active_style<R>(&self, f: impl FnOnce() -> R) -> R {
        match &self.style {
            Some(style) => crate::density::with_style(style, f),
            None => f(),
        }
    }

    fn open_pressed<M: Clone + 'static>(&mut self, root: &mut Node<M>) -> bool {
        let mut any = false;
        let opened_fingers = std::mem::take(&mut self.fingers.pressed.opened);
        let opened_focus = std::mem::take(&mut self.focus.pressed.opened);
        let context_menus: Vec<_> = std::mem::take(&mut self.fingers.pressed.context_menus)
            .into_iter()
            .chain(std::mem::take(&mut self.focus.pressed.context_menus))
            .collect();
        let style = self.style;
        self.with_active_style(|| {
            for id in opened_fingers {
                any |= root.open_popover(id, false);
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

    fn route<M: Clone>(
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

    fn route_pointer_buttons<M: Clone>(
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

    fn menu_bar<M: Clone>(
        &mut self,
        root: &mut Node<M>,
        input: &Input,
        told: &mut Vec<M>,
    ) -> Option<Vec<NodeId>> {
        if self.popups.is_empty() {
            return Some(Vec::new());
        }
        // A press beside a menu open from the surface closes it, and
        // does nothing else.
        let pressed = matches!(
            input,
            Input::Down { .. } | Input::Secondary { .. } | Input::Middle { .. }
        );
        let open: Vec<NodeId> = self
            .popups
            .iter()
            .filter(|popup| !popup.dismissed)
            .map(|popup| popup.anchor)
            .collect();
        let all_submenus = !open.is_empty()
            && open
                .iter()
                .all(|&anchor| popover(root, anchor).is_some_and(|p| p.options.submenu));
        // The press that follows the pointer onto a view whose menu it
        // opened, as a click there, leaves that menu open.
        let hovered = if pressed {
            self.hovered_open.take()
        } else {
            None
        };
        if let Input::Down { x, y, .. } = input
            && let Some(hit) = input::drawn_as(root, (*x, *y))
            && open.contains(&hit)
            && (hovered == Some(hit) || all_submenus)
        {
            return None;
        }
        let closed = if pressed {
            self.dismiss(root, told)
        } else {
            Vec::new()
        };
        // Clicking another item on a parent menu while a cascading submenu is
        // open closes the submenu and immediately activates that item.
        if pressed && all_submenus {
            return Some(Vec::new());
        }
        // As on a menu bar, the pointer coming onto another view that
        // opens a menu while one is open goes on to that one's.
        if let Input::Moved {
            by: Finger::Pointer,
            x,
            y,
        } = *input
            && !open.is_empty()
            && let Some((drawn_as, next)) = input::other_menu(root, (x, y), &open)
        {
            self.dismiss(root, told);
            told.push(next);
            self.hovered_open = drawn_as;
        }
        Some(closed)
    }

    fn keys_to_menu(&self, inputs: Vec<(Input, Instant)>) -> Vec<(Input, Instant)> {
        let Some(menu) = self
            .popups
            .iter()
            .rev()
            .find(|popup| popup.interactive && !popup.dismissed && !popup.surface.closed())
        else {
            return inputs;
        };
        let (keys, rest): (Vec<_>, Vec<_>) = inputs
            .into_iter()
            .partition(|(input, _)| matches!(input, Input::Key(_)));
        let mut handed = Vec::new();
        if self.focus.has_keyboard() && !menu.drawn.focus.has_keyboard() {
            handed.push((Input::Focused(true), Instant::now()));
        }
        handed.extend(keys);
        if !handed.is_empty() {
            menu.surface.put_back(handed);
        }
        rest
    }

    pub(super) fn take<M: Clone + 'static>(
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
                if self.route_touch_text((&input, at), root, heard)
                    == focus::TouchConsume::PassThrough
                {
                    if let Input::Down { x, y, .. }
                    | Input::Secondary { x, y }
                    | Input::Middle { x, y } = input
                    {
                        input::pressed_within(root, input::Frame::SURFACE, (x, y), heard.told);
                    }
                    self.route((&input, at), root, heard);
                    if let Input::Key(keystroke) = &input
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
                    self.submenu_hover_input(root, &input, heard.now, heard.told);
                    let mut lifts = Vec::new();
                    let _ = self
                        .fingers
                        .take(root, &input, at, heard.now, heard.told, &mut lifts);
                    self.sync_deferred_popups(root, &input, !lifts.is_empty(), heard.told);
                    self.route_pointer_buttons(&input, root, heard);
                    let origin = surface.wl_surface();
                    heard
                        .lifts
                        .extend(lifts.into_iter().map(|lift| (lift, origin.clone())));
                    self.picked |= std::mem::take(&mut self.fingers.pressed.picked)
                        | std::mem::take(&mut self.focus.pressed.picked);
                }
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
                        input::other_menu(root, (x, y), &closed).map(|(_, pressed)| pressed),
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
        self.take_popups(root, heard);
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

    fn take_popups<M: Clone + 'static>(&mut self, root: &mut Node<M>, heard: &mut Heard<'_, M>) {
        let mut closing = Vec::new();
        for popup in &mut self.popups {
            if let Some(popover) = popover(root, popup.anchor) {
                // Escape closes a menu, as a press beside it does.
                let owned = popover.options.owned;
                let submenu = popover.options.submenu;
                let escaped = popover.options.dismissed.clone().filter(|_| !owned);
                popup.drawn.take(
                    &popup.surface,
                    (&mut popover.root, &mut popover.gone),
                    escaped.as_ref(),
                    submenu,
                    heard,
                );
                if owned && (popup.drawn.picked || popup.drawn.escaped) {
                    closing.push(popup.anchor);
                    if popup.drawn.picked && submenu {
                        self.picked = true;
                    }
                }
                let placed = popup.surface.placed();
                if placed.is_some() && placed != popup.told {
                    popup.told = placed;
                    if let (Some((x, y, width, height)), Some(tell)) =
                        (placed, &popover.options.placed)
                    {
                        let (left, top, _, _) = popup.placement.anchor;
                        heard.told.push(tell(Placed {
                            x: (x - left) as f32,
                            y: (y - top) as f32,
                            width: width as f32,
                            height: height as f32,
                        }));
                    }
                }
            }
        }
        for anchor in closing {
            self.close(root, anchor, heard.told);
        }
    }

    pub(super) fn keys_held(&self) -> bool {
        self.keys == KeysHeld::ForDrawing || self.popups.iter().any(|popup| popup.drawn.keys_held())
    }

    pub(super) fn take_sent(&mut self) -> bool {
        let mut sent = std::mem::take(&mut self.sent);
        for popup in &mut self.popups {
            sent |= popup.drawn.take_sent();
        }
        sent
    }

    pub(super) fn blinks_until(&self) -> Option<Instant> {
        self.popups
            .iter()
            .filter_map(|popup| popup.drawn.blinks_until())
            .chain(self.blinks_until)
            .min()
    }

    /// Tells the views reading the focus on the surface and its popups,
    /// in `told`, where it went since they were last told: whether it moved
    /// since it was marked.
    pub(super) fn tell_focus<M>(&mut self, root: &mut Node<M>, told: &mut Vec<M>) -> bool {
        let mut moved = self.focus.tell(root, told);
        for popup in &mut self.popups {
            if let Some(popover) = popover(root, popup.anchor) {
                moved |= popup.drawn.tell_focus(&mut popover.root, told);
            }
        }
        moved
    }

    pub(super) fn tell_settled<M: Clone>(&mut self, root: &mut Node<M>, told: &mut Vec<M>) {
        if root.sent.subtree_settled_now {
            root.tell_settled(told);
        }
        for popup in &mut self.popups {
            if let Some(popover) = popover(root, popup.anchor) {
                popup.drawn.tell_settled(&mut popover.root, told);
            }
        }
    }

    pub(super) fn settle_arrivals(&mut self, cookies: &[u32]) {
        self.ids.settle_arrivals(cookies);
    }

    pub(super) fn has_pending_arrivals(&self) -> bool {
        self.ids.has_pending_arrivals()
    }

    #[cfg(test)]
    pub(super) fn pending_arrival_cookies(&self) -> Vec<u32> {
        self.ids.arrival_cookies()
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "what is drawn, where, and with what"
    )]
    pub(super) fn draw<M: 'static>(
        &mut self,
        on: On<'_>,
        root: &mut Node<M>,
        gone: &mut Vec<Node<M>>,
        fade: Option<Fade>,
        display: &Display,
        typesetter: &mut Typesetter,
        style: &Style,
    ) -> bool {
        let (width, height) = on.size;
        if self.keys == KeysHeld::ForDrawing {
            self.keys = KeysHeld::Drawn;
        }
        self.prepare_frame(&on, root, display, typesetter);
        let resized = on.snap_on_resize && self.size.is_some_and(|was| was != on.size);
        let mut edits = Vec::new();
        if self.size != Some(on.size) {
            edits.push(Edit::Size { width, height });
            self.size = Some(on.size);
        }
        let faded = {
            let mut fonts = display.shared().fonts.borrow_mut();
            let mut pictures = display.shared().pictures.borrow_mut();
            let mut asking = self.pictures.ask_more(&mut pictures);
            let prev_style = self.style.replace(*style);
            let scheme_changed = prev_style.is_some_and(|was| was.scheme != style.scheme);
            let style_changed = prev_style.is_some_and(|was| was != *style);
            let corner_changed = prev_style
                .is_some_and(|was| was.corner_scale.to_bits() != style.corner_scale.to_bits());
            let corner_morph =
                (corner_changed && !scheme_changed).then_some(meridian_motion::Spring::QUICK);
            let mut drawing = Drawing {
                typesetter: &mut *typesetter,
                fonts: &mut *fonts,
                pictures: &mut asking,
                ids: &mut self.ids,
                edits: &mut edits,
                signals: [style.success.color, style.warning.color, style.error.color],
                foreground: style.card.foreground,
                focus_ring: style.focus_ring(),
                selection: style.selection(),
                link: style.accent.color,
                default_link: style.accent.color,
                transition: corner_morph.filter(|_| !resized),
                recolor: None,
                parent_fade: None,
                held: false,
                hover_revealed: false,
                afresh: prev_style != Some(*style),
                leaving: if scheme_changed {
                    crate::draw::Leaving::Canceled
                } else if resized {
                    crate::draw::Leaving::Resize
                } else {
                    crate::draw::Leaving::Allowed
                },
                mode: DrawMode {
                    pace: self.fingers.motion_pace(),
                    track_arrivals: on.track_arrivals,
                    snap_layout: on.snap_layout || resized,
                    snap_color: style_changed,
                    corner_morph,
                },
                scale: on.surface.scale(),
                now: Instant::now(),
                blinks_until: None,
                surface: Some(on.surface.wl_surface().id()),
            };
            for node in gone.drain(..) {
                drawing.forget(node);
            }
            if scheme_changed {
                drawing.cancel_transitions(root);
            } else if resized {
                drawing.cancel_layout_transitions(root);
            }
            let pre_draw_scroll = self.focus.touch_scroll_signature(root);
            let (drawn, faded) = drawing.root(root, fade);
            finish_touch_overlay(
                (&mut self.focus, &mut self.touch_overlay, &mut self.root),
                &mut drawing,
                root,
                (drawn, on.shows, pre_draw_scroll),
                style,
            );
            self.blinks_until = drawing.blinks_until;
            asking.finish(display);
            faded
        };
        self.sent |= !edits.is_empty();
        if !edits.is_empty() || on.surface.pending() {
            on.surface.edit(&edits);
        }
        on.surface.want_cursor(self.fingers.cursor(root));
        on.surface
            .set_text_loupe(on.shows.then(|| self.focus.text_loupe()).flatten());
        self.ids.sent();
        self.content_origin = (on.content.x, on.content.y);
        self.popovers(
            on.parent,
            on.content,
            on.surface.scale(),
            root,
            display,
            typesetter,
            style,
        );
        faded
    }

    fn prepare_frame<M>(
        &mut self,
        on: &On<'_>,
        root: &mut Node<M>,
        display: &Display,
        typesetter: &mut Typesetter,
    ) {
        self.allocate_with_file_pictures(on, root, display, typesetter);
        if let Some(layer) = on.solid {
            let mut solid = Vec::new();
            input::solid(root, Frame::SURFACE, &mut solid);
            layer.reach_solid(solid);
        }
        self.fingers.mark(root);
        self.focus.mark(root);
        self.focus.set_touch_viewport(meridian_canvas::Rect {
            x: on.content.x,
            y: on.content.y,
            width: on.content.width,
            height: on.content.height,
        });
        if self.text_input.tell(root, &self.focus, typesetter) {
            display.flush();
        }
    }

    fn allocate_with_file_pictures<M>(
        &mut self,
        on: &On<'_>,
        root: &mut Node<M>,
        display: &Display,
        typesetter: &mut Typesetter,
    ) {
        let content_size = (on.content.width, on.content.height);
        let scale = on.surface.scale();
        sync_cached_file_pictures(root, display);
        self.focus.allocate(root, on.content, typesetter);
        for pass in 0..=MAX_ASPECT_SYNC_PASSES {
            self.pictures.reset_asked();
            if !root.holds.live_aspect {
                break;
            }
            let can_relayout = pass < MAX_ASPECT_SYNC_PASSES;
            let synced = {
                let mut pictures = display.shared().pictures.borrow_mut();
                let mut asking = self.pictures.ask_more(&mut pictures);
                let synced = sync_file_pictures(root, &mut asking, content_size, scale);
                if synced && can_relayout {
                    asking.finish(display);
                }
                synced
            };
            if !synced || !can_relayout {
                break;
            }
            self.focus.allocate(root, on.content, typesetter);
        }
    }

    fn tooltips<M: 'static>(&mut self, root: &mut Node<M>, style: &Style) {
        self.fingers.prune_tooltips(root);
        if self.fingers.rests() {
            tooltips(root, style);
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "popover pass takes parent context, layout bounds, scale, and draw state"
    )]
    fn popovers<M: 'static>(
        &mut self,
        parent: Option<Parent<'_>>,
        content: Place,
        scale: f32,
        root: &mut Node<M>,
        display: &Display,
        typesetter: &mut Typesetter,
        style: &Style,
    ) {
        let Some(parent) = parent else {
            self.popups.clear();
            self.closing_popups.clear();
            return;
        };
        self.tooltips(root, style);
        let mut anchors = Vec::new();
        let frame = Frame {
            x: -content.x,
            y: -content.y,
            scale: 1.0,
            top: None,
        };
        anchored(root, frame, &mut anchors);
        let mut kept = Vec::with_capacity(self.popups.len());
        let mut retired = Vec::new();
        for popup in std::mem::take(&mut self.popups) {
            if anchors.iter().any(|(anchor, _)| *anchor == popup.anchor) {
                kept.push(popup);
            } else {
                retired.push(popup);
            }
        }
        self.popups = kept;
        for popup in retired {
            self.retire_popup(popup);
        }
        let mut ctx = DrawContext {
            display,
            typesetter,
            style,
            parent_size: (content.width.round() as i32, content.height.round() as i32),
            scale,
        };
        for (anchor, rect) in anchors {
            self.draw_popover(parent, root, anchor, rect, &mut ctx);
        }
        self.fingers.clear_long_press_touch();
    }

    fn ensure_popup<M>(
        &mut self,
        parent: Parent<'_>,
        anchor: NodeId,
        rect: Bounds,
        popover: &mut Popover<M>,
        ctx: &mut DrawContext<'_>,
    ) -> (&mut Popup, Placement) {
        let fallback_size = (
            ctx.parent_size.0.max(1) as f32,
            ctx.parent_size.1.max(1) as f32,
        );
        if let Some(at) = self.popups.iter().position(|popup| popup.anchor == anchor) {
            let popup = &mut self.popups[at];
            sync_popover_pictures(
                &mut popover.root,
                &mut popup.drawn.pictures,
                ctx.display,
                fallback_size,
                popup.surface.scale(),
            );
            let placement = placement(
                popover,
                rect,
                ctx.parent_size,
                ctx.typesetter,
                popup.touch_placed,
            );
            if popup.placement != placement {
                popup.surface.reposition(placement);
                popup.placement = placement;
            }
            return (popup, placement);
        }
        let mut preloaded = crate::picture::Shown::default();
        sync_popover_pictures(
            &mut popover.root,
            &mut preloaded,
            ctx.display,
            fallback_size,
            ctx.scale,
        );
        let dismissible = popover.options.dismissed.is_some() || popover.options.owned;
        let touch_finger = (dismissible && !popover.options.passive)
            .then(|| {
                popover
                    .touch_finger
                    .or_else(|| self.fingers.long_press_touch())
            })
            .flatten();
        let touch_placed = touch_finger.is_some();
        let deferred_touch = touch_finger
            .filter(|&finger| self.fingers.is_pressed(finger) && !self.fingers.moved_away(finger));
        let placement = placement(popover, rect, ctx.parent_size, ctx.typesetter, touch_placed);
        let mut opened = Popup::new(
            anchor,
            placement,
            popover,
            (ctx.display, parent),
            deferred_touch,
            touch_placed,
        );
        opened.drawn.pictures = preloaded;
        opened.drawn.set_pace(self.fingers.motion_pace());
        self.popups.push(opened);
        (self.popups.last_mut().expect("just pushed"), placement)
    }

    fn draw_popover<M: 'static>(
        &mut self,
        parent: Parent<'_>,
        root: &mut Node<M>,
        anchor: NodeId,
        rect: Bounds,
        ctx: &mut DrawContext<'_>,
    ) {
        let Some(popover) = popover(root, anchor) else {
            return;
        };
        let (popup, placement) = self.ensure_popup(parent, anchor, rect, popover, ctx);
        let passive = popover.options.passive || popup.deferred_touch.is_some();
        if popup.surface.closed() {
            return;
        }
        let Some(configured) = popup.surface.size() else {
            return;
        };
        let size = (
            if configured.0 == 0 {
                placement.size.0
            } else {
                configured.0
            },
            if configured.1 == 0 {
                placement.size.1
            } else {
                configured.1
            },
        );
        let around = shadow_room(&popover.root);
        if popup.shaped != Some((around, size, passive)) {
            popup.surface.shape(around, size, passive);
            popup.shaped = Some((around, size, passive));
        }
        let on = On {
            surface: &popup.surface,
            parent: Some(Parent::Popup(&popup.surface)),
            size: (
                size.0 + around.left + around.right,
                size.1 + around.top + around.bottom,
            ),
            content: Place {
                x: around.left as f32,
                y: around.top as f32,
                width: size.0 as f32,
                height: size.1 as f32,
            },
            solid: None,
            shows: true,
            track_arrivals: false,
            snap_layout: false,
            snap_on_resize: false,
        };
        popup.drawn.draw(
            on,
            &mut popover.root,
            &mut popover.gone,
            None,
            ctx.display,
            ctx.typesetter,
            ctx.style,
        );
    }
}

struct DrawContext<'a> {
    display: &'a Display,
    typesetter: &'a mut Typesetter,
    style: &'a Style,
    parent_size: (i32, i32),
    scale: f32,
}

/// Maximum post-allocate aspect-fit file picture sync rounds per frame.
const MAX_ASPECT_SYNC_PASSES: usize = 4;

fn sync_cached_file_pictures<M>(root: &mut Node<M>, display: &Display) {
    if !root.holds.live_aspect {
        return;
    }
    let _ = root.sync_picture_aspect(&mut |path, _, _| display.picture_size(path));
}

fn picture_query_room((max_w, max_h): (f32, f32), fallback: (f32, f32), scale: f32) -> (f32, f32) {
    let room_w = if max_w.is_finite() { max_w } else { fallback.0 };
    let room_h = if max_h.is_finite() { max_h } else { fallback.1 };
    (room_w * scale, room_h * scale)
}

fn sync_file_pictures<M>(
    root: &mut Node<M>,
    asking: &mut crate::picture::Asking<'_>,
    content_size: (f32, f32),
    scale: f32,
) -> bool {
    if !root.holds.live_aspect {
        return false;
    }
    root.sync_picture_aspect(&mut |path, covering, bounds| {
        asking
            .picture(
                path,
                picture_query_room(bounds, content_size, scale),
                covering,
            )
            .map(|(_, size)| size)
    })
}

fn sync_popover_pictures<M>(
    root: &mut Node<M>,
    shown: &mut crate::picture::Shown,
    display: &Display,
    fallback_size: (f32, f32),
    scale: f32,
) {
    if !root.holds.live_aspect {
        return;
    }
    let mut pictures = display.shared().pictures.borrow_mut();
    root.sync_picture_aspect(&mut |path, covering, bounds| {
        shown
            .preload_picture(
                &mut pictures,
                display,
                path,
                picture_query_room(bounds, fallback_size, scale),
                covering,
            )
            .map(|(_, size)| size)
    });
}

impl Popup {
    fn new<M>(
        anchor: NodeId,
        placement: Placement,
        popover: &mut Popover<M>,
        (display, parent): (&Display, Parent<'_>),
        deferred_touch: Option<Finger>,
        touch_placed: bool,
    ) -> Self {
        // A new canvas: what the popover sent before was to another.
        popover.root.unsend();
        popover.gone.clear();
        let dismissible = popover.options.dismissed.is_some() || popover.options.owned;
        // A menu opened from the keyboard holds it as one clicked open does;
        // any child popup of a popup inherits its parent's grab serial so a
        // popover opened inside an ungrabbed touch popup never grabs over an
        // ungrabbed parent (which would trigger NotTheTopmostPopup).
        let grabbing = if deferred_touch.is_some() || !dismissible {
            None
        } else {
            match parent {
                Parent::Popup(parent_popup) => parent_popup.grab(),
                Parent::Layer(_) => display.last_input(),
                Parent::Window(_) => display.popup_grab(),
            }
        };
        let interactive = dismissible && !popover.options.passive && deferred_touch.is_none();
        let mut drawn = Drawn::default();
        if popover.keyed {
            drawn.focus.show();
        }
        Self {
            anchor,
            placement,
            shaped: None,
            told: None,
            dismissed: false,
            grabs: grabbing.is_some(),
            interactive,
            deferred_touch,
            touch_placed,
            own_drawn: display.draws_itself(),
            drawn,
            surface: PopupSurface::new(display, parent, placement, grabbing, interactive),
        }
    }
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

fn in_safe_triangle(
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

fn shadow_room<M>(node: &Node<M>) -> Room {
    let Some(shadow) = node.look.box_shadow.filter(|shadow| !shadow.inset) else {
        return Room::default();
    };
    let reach = shadow.blur + shadow.spread;
    let side = |toward: f32| (reach + toward).max(0.0).ceil() as u32;
    Room {
        top: side(-shadow.offset.y),
        right: side(shadow.offset.x),
        bottom: side(shadow.offset.y),
        left: side(-shadow.offset.x),
    }
}

fn popover<M>(node: &mut Node<M>, anchor: NodeId) -> Option<&mut Popover<M>> {
    let node = anchor_of(node, anchor)?;
    node.popover.as_deref_mut().or(node.tooltip.as_deref_mut())
}

pub(crate) fn anchor_of<M>(node: &mut Node<M>, anchor: NodeId) -> Option<&mut Node<M>> {
    if let Some(steps) = node
        .sent
        .index
        .as_deref()
        .filter(|index| index.valid)
        .and_then(|index| index.path(anchor))
        && steps.len() <= 32
    {
        let mut buf = [0_usize; 32];
        let len = steps.len();
        buf[..len].copy_from_slice(steps);
        let mut cursor = node;
        for &step in &buf[..len] {
            cursor = cursor.children.get_mut(step)?;
        }
        return cursor
            .sent
            .group
            .as_ref()
            .is_some_and(|(id, _)| *id == anchor)
            .then_some(cursor);
    }
    anchor_of_scan(node, anchor)
}

fn anchor_of_scan<M>(node: &mut Node<M>, anchor: NodeId) -> Option<&mut Node<M>> {
    if node
        .sent
        .group
        .as_ref()
        .is_some_and(|(id, _)| *id == anchor)
    {
        return Some(node);
    }
    node.children
        .iter_mut()
        .find_map(|child| anchor_of_scan(child, anchor))
}

fn tooltips<M: 'static>(node: &mut Node<M>, style: &Style) -> bool {
    if !node.holds.tooltip && node.tooltip.is_none() {
        return false;
    }
    let tip = |text: &str| {
        let mut tip = controls::tooltip(text).styled(|look, style| {
            crate::view::widget::material::app_part(
                look,
                style,
                meridian_style::Tier::Menu,
                style.floating,
            );
        });
        tip.in_style(style);
        tip
    };
    let had_tooltip = node.tooltip.is_some();
    let text = node
        .handlers
        .tooltip()
        .filter(|_| node.rest == Some(Rest::Long) && node.popover.is_none());
    match (text, &mut node.tooltip) {
        (Some(text), Some(tooltip)) => {
            tooltip.root.update(tip(text), &mut tooltip.gone);
        }
        (Some(text), tooltip) => {
            *tooltip = Some(Popover::tooltip(tip(text)));
        }
        (None, tooltip) => *tooltip = None,
    }
    let mut changed = node.tooltip.is_some() != had_tooltip;
    for child in &mut node.children {
        changed |= tooltips(child, style);
    }
    if changed {
        node.sum();
    }
    changed
}

fn bounds<M>(frame: Frame, node: &Node<M>) -> Bounds {
    (
        frame.x.round() as i32,
        frame.y.round() as i32,
        (node.place.width * frame.scale).round() as i32,
        (node.place.height * frame.scale).round() as i32,
    )
}

fn anchored<M>(node: &Node<M>, parent: Frame, anchors: &mut Vec<(NodeId, Bounds)>) {
    if !node.holds.anchors {
        return;
    }
    let frame = parent.of(node);
    if let Some((id, _)) = &node.sent.group {
        if let Some(popover) = &node.popover {
            let rect = match popover.at {
                Some((lx, ly)) => (
                    (frame.x + lx * frame.scale).round() as i32,
                    (frame.y + ly * frame.scale).round() as i32,
                    1,
                    1,
                ),
                None => bounds(frame, node),
            };
            anchors.push((*id, rect));
        } else if node.tooltip.is_some() {
            anchors.push((*id, bounds(frame, node)));
        }
    }
    for (idx, child) in node
        .children
        .iter()
        .enumerate()
        .filter(|(_, child)| node.shown.shows(child))
    {
        anchored(child, frame.within_child(node, idx), anchors);
    }
}

fn finish_touch_overlay<M: 'static>(
    (focus, overlay, current_root): (
        &mut focus::Focus,
        &mut crate::draw::TouchOverlay,
        &mut Option<NodeId>,
    ),
    drawing: &mut Drawing<'_>,
    root: &mut Node<M>,
    (content_root, shows, pre_draw_scroll): (NodeId, bool, Option<u64>),
    style: &Style,
) {
    focus.refresh_touch_scroll_after_draw(root, pre_draw_scroll);
    let drawn = if shows {
        let touch_bar_node = focus.sync_touch_layout(root, drawing.typesetter, Some(style));
        let bar =
            touch_bar_node
                .zip(focus.touch_bar())
                .map(|(node, layout)| crate::draw::TouchBarDraw {
                    node,
                    layout,
                    pressed: focus.touch_bar_pressed(),
                });
        drawing.apply_touch_overlay(
            overlay,
            content_root,
            current_root,
            focus.touch_handles(),
            bar,
            style.accent.background,
        )
    } else {
        drawing.clear_touch_overlay(overlay, current_root);
        content_root
    };
    let target_root = shows.then_some(drawn);
    if *current_root != target_root {
        drawing.edits.push(Edit::Root(target_root));
        *current_root = target_root;
    }
}

#[cfg(test)]
mod submenu_tests {
    use super::in_safe_triangle;

    #[test]
    fn diagonal_motion_toward_child_submenu_stays_in_safe_triangle() {
        let child_right = (200.0, 40.0, 160.0, 120.0);
        assert!(in_safe_triangle((100.0, 56.0), (140.0, 90.0), child_right));
        assert!(!in_safe_triangle((100.0, 56.0), (100.0, 90.0), child_right));
        assert!(!in_safe_triangle((100.0, 56.0), (80.0, 70.0), child_right));

        let child_left = (-160.0, 40.0, 160.0, 120.0);
        assert!(in_safe_triangle((80.0, 56.0), (40.0, 90.0), child_left));
        assert!(!in_safe_triangle((80.0, 56.0), (100.0, 70.0), child_left));
    }

    fn dispatch_input<M: Clone>(
        drawn_state: &mut crate::app::Drawn,
        root: &mut crate::tree::Node<M>,
        typesetter: &mut meridian_text::Typesetter,
        now: std::time::Instant,
        input: &crate::seat::Input,
    ) -> Vec<M> {
        let mut told = Vec::new();
        let mut wakes = Vec::new();
        let mut clips = Vec::new();
        let mut lifts = Vec::new();
        let mut taking = None;
        let mut more = false;
        let mut felt = Vec::new();
        let mut heard = crate::app::Heard {
            now,
            typesetter,
            told: &mut told,
            wakes: &mut wakes,
            clips: &mut clips,
            lifts: &mut lifts,
            taking: &mut taking,
            more: &mut more,
            felt: &mut felt,
        };
        drawn_state.route((input, now), root, &mut heard);
        let mut local_lifts = Vec::new();
        drawn_state
            .fingers
            .take(root, input, now, now, heard.told, &mut local_lifts);
        drawn_state.route_pointer_buttons(input, root, &mut heard);
        told
    }

    #[test]
    fn direct_secondary_routing_uses_current_event_consumption_not_previous() {
        use std::time::Instant;

        use meridian_text::Typesetter;

        use crate::{
            WidgetInput, WidgetLayout,
            app::Drawn,
            draw::drawn,
            seat::Input,
            view::{Finger, PointerEvent, View, empty, row},
        };

        let left: View<u8> = empty()
            .min_size(50.0, 50.0)
            .on_pointer_direct(|ev| {
                matches!(
                    ev,
                    PointerEvent::Down { .. }
                        | PointerEvent::Enter { .. }
                        | PointerEvent::Motion { .. }
                )
            })
            .on_secondary_press(|_, _| 1);
        let right: View<u8> = empty().min_size(50.0, 50.0).on_secondary_press(|_, _| 2);
        let mut root = drawn(row([left, right]), 100.0, 50.0);
        let mut drawn_state = Drawn::default();
        let now = Instant::now();
        let mut typesetter = Typesetter::default();

        // Hover non-direct right widget, then right-click direct left widget:
        // direct handler consumes it, so on_secondary_press(1) must NOT fire.
        assert_eq!(
            dispatch_input(
                &mut drawn_state,
                &mut root,
                &mut typesetter,
                now,
                &Input::Moved {
                    by: Finger::Pointer,
                    x: 75.0,
                    y: 25.0,
                },
            ),
            [] as [u8; 0]
        );
        assert_eq!(
            dispatch_input(
                &mut drawn_state,
                &mut root,
                &mut typesetter,
                now,
                &Input::Secondary { x: 25.0, y: 25.0 },
            ),
            [] as [u8; 0]
        );
        assert_eq!(
            dispatch_input(
                &mut drawn_state,
                &mut root,
                &mut typesetter,
                now,
                &Input::SecondaryUp { x: 25.0, y: 25.0 },
            ),
            [] as [u8; 0]
        );

        // Hover direct left widget (sets direct_consumed=true), then right-click
        // non-direct right widget: on_secondary_press(2) MUST fire.
        assert_eq!(
            dispatch_input(
                &mut drawn_state,
                &mut root,
                &mut typesetter,
                now,
                &Input::Moved {
                    by: Finger::Pointer,
                    x: 25.0,
                    y: 25.0,
                },
            ),
            [] as [u8; 0]
        );
        assert_eq!(
            dispatch_input(
                &mut drawn_state,
                &mut root,
                &mut typesetter,
                now,
                &Input::Secondary { x: 75.0, y: 25.0 },
            ),
            vec![2]
        );
    }

    #[test]
    fn closed_by_press_clears_on_touch_up_and_prevents_stale_secondary_up() {
        use std::time::Instant;

        use meridian_text::Typesetter;

        use crate::{
            WidgetInput, WidgetLayout,
            app::Drawn,
            draw::drawn,
            seat::Input,
            view::{Finger, View, empty},
        };

        let target: View<u8> = empty().min_size(100.0, 100.0).on_secondary_press(|_, _| 7);
        let mut root = drawn(target, 100.0, 100.0);
        let mut drawn_state = Drawn::default();
        let now = Instant::now();
        let mut typesetter = Typesetter::default();

        // Simulate a popup dismissed by an outside press, then finger lifts.
        drawn_state.closed_by_press = true;
        assert_eq!(
            dispatch_input(
                &mut drawn_state,
                &mut root,
                &mut typesetter,
                now,
                &Input::Up {
                    by: Finger::Touch(0),
                },
            ),
            [] as [u8; 0]
        );
        assert!(!drawn_state.closed_by_press);
        assert!(
            dispatch_input(
                &mut drawn_state,
                &mut root,
                &mut typesetter,
                now,
                &Input::SecondaryUp { x: 50.0, y: 50.0 },
            )
            .is_empty(),
            "stale closed_by_press must not trigger secondary menu after touch lift"
        );

        // Canceled also clears closed_by_press.
        drawn_state.closed_by_press = true;
        assert_eq!(
            dispatch_input(
                &mut drawn_state,
                &mut root,
                &mut typesetter,
                now,
                &Input::Cancelled,
            ),
            [] as [u8; 0]
        );
        assert!(!drawn_state.closed_by_press);
    }

    #[test]
    fn lazy_context_menu_density_follows_trigger_modality_not_stale_thread_local() {
        use std::{cell::Cell, rc::Rc, time::Instant};

        use meridian_text::Typesetter;

        use crate::{
            WidgetInput, WidgetLayout,
            app::Drawn,
            draw::drawn,
            seat::Input,
            view::{Finger, Modifiers, View, empty},
        };

        let seen_density = Rc::new(Cell::new(None));
        let recorded = Rc::clone(&seen_density);
        let view: View<()> = empty().min_size(100.0, 100.0).context_menu(move || {
            recorded.set(Some(crate::density()));
            empty()
        });
        let mut root = drawn(view, 100.0, 100.0);
        let mut drawn_state = Drawn::default();
        let now = Instant::now();
        let mut typesetter = Typesetter::default();

        // Pointer right-click keeps static density and pointer clearance.
        crate::density::with_density(meridian_style::Density::Comfortable, || {
            let _ = dispatch_input(
                &mut drawn_state,
                &mut root,
                &mut typesetter,
                now,
                &Input::Secondary { x: 40.0, y: 40.0 },
            );
            assert!(drawn_state.open_pressed(&mut root));
        });
        assert_eq!(
            seen_density.get(),
            Some(meridian_style::Density::Comfortable)
        );
        let popover = root.popover.as_ref().expect("pointer context menu opened");
        assert_eq!(popover.options.offset, crate::menu::FROM_POINT);
        assert_eq!(popover.touch_finger, None);
        root.popover = None;

        // Touch long-press keeps static density while applying touch fingertip clearance and finger tracking.
        crate::density::with_density(meridian_style::Density::Compact, || {
            let finger = Finger::Touch(3);
            let _ = dispatch_input(
                &mut drawn_state,
                &mut root,
                &mut typesetter,
                now,
                &Input::Down {
                    by: finger,
                    x: 40.0,
                    y: 40.0,
                    keys: Modifiers::default(),
                },
            );
            let mut told = Vec::new();
            let _ = drawn_state.fingers.tick(
                &mut root,
                now + std::time::Duration::from_secs(1),
                &mut told,
            );
            assert!(drawn_state.open_pressed(&mut root));
            assert_eq!(seen_density.get(), Some(meridian_style::Density::Compact));
            let popover = root.popover.as_ref().expect("touch context menu opened");
            assert_eq!(popover.options.offset, crate::menu::FROM_POINT_TOUCH);
            assert_eq!(popover.touch_finger, Some(finger));
        });
    }

    #[test]
    fn resting_touch_finger_does_not_mark_unrelated_menu_for_deferred_touch() {
        use std::time::Instant;

        use meridian_text::Typesetter;

        use crate::{
            WidgetInput, WidgetLayout,
            app::Drawn,
            draw::drawn,
            seat::Input,
            view::{Finger, Modifiers, View, empty},
        };

        let view: View<()> = empty().min_size(100.0, 100.0).context_menu(empty);
        let mut root = drawn(view, 100.0, 100.0);
        let mut drawn_state = Drawn::default();
        let now = Instant::now();
        let mut typesetter = Typesetter::default();

        // A finger merely resting on the surface has not triggered a long press.
        let _ = dispatch_input(
            &mut drawn_state,
            &mut root,
            &mut typesetter,
            now,
            &Input::Down {
                by: Finger::Touch(0),
                x: 10.0,
                y: 10.0,
                keys: Modifiers::default(),
            },
        );
        assert!(drawn_state.fingers.has_active_presses());
        assert_eq!(drawn_state.fingers.long_press_touch(), None);

        // A pointer secondary click while that finger rests must not inherit
        // deferred touch placement or passivity.
        let _ = dispatch_input(
            &mut drawn_state,
            &mut root,
            &mut typesetter,
            now,
            &Input::Secondary { x: 60.0, y: 60.0 },
        );
        assert!(drawn_state.open_pressed(&mut root));
        let popover = root.popover.as_ref().expect("context menu opened");
        assert_eq!(
            popover
                .touch_finger
                .or_else(|| drawn_state.fingers.long_press_touch()),
            None
        );
    }

    struct FakeShowing {
        inputs: std::cell::RefCell<Vec<(crate::seat::Input, std::time::Instant)>>,
        surface: wayland_client::protocol::wl_surface::WlSurface,
        _connection: wayland_client::Connection,
    }

    impl FakeShowing {
        fn new(inputs: Vec<(crate::seat::Input, std::time::Instant)>) -> Self {
            use wayland_client::{Connection, Proxy, protocol::wl_surface::WlSurface};

            let (client, _server) = std::os::unix::net::UnixStream::pair().expect("socket pair");
            let connection = Connection::from_socket(client).expect("wayland connection");
            let surface = WlSurface::inert(connection.backend().downgrade());
            Self {
                inputs: std::cell::RefCell::new(inputs),
                surface,
                _connection: connection,
            }
        }
    }

    impl crate::surface::Showing for FakeShowing {
        fn size(&self) -> Option<(u32, u32)> {
            Some((200, 200))
        }

        fn closed(&self) -> bool {
            false
        }

        fn pending(&self) -> bool {
            false
        }

        fn take_settled(&self) -> Vec<u32> {
            Vec::new()
        }

        fn take_input(&self) -> Vec<(crate::seat::Input, std::time::Instant)> {
            std::mem::take(&mut *self.inputs.borrow_mut())
        }

        fn put_back(&self, input: Vec<(crate::seat::Input, std::time::Instant)>) {
            *self.inputs.borrow_mut() = input;
        }

        fn edit(&self, _: &[meridian_canvas::Edit]) {}

        fn take_frame(&self) -> bool {
            false
        }

        fn await_frame(&self) {}

        fn wl_surface(&self) -> &wayland_client::protocol::wl_surface::WlSurface {
            &self.surface
        }

        fn want_cursor(&self, _: Option<crate::view::Cursor>) {}
    }

    fn take_wakes(
        drawn_state: &mut crate::app::Drawn,
        root: &mut crate::tree::Node<()>,
        inputs: Vec<(crate::seat::Input, std::time::Instant)>,
        now: std::time::Instant,
    ) -> Vec<std::time::Instant> {
        let showing = FakeShowing::new(inputs);
        let mut gone = Vec::new();
        let mut typesetter = meridian_text::Typesetter::default();
        let mut told = Vec::new();
        let mut wakes = Vec::new();
        let mut clips = Vec::new();
        let mut lifts = Vec::new();
        let mut taking = None;
        let mut more = false;
        let mut felt = Vec::new();
        let mut heard = crate::app::Heard {
            now,
            typesetter: &mut typesetter,
            told: &mut told,
            wakes: &mut wakes,
            clips: &mut clips,
            lifts: &mut lifts,
            taking: &mut taking,
            more: &mut more,
            felt: &mut felt,
        };
        let _ = drawn_state.take(&showing, (root, &mut gone), None, false, &mut heard);
        wakes
    }

    #[test]
    fn drawn_take_does_not_emit_duplicate_or_stale_hover_wakes() {
        use std::time::Instant;

        use crate::{
            WidgetAccess, WidgetLayout,
            app::Drawn,
            draw::drawn,
            seat::Input,
            view::{Finger, View, empty},
        };

        let view: View<()> = empty().min_size(100.0, 100.0).tooltip("Tip");
        let mut root = drawn(view, 200.0, 200.0);
        let mut drawn_state = Drawn::default();
        let now = Instant::now();

        let moves: Vec<_> = (0..5)
            .map(|step| {
                (
                    Input::Moved {
                        by: Finger::Pointer,
                        x: 20.0 + step as f32,
                        y: 20.0,
                    },
                    now,
                )
            })
            .collect();
        let wakes = take_wakes(&mut drawn_state, &mut root, moves, now);
        assert_eq!(
            wakes.len(),
            1,
            "batched hover motion must not emit duplicate wake deadlines"
        );

        let enter_and_leave = vec![
            (
                Input::Moved {
                    by: Finger::Pointer,
                    x: 30.0,
                    y: 20.0,
                },
                now,
            ),
            (Input::Left, now),
        ];
        let wakes = take_wakes(&mut drawn_state, &mut root, enter_and_leave, now);
        assert!(
            wakes.is_empty(),
            "hover canceled by Left in the same turn must emit no wake"
        );
    }

    #[test]
    fn drawn_take_does_not_emit_spurious_drag_edge_wake_in_middle() {
        use std::time::Instant;

        use crate::{
            Axis,
            app::Drawn,
            draw::drawn,
            lazy_grid, scroll,
            seat::Input,
            view::{Finger, Modifiers, View, empty},
        };

        let view: View<()> = scroll(
            Axis::Down,
            lazy_grid(2, 40, (80.0, 40.0), |_| empty()).on_band(|_| ()),
        )
        .into();
        let mut root = drawn(view, 200.0, 200.0);
        let mut drawn_state = Drawn::default();
        let now = Instant::now();

        let inputs = vec![
            (
                Input::Down {
                    by: Finger::Pointer,
                    x: 100.0,
                    y: 100.0,
                    keys: Modifiers::default(),
                },
                now,
            ),
            (
                Input::Moved {
                    by: Finger::Pointer,
                    x: 120.0,
                    y: 110.0,
                },
                now,
            ),
        ];
        let wakes = take_wakes(&mut drawn_state, &mut root, inputs, now);
        assert!(
            wakes.is_empty(),
            "rubber-band motion away from scroll edges must not schedule an immediate wake"
        );
    }

    fn modal_tooltip_view(modal: bool) -> crate::view::View<()> {
        use crate::view::{Align, View, WidgetAccess, WidgetInput, WidgetLayout, empty};

        let base = empty()
            .min_size(100.0, 100.0)
            .align(Align::Start, Align::Start)
            .tooltip("Tab tip");
        let mut view: View<()> = if modal {
            let sheet = empty()
                .min_size(60.0, 60.0)
                .align(Align::Center, Align::Center)
                .input_region()
                .tooltip("Dialog tip");
            crate::overlay![base, crate::overlay![crate::dialog::scrim(None), sheet]].into()
        } else {
            crate::overlay![base].into()
        };
        view.in_style(&meridian_style::Style::new(
            meridian_style::Choices::default(),
        ));
        view
    }

    fn mount_modal_tooltip(root: &mut crate::tree::Node<()>) {
        let mut gone = Vec::new();
        root.update(modal_tooltip_view(true), &mut gone);
        let mut typesetter = meridian_text::Typesetter::default();
        let mut ids = crate::draw::Ids::default();
        root.allocate(
            crate::tree::Place {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 200.0,
            },
            &mut typesetter,
        );
        crate::draw::unseen(root, &mut typesetter, &mut ids);
    }

    fn hover_at(
        drawn_state: &mut crate::app::Drawn,
        root: &mut crate::tree::Node<()>,
        at: (f32, f32),
        now: std::time::Instant,
    ) {
        let _ = take_wakes(
            drawn_state,
            root,
            vec![(
                crate::seat::Input::Moved {
                    by: crate::view::Finger::Pointer,
                    x: at.0,
                    y: at.1,
                },
                now,
            )],
            now,
        );
    }

    #[test]
    fn drawn_tooltips_clears_occluded_tooltip_when_modal_mounts_without_pointer_move() {
        use std::time::Instant;

        use meridian_style::{Choices, Style};

        use crate::{
            app::Drawn,
            draw::drawn,
            input::{Frame, TOOLTIP_WAIT},
            tree::Rest,
        };

        let style = Style::new(Choices::default());
        let mut root = drawn(modal_tooltip_view(false), 200.0, 200.0);
        let mut drawn_state = Drawn::default();
        let now = Instant::now();

        hover_at(&mut drawn_state, &mut root, (50.0, 50.0), now);
        let _ = take_wakes(&mut drawn_state, &mut root, Vec::new(), now + TOOLTIP_WAIT);
        drawn_state.tooltips(&mut root, &style);
        assert_eq!(root.children[0].rest, Some(Rest::Long));
        assert!(root.children[0].tooltip.is_some());

        let mut anchors = Vec::new();
        super::anchored(&root, Frame::SURFACE, &mut anchors);
        assert_eq!(anchors.len(), 1);

        mount_modal_tooltip(&mut root);
        drawn_state.tooltips(&mut root, &style);

        assert_eq!(root.children[0].rest, None);
        assert!(root.children[0].tooltip.is_none());
        assert!(!drawn_state.fingers.rests());
        anchors.clear();
        super::anchored(&root, Frame::SURFACE, &mut anchors);
        assert_eq!(anchors, []);

        let moved = now + TOOLTIP_WAIT;
        hover_at(&mut drawn_state, &mut root, (100.0, 100.0), moved);
        let _ = take_wakes(
            &mut drawn_state,
            &mut root,
            Vec::new(),
            moved + TOOLTIP_WAIT,
        );
        drawn_state.tooltips(&mut root, &style);
        drawn_state.tooltips(&mut root, &style);
        assert_eq!(root.children[1].children[1].rest, Some(Rest::Long));
        assert!(root.children[1].children[1].tooltip.is_some());
        anchors.clear();
        super::anchored(&root, Frame::SURFACE, &mut anchors);
        assert_eq!(anchors.len(), 1);
    }

    #[test]
    fn drawn_tooltips_cancels_pending_tooltip_when_modal_mounts() {
        use std::time::Instant;

        use meridian_style::{Choices, Style};

        use crate::{app::Drawn, draw::drawn, input::TOOLTIP_WAIT, tree::Rest};

        let style = Style::new(Choices::default());
        let mut root = drawn(modal_tooltip_view(false), 200.0, 200.0);
        let mut drawn_state = Drawn::default();
        let now = Instant::now();

        hover_at(&mut drawn_state, &mut root, (50.0, 50.0), now);
        assert!(matches!(root.children[0].rest, Some(Rest::Since(_))));

        mount_modal_tooltip(&mut root);
        drawn_state.tooltips(&mut root, &style);

        assert_eq!(root.children[0].rest, None);
        assert!(!drawn_state.fingers.rests());

        let _ = take_wakes(&mut drawn_state, &mut root, Vec::new(), now + TOOLTIP_WAIT);
        drawn_state.tooltips(&mut root, &style);
        assert!(root.children[0].tooltip.is_none());
    }

    fn write_wl_global(
        stream: &mut std::os::unix::net::UnixStream,
        registry: u32,
        name: u32,
        interface: &str,
        version: u32,
    ) {
        use std::io::Write;

        let len = interface.len() + 1;
        let padded = (len + 3) & !3;
        let size = u32::try_from(8 + 4 + 4 + padded + 4).expect("global size");
        let mut msg = Vec::with_capacity(size as usize);
        msg.extend_from_slice(&registry.to_ne_bytes());
        msg.extend_from_slice(&(size << 16).to_ne_bytes());
        msg.extend_from_slice(&name.to_ne_bytes());
        msg.extend_from_slice(&u32::try_from(len).expect("str len").to_ne_bytes());
        msg.extend_from_slice(interface.as_bytes());
        msg.resize(msg.len() + (padded - interface.len()), 0);
        msg.extend_from_slice(&version.to_ne_bytes());
        let _ = stream.write_all(&msg);
    }

    type PopupStubServer = (
        std::os::unix::net::UnixStream,
        std::sync::Arc<std::sync::Mutex<Vec<(u32, u32)>>>,
        std::thread::JoinHandle<()>,
    );

    fn spawn_popup_stub_server() -> PopupStubServer {
        use std::io::{Read, Write};
        use std::sync::{Arc, Mutex};

        let (client, mut server) = std::os::unix::net::UnixStream::pair().expect("socket pair");
        let grabs = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&grabs);
        let thread = std::thread::spawn(move || {
            let mut header = [0_u8; 8];
            let mut payload = Vec::new();
            let (mut reg_id, mut wm_base_id) = (None, None);
            let mut xdg_surfaces = Vec::new();
            let mut xdg_popups = Vec::new();
            while server.read_exact(&mut header).is_ok() {
                let object = u32::from_ne_bytes(header[0..4].try_into().expect("obj"));
                let word = u32::from_ne_bytes(header[4..8].try_into().expect("word"));
                let size = (word >> 16) as usize;
                let opcode = word & 0xFFFF;
                if size < 8 {
                    break;
                }
                payload.resize(size - 8, 0);
                if server.read_exact(&mut payload).is_err() {
                    break;
                }
                if object == 1 && opcode == 1 && payload.len() >= 4 {
                    let reg = u32::from_ne_bytes(payload[0..4].try_into().expect("reg"));
                    reg_id = Some(reg);
                    write_wl_global(&mut server, reg, 1, "wl_compositor", 4);
                    write_wl_global(&mut server, reg, 2, "xdg_wm_base", 3);
                    write_wl_global(
                        &mut server,
                        reg,
                        3,
                        "meridian_canvas_manager_v1",
                        meridian_canvas::WIRE_PROTOCOL_VERSION,
                    );
                    write_wl_global(&mut server, reg, 4, "wl_seat", 5);
                } else if object == 1 && opcode == 0 && payload.len() >= 4 {
                    let cb = u32::from_ne_bytes(payload[0..4].try_into().expect("cb"));
                    let mut reply = Vec::with_capacity(24);
                    reply.extend_from_slice(&cb.to_ne_bytes());
                    reply.extend_from_slice(&(12_u32 << 16).to_ne_bytes());
                    reply.extend_from_slice(&0_u32.to_ne_bytes());
                    reply.extend_from_slice(&1_u32.to_ne_bytes());
                    reply.extend_from_slice(&((12_u32 << 16) | 1).to_ne_bytes());
                    reply.extend_from_slice(&cb.to_ne_bytes());
                    let _ = server.write_all(&reply);
                } else if Some(object) == reg_id && opcode == 0 && payload.len() >= 8 {
                    let name = u32::from_ne_bytes(payload[0..4].try_into().expect("name"));
                    let tail = payload.len() - 4;
                    let new_id = u32::from_ne_bytes(payload[tail..].try_into().expect("id"));
                    if name == 2 {
                        wm_base_id = Some(new_id);
                    }
                } else if Some(object) == wm_base_id && opcode == 2 && payload.len() >= 4 {
                    xdg_surfaces.push(u32::from_ne_bytes(payload[0..4].try_into().expect("xdg")));
                } else if xdg_surfaces.contains(&object) && opcode == 2 && payload.len() >= 4 {
                    xdg_popups.push(u32::from_ne_bytes(payload[0..4].try_into().expect("popup")));
                } else if xdg_popups.contains(&object) && opcode == 1 && payload.len() >= 8 {
                    let serial = u32::from_ne_bytes(payload[4..8].try_into().expect("serial"));
                    recorded.lock().expect("grabs").push((object, serial));
                }
            }
        });
        (client, grabs, thread)
    }

    fn dummy_placement() -> crate::surface::Placement {
        crate::surface::Placement {
            anchor: (0, 0, 10, 10),
            size: (80, 40),
            side: crate::view::Side::Bottom,
            align: crate::view::Align::Start,
            offset: (0, 0),
            pointer: false,
        }
    }

    fn dismissible_popover<M>(dismissed: M, submenu: bool) -> crate::tree::Popover<M> {
        crate::tree::Popover {
            side: crate::view::Side::Bottom,
            options: crate::view::PopoverOptions {
                dismissed: Some(dismissed),
                submenu,
                ..crate::view::PopoverOptions::default()
            },
            root: crate::tree::Node::new(crate::view::empty()),
            gone: Vec::new(),
            keyed: false,
            at: None,
            lazy: false,
            builtin_text: false,
            touch_finger: None,
        }
    }

    fn test_node_id(raw: u32) -> meridian_canvas::NodeId {
        meridian_canvas::NodeId(std::num::NonZeroU32::new(raw).expect("non-zero id"))
    }

    #[test]
    fn child_popup_inherits_parent_grab_even_when_not_a_submenu() {
        use crate::{
            app::Popup,
            display::Display,
            surface::{Parent, WindowOptions, WindowSurface},
            view::Finger,
        };

        let _loop = meridian_loop::Loop::new().expect("loop");
        let (client, grabs, server) = spawn_popup_stub_server();
        let display = Display::from_socket(client).expect("display");
        {
            let shared = display.shared();
            let mut heard = shared.heard.borrow_mut();
            let seat = heard.seats[0].clone();
            heard.grab_serial = Some((seat, 77));
        }
        let window = WindowSurface::new(&display, &WindowOptions::default(), (0, 0), (0, 0), None);

        // Ungrabbed parent popup (e.g. deferred touch context menu) with a
        // non-submenu dismissible child popover: child must NOT grab.
        let mut parent_pop = dismissible_popover(1_u8, false);
        let ungrabbed_parent = Popup::new(
            test_node_id(1),
            dummy_placement(),
            &mut parent_pop,
            (&display, Parent::Window(&window)),
            Some(Finger::Touch(1)),
            true,
        );
        assert!(!ungrabbed_parent.grabs);

        let mut child_pop = dismissible_popover(2_u8, false);
        let child_of_ungrabbed = Popup::new(
            test_node_id(2),
            dummy_placement(),
            &mut child_pop,
            (&display, Parent::Popup(&ungrabbed_parent.surface)),
            None,
            false,
        );
        display.roundtrip();
        assert!(
            !child_of_ungrabbed.grabs,
            "non-submenu popover under an ungrabbed parent must not grab"
        );
        assert!(
            grabs.lock().expect("grabs").is_empty(),
            "no xdg_popup::grab request may be sent over an ungrabbed parent"
        );

        // Grabbed parent popup with a non-submenu dismissible child popover:
        // child inherits the parent's grab serial.
        let mut grabbed_parent_pop = dismissible_popover(3_u8, false);
        let grabbed_parent = Popup::new(
            test_node_id(3),
            dummy_placement(),
            &mut grabbed_parent_pop,
            (&display, Parent::Window(&window)),
            None,
            false,
        );
        assert!(grabbed_parent.grabs);

        let mut child_pop_grabbed = dismissible_popover(4_u8, false);
        let child_of_grabbed = Popup::new(
            test_node_id(4),
            dummy_placement(),
            &mut child_pop_grabbed,
            (&display, Parent::Popup(&grabbed_parent.surface)),
            None,
            false,
        );
        display.roundtrip();
        assert!(child_of_grabbed.grabs);
        let sent_serials: Vec<u32> = grabs
            .lock()
            .expect("grabs")
            .iter()
            .map(|&(_, serial)| serial)
            .collect();
        assert_eq!(sent_serials, vec![77, 77]);

        drop(child_of_grabbed);
        drop(grabbed_parent);
        drop(child_of_ungrabbed);
        drop(ungrabbed_parent);
        drop(window);
        drop(display);
        server.join().expect("server thread");
    }

    fn assert_non_owned_deferred_popup_does_not_promote(
        display: &crate::display::Display,
        window: &crate::surface::WindowSurface,
        finger: crate::view::Finger,
        now: std::time::Instant,
        typesetter: &mut meridian_text::Typesetter,
    ) {
        use crate::{
            WidgetLayout,
            app::{Drawn, Popup},
            draw::drawn,
            seat::Input,
            surface::Parent,
            view::empty,
        };

        let mut root_ext = drawn(empty::<u8>().min_size(100.0, 100.0), 100.0, 100.0);
        let ext_anchor = crate::input::id_of(&root_ext).expect("ext anchor");
        root_ext.popover = Some(Box::new(dismissible_popover(9_u8, false)));
        let mut ext_drawn = Drawn::default();
        let ext_popover = root_ext.popover.as_mut().expect("ext popover");
        ext_drawn.popups.push(Popup::new(
            ext_anchor,
            dummy_placement(),
            ext_popover,
            (display, Parent::Window(window)),
            Some(finger),
            true,
        ));
        let emitted = dispatch_input(
            &mut ext_drawn,
            &mut root_ext,
            typesetter,
            now,
            &Input::Focused(false),
        );
        assert_eq!(emitted, vec![9_u8]);
        assert!(ext_drawn.popups[0].dismissed);

        let mut up_told = Vec::new();
        ext_drawn.sync_deferred_popups(
            &mut root_ext,
            &Input::Up { by: finger },
            false,
            &mut up_told,
        );
        assert!(
            !ext_drawn.popups[0].interactive,
            "dismissed deferred touch popup must not promote when finger lifts"
        );
    }

    #[test]
    fn focus_loss_dismisses_deferred_touch_popup_and_blocks_promotion_on_lift() {
        use std::time::Instant;

        use meridian_text::Typesetter;

        use crate::{
            WidgetInput, WidgetLayout,
            app::{Drawn, Popup},
            display::Display,
            draw::drawn,
            seat::Input,
            surface::{Parent, WindowOptions, WindowSurface},
            view::{Finger, Modifiers, View, empty},
        };

        let _loop = meridian_loop::Loop::new().expect("loop");
        let (client, _grabs, server) = spawn_popup_stub_server();
        let display = Display::from_socket(client).expect("display");
        let window = WindowSurface::new(&display, &WindowOptions::default(), (0, 0), (0, 0), None);

        // Case 1: owned deferred touch context menu is torn down immediately on focus loss.
        let finger = Finger::Touch(2);
        let view: View<u8> = empty().min_size(100.0, 100.0).context_menu(empty);
        let mut root = drawn(view, 100.0, 100.0);
        let anchor = crate::input::id_of(&root).expect("anchor");
        let mut drawn_state = Drawn::default();
        let now = Instant::now();
        let mut typesetter = Typesetter::default();

        let _ = dispatch_input(
            &mut drawn_state,
            &mut root,
            &mut typesetter,
            now,
            &Input::Down {
                by: finger,
                x: 40.0,
                y: 40.0,
                keys: Modifiers::default(),
            },
        );
        let mut told = Vec::new();
        let _ = drawn_state
            .fingers
            .tick(&mut root, now + crate::input::LONG_PRESS, &mut told);
        assert!(drawn_state.open_pressed(&mut root));
        let popover = root.popover.as_mut().expect("opened context menu");
        drawn_state.popups.push(Popup::new(
            anchor,
            dummy_placement(),
            popover,
            (&display, Parent::Window(&window)),
            Some(finger),
            true,
        ));
        assert_eq!(drawn_state.popups.len(), 1);
        assert!(!drawn_state.popups[0].interactive);
        assert_eq!(drawn_state.popups[0].deferred_touch, Some(finger));

        let _ = dispatch_input(
            &mut drawn_state,
            &mut root,
            &mut typesetter,
            now,
            &Input::Focused(false),
        );
        assert!(
            drawn_state.popups.is_empty(),
            "owned deferred touch popup must be torn down on focus loss"
        );
        assert!(root.popover.is_none());

        assert_non_owned_deferred_popup_does_not_promote(
            &display,
            &window,
            finger,
            now,
            &mut typesetter,
        );

        drop(drawn_state);
        drop(window);
        drop(display);
        server.join().expect("server thread");
    }

    fn make_test_shown(
        window: crate::surface::WindowSurface,
        options: crate::surface::WindowOptions,
        root: crate::tree::Node<()>,
        gone: Vec<crate::tree::Node<()>>,
        drawn: crate::app::Drawn,
    ) -> crate::app::Shown<()> {
        crate::app::Shown {
            key: crate::view::Key::of("test"),
            surface: crate::app::Shell::Window {
                options: options.clone(),
                sent: options,
                chosen: None,
                limits: None,
                surface: Box::new(window),
            },
            root,
            gone,
            drawn,
            frame_ready: false,
            access: None,
            access_told: None,
            access_keyboard: None,
            access_stale: false,
            access_pushed: std::rc::Rc::new(std::cell::Cell::new(false)),
            handle_pushed: std::rc::Rc::new(std::cell::Cell::new(false)),
            covered: false,
            told_covered: None,
            gauged: None,
            behind: None,
            told_behind: None,
            tinting: None,
            tint: None,
            told_tint: None,
            output: None,
            told_output: None,
            active_output: None,
            told_output_info: None,
            scale: None,
            told_scale: None,
            told_close: None,
            state: None,
            told_state: None,
            told_shortcuts: None,
            runs: crate::app::SurfaceRuns::default(),
            drawn_once: true,
            told_shown: None,
            told_gone: None,
            fading: None,
            leaving: None,
            fading_out: false,
            left: false,
            hidden: false,
        }
    }

    fn begin_test_word_drag(
        drawn: &mut crate::app::Drawn,
        root: &mut crate::tree::Node<()>,
        typesetter: &mut meridian_text::Typesetter,
        style: &meridian_style::Style,
    ) {
        use std::time::{Duration, Instant};

        let finger = crate::view::Finger::Touch(1);
        let mut t = Instant::now();
        let mut told = Vec::new();
        let _ = drawn
            .focus
            .touch_down(root, finger, (48.0, 98.0), t, typesetter, Some(style));
        drawn
            .focus
            .pressed(root, (48.0, 98.0), false, false, t, typesetter);
        t += Duration::from_millis(30);
        let _ = drawn
            .focus
            .touch_up(root, finger, t, typesetter, Some(style), &mut told);
        t += Duration::from_millis(60);
        let _ = drawn
            .focus
            .touch_down(root, finger, (48.0, 98.0), t, typesetter, Some(style));
    }

    #[test]
    fn hiding_surface_clears_text_loupe_and_touch_selection_state() {
        use meridian_style::{Choices, Style};
        use meridian_text::Typesetter;

        use crate::{
            WidgetLayout,
            app::{Drawn, On},
            display::Display,
            draw::unseen,
            focus::touch_tests::spawn_loupe_stub_server,
            surface::{WindowOptions, WindowSurface},
            tree::{Node, Place},
            view::{View, empty, entry},
        };

        let _loop = meridian_loop::Loop::new().expect("loop");
        let (client, loupes, server) =
            spawn_loupe_stub_server(meridian_canvas::WIRE_PROTOCOL_VERSION);
        let display = Display::from_socket(client).expect("display");
        let options = WindowOptions::default().size(440, 320);
        let window = WindowSurface::new(&display, &options, (0, 0), (0, 0), None);
        let style = Style::new(Choices::default());
        let mut typesetter = Typesetter::default();

        let body: View<()> = crate::column![
            empty().min_size(0.0, 80.0),
            entry("alpha beta gamma").min_size(360.0, 36.0),
        ]
        .into();
        let mut root = Node::new(body);
        let area = Place {
            x: 0.0,
            y: 0.0,
            width: 440.0,
            height: 320.0,
        };
        let mut drawn = Drawn::default();
        drawn.focus.keyboard(true);
        drawn.focus.allocate(&mut root, area, &mut typesetter);
        unseen(&mut root, &mut typesetter, &mut drawn.ids);
        drawn.focus.set_touch_viewport(meridian_canvas::Rect {
            x: 0.0,
            y: 0.0,
            width: 440.0,
            height: 320.0,
        });
        begin_test_word_drag(&mut drawn, &mut root, &mut typesetter, &style);
        assert!(drawn.focus.text_loupe().is_some());

        let mut gone = Vec::new();
        for (shows, expected_len, cleared) in [(true, 1, false), (false, 2, true), (true, 3, false)]
        {
            let on = On {
                surface: &window,
                parent: None,
                size: (440, 320),
                content: area,
                solid: None,
                shows,
                track_arrivals: false,
                snap_layout: false,
                snap_on_resize: true,
            };
            let _ = drawn.draw(
                on,
                &mut root,
                &mut gone,
                None,
                &display,
                &mut typesetter,
                &style,
            );
            display.roundtrip();
            let recorded = loupes.lock().expect("loupes");
            assert_eq!(recorded.len(), expected_len);
            if cleared {
                assert_eq!(recorded.last().copied(), Some((0.0, 0.0, 0.0)));
            }
        }

        let mut shown = make_test_shown(window, options, root, gone, drawn);
        let mut told = Vec::new();
        shown.hide(true, &mut told);
        display.roundtrip();
        assert_eq!(shown.drawn.focus.text_loupe(), None);
        assert_eq!(shown.drawn.focus.touch_handles(), []);
        assert!(shown.drawn.focus.touch_bar().is_none());
        assert_eq!(
            loupes.lock().expect("loupes").last().copied(),
            Some((0.0, 0.0, 0.0))
        );

        drop(shown);
        drop(display);
        server.join().expect("server thread");
    }

    #[test]
    fn lazy_list_builder_can_borrow_display_pictures_and_resolves_file_aspect_fit_in_draw() {
        use std::{cell::Cell, path::PathBuf, rc::Rc};

        use meridian_style::{Choices, Style};
        use meridian_text::Typesetter;

        use crate::{
            Align, WidgetLayout,
            app::{Drawn, On},
            display::Display,
            focus::touch_tests::spawn_loupe_stub_server,
            surface::{WindowOptions, WindowSurface},
            tree::{Node, Place},
            view::{Axis, View, fitted_picture, lazy_list, scroll},
        };

        let _loop = meridian_loop::Loop::new().expect("loop");
        let (client, _, server) = spawn_loupe_stub_server(meridian_canvas::WIRE_PROTOCOL_VERSION);
        let display = Display::from_socket(client).expect("display");
        let photo = PathBuf::from("/cached-lazy-photo.png");
        let kept_path = PathBuf::from("/transient-kept.png");
        display.shared().pictures.borrow_mut().insert_test_read(
            display.connection(),
            &photo,
            (1600, 800),
        );
        display.shared().pictures.borrow_mut().insert_test_read(
            display.connection(),
            &kept_path,
            (64, 64),
        );

        let options = WindowOptions::default().size(440, 320);
        let window = WindowSurface::new(&display, &options, (0, 0), (0, 0), None);
        let style = Style::new(Choices::default());
        let mut typesetter = Typesetter::default();

        let builder_display = display.clone();
        let builder_photo = photo.clone();
        let builder_kept = kept_path.clone();
        let queried_size = Rc::new(Cell::new(None));
        let queried_out = Rc::clone(&queried_size);
        let list = scroll(
            Axis::Down,
            lazy_list(1, 140.0, move |_| {
                queried_out.set(builder_display.picture_size(&builder_photo));
                let kept = builder_display.read_picture(&builder_kept, |_| {});
                drop(kept);
                fitted_picture(&builder_photo)
                    .aspect_fit(280.0, 320.0)
                    .align(Align::Start, Align::Start)
            }),
        );
        let mut root = Node::new(View::<()>::from(list));
        let area = Place {
            x: 0.0,
            y: 0.0,
            width: 440.0,
            height: 320.0,
        };
        let mut drawn = Drawn::default();
        let mut gone = Vec::new();
        let on = On {
            surface: &window,
            parent: None,
            size: (440, 320),
            content: area,
            solid: None,
            shows: true,
            track_arrivals: false,
            snap_layout: false,
            snap_on_resize: true,
        };
        let _ = drawn.draw(
            on,
            &mut root,
            &mut gone,
            None,
            &display,
            &mut typesetter,
            &style,
        );

        assert_eq!(queried_size.get(), Some((1600, 800)));
        let pic = &root.children[0].children[0];
        assert_eq!(
            (pic.place.width, pic.place.height),
            (280.0, 140.0),
            "newly materialized lazy_list file picture must sync and allocate on first draw"
        );

        drop(drawn);
        drop(root);
        drop(window);
        drop(display);
        server.join().expect("server thread");
    }

    #[test]
    fn lazy_list_multi_row_file_aspect_fit_converges_without_evicting_top_rows() {
        use std::path::PathBuf;

        use meridian_style::{Choices, Style};
        use meridian_text::Typesetter;

        use crate::{
            Align, WidgetLayout,
            app::{Drawn, On},
            display::Display,
            focus::touch_tests::spawn_loupe_stub_server,
            surface::{WindowOptions, WindowSurface},
            tree::{Node, Place, Shown},
            view::{Axis, View, fitted_picture, lazy_list, scroll},
        };

        let _loop = meridian_loop::Loop::new().expect("loop");
        let (client, _, server) = spawn_loupe_stub_server(meridian_canvas::WIRE_PROTOCOL_VERSION);
        let display = Display::from_socket(client).expect("display");
        let photo = PathBuf::from("/cached-multi-row.png");
        display.shared().pictures.borrow_mut().insert_test_read(
            display.connection(),
            &photo,
            (1600, 800),
        );

        let options = WindowOptions::default().size(440, 320);
        let window = WindowSurface::new(&display, &options, (0, 0), (0, 0), None);
        let style = Style::new(Choices::default());
        let mut typesetter = Typesetter::default();

        let row_photo = photo.clone();
        let list = scroll(
            Axis::Down,
            lazy_list(10, 140.0, move |_| {
                fitted_picture(&row_photo)
                    .aspect_fit(280.0, 320.0)
                    .align(Align::Start, Align::Start)
            }),
        );
        let mut root = Node::new(View::<()>::from(list));
        let area = Place {
            x: 0.0,
            y: 0.0,
            width: 440.0,
            height: 320.0,
        };
        let mut drawn = Drawn::default();
        let mut gone = Vec::new();
        let on = On {
            surface: &window,
            parent: None,
            size: (440, 320),
            content: area,
            solid: None,
            shows: true,
            track_arrivals: false,
            snap_layout: false,
            snap_on_resize: true,
        };
        let _ = drawn.draw(
            on,
            &mut root,
            &mut gone,
            None,
            &display,
            &mut typesetter,
            &style,
        );

        let lazy_node = &root.children[0];
        let Shown::LazyList(lazy) = &lazy_node.shown else {
            panic!("expected LazyList");
        };
        assert_eq!(
            lazy.built.first().copied(),
            Some(0),
            "top row must not be evicted before aspect sync: built={:?}",
            lazy.built
        );
        assert!(lazy.built.len() >= 3);
        for (slot, row_node) in lazy_node.children.iter().enumerate() {
            assert_eq!(
                (row_node.place.width, row_node.place.height),
                (280.0, 140.0),
                "materialized row {slot} must converge to resolved aspect_fit size"
            );
            assert_eq!(row_node.place.y, slot as f32 * 140.0);
        }

        drop(drawn);
        drop(root);
        drop(window);
        drop(display);
        server.join().expect("server thread");
    }

    #[test]
    fn narrow_responsive_does_not_pin_or_decode_hidden_wide_file_picture() {
        use std::path::PathBuf;

        use meridian_style::{Choices, Style};
        use meridian_text::Typesetter;

        use crate::{
            Align, WidgetLayout,
            app::{Drawn, On},
            display::Display,
            focus::touch_tests::spawn_loupe_stub_server,
            surface::{WindowOptions, WindowSurface},
            tree::{Node, Place},
            view::{View, fitted_picture, responsive},
        };

        let _loop = meridian_loop::Loop::new().expect("loop");
        let (client, _, server) = spawn_loupe_stub_server(meridian_canvas::WIRE_PROTOCOL_VERSION);
        let display = Display::from_socket(client).expect("display");
        let narrow_photo = PathBuf::from("/narrow-photo.png");
        let cached_wide = PathBuf::from("/cached-wide-photo.png");
        let uncached_wide = PathBuf::from("/uncached-wide-photo.png");
        display.shared().pictures.borrow_mut().insert_test_read(
            display.connection(),
            &narrow_photo,
            (800, 400),
        );
        display.shared().pictures.borrow_mut().insert_test_read(
            display.connection(),
            &cached_wide,
            (1600, 800),
        );

        let options = WindowOptions::default().size(400, 300);
        let window = WindowSurface::new(&display, &options, (0, 0), (0, 0), None);
        let style = Style::new(Choices::default());
        let mut typesetter = Typesetter::default();

        let view: View<()> = responsive(
            600.0,
            fitted_picture(&narrow_photo)
                .aspect_fit(200.0, 200.0)
                .align(Align::Start, Align::Start),
            crate::column![
                fitted_picture(&cached_wide).aspect_fit(400.0, 300.0),
                fitted_picture(&uncached_wide).aspect_fit(400.0, 300.0),
            ],
        );
        let mut root = Node::new(view);
        let mut drawn = Drawn::default();
        let mut gone = Vec::new();
        let on = On {
            surface: &window,
            parent: None,
            size: (400, 300),
            content: Place {
                x: 0.0,
                y: 0.0,
                width: 400.0,
                height: 300.0,
            },
            solid: None,
            shows: true,
            track_arrivals: false,
            snap_layout: false,
            snap_on_resize: true,
        };
        let _ = drawn.draw(
            on,
            &mut root,
            &mut gone,
            None,
            &display,
            &mut typesetter,
            &style,
        );

        let narrow_child = &root.children[0];
        assert_eq!(
            (narrow_child.place.width, narrow_child.place.height),
            (200.0, 100.0)
        );
        let pictures = display.shared().pictures.borrow();
        assert_eq!(pictures.shown_count(&narrow_photo), 1);
        assert_eq!(
            pictures.shown_count(&cached_wide),
            0,
            "hidden wide responsive branch picture must not be pinned"
        );
        assert!(
            !pictures.has_entry(&uncached_wide),
            "hidden wide responsive branch picture must not start decoding"
        );
        drop(pictures);

        drop(drawn);
        drop(root);
        drop(window);
        drop(display);
        server.join().expect("server thread");
    }

    struct RecordingShowing {
        surface: wayland_client::protocol::wl_surface::WlSurface,
        edits: std::cell::RefCell<Vec<meridian_canvas::Edit>>,
    }

    impl RecordingShowing {
        fn new(display: &crate::display::Display) -> Self {
            let surface = {
                let shared = display.shared();
                shared.globals.compositor.create_surface(
                    &shared.handle,
                    std::sync::Arc::new(std::sync::Mutex::new(crate::surface::Told::default())),
                )
            };
            Self {
                surface,
                edits: std::cell::RefCell::new(Vec::new()),
            }
        }
    }

    impl crate::surface::Showing for RecordingShowing {
        fn size(&self) -> Option<(u32, u32)> {
            None
        }
        fn closed(&self) -> bool {
            false
        }
        fn pending(&self) -> bool {
            false
        }
        fn take_settled(&self) -> Vec<u32> {
            Vec::new()
        }
        fn take_input(&self) -> Vec<(crate::seat::Input, std::time::Instant)> {
            Vec::new()
        }
        fn put_back(&self, _: Vec<(crate::seat::Input, std::time::Instant)>) {}
        fn edit(&self, edits: &[meridian_canvas::Edit]) {
            self.edits.borrow_mut().extend_from_slice(edits);
        }
        fn take_frame(&self) -> bool {
            true
        }
        fn await_frame(&self) {}
        fn wl_surface(&self) -> &wayland_client::protocol::wl_surface::WlSurface {
            &self.surface
        }
        fn want_cursor(&self, _: Option<crate::view::Cursor>) {}
    }

    fn build_resize_motion_root(
        win: &crate::app_window::AppWindow,
        push: &std::rc::Rc<dyn Fn(crate::app_window::AppWindowMessage)>,
        style: &meridian_style::Style,
        extra_banner: bool,
    ) -> crate::View<()> {
        use crate::{
            Body, Page, Widget, WidgetLayout, card_list, column, level_bar, paint,
            preferences::{sidebar as pref_sidebar, sidebar_item, sidebar_title},
            progress, section, slider,
            surface::WindowOptions,
            switch_row,
            view::Key,
            view_switcher, views,
        };

        let sidebar = pref_sidebar([(
            sidebar_title("General").key("sec-general"),
            vec![
                sidebar_item("video-display-symbolic", "Display", true, ()).key("display"),
                sidebar_item("audio-volume-high-symbolic", "Sound", false, ()).key("sound"),
            ],
        )]);
        let card = card_list(views![
            switch_row("Night Light", true, ()).subtitle("Shift display colors"),
            slider(0.5, |_, _| ()).expand_width(),
            progress(paint::ACCENT, 0.6),
            level_bar(0.4, 1.0),
        ]);
        let banner = extra_banner.then(|| crate::banner("Pending notice").key("departing-banner"));
        let page =
            Page::scrolled(column![..banner, section("Display").content(card)].spacing(12.0))
                .title("Settings")
                .middle(view_switcher(["General", "Advanced", "About"], 0, |_| ()));
        let mut root_view = win
            .managed_window(
                Key::of("main"),
                WindowOptions::default(),
                Body::sidebar(sidebar, page),
                std::rc::Rc::clone(push),
                std::rc::Rc::new(|| {}),
                1.0,
            )
            .into_root();
        root_view.in_style(style);
        root_view
    }

    struct ResizeDrawHarness {
        drawn: crate::app::Drawn,
        root: crate::tree::Node<()>,
        gone: Vec<crate::tree::Node<()>>,
        showing: RecordingShowing,
        display: crate::display::Display,
        typesetter: meridian_text::Typesetter,
        style: meridian_style::Style,
    }

    impl ResizeDrawHarness {
        fn new(
            display: crate::display::Display,
            win: &crate::app_window::AppWindow,
            push: &std::rc::Rc<dyn Fn(crate::app_window::AppWindowMessage)>,
        ) -> Self {
            let showing = RecordingShowing::new(&display);
            let style = meridian_style::Style::new(meridian_style::Choices::default());
            let root = crate::tree::Node::new(build_resize_motion_root(win, push, &style, true));
            Self {
                drawn: crate::app::Drawn::default(),
                root,
                gone: Vec::new(),
                showing,
                display,
                typesetter: meridian_text::Typesetter::default(),
                style,
            }
        }

        fn update_and_draw(
            &mut self,
            win: &crate::app_window::AppWindow,
            push: &std::rc::Rc<dyn Fn(crate::app_window::AppWindowMessage)>,
            extra_banner: bool,
            size: (u32, u32),
        ) -> Vec<meridian_canvas::Edit> {
            let view = build_resize_motion_root(win, push, &self.style, extra_banner);
            self.root.update(view, &mut self.gone);
            self.showing.edits.borrow_mut().clear();
            let on = crate::app::On {
                surface: &self.showing,
                parent: None,
                size,
                content: crate::tree::Place {
                    x: 0.0,
                    y: 0.0,
                    width: size.0 as f32,
                    height: size.1 as f32,
                },
                solid: None,
                shows: true,
                track_arrivals: false,
                snap_layout: false,
                snap_on_resize: true,
            };
            let _ = self.drawn.draw(
                on,
                &mut self.root,
                &mut self.gone,
                None,
                &self.display,
                &mut self.typesetter,
                &self.style,
            );
            std::mem::take(&mut *self.showing.edits.borrow_mut())
        }
    }

    #[test]
    fn drawn_draw_snaps_layout_and_cancels_departing_on_surface_resize_while_preserving_fixed_size_motion()
     {
        use std::{cell::RefCell, rc::Rc};

        use meridian_canvas::{Channel, Edit};

        use crate::{
            About,
            app_window::{AppWindow, AppWindowMessage},
            display::Display,
            focus::touch_tests::spawn_loupe_stub_server,
        };

        let _loop = meridian_loop::Loop::new().expect("loop");
        let (client, _, server) = spawn_loupe_stub_server(meridian_canvas::WIRE_PROTOCOL_VERSION);
        let display = Display::from_socket(client).expect("display");
        let queue: Rc<RefCell<Vec<AppWindowMessage>>> = Rc::new(RefCell::new(Vec::new()));
        let push: Rc<dyn Fn(AppWindowMessage)> = {
            let q = Rc::clone(&queue);
            Rc::new(move |msg: AppWindowMessage| q.borrow_mut().push(msg))
        };
        let mut win = AppWindow::on_run(None, About::default(), &push);
        let mut harness = ResizeDrawHarness::new(display, &win, &push);

        win.update_changed(AppWindowMessage::Sized(900.0, 640.0));
        let _ = harness.update_and_draw(&win, &push, true, (900, 640));

        // Same-breakpoint resizes cancel departing views and emit zero Translation/Bounds animations.
        for (idx, &(w, h)) in [(740, 620), (820, 630), (920, 660)].iter().enumerate() {
            win.update_changed(AppWindowMessage::Sized(w as f32, h as f32));
            let edits = harness.update_and_draw(&win, &push, idx == 1, (w, h));
            let layout_anims: Vec<_> = edits
                .iter()
                .filter(|e| {
                    matches!(
                        e,
                        Edit::Animate(a)
                            if matches!(a.channel, Channel::Translation | Channel::Bounds)
                    )
                })
                .collect();
            assert!(
                layout_anims.is_empty(),
                "same-breakpoint resize to {w}x{h} must emit zero Translation/Bounds animations, got {layout_anims:?}"
            );
        }

        win.update_changed(AppWindowMessage::Sidebar);
        let toggle_edits = harness.update_and_draw(&win, &push, false, (920, 660));
        assert!(
            toggle_edits
                .iter()
                .any(|e| matches!(e, Edit::Animate(a) if a.channel == Channel::Translation)),
            "non-resize sidebar toggle must animate Translation"
        );

        win.update_changed(AppWindowMessage::Sidebar);
        let post_resize_toggle = harness.update_and_draw(&win, &push, false, (920, 660));
        assert!(
            post_resize_toggle
                .iter()
                .any(|e| matches!(e, Edit::Animate(a) if a.channel == Channel::Translation)),
            "fixed-size sidebar toggle after resize must still animate"
        );

        drop(harness);
        server.join().expect("server thread");
    }

    #[test]
    fn sidebar_breakpoint_resize_animates_slide_while_same_breakpoint_resize_snaps() {
        use std::{cell::RefCell, rc::Rc};

        use meridian_canvas::{Channel, Edit};

        use crate::{
            About,
            app_window::{AppWindow, AppWindowMessage},
            display::Display,
            focus::touch_tests::spawn_loupe_stub_server,
            view::Key,
        };

        let _loop = meridian_loop::Loop::new().expect("loop");
        let (client, _, server) = spawn_loupe_stub_server(meridian_canvas::WIRE_PROTOCOL_VERSION);
        let display = Display::from_socket(client).expect("display");
        let queue: Rc<RefCell<Vec<AppWindowMessage>>> = Rc::new(RefCell::new(Vec::new()));
        let push: Rc<dyn Fn(AppWindowMessage)> = {
            let q = Rc::clone(&queue);
            Rc::new(move |msg: AppWindowMessage| q.borrow_mut().push(msg))
        };
        let mut win = AppWindow::on_run(None, About::default(), &push);
        let mut harness = ResizeDrawHarness::new(display, &win, &push);

        win.update_changed(AppWindowMessage::Sized(900.0, 640.0));
        let _ = harness.update_and_draw(&win, &push, true, (900, 640));

        // Same-breakpoint resize stays snapped with zero Translation/Bounds animations.
        win.update_changed(AppWindowMessage::Sized(740.0, 620.0));
        let same_edits = harness.update_and_draw(&win, &push, false, (740, 620));
        let same_layout_anims: Vec<_> = same_edits
            .iter()
            .filter(|e| {
                matches!(
                    e,
                    Edit::Animate(a)
                        if matches!(a.channel, Channel::Translation | Channel::Bounds)
                )
            })
            .collect();
        assert!(
            same_layout_anims.is_empty(),
            "same-breakpoint resize must snap without Translation/Bounds animations: {same_layout_anims:?}"
        );

        let sidebar_id =
            find_group_id_by_key(&harness.root, Key::of("sidebar")).expect("sidebar group id");

        // Crossing wide -> narrow animates sidebar Translation (to -width) and Opacity (to 0).
        win.update_changed(AppWindowMessage::Sized(520.0, 580.0));
        let hide_edits = harness.update_and_draw(&win, &push, false, (520, 580));
        assert!(
            hide_edits.iter().any(|e| matches!(
                e,
                Edit::Animate(a)
                    if a.node == sidebar_id
                        && a.channel == Channel::Translation
                        && a.target[0] < -100.0
            )),
            "wide -> narrow resize must animate sidebar Translation off-screen: {hide_edits:?}"
        );
        assert!(
            hide_edits.iter().any(|e| matches!(
                e,
                Edit::Animate(a)
                    if a.node == sidebar_id
                        && a.channel == Channel::Opacity
                        && a.target[0].abs() < 1e-4
            )),
            "wide -> narrow resize must animate sidebar Opacity to 0: {hide_edits:?}"
        );

        // Crossing narrow -> wide animates sidebar Translation back to 0 and Opacity back to 1.
        win.update_changed(AppWindowMessage::Sized(660.0, 600.0));
        let show_edits = harness.update_and_draw(&win, &push, false, (660, 600));
        assert!(
            show_edits.iter().any(|e| matches!(
                e,
                Edit::Animate(a)
                    if a.node == sidebar_id
                        && a.channel == Channel::Translation
                        && a.target[0].abs() < 1e-4
            )),
            "narrow -> wide resize must animate sidebar Translation back to 0: {show_edits:?}"
        );
        assert!(
            show_edits.iter().any(|e| matches!(
                e,
                Edit::Animate(a)
                    if a.node == sidebar_id
                        && a.channel == Channel::Opacity
                        && (a.target[0] - 1.0).abs() < 1e-4
            )),
            "narrow -> wide resize must animate sidebar Opacity back to 1: {show_edits:?}"
        );

        drop(harness);
        server.join().expect("server thread");
    }

    fn find_group_id_by_key<M>(
        node: &crate::tree::Node<M>,
        key: crate::view::Key,
    ) -> Option<meridian_canvas::NodeId> {
        if node.key == Some(key) {
            return node.sent.group.as_ref().map(|(id, _)| *id);
        }
        node.children
            .iter()
            .find_map(|child| find_group_id_by_key(child, key))
    }

    #[test]
    fn tooltip_popup_follows_app_glass_setting() {
        use super::tooltips;
        use crate::{
            WidgetAccess,
            tree::{Node, Rest},
            view::empty,
        };
        use meridian_style::{Choices, Scheme, Style};

        let mut node = Node::new(empty::<()>().tooltip("Preferences"));
        node.rest = Some(Rest::Long);
        for scheme in [Scheme::Light, Scheme::Dark] {
            let on = Style::new(Choices {
                scheme,
                app: true,
                glass: true,
                glass_apps: true,
                ..Choices::default()
            });
            let off = Style::new(Choices {
                scheme,
                app: true,
                glass: true,
                glass_apps: false,
                ..Choices::default()
            });
            tooltips(&mut node, &on);
            let tip_on = node.tooltip.as_ref().expect("tooltip built when resting");
            assert!(
                tip_on.root.look.glass.is_some(),
                "tooltip must emit glass when app_glass() is ON ({scheme:?})"
            );
            tooltips(&mut node, &off);
            let tip_off = node.tooltip.as_ref().expect("tooltip kept when resting");
            assert!(
                tip_off.root.look.glass.is_none(),
                "tooltip must emit zero glass when app_glass() is OFF ({scheme:?})"
            );
        }
    }

    #[test]
    fn ensure_popup_inherits_parent_motion_pace_before_first_draw() {
        use meridian_style::{Choices, Style};
        use meridian_text::Typesetter;

        use crate::{
            app::{Drawn, drawn::DrawContext},
            display::Display,
            surface::{Parent, WindowOptions, WindowSurface},
        };

        let _loop = meridian_loop::Loop::new().expect("loop");
        let (client, _grabs, server) = spawn_popup_stub_server();
        let display = Display::from_socket(client).expect("display");
        let window = WindowSurface::new(&display, &WindowOptions::default(), (0, 0), (0, 0), None);
        let style = Style::new(Choices::default());
        let mut typesetter = Typesetter::default();

        for (slot, pace) in [
            (
                1_u8,
                crate::draw::Pace {
                    speed: 2.5,
                    reduced: false,
                },
            ),
            (
                2_u8,
                crate::draw::Pace {
                    speed: 1.5,
                    reduced: true,
                },
            ),
            (
                3_u8,
                crate::draw::Pace {
                    speed: f64::INFINITY,
                    reduced: false,
                },
            ),
        ] {
            let mut drawn = Drawn::default();
            drawn.set_pace(pace);
            let mut popover = dismissible_popover(slot, true);
            let mut ctx = DrawContext {
                display: &display,
                typesetter: &mut typesetter,
                style: &style,
                parent_size: (400, 300),
                scale: 1.0,
            };
            let (popup, _) = drawn.ensure_popup(
                Parent::Window(&window),
                test_node_id(u32::from(slot)),
                (20, 20, 40, 24),
                &mut popover,
                &mut ctx,
            );
            assert_eq!(popup.drawn.fingers.motion_pace(), pace);
            drop(drawn);
        }

        drop(window);
        drop(display);
        server.join().expect("server thread");
    }

    #[test]
    fn content_sized_surface_growth_keeps_animated_sibling_translations() {
        use meridian_canvas::{Channel, Edit};
        use meridian_motion::Spring;
        use meridian_style::{Choices, Style};
        use meridian_text::Typesetter;

        use crate::{
            Widget, WidgetLayout, WidgetMotion,
            app::{Drawn, On},
            column,
            display::Display,
            empty,
            focus::touch_tests::spawn_loupe_stub_server,
            tree::{Node, Place},
        };

        let _loop = meridian_loop::Loop::new().expect("loop");
        let (client, _, server) = spawn_loupe_stub_server(meridian_canvas::WIRE_PROTOCOL_VERSION);
        let display = Display::from_socket(client).expect("display");
        let style = Style::new(Choices::default());
        let mut typesetter = Typesetter::default();
        let showing = RecordingShowing::new(&display);
        let mut drawn = Drawn::default();
        let mut gone = Vec::new();

        let one: crate::View<()> = column![
            empty()
                .min_size(300.0, 80.0)
                .key(1_u32)
                .animate(Spring::SWIFT)
        ]
        .into();
        let mut root = Node::new(one);
        let first_on = On {
            surface: &showing,
            parent: None,
            size: (300, 80),
            content: Place {
                x: 0.0,
                y: 0.0,
                width: 300.0,
                height: 80.0,
            },
            solid: None,
            shows: true,
            track_arrivals: false,
            snap_layout: false,
            snap_on_resize: false,
        };
        let _ = drawn.draw(
            first_on,
            &mut root,
            &mut gone,
            None,
            &display,
            &mut typesetter,
            &style,
        );

        let two: crate::View<()> = column![
            empty()
                .min_size(300.0, 80.0)
                .key(2_u32)
                .animate(Spring::SWIFT),
            empty()
                .min_size(300.0, 80.0)
                .key(1_u32)
                .animate(Spring::SWIFT),
        ]
        .into();
        root.update(two, &mut gone);
        showing.edits.borrow_mut().clear();
        let grown_on = On {
            size: (300, 160),
            content: Place {
                x: 0.0,
                y: 0.0,
                width: 300.0,
                height: 160.0,
            },
            ..first_on
        };
        let _ = drawn.draw(
            grown_on,
            &mut root,
            &mut gone,
            None,
            &display,
            &mut typesetter,
            &style,
        );
        let edits = std::mem::take(&mut *showing.edits.borrow_mut());
        assert!(
            edits.iter().any(
                |edit| matches!(edit, Edit::Animate(anim) if anim.channel == Channel::Translation)
            ),
            "content-sized growth must let animated siblings glide to their new position: {edits:?}"
        );

        drop(drawn);
        drop(showing);
        drop(display);
        server.join().expect("server thread");
    }

    #[test]
    fn style_tone_change_snaps_recolor_fills_borders_and_text_atomically() {
        use meridian_canvas::{Channel, Edit, NodeData};
        use meridian_motion::Spring;
        use meridian_style::{Choices, Scheme, Style};
        use meridian_text::Typesetter;

        use crate::{
            Widget, WidgetLayout, WidgetLook, WidgetMotion,
            app::{Drawn, On},
            display::Display,
            focus::touch_tests::spawn_loupe_stub_server,
            tree::{Node, Place},
        };

        let _loop = meridian_loop::Loop::new().expect("loop");
        let (client, _, server) = spawn_loupe_stub_server(meridian_canvas::WIRE_PROTOCOL_VERSION);
        let display = Display::from_socket(client).expect("display");
        let untinted = Style::new(Choices {
            scheme: Scheme::Dark,
            surface_tint: 0.0,
            ..Choices::default()
        });
        let tinted = Style::new(Choices {
            scheme: Scheme::Dark,
            accent: 0x3584e4,
            surface_tint: 1.0,
            ..Choices::default()
        });
        let make = |style: &Style| -> crate::View<()> {
            crate::overlay![crate::label("Surface").foreground(style.card.foreground)]
                .min_size(180.0, 44.0)
                .background(style.card.background)
                .border(1.0, style.card.rim)
                .color_transition(Spring::QUICK)
                .key("card")
                .into()
        };

        let mut typesetter = Typesetter::default();
        let showing = RecordingShowing::new(&display);
        let mut drawn = Drawn::default();
        let mut gone = Vec::new();
        let mut root = Node::new(make(&untinted).styled_in(&untinted));
        let on = On {
            surface: &showing,
            parent: None,
            size: (240, 80),
            content: Place {
                x: 0.0,
                y: 0.0,
                width: 240.0,
                height: 80.0,
            },
            solid: None,
            shows: true,
            track_arrivals: false,
            snap_layout: false,
            snap_on_resize: false,
        };
        let _ = drawn.draw(
            on,
            &mut root,
            &mut gone,
            None,
            &display,
            &mut typesetter,
            &untinted,
        );

        root.update(make(&tinted).styled_in(&tinted), &mut gone);
        showing.edits.borrow_mut().clear();
        let _ = drawn.draw(
            on,
            &mut root,
            &mut gone,
            None,
            &display,
            &mut typesetter,
            &tinted,
        );
        let edits = std::mem::take(&mut *showing.edits.borrow_mut());
        assert!(
            !edits
                .iter()
                .any(|edit| matches!(edit, Edit::Animate(anim) if anim.channel == Channel::Color)),
            "style tone change must commit colors atomically without gliding Channel::Color: {edits:?}"
        );
        let close = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-4);
        assert!(
            edits.iter().any(|edit| matches!(
                edit,
                Edit::Node {
                    node: NodeData::Rectangle(rect),
                    ..
                } if close(rect.color, tinted.card.background)
                    && rect.border.is_some_and(|b| close(b.color, tinted.card.rim))
            )),
            "style tone change must emit new fill and border together in one Edit::Node: {edits:?}"
        );

        drop(drawn);
        drop(showing);
        drop(display);
        server.join().expect("server thread");
    }

    struct ViewDrawHarness {
        drawn: crate::app::Drawn,
        root: crate::tree::Node<()>,
        gone: Vec<crate::tree::Node<()>>,
        showing: RecordingShowing,
        display: crate::display::Display,
        typesetter: meridian_text::Typesetter,
        server: Option<std::thread::JoinHandle<()>>,
    }

    impl ViewDrawHarness {
        fn new(view: crate::View<()>, style: &meridian_style::Style) -> Self {
            use crate::{display::Display, focus::touch_tests::spawn_loupe_stub_server};

            let (client, _, server) =
                spawn_loupe_stub_server(meridian_canvas::WIRE_PROTOCOL_VERSION);
            let display = Display::from_socket(client).expect("display");
            let showing = RecordingShowing::new(&display);
            let root = crate::tree::Node::new(view.styled_in(style));
            Self {
                drawn: crate::app::Drawn::default(),
                root,
                gone: Vec::new(),
                showing,
                display,
                typesetter: meridian_text::Typesetter::default(),
                server: Some(server),
            }
        }

        fn draw_at(
            &mut self,
            view: Option<crate::View<()>>,
            size: (u32, u32),
            style: &meridian_style::Style,
        ) -> Vec<meridian_canvas::Edit> {
            if let Some(view) = view {
                self.root.update(view.styled_in(style), &mut self.gone);
            }
            self.showing.edits.borrow_mut().clear();
            let on = crate::app::On {
                surface: &self.showing,
                parent: None,
                size,
                content: crate::tree::Place {
                    x: 0.0,
                    y: 0.0,
                    width: size.0 as f32,
                    height: size.1 as f32,
                },
                solid: None,
                shows: true,
                track_arrivals: false,
                snap_layout: false,
                snap_on_resize: true,
            };
            let _ = self.drawn.draw(
                on,
                &mut self.root,
                &mut self.gone,
                None,
                &self.display,
                &mut self.typesetter,
                style,
            );
            std::mem::take(&mut *self.showing.edits.borrow_mut())
        }

        fn finish(mut self) {
            let server = self.server.take();
            drop(self);
            if let Some(server) = server {
                server.join().expect("server thread");
            }
        }
    }

    fn has_channel_animation(
        edits: &[meridian_canvas::Edit],
        channel: meridian_canvas::Channel,
    ) -> bool {
        edits.iter().any(
            |edit| matches!(edit, meridian_canvas::Edit::Animate(anim) if anim.channel == channel),
        )
    }

    #[test]
    fn lazy_grid_column_reflow_animates_on_resize_while_same_column_resize_snaps() {
        use meridian_canvas::Channel;
        use meridian_style::{Choices, Style};

        use crate::{Widget, WidgetLayout, empty, lazy_grid, scroll, view::Axis};

        let _loop = meridian_loop::Loop::new().expect("loop");
        let style = Style::new(Choices::default());
        let make = || -> crate::View<()> {
            scroll(
                Axis::Down,
                lazy_grid(4, 12, (140.0, 90.0), |index| {
                    empty().min_size(140.0, 90.0).key(index)
                })
                .fit_columns(1, 6)
                .spacing(12.0),
            )
            .expand()
            .into()
        };

        let mut harness = ViewDrawHarness::new(make(), &style);
        let _ = harness.draw_at(None, (640, 480), &style);

        // 1px..20px resize keeping 4 columns must snap without layout animations.
        let same_cols = harness.draw_at(Some(make()), (620, 480), &style);
        assert!(
            !has_channel_animation(&same_cols, Channel::Translation)
                && !has_channel_animation(&same_cols, Channel::Bounds),
            "same-column LazyGrid resize must snap: {same_cols:?}"
        );

        // Crossing from 4 -> 3 columns must smoothly animate kept cells' positions.
        let reflow = harness.draw_at(Some(make()), (440, 480), &style);
        assert!(
            has_channel_animation(&reflow, Channel::Translation),
            "column-count change on LazyGrid resize must animate Translation: {reflow:?}"
        );

        harness.finish();
    }

    #[test]
    fn form_row_trailing_to_stacked_reflow_animates_on_resize_while_steady_resize_snaps() {
        use meridian_canvas::Channel;
        use meridian_style::{Choices, Style};

        use crate::{WidgetLayout, list_row, section, sections, slider};

        let _loop = meridian_loop::Loop::new().expect("loop");
        let style = Style::new(Choices::default());
        let make = || -> crate::View<()> {
            sections([section("Glass").rows([list_row("App Glass Clarity")
                .subtitle("Controls how frosted floating app surfaces appear over content")
                .in_form()
                .suffix(slider(0.25, |_, _| ()))])])
            .expand()
            .into()
        };

        let mut harness = ViewDrawHarness::new(make(), &style);
        let _ = harness.draw_at(None, (640, 400), &style);

        // Steady resize keeping Trailing layout must snap.
        let steady = harness.draw_at(Some(make()), (620, 400), &style);
        assert!(
            !has_channel_animation(&steady, Channel::Translation)
                && !has_channel_animation(&steady, Channel::Bounds),
            "steady Fitted::Form resize within Trailing must snap: {steady:?}"
        );

        // Crossing into Stacked layout must animate the reflow.
        let stacked = harness.draw_at(Some(make()), (340, 400), &style);
        assert!(
            has_channel_animation(&stacked, Channel::Translation)
                || has_channel_animation(&stacked, Channel::Bounds),
            "Trailing -> Stacked Fitted::Form resize must animate reflow: {stacked:?}"
        );

        harness.finish();
    }

    #[test]
    fn transition_on_resize_allows_entering_and_leaving_fade_while_plain_resize_snaps() {
        use meridian_canvas::{Channel, Edit};
        use meridian_motion::Spring;
        use meridian_style::{Choices, Style};

        use crate::{Widget, WidgetLayout, WidgetMotion, column, empty, label, view::Key};

        let _loop = meridian_loop::Loop::new().expect("loop");
        let style = Style::new(Choices::default());
        let make = |show_opt_in: bool, show_plain: bool| -> crate::View<()> {
            let opted = column![
                ..show_opt_in.then(|| label("Filter bar")
                    .min_size(120.0, 32.0)
                    .fade_transition(Spring::QUICK)
                    .key("opt-in-banner")),
                empty().min_size(120.0, 40.0).key("opt-in-body"),
            ]
            .transition_on_resize(Spring::QUICK, show_opt_in)
            .key("opt-in-box");
            let plain = column![
                ..show_plain.then(|| label("Plain bar")
                    .min_size(120.0, 32.0)
                    .fade_transition(Spring::QUICK)
                    .key("plain-banner")),
                empty().min_size(120.0, 40.0).key("plain-body"),
            ]
            .key("plain-box");
            column![opted, plain].spacing(8.0).expand().into()
        };

        let mut harness = ViewDrawHarness::new(make(false, true), &style);
        let _ = harness.draw_at(None, (600, 300), &style);

        // Same key on resize snaps with zero animations.
        let same = harness.draw_at(Some(make(false, true)), (590, 300), &style);
        assert!(
            !has_channel_animation(&same, Channel::Translation)
                && !has_channel_animation(&same, Channel::Opacity),
            "unchanged transition_on_resize key on resize must snap: {same:?}"
        );

        // Key flip on resize fades in the opted-in banner and slides its sibling,
        // while the plain sibling drops its banner immediately without fading out.
        let plain_banner_id =
            find_group_id_by_key(&harness.root, Key::of("plain-banner")).expect("plain banner id");
        let enter = harness.draw_at(Some(make(true, false)), (520, 300), &style);
        let opt_in_banner_id = find_group_id_by_key(&harness.root, Key::of("opt-in-banner"))
            .expect("opt-in banner id");
        assert!(
            enter.iter().any(|edit| matches!(
                edit,
                Edit::Animate(anim)
                    if anim.node == opt_in_banner_id
                        && anim.channel == Channel::Opacity
                        && (anim.target[0] - 1.0).abs() < 1e-4
            )),
            "entering child inside active transition_on_resize must fade in: {enter:?}"
        );
        assert!(
            has_channel_animation(&enter, Channel::Translation),
            "sibling inside active transition_on_resize must glide Translation: {enter:?}"
        );
        assert!(
            !enter.iter().any(|edit| matches!(
                edit,
                Edit::Animate(anim)
                    if anim.node == plain_banner_id && anim.channel == Channel::Opacity
            )),
            "leaving child outside transition_on_resize must cancel immediately: {enter:?}"
        );

        // Key flip back on resize fades out the opted-in banner cleanly.
        let leave = harness.draw_at(Some(make(false, false)), (600, 300), &style);
        assert!(
            leave.iter().any(|edit| matches!(
                edit,
                Edit::Animate(anim)
                    if anim.node == opt_in_banner_id
                        && anim.channel == Channel::Opacity
                        && anim.target[0].abs() < 1e-4
            )),
            "leaving child inside active transition_on_resize must fade out to 0: {leave:?}"
        );

        harness.finish();
    }

    fn build_corner_morph_view(
        win: &crate::app_window::AppWindow,
        noop: &std::rc::Rc<dyn Fn(crate::app_window::AppWindowMessage)>,
        style: &meridian_style::Style,
    ) -> crate::View<()> {
        use meridian_canvas::Point;
        use meridian_style::Tier;

        use crate::{
            Body, Page, Widget, WidgetLayout, WidgetLook, column, empty,
            surface::WindowOptions,
            view::{BoxShadow, Key, WidgetMaterial},
        };

        let content = column![
            crate::overlay![crate::label("Card")]
                .min_size(120.0, 40.0)
                .background(style.card.background)
                .box_shadow(BoxShadow {
                    offset: Point { x: 0.0, y: 2.0 },
                    blur: 8.0,
                    spread: 0.0,
                    color: [0.0, 0.0, 0.0, 0.25],
                    inset: false,
                })
                .radius(12.0)
                .clip()
                .key("rounded-card"),
            empty()
                .min_size(120.0, 40.0)
                .tier_glass(Tier::Card)
                .radius(12.0)
                .key("positive-glass"),
            empty()
                .min_size(120.0, 40.0)
                .tier_glass(Tier::Card)
                .radii([
                    12.0 * style.corner_scale,
                    -12.0,
                    12.0 * style.corner_scale,
                    12.0 * style.corner_scale,
                ])
                .key("flare-glass"),
        ]
        .spacing(8.0);
        win.managed_window(
            Key::of("corners-main"),
            WindowOptions::default(),
            Body::page(Page::new(content).title("Corners")),
            std::rc::Rc::clone(noop),
            std::rc::Rc::new(|| {}),
            style.corner_scale,
        )
        .into_root()
    }

    #[test]
    fn corner_scale_change_emits_radii_animations_for_rounded_nodes_and_glides_inset() {
        use std::rc::Rc;

        use meridian_canvas::{Channel, Edit, NodeData};
        use meridian_style::{Choices, Style};

        use crate::{
            About,
            app_window::{AppWindow, AppWindowMessage},
        };

        let _loop = meridian_loop::Loop::new().expect("loop");
        let base_choices = Choices {
            glass: true,
            app: true,
            glass_apps: true,
            ..Choices::default()
        };
        let default_style = Style::new(Choices {
            corner_scale: 1.0,
            ..base_choices
        });
        let large_style = Style::new(Choices {
            corner_scale: 1.5,
            ..base_choices
        });
        let noop: Rc<dyn Fn(AppWindowMessage)> = Rc::new(|_| {});
        let mut win = AppWindow::on_run(None, About::default(), &noop);
        win.update_changed(AppWindowMessage::Sized(640.0, 480.0));

        let mut harness = ViewDrawHarness::new(
            build_corner_morph_view(&win, &noop, &default_style),
            &default_style,
        );
        let initial = harness.draw_at(None, (640, 480), &default_style);

        let kind_by_id: std::collections::HashMap<_, _> = initial
            .iter()
            .filter_map(|edit| match edit {
                Edit::Node { id, node } => Some((
                    *id,
                    match node {
                        NodeData::Group(_) => "group",
                        NodeData::Rectangle(_) => "rect",
                        NodeData::Shadow(_) => "shadow",
                        NodeData::Glass(_) => "glass",
                        _ => "other",
                    },
                )),
                _ => None,
            })
            .collect();

        let morph = harness.draw_at(
            Some(build_corner_morph_view(&win, &noop, &large_style)),
            (640, 480),
            &large_style,
        );
        let radii_anims: Vec<_> = morph
            .iter()
            .filter_map(|edit| match edit {
                Edit::Animate(anim) if anim.channel == Channel::Radii => Some(anim),
                _ => None,
            })
            .collect();
        assert!(
            !radii_anims.is_empty(),
            "corner_scale change must emit Channel::Radii animations"
        );
        assert!(
            radii_anims
                .iter()
                .all(|anim| anim.target.iter().all(|&v| v >= 0.0)),
            "Channel::Radii must skip negative glass flare radii: {radii_anims:?}"
        );
        let animated_kinds: std::collections::HashSet<&str> = radii_anims
            .iter()
            .filter_map(|anim| kind_by_id.get(&anim.node).copied())
            .collect();
        for expected in ["group", "rect", "shadow", "glass"] {
            assert!(
                animated_kinds.contains(expected),
                "expected Channel::Radii animation on {expected} node, got {animated_kinds:?}"
            );
        }
        assert!(
            has_channel_animation(&morph, Channel::Translation)
                || has_channel_animation(&morph, Channel::Bounds),
            "corner_scale change must glide window_inset layout shifts: {morph:?}"
        );

        harness.finish();
    }
}
