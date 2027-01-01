use std::time::Instant;

use meridian_canvas::NodeId;
use meridian_style::Style;
use meridian_text::Typesetter;

use super::{
    pictures::sync_popover_pictures,
    popup_motion::{
        PopupMotion, effective_side, find_drawn_descendant_fade, popup_fade_for, popup_room,
        retire_popup_edits,
    },
};
use crate::{
    app::{
        ClosingPopup, Drawn, Heard, On, Popup,
        describe::{
            PopupAnchorKey, capture_pin, measure_popover_size, pinned_placement, placement,
        },
    },
    controls,
    display::Display,
    input::{self, Frame},
    seat::Input,
    surface::{Bounds, Parent, Placement, PopupSurface, Room, Showing},
    tree::{Node, Place, Popover, Rest},
    view::{Finger, Placed},
};

pub(super) struct DrawContext<'a> {
    pub(super) display: &'a Display,
    pub(super) typesetter: &'a mut Typesetter,
    pub(super) style: &'a Style,
    pub(super) parent_size: (i32, i32),
    pub(super) scale: f32,
    pub(super) now: Instant,
}

impl Drawn {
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

    pub(super) fn dismiss_ungrabbed<M: Clone>(&mut self, root: &mut Node<M>, told: &mut Vec<M>) {
        self.dismiss_matching(root, told, |popup| {
            !popup.grabs && (popup.interactive || popup.deferred_touch.is_some())
        });
    }

