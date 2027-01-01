use std::{hash::Hash, time::Instant};

use meridian_style::Style;
use meridian_text::Typesetter;
use xkbcommon::xkb;

use super::{Driver, Laid};
use crate::{
    access,
    app::Component,
    draw::unseen,
    focus::{Clip, Focus},
    seat::Input,
    tree::{Node, Shown},
    view::{Key, Keystroke, Keysym, Modifiers, ScrollBounds},
};

impl<C: Component + 'static> Driver<C> {
    /// Dispatches a keyboard shortcut or key press written in accelerator
    /// syntax (such as `"<Control>s"`, `"<Primary>n"`, `"Tab"`, or `"Escape"`)
    /// on the active surface, and settles.
    ///
    /// # Panics
    ///
    /// No surface is open, or `accelerator` is not a valid accelerator string.
    pub fn shortcut(&mut self, accelerator: &str) {
        assert!(!self.surfaces.is_empty(), "shortcut: no open surface");
        let keystroke = parse_shortcut(accelerator);
        let at = self
            .surfaces
            .iter()
            .position(|laid| laid.focus.focused().is_some())
            .unwrap_or(0);
        let mut told = Vec::new();
        let (clip, popover_changed) = {
            let laid = &mut self.surfaces[at];
            if let Some((clip, changed)) =
                popover_shortcut(laid, &keystroke, &mut self.typesetter, &mut told)
            {
                (clip, changed)
            } else {
                (
                    laid.focus
                        .key(&mut laid.root, &keystroke, &mut self.typesetter, &mut told),
                    false,
                )
            }
        };
        self.apply_clip(at, clip, &mut told);
        if let Some(primary) = self.surfaces[at].focus.take_primary() {
            self.primary_text = Some(primary);
        }
        let changed = popover_changed
            || self.apply_focus_pressed(at)
            || self.drain_text_actions(at, &mut told);
        if changed {
            self.relayout(at);
        }
        self.inbox.borrow_mut().extend(told);
        self.settle();
    }

    pub(super) fn apply_clip(&mut self, at: usize, clip: Option<Clip>, told: &mut Vec<C::Message>) {
        match clip {
            Some(Clip::Copy(text)) => {
                self.clipboard_text = Some(text);
                self.sync_clipboard_presence();
            }
            Some(Clip::Primary(text)) => self.primary_text = Some(text),
            Some(Clip::Paste(id)) => {
                if let Some(text) = self.clipboard_text.clone() {
                    self.paste_into(at, id, &text, told);
                }
            }
            Some(Clip::PastePrimary(id)) => {
                if let Some(text) = self.primary_text.clone() {
                    self.paste_into(at, id, &text, told);
                }
            }
            None => {}
        }
    }

    fn paste_into(
        &mut self,
        at: usize,
        id: meridian_canvas::NodeId,
        text: &str,
        told: &mut Vec<C::Message>,
    ) {
        let laid = &mut self.surfaces[at];
        let pasted = crate::entry::Secret::from(text);
        if let Some(anchor_id) = topmost_popover_id(&laid.root)
            && let Some((focused_anchor, focus)) = &mut laid.popover_focus
            && *focused_anchor == anchor_id
            && let Some(anchor) = crate::app::anchor_of(&mut laid.root, anchor_id)
            && let Some(popover) = &mut anchor.popover
        {
            focus.paste(&mut popover.root, id, &pasted, told);
        } else {
            laid.focus.paste(&mut laid.root, id, &pasted, told);
        }
    }

    pub(super) fn drain_text_actions(&mut self, at: usize, told: &mut Vec<C::Message>) -> bool {
        let actions = std::mem::take(&mut *self.surfaces[at].text_actions.borrow_mut());
        if actions.is_empty() {
            return false;
        }
        for (id, action) in actions {
            let clip = {
                let laid = &mut self.surfaces[at];
                laid.focus
                    .perform_text_action(&mut laid.root, id, action, told)
            };
            self.apply_clip(at, clip, told);
            if let Some(primary) = self.surfaces[at].focus.take_primary() {
                self.primary_text = Some(primary);
            }
        }
        true
    }

    /// Scrolls the first scrollable view on the active surface by `by` logical
    /// pixels (positive scrolls forward, negative scrolls back), re-lays out,
    /// and settles.
    ///
    /// # Panics
    ///
    /// No scrollable view exists in the current tree.
    pub fn scroll(&mut self, by: f32) {
        let mut told = Vec::new();
        let mut scrolled_at = None;
        for (at, laid) in self.surfaces.iter_mut().enumerate() {
            if apply_first_scroll(&mut laid.root, by, &mut told) {
                scrolled_at = Some(at);
                break;
            }
        }
        let Some(at) = scrolled_at else {
            panic!("scroll: no scrollable view in the current tree");
        };
        self.relayout(at);
        self.inbox.borrow_mut().extend(told);
        self.settle();
    }

    /// Scrolls the scrollable view associated with `name` (either `name`
    /// itself, a scrollable descendant inside it, or its nearest scrollable
    /// ancestor) by `by` logical pixels, re-lays out, and settles.
    ///
    /// # Panics
    ///
    /// No view, or more than one, is called `name`, or no scrollable view
    /// encloses or lies inside it.
    pub fn scroll_in(&mut self, name: &str, by: f32) {
        let (at, target, _) = self.only("scroll_in", name, None, None);
        let target_ptr = access::view_of(&self.surfaces[at].root, target).map_or_else(
            || panic!("scroll_in: view {name:?} is not in the laid-out tree"),
            std::ptr::from_ref,
        );
        let mut told = Vec::new();
        let ok = apply_scroll_for_target(&mut self.surfaces[at].root, target_ptr, by, &mut told);
        assert!(
            ok,
            "scroll_in: view {name:?} has no enclosing or nested scrollable view"
        );
        self.relayout(at);
        self.inbox.borrow_mut().extend(told);
        self.settle();
    }

    /// Moves the pointer to `(x, y)` on the primary surface and settles.
    pub fn pointer_move(&mut self, x: f32, y: f32) {
        self.dispatch_pointer(&Input::Moved {
            by: crate::Finger::Pointer,
            x,
            y,
        });
    }

    /// Presses the primary pointer button at `(x, y)` on the primary surface and settles.
    pub fn pointer_down(&mut self, x: f32, y: f32) {
        self.dispatch_pointer(&Input::Down {
            by: crate::Finger::Pointer,
            x,
            y,
            keys: Modifiers::default(),
        });
    }

    /// Releases the primary pointer button on the primary surface and settles.
    pub fn pointer_up(&mut self) {
        self.dispatch_pointer(&Input::Up {
            by: crate::Finger::Pointer,
        });
    }

    /// Moves the pointer off the primary surface and settles.
    pub fn pointer_leave(&mut self) {
        self.dispatch_pointer(&Input::Left);
    }

    /// Clicks the primary pointer button at `(x, y)` on the primary surface and settles.
    pub fn click_at(&mut self, x: f32, y: f32) {
        self.pointer_move(x, y);
        self.pointer_down(x, y);
        self.pointer_up();
    }

    /// Presses at `from`, drags to `to`, releases on the primary surface, and settles.
    pub fn drag_pointer(&mut self, from: (f32, f32), to: (f32, f32)) {
        self.pointer_move(from.0, from.1);
        self.pointer_down(from.0, from.1);
        self.pointer_move(to.0, to.1);
        self.pointer_up();
    }

    /// Clicks the secondary pointer button at `(x, y)` on the primary surface and settles.
    pub fn secondary_click_at(&mut self, x: f32, y: f32) {
        self.pointer_move(x, y);
        self.dispatch_pointer(&Input::Secondary { x, y });
        self.dispatch_pointer(&Input::SecondaryUp { x, y });
    }

    /// Clicks the middle pointer button at `(x, y)` on the primary surface and settles.
    pub fn middle_click_at(&mut self, x: f32, y: f32) {
        self.pointer_move(x, y);
        self.dispatch_pointer(&Input::Middle { x, y });
    }

    /// Active pointer cursor shape on the primary surface, if the pointer is inside it.
    #[must_use]
    pub fn cursor(&self) -> Option<crate::Cursor> {
        self.surfaces
            .first()
            .and_then(|laid| laid.fingers.cursor(&laid.root))
    }

    /// Drawn background rectangle of the visible node keyed `key` (with `rect`
    /// in surface coordinates), if it currently paints a background or border.
    #[must_use]
    pub fn drawn_background_of_key(&self, key: impl Hash) -> Option<meridian_canvas::Rectangle> {
        let key = Key::of(key);
        self.surfaces.iter().find_map(|laid| {
            find_node_of_key(&laid.root, crate::input::Frame::SURFACE, key)
                .and_then(|(node, frame)| background_at(node, frame))
        })
    }

    /// Drawn glass node of the visible node keyed `key` (with `rect` in
    /// surface coordinates), if it currently paints glass.
    #[must_use]
    pub fn drawn_glass_of_key(&self, key: impl Hash) -> Option<meridian_canvas::Glass> {
        let key = Key::of(key);
        self.surfaces.iter().find_map(|laid| {
            find_node_of_key(&laid.root, crate::input::Frame::SURFACE, key)
                .and_then(|(node, frame)| glass_at(node, frame))
        })
    }

    /// Drawn `(outer_rim, inner_rim)` nodes of the visible node keyed `key`
    /// (with each `rect` in surface coordinates).
    #[must_use]
    pub fn drawn_rims_of_key(
        &self,
        key: impl Hash,
    ) -> (Option<meridian_canvas::Rim>, Option<meridian_canvas::Rim>) {
        let key = Key::of(key);
        self.surfaces
            .iter()
            .find_map(|laid| {
                find_node_of_key(&laid.root, crate::input::Frame::SURFACE, key).map(
                    |(node, frame)| {
                        (
                            rim_at(node.sent.outer_rim.as_ref(), frame),
                            rim_at(node.sent.inner_rim.as_ref(), frame),
                        )
                    },
                )
            })
            .unwrap_or((None, None))
    }

    /// Drawn background rectangles across open surfaces and popovers (with each
    /// `rect` in surface coordinates), in pre-order.
    #[must_use]
    pub fn drawn_backgrounds(&self) -> Vec<meridian_canvas::Rectangle> {
        let mut out = Vec::new();
        for laid in &self.surfaces {
            collect_backgrounds(&laid.root, crate::input::Frame::SURFACE, &mut out);
        }
        out
    }

    /// Presses touch contact `id` at `(x, y)` on the primary surface at `at` and settles.
    pub fn touch_down(&mut self, id: i32, x: f32, y: f32, at: Instant) {
        self.touch_event(
            &Input::Down {
                by: crate::Finger::Touch(id),
                x,
                y,
                keys: Modifiers::default(),
            },
            at,
        );
    }

    /// Moves touch contact `id` to `(x, y)` on the primary surface at `at` and settles.
    pub fn touch_move(&mut self, id: i32, x: f32, y: f32, at: Instant) {
        self.touch_event(
            &Input::Moved {
                by: crate::Finger::Touch(id),
                x,
                y,
            },
            at,
        );
    }

    /// Releases touch contact `id` on the primary surface at `at` and settles.
    pub fn touch_up(&mut self, id: i32, at: Instant) {
        self.touch_event(
            &Input::Up {
                by: crate::Finger::Touch(id),
            },
            at,
        );
    }

    /// Cancels all active touch contacts on the primary surface at `at` and settles.
    pub fn touch_cancel(&mut self, at: Instant) {
        self.touch_event(&Input::Cancelled, at);
    }

    pub(crate) fn touch_event(&mut self, input: &Input, at: Instant) {
        assert!(!self.surfaces.is_empty(), "touch: no open surface");
        let mut told = Vec::new();
        let clip = {
            let laid = &mut self.surfaces[0];
            let style = Some(&self.style);
            let (consumed, clip) =
                dispatch_driver_touch(laid, input, at, &mut self.typesetter, style, &mut told);
            if consumed == crate::focus::TouchConsume::PassThrough {
                if let Input::Focused(on) = *input {
                    laid.focus.keyboard(on);
                } else if let Input::Down { by, x, y, keys } = *input {
                    crate::input::pressed_within(
                        &laid.root,
                        crate::input::Frame::SURFACE,
                        (x, y),
                        &mut told,
                    );
                    laid.focus.pressed(
                        &mut laid.root,
                        (x, y),
                        by == crate::Finger::Pointer,
                        keys.shift,
                        at,
                        &mut self.typesetter,
                    );
                }
                let mut lifts = Vec::new();
                let _ = laid
                    .fingers
                    .take(&mut laid.root, input, at, at, &mut told, &mut lifts);
            }
            laid.felt.append(&mut laid.fingers.felt);
            laid.felt.extend(laid.focus.take_touch_felt());
            laid.fingers.mark(&mut laid.root);
            laid.focus.tell(&mut laid.root, &mut told);
            laid.focus.mark(&mut laid.root);
            unseen(&mut laid.root, &mut self.typesetter, &mut laid.ids);
            laid.root.tell_laid_out(&mut told);
            let _ = laid
                .focus
                .sync_touch_layout(&mut laid.root, &mut self.typesetter, style);
            clip
        };
        if let Some(primary) = self.surfaces[0].focus.take_primary() {
            self.primary_text = Some(primary);
        }
        self.apply_clip(0, clip, &mut told);
        let changed = self.apply_focus_pressed(0) || self.drain_text_actions(0, &mut told);
        if changed {
            self.relayout(0);
        }
        self.inbox.borrow_mut().extend(told);
        self.settle();
    }

    /// Advances active input timers, fling glides, and touch-selection ticks to `now`,
    /// returning the next scheduled wake time if any timer or glide remains active.
    ///
    /// # Panics
    ///
    /// Panics when no surface is open.
    pub fn tick_at(&mut self, now: Instant) -> Option<Instant> {
        assert!(!self.surfaces.is_empty(), "tick: no open surface");
        let mut told = Vec::new();
        let wake = {
            let laid = &mut self.surfaces[0];
            let held = laid.fingers.tick(&mut laid.root, now, &mut told);
            let selecting = laid
                .focus
                .tick(&mut laid.root, now, &mut self.typesetter, &mut told);
            if let Some(finger) = laid.focus.take_cancelled_finger() {
                laid.fingers.cancel_finger(finger);
            }
            laid.felt.append(&mut laid.fingers.felt);
            laid.felt.extend(laid.focus.take_touch_felt());
            laid.root.tell_laid_out(&mut told);
            let _ = laid.focus.sync_touch_layout(
                &mut laid.root,
                &mut self.typesetter,
                Some(&self.style),
            );
            held.into_iter().chain(selecting).min()
        };
        if let Some(primary) = self.surfaces[0].focus.take_primary() {
            self.primary_text = Some(primary);
        }
        let changed = self.apply_focus_pressed(0) || self.drain_text_actions(0, &mut told);
        if changed {
            self.relayout(0);
        }
        self.inbox.borrow_mut().extend(told);
        self.settle();
        wake
    }

    fn dispatch_pointer(&mut self, input: &Input) {
        assert!(!self.surfaces.is_empty(), "pointer: no open surface");
        let now = Instant::now();
        let mut told = Vec::new();
        let mut clip = None;
        {
            let laid = &mut self.surfaces[0];
            match *input {
                Input::Down { by, x, y, keys } => {
                    laid.focus.pressed(
                        &mut laid.root,
                        (x, y),
                        by == crate::Finger::Pointer,
                        keys.shift,
                        now,
                        &mut self.typesetter,
                    );
                }
                Input::Moved {
                    by: crate::Finger::Pointer,
                    x,
                    y,
                } => laid
                    .focus
                    .pointed(&mut laid.root, (x, y), &mut self.typesetter),
                Input::Up {
                    by: crate::Finger::Pointer,
                }
                | Input::Left => laid.focus.let_go(),
                Input::Secondary { x, y } => queue_secondary(laid, (x, y), &mut told),
                Input::Middle { x, y } => {
                    if let Some(message) = crate::input::middle(&laid.root, (x, y)) {
                        told.push(message);
                    } else if let Some(id) =
                        laid.focus
                            .middle_pressed(&mut laid.root, (x, y), &mut self.typesetter)
                    {
                        clip = Some(Clip::PastePrimary(id));
                    }
                }
                _ => {}
            }
            let mut lifts = Vec::new();
            let _ = laid
                .fingers
                .take(&mut laid.root, input, now, now, &mut told, &mut lifts);
            let _ = laid.fingers.sync_bars(&mut laid.root, now);
            laid.fingers.mark(&mut laid.root);
            laid.focus.tell(&mut laid.root, &mut told);
            laid.focus.mark(&mut laid.root);
            unseen(&mut laid.root, &mut self.typesetter, &mut laid.ids);
            laid.root.tell_laid_out(&mut told);
            let _ = laid.focus.sync_touch_layout(
                &mut laid.root,
                &mut self.typesetter,
                Some(&self.style),
            );
        }
        if let Some(primary) = self.surfaces[0].focus.take_primary() {
            self.primary_text = Some(primary);
        }
        self.apply_clip(0, clip, &mut told);
        let changed = self.apply_focus_pressed(0) || self.drain_text_actions(0, &mut told);
        if changed {
            self.relayout(0);
        }
        self.inbox.borrow_mut().extend(told);
        self.settle();
    }
}