    pub(super) fn sync_deferred_popups<M: Clone>(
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
        crate::app::glass::clear_single_popup_gauge(&mut popup);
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
            let edits = retire_popup_edits(root, popup.motion, cookie);
            popup.surface.edit(&edits);
            self.closing_popups.push(ClosingPopup {
                cookie,
                _children: children,
                surface: popup.surface,
            });
        }
    }

    pub(in crate::app) fn close<M: Clone>(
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

    pub(super) fn menu_bar<M: Clone>(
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
            && let Some((drawn_as, next)) =
                input::other_menu(root, (x, y), &open, crate::view::MenuTrigger::Hover)
        {
            self.dismiss(root, told);
            told.push(next);
            self.hovered_open = drawn_as;
        }
        Some(closed)
    }

    pub(super) fn keys_to_menu(&self, inputs: Vec<(Input, Instant)>) -> Vec<(Input, Instant)> {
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

    pub(super) fn take_popups<M: Clone + 'static>(
        &mut self,
        root: &mut Node<M>,
        heard: &mut Heard<'_, M>,
    ) {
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

    pub(super) fn pointer_active(&self) -> bool {
        self.fingers.has_pointer()
            || self.popups.iter().any(|popup| {
                !popup.dismissed && !popup.surface.closed() && popup.drawn.pointer_active()
            })
    }

    pub(super) fn has_open_popover<M>(&self, root: &Node<M>) -> bool {
        self.popups.iter().any(|popup| {
            !popup.dismissed && !popup.surface.closed() && !is_tooltip_anchor(root, popup.anchor)
        })
    }

    pub(super) fn hovered_popup_anchor<M>(&self, root: &Node<M>) -> Option<NodeId> {
        self.popups
            .iter()
            .find(|popup| {
                !popup.dismissed
                    && !popup.surface.closed()
                    && !is_tooltip_anchor(root, popup.anchor)
                    && popup.drawn.pointer_active()
            })
            .map(|popup| popup.anchor)
    }

    pub(in crate::app) fn sync_popup_hover_tree<M>(
        &mut self,
        root: &mut Node<M>,
        told: &mut Vec<M>,
    ) -> bool {
        let mut changed = false;
        for popup in &mut self.popups {
            if let Some(popover) = popover(root, popup.anchor) {
                changed |= popup.drawn.sync_popup_hover_tree(&mut popover.root, told);
            }
        }
        let anchor = self.hovered_popup_anchor(root);
        changed |= self.fingers.sync_popup_hover(root, anchor, told);
        changed
    }

    pub(super) fn tooltips<M: 'static>(&mut self, root: &mut Node<M>, style: &Style) {
        self.fingers.prune_tooltips(root);
        let has_open_tooltip = self
            .popups
            .iter()
            .any(|popup| is_tooltip_anchor(root, popup.anchor));
        if self.fingers.rests() || has_open_tooltip {
            tooltips_with(root, style, &self.popups);
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "popover pass takes parent context, layout bounds, scale, and draw state"
    )]
    pub(super) fn popovers<M: 'static>(
        &mut self,
        parent: Option<Parent<'_>>,
        content: Place,
        scale: f32,
        now: Instant,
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
            now,
        };
        for (anchor, rect) in anchors {
            self.draw_popover(parent, root, anchor, rect, &mut ctx);
        }
        self.fingers.clear_long_press_touch();
    }

    pub(super) fn ensure_popup<M>(
        &mut self,
        parent: Parent<'_>,
        anchor: NodeId,
        rect: Bounds,
        popover: &mut Popover<M>,
        ctx: &mut DrawContext<'_>,
    ) -> (&mut Popup, Placement) {
        let clamp_to_parent = matches!(parent, Parent::Window(_));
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
            let next = reconcile_popup_placement(popup, rect, popover, ctx, clamp_to_parent);
            return (popup, next);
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
        let touch_placed =
            touch_finger.is_some() || (popover.options.pointer && self.fingers.touch_active());
        let deferred_touch = touch_finger
            .filter(|&finger| self.fingers.is_pressed(finger) && !self.fingers.moved_away(finger));
        let anchor_key = PopupAnchorKey::of(popover, rect, touch_placed);
        let placement = placement(
            popover,
            rect,
            ctx.parent_size,
            ctx.typesetter,
            touch_placed,
            clamp_to_parent,
        );
        let mut opened = Popup::new(
            anchor,
            placement,
            popover,
            (ctx.display, parent),
            deferred_touch,
            touch_placed,
        );
        opened.anchor_key = Some(anchor_key);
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
        let reduced = self.fingers.motion_pace().snaps_spatial();
        let (popup, placement) = self.ensure_popup(parent, anchor, rect, popover, ctx);
        let passive = popover.options.passive || popup.deferred_touch.is_some();
        if popup.surface.closed() || popup.surface.awaiting_reposition() {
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
        let (fade, around) = shape_popover(
            popup,
            popover,
            size,
            passive,
            ctx.style.motion_style,
            reduced,
        );
        let mut on = popup_on(&popup.surface, size, around);
        let probe_eligible = (ctx.style.glass || ctx.style.app_glass())
            && !popup.dismissed
            && popup.surface.supports_gauge();
        if popup.glass_probe.needs_check() {
            if probe_eligible && popup.glass_probe.needs_layout() {
                popup.drawn.allocate_with_file_pictures(
                    &on,
                    &mut popover.root,
                    ctx.display,
                    ctx.typesetter,
                );
            }
            if crate::app::glass::probe_step(
                &mut popup.glass_probe,
                popup.glass_polarity,
                &mut popup.glass_gauged,
                &mut popup.drawn,
                &popup.surface,
                &popover.root,
                on.size,
                probe_eligible,
                ctx.now,
            ) {
                return;
            }
        }
        if popup.glass_polarity.measured().is_none() {
            popup.glass_polarity.mark_revealed();
        }
        on.snap_glass_ink = std::mem::take(&mut popup.glass_snap);
        let popup_style = popup.glass_polarity.style_for(ctx.style);
        let gauge = crate::app::drawn::GaugeSync {
            active: (ctx.style.glass || ctx.style.app_glass())
                && !popup.dismissed
                && !popup.surface.closed(),
            preserve_polarity: false,
            gauged: &mut popup.glass_gauged,
            polarity: &mut popup.glass_polarity,
            snap: &mut popup.glass_snap,
        };
        let draw_fade = if popup.faded_in { None } else { fade };
        popup.drawn.draw_with_gauge(
            on,
            &mut popover.root,
            &mut popover.gone,
            draw_fade,
            ctx.display,
            ctx.typesetter,
            (&popup_style, ctx.style),
            Some(gauge),
        );
        popup.faded_in = true;
        if !popup.motion.close_pose.is_active() && !reduced {
            popup.motion.child_close = find_drawn_descendant_fade(&popover.root, 4);
        }
    }
}

fn apply_reposition(popup: &mut Popup, next: Placement, allow_flip: bool) {
    if popup.placement != next {
        let size_changed = popup.placement.size != next.size && popup.drawn.root.is_some();
        popup.surface.reposition(next, size_changed, allow_flip);
        popup.placement = next;
    }
}