fn dispatch_driver_touch<M>(
    laid: &mut Laid<M>,
    input: &Input,
    at: Instant,
    typesetter: &mut Typesetter,
    style: Option<&Style>,
    told: &mut Vec<M>,
) -> (crate::focus::TouchConsume, Option<Clip>) {
    match *input {
        Input::Down {
            by: finger @ crate::Finger::Touch(_),
            x,
            y,
            ..
        } => (
            laid.focus
                .touch_down(&mut laid.root, finger, (x, y), at, typesetter, style),
            None,
        ),
        Input::Moved {
            by: finger @ crate::Finger::Touch(_),
            x,
            y,
        } => (
            laid.focus
                .touch_moved(&mut laid.root, finger, (x, y), typesetter),
            None,
        ),
        Input::Up {
            by: finger @ crate::Finger::Touch(_),
        } => laid
            .focus
            .touch_up(&mut laid.root, finger, at, typesetter, style, told),
        Input::Cancelled => {
            laid.focus.touch_cancelled();
            (crate::focus::TouchConsume::PassThrough, None)
        }
        Input::Scroll { .. } => {
            laid.focus.on_scroll();
            (crate::focus::TouchConsume::PassThrough, None)
        }
        _ => (crate::focus::TouchConsume::PassThrough, None),
    }
}