fn reconcile_popup_placement<M>(
    popup: &mut Popup,
    rect: Bounds,
    popover: &mut Popover<M>,
    ctx: &mut DrawContext<'_>,
    clamp_to_parent: bool,
) -> Placement {
    let key = PopupAnchorKey::of(popover, rect, popup.touch_placed);
    if popup.anchor_key != Some(key) {
        popup.anchor_key = Some(key);
        popup.pin = None;
        let next = placement(
            popover,
            rect,
            ctx.parent_size,
            ctx.typesetter,
            popup.touch_placed,
            clamp_to_parent,
        );
        apply_reposition(popup, next, true);
        return popup.placement;
    }
    if popup.pin.is_none()
        && !popup.surface.awaiting_reposition()
        && let Some(placed) = popup.surface.placed()
    {
        popup.pin = Some(capture_pin(popup.placement, placed, ctx.parent_size));
    }
    let size = measure_popover_size(popover, ctx.typesetter);
    if size == popup.placement.size {
        return popup.placement;
    }
    let (next, allow_flip) = match popup.pin {
        Some(pin) => (
            pinned_placement(pin, size, ctx.parent_size, clamp_to_parent),
            false,
        ),
        None => (
            placement(
                popover,
                rect,
                ctx.parent_size,
                ctx.typesetter,
                popup.touch_placed,
                clamp_to_parent,
            ),
            true,
        ),
    };
    apply_reposition(popup, next, allow_flip);
    popup.placement
}

fn popup_on(surface: &PopupSurface, size: (u32, u32), around: Room) -> On<'_> {
    On {
        surface,
        parent: Some(Parent::Popup(surface)),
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
        snap_glass_ink: false,
    }
}

fn shape_popover<M>(
    popup: &mut Popup,
    popover: &Popover<M>,
    size: (u32, u32),
    passive: bool,
    style: meridian_motion::MotionStyle,
    reduced: bool,
) -> (Option<crate::draw::Fade>, Room) {
    let edge = effective_side(popover.side, popup.placement.anchor, popup.surface.placed());
    let (fade, close_pose) = popup_fade_for(&popover.root, edge, style, reduced);
    let close_spring = match fade {
        Some(crate::draw::Fade::In(spring, _)) => spring,
        _ => meridian_motion::Spring::QUICK,
    };
    let around = popup_room(&popover.root, close_pose, size, style, reduced);
    if popup.shaped != Some((around, size, passive)) {
        popup.surface.shape(around, size, passive);
        popup.shaped = Some((around, size, passive));
    }
    popup.motion = PopupMotion {
        close_pose,
        close_spring,
        child_close: popup.motion.child_close,
        root_origin: meridian_canvas::Point {
            x: around.left as f32,
            y: around.top as f32,
        },
        root_size: (size.0 as f32, size.1 as f32),
        reduced,
    };
    (fade, around)
}