fn queue_secondary<M>(laid: &mut Laid<M>, (x, y): (f32, f32), told: &mut Vec<M>) {
    laid.focus.dismiss_touch();
    match crate::input::secondary(&laid.root, x, y) {
        Some(crate::input::Secondary::Tell(message)) => told.push(message),
        Some(crate::input::Secondary::Menu(id, local)) => {
            laid.fingers
                .pressed
                .context_menus
                .push(crate::input::ContextMenuOpen {
                    id,
                    local,
                    keyed: false,
                    touch: None,
                    builtin_text: false,
                });
        }
        Some(crate::input::Secondary::TextMenu(id, local)) => {
            laid.focus.focus_silent(id);
            laid.fingers
                .pressed
                .context_menus
                .push(crate::input::ContextMenuOpen {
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

fn background_at<M>(
    node: &Node<M>,
    frame: crate::input::Frame,
) -> Option<meridian_canvas::Rectangle> {
    if node.sent.background_leaving.is_some() {
        return None;
    }
    let (_, meridian_canvas::NodeData::Rectangle(rect)) = node.sent.background.as_ref()? else {
        return None;
    };
    if rect.color[3] <= 0.0 && rect.border.is_none() {
        return None;
    }
    let mut rect = *rect;
    rect.rect.x = frame.x + rect.rect.x * frame.scale;
    rect.rect.y = frame.y + rect.rect.y * frame.scale;
    rect.rect.width *= frame.scale;
    rect.rect.height *= frame.scale;
    rect.radii = rect.radii.map(|radius| radius * frame.scale);
    if let Some(border) = &mut rect.border {
        border.width *= frame.scale;
    }
    Some(rect)
}

fn glass_at<M>(node: &Node<M>, frame: crate::input::Frame) -> Option<meridian_canvas::Glass> {
    let (_, meridian_canvas::NodeData::Glass(glass)) = node.sent.glass.as_ref()? else {
        return None;
    };
    let mut glass = *glass;
    glass.rect.x = frame.x + glass.rect.x * frame.scale;
    glass.rect.y = frame.y + glass.rect.y * frame.scale;
    glass.rect.width *= frame.scale;
    glass.rect.height *= frame.scale;
    glass.radii = glass.radii.map(|radius| radius * frame.scale);
    glass.fade *= frame.scale;
    Some(glass)
}

fn rim_at(
    slot: Option<&(meridian_canvas::NodeId, meridian_canvas::NodeData)>,
    frame: crate::input::Frame,
) -> Option<meridian_canvas::Rim> {
    let (_, meridian_canvas::NodeData::Rim(rim)) = slot? else {
        return None;
    };
    let mut rim = *rim;
    rim.rect.x = frame.x + rim.rect.x * frame.scale;
    rim.rect.y = frame.y + rim.rect.y * frame.scale;
    rim.rect.width *= frame.scale;
    rim.rect.height *= frame.scale;
    rim.radii = rim.radii.map(|radius| radius * frame.scale);
    Some(rim)
}

fn find_node_of_key<M>(
    node: &Node<M>,
    frame: crate::input::Frame,
    key: Key,
) -> Option<(&Node<M>, crate::input::Frame)> {
    let here = frame.of(node);
    if node.key == Some(key) {
        return Some((node, here));
    }
    for (index, child) in node.children.iter().enumerate() {
        if !node.shown.shows(child) {
            continue;
        }
        if let Some(found) = find_node_of_key(child, here.within_child(node, index), key) {
            return Some(found);
        }
    }
    node.popover
        .as_ref()
        .and_then(|popover| find_node_of_key(&popover.root, crate::input::Frame::SURFACE, key))
}

fn collect_backgrounds<M>(
    node: &Node<M>,
    frame: crate::input::Frame,
    out: &mut Vec<meridian_canvas::Rectangle>,
) {
    let here = frame.of(node);
    if let Some(rect) = background_at(node, here) {
        out.push(rect);
    }
    for (index, child) in node.children.iter().enumerate() {
        if !node.shown.shows(child) {
            continue;
        }
        collect_backgrounds(child, here.within_child(node, index), out);
    }
    if let Some(popover) = &node.popover {
        collect_backgrounds(&popover.root, crate::input::Frame::SURFACE, out);
    }
}

fn parse_shortcut(accelerator: &str) -> Keystroke {
    let parsed = meridian_desktop::accelerator::parse(accelerator)
        .unwrap_or_else(|| panic!("shortcut: invalid accelerator {accelerator:?}"));
    let raw = xkb::keysym_from_name(parsed.key, xkb::KEYSYM_CASE_INSENSITIVE);
    assert!(
        raw != Keysym::NoSymbol,
        "shortcut: unknown key {:?} in accelerator {accelerator:?}",
        parsed.key
    );
    let plain = match raw.key_char() {
        Some(ch) if ch.is_ascii_uppercase() => {
            xkb::utf32_to_keysym(u32::from(ch.to_ascii_lowercase()))
        }
        _ => raw,
    };
    let keysym = if parsed.shift {
        match plain.key_char() {
            Some(ch) if ch.is_ascii_lowercase() => {
                xkb::utf32_to_keysym(u32::from(ch.to_ascii_uppercase()))
            }
            _ => raw,
        }
    } else {
        raw
    };
    let modifiers = Modifiers {
        shift: parsed.shift,
        control: parsed.control,
        alt: parsed.alt,
        logo: parsed.super_key,
        ..Modifiers::default()
    };
    let text = if modifiers.control || modifiers.alt || modifiers.logo {
        String::new()
    } else {
        match keysym.key_char() {
            Some(ch) if !ch.is_control() => ch.to_string(),
            _ => String::new(),
        }
    };
    let latin_keysym = crate::accelerator::is_latin(plain).then_some(plain);
    Keystroke {
        keysym,
        plain,
        text,
        modifiers,
        pressed: true,
        repeat: false,
        keycode: 0,
        latin_keysym,
    }
}

fn scroll_node<M>(node: &mut Node<M>, by: f32, told: &mut Vec<M>) -> bool {
    if let Shown::CodeEditor(editor) = &mut node.shown {
        let place = node.place;
        return editor.scroll_by_y(by, place, told);
    }
    let Shown::Scroll(scrolled) = &mut node.shown else {
        return false;
    };
    scrolled.cancel_glide();
    scrolled.overscroll = 0.0;
    scrolled.offset = (scrolled.offset + by).clamp(0.0, scrolled.most);
    if let Some(on_scrolled) = node.handlers.get().and_then(|h| h.scrolled.as_ref()) {
        told.push(on_scrolled(scrolled.offset));
    }
    if let Some(on_bounds) = node.handlers.get().and_then(|h| h.scrolled_bounds.as_ref()) {
        told.push(on_bounds(ScrollBounds {
            offset: scrolled.offset,
            viewport: scrolled.shown,
            content: scrolled.most + scrolled.shown,
            max_offset: scrolled.most,
            at_end: scrolled.offset >= scrolled.most - 0.5,
        }));
    }
    true
}

fn apply_first_scroll<M>(node: &mut Node<M>, by: f32, told: &mut Vec<M>) -> bool {
    if scroll_node(node, by, told) {
        return true;
    }
    for child in &mut node.children {
        if node.shown.shows(child) && apply_first_scroll(child, by, told) {
            return true;
        }
    }
    node.popover
        .as_mut()
        .is_some_and(|popover| apply_first_scroll(&mut popover.root, by, told))
}

enum TargetScroll {
    NotFound,
    NeedAncestor,
    Done,
}

fn apply_scroll_for_target<M>(
    node: &mut Node<M>,
    target: *const Node<M>,
    by: f32,
    told: &mut Vec<M>,
) -> bool {
    matches!(
        scroll_for_target(node, target, by, told),
        TargetScroll::Done
    )
}

fn scroll_for_target<M>(
    node: &mut Node<M>,
    target: *const Node<M>,
    by: f32,
    told: &mut Vec<M>,
) -> TargetScroll {
    if std::ptr::eq(node, target) {
        return if apply_first_scroll(node, by, told) {
            TargetScroll::Done
        } else {
            TargetScroll::NeedAncestor
        };
    }
    let mut state = TargetScroll::NotFound;
    for child in &mut node.children {
        if !node.shown.shows(child) {
            continue;
        }
        state = scroll_for_target(child, target, by, told);
        if !matches!(state, TargetScroll::NotFound) {
            break;
        }
    }
    if matches!(state, TargetScroll::NotFound)
        && let Some(popover) = &mut node.popover
    {
        state = scroll_for_target(&mut popover.root, target, by, told);
    }
    if matches!(state, TargetScroll::NeedAncestor) && scroll_node(node, by, told) {
        return TargetScroll::Done;
    }
    state
}

fn popover_focus_mut(
    slot: &mut Option<(meridian_canvas::NodeId, Focus)>,
    anchor_id: meridian_canvas::NodeId,
) -> &mut Focus {
    if slot.as_ref().is_none_or(|(id, _)| *id != anchor_id) {
        let mut focus = Focus::default();
        focus.keyboard(true);
        *slot = Some((anchor_id, focus));
    }
    &mut slot.as_mut().expect("popover focus").1
}

fn popover_shortcut<M: Clone>(
    laid: &mut Laid<M>,
    keystroke: &Keystroke,
    typesetter: &mut Typesetter,
    told: &mut Vec<M>,
) -> Option<(Option<Clip>, bool)> {
    let anchor_id = topmost_popover_id(&laid.root)?;
    let telling = told.len();
    let (clip, owned, dismissed) = {
        let anchor = crate::app::anchor_of(&mut laid.root, anchor_id)?;
        let focus = popover_focus_mut(&mut laid.popover_focus, anchor_id);
        let clip = {
            let popover = anchor.popover.as_mut()?;
            focus.key(&mut popover.root, keystroke, typesetter, told)
        };
        let owned = anchor
            .popover
            .as_ref()
            .is_some_and(|popover| popover.options.owned);
        let dismissed = anchor
            .popover
            .as_ref()
            .and_then(|popover| popover.options.dismissed.clone());
        (clip, owned, dismissed)
    };
    let picked = laid
        .popover_focus
        .as_mut()
        .is_some_and(|(_, focus)| std::mem::take(&mut focus.pressed.picked));
    let escaped = keystroke.pressed && keystroke.keysym == Keysym::Escape && told.len() == telling;
    let mut closed = false;
    if picked || escaped {
        if owned {
            laid.root.close_popover_at(anchor_id, told);
        } else if let Some(dismissed) = dismissed {
            told.push(dismissed);
        }
        laid.popover_focus = None;
        closed = true;
    }
    Some((clip, closed))
}

fn topmost_popover_id<M>(node: &Node<M>) -> Option<meridian_canvas::NodeId> {
    if let Some(found) = node.children.iter().rev().find_map(topmost_popover_id) {
        return Some(found);
    }
    if let Some(popover) = &node.popover {
        return topmost_popover_id(&popover.root).or_else(|| crate::input::id_of(node));
    }
    None
}

pub(super) fn sync_popover_focus<M>(laid: &mut Laid<M>, told: &mut Vec<M>) {
    let Some(anchor_id) = topmost_popover_id(&laid.root) else {
        laid.popover_focus = None;
        return;
    };
    let Some(anchor) = crate::app::anchor_of(&mut laid.root, anchor_id) else {
        laid.popover_focus = None;
        return;
    };
    let focus = popover_focus_mut(&mut laid.popover_focus, anchor_id);
    if let Some(popover) = &mut anchor.popover {
        focus.tell(&mut popover.root, told);
        focus.mark(&mut popover.root);
    }
}