impl Popup {
    pub(super) fn new<M>(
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
        // A menu opened from the keyboard holds it as one clicked open does.
        // Layer popups can open from shortcuts, gestures, or IPC with no prior
        // input on their surface, so they fall back to serial 0 on the seat.
        // Child popups inherit their parent's grab serial so a popover inside
        // an ungrabbed touch popup never triggers NotTheTopmostPopup.
        let grabbing = if deferred_touch.is_some() || !dismissible {
            None
        } else {
            match parent {
                Parent::Popup(parent_popup) => parent_popup.grab(),
                Parent::Layer(_) => display
                    .last_input()
                    .or_else(|| display.seat().map(|seat| (seat, 0))),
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
            anchor_key: None,
            pin: None,
            placement,
            shaped: None,
            told: None,
            dismissed: false,
            grabs: grabbing.is_some(),
            interactive,
            deferred_touch,
            touch_placed,
            own_drawn: display.draws_itself(),
            glass_polarity: meridian_style::BackdropPolarity::new(),
            glass_gauged: None,
            glass_snap: false,
            glass_probe: crate::app::glass::GlassProbe::Idle,
            faded_in: false,
            motion: PopupMotion::default(),
            drawn,
            surface: PopupSurface::new(display, parent, placement, grabbing, interactive),
        }
    }
}

pub(super) fn shadow_room<M>(node: &Node<M>) -> Room {
    let has_outset = |candidate: &Node<M>| {
        candidate
            .look
            .box_shadow
            .is_some_and(|shadow| !shadow.inset)
            || candidate.look.surface_rim.is_some()
    };
    let (target, margin) = if has_outset(node) {
        (node, crate::Insets::default())
    } else if node.children.len() == 1
        && node.look.fill.is_none()
        && node.look.glass.is_none()
        && let Some(child) = node.children.first()
        && has_outset(child)
    {
        (child, child.layout.margin)
    } else {
        return Room::default();
    };
    let shadow = target.look.box_shadow.filter(|shadow| !shadow.inset);
    // Reserve 2 logical px (1 logical px outer hairline + fractional-scale
    // edge-rounding headroom) when shadows are off.
    let rim = if target.look.surface_rim.is_some() {
        2.0
    } else {
        0.0
    };
    let side = |toward: f32, kept: f32| {
        let shadow_reach = shadow.map_or(0.0, |shadow| shadow.blur + shadow.spread + toward);
        (shadow_reach.max(rim) - kept).max(0.0).ceil() as u32
    };
    let offset = shadow.map_or(meridian_canvas::Point::default(), |shadow| shadow.offset);
    Room {
        top: side(-offset.y, margin.top),
        right: side(offset.x, margin.right),
        bottom: side(offset.y, margin.bottom),
        left: side(-offset.x, margin.left),
    }
}

pub(in crate::app) fn popover<M>(node: &mut Node<M>, anchor: NodeId) -> Option<&mut Popover<M>> {
    let node = anchor_of(node, anchor)?;
    node.popover.as_deref_mut().or(node.tooltip.as_deref_mut())
}

pub(in crate::app) fn popover_ref<M>(node: &Node<M>, anchor: NodeId) -> Option<&Popover<M>> {
    let node = anchor_of_ref(node, anchor)?;
    node.popover.as_deref().or(node.tooltip.as_deref())
}

pub(in crate::app) fn is_tooltip_anchor<M>(node: &Node<M>, anchor: NodeId) -> bool {
    anchor_of_ref(node, anchor).is_some_and(|node| node.popover.is_none() && node.tooltip.is_some())
}

fn anchor_of_ref<M>(node: &Node<M>, anchor: NodeId) -> Option<&Node<M>> {
    if let Some(steps) = node
        .sent
        .index
        .as_deref()
        .filter(|index| index.valid)
        .and_then(|index| index.path(anchor))
        && steps.len() <= 32
    {
        let mut cursor = node;
        for &step in steps {
            cursor = cursor.children.get(step)?;
        }
        return cursor
            .sent
            .group
            .as_ref()
            .is_some_and(|(id, _)| *id == anchor)
            .then_some(cursor);
    }
    anchor_of_scan_ref(node, anchor)
}

fn anchor_of_scan_ref<M>(node: &Node<M>, anchor: NodeId) -> Option<&Node<M>> {
    if node
        .sent
        .group
        .as_ref()
        .is_some_and(|(id, _)| *id == anchor)
    {
        return Some(node);
    }
    node.children
        .iter()
        .find_map(|child| anchor_of_scan_ref(child, anchor))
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

#[cfg(test)]
pub(super) fn tooltips<M: 'static>(node: &mut Node<M>, style: &Style) -> bool {
    tooltips_with(node, style, &[])
}

fn tooltips_with<M: 'static>(node: &mut Node<M>, style: &Style, popups: &[Popup]) -> bool {
    if !node.holds.tooltip && node.tooltip.is_none() {
        return false;
    }
    let anchor = node.sent.group.as_ref().map(|(id, _)| *id);
    let tip_style = crate::app::glass::popup_style_for(popups, anchor, style);
    let tip = |text: &str| {
        let mut tip = controls::tooltip(text);
        tip.in_style(&tip_style);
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
            tooltip.styled_with = Some(Box::new(tip_style));
        }
        (Some(text), tooltip) => {
            *tooltip = Some(Popover::tooltip(tip(text)).with_style(Some(&tip_style)));
        }
        (None, tooltip) => *tooltip = None,
    }
    let mut changed = node.tooltip.is_some() != had_tooltip;
    for child in &mut node.children {
        changed |= tooltips_with(child, style, popups);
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

pub(super) fn anchored<M>(node: &Node<M>, parent: Frame, anchors: &mut Vec<(NodeId, Bounds)>) {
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
