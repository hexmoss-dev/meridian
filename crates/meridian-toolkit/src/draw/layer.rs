use meridian_canvas::{
    Animation, Border, Channel, Curve, Edit, Glass, Group, NodeData, NodeId, Rect, Rectangle, Rim,
    Shadow,
};
use meridian_motion::Spring;

use super::{
    BAND_FILL, BLINK_FADE, BLINK_FOR, BLINK_WAIT, Drawing, FoldBounds, Slot, curve,
    look::{background, casts_out, shut, touched},
};
use crate::tree::{Node, Shown};

impl Drawing<'_> {
    pub(super) fn band<M>(&self, node: &Node<M>) -> Option<NodeData> {
        let Shown::LazyGrid(lazy) = &node.shown else {
            return None;
        };
        let rect = lazy.band?;
        let [red, green, blue, _] = self.focus_ring.0;
        Some(NodeData::Rectangle(Rectangle {
            rect,
            radii: [0.0; 4],
            color: [red, green, blue, BAND_FILL],
            bottom: None,
            border: Some(Border {
                width: 1.0,
                color: self.focus_ring.0,
            }),
        }))
    }

    pub(super) fn focus_ring<M>(
        &mut self,
        node: &mut Node<M>,
        whole: Rect,
        drawn: bool,
        children: &mut Vec<NodeId>,
    ) {
        raise_dragged_children(node, children);
        if node.touched.focused && !node.look.ringless {
            let ring = self.focus_ring_node(node, whole);
            let was_ring = node.sent.ring.as_ref().map(|(id, _)| *id);
            let ring_id = self.send(&mut node.sent.ring, ring);
            let new_group = node.sent.ring_group.is_none();
            if new_group && drawn {
                self.send(
                    &mut node.sent.ring_group,
                    NodeData::Group(Group {
                        opacity: 0.0,
                        ..Group::default()
                    }),
                );
            }
            let group_id = self.send_gliding(
                &mut node.sent.ring_group,
                NodeData::Group(Group::default()),
                drawn.then_some(Spring::QUICK),
                &[Channel::Opacity],
            );
            if new_group || was_ring != Some(ring_id) {
                self.edits.push(Edit::Children {
                    group: group_id,
                    children: vec![ring_id],
                });
            }
            children.push(group_id);
        } else if node.sent.ring_group.is_some() {
            let hidden = NodeData::Group(Group {
                opacity: 0.0,
                ..Group::default()
            });
            let group_id = self.send_gliding(
                &mut node.sent.ring_group,
                hidden,
                Some(Spring::QUICK),
                &[Channel::Opacity],
            );
            children.push(group_id);
        }
    }

    fn focus_ring_node<M>(&self, node: &Node<M>, whole: Rect) -> NodeData {
        let (color, width) = self.focus_ring;
        let outset = if !node.look.clip && node.look.fill.is_some() {
            2.0
        } else {
            0.0
        };
        let radii = node
            .look
            .drawn_radii(whole.width, whole.height)
            .map(|r| if r > 0.0 { r + outset } else { 0.0 });
        NodeData::Rectangle(Rectangle {
            rect: Rect {
                x: whole.x - outset,
                y: whole.y - outset,
                width: whole.width + 2.0 * outset,
                height: whole.height + 2.0 * outset,
            },
            radii,
            color: [0.0; 4],
            bottom: None,
            border: Some(Border { width, color }),
        })
    }

    pub(super) fn own_cut<M>(
        &mut self,
        node: &mut Node<M>,
        drawn: bool,
        fold_bounds: Option<FoldBounds>,
        parent_surface: (meridian_canvas::Color, meridian_canvas::Color),
        ids: &mut Vec<NodeId>,
    ) -> Vec<NodeId> {
        let content = self.own(node, drawn, fold_bounds, parent_surface, ids);
        if casts_out(node) {
            ids.split_off(content)
        } else {
            Vec::new()
        }
    }

    fn send_foldable(
        &mut self,
        slot: &mut Slot,
        data: Option<NodeData>,
        spring: Option<Spring>,
        fold_bounds: Option<FoldBounds>,
        ids: &mut Vec<NodeId>,
    ) {
        let Some(fold) = fold_bounds else {
            self.send_some(slot, data, spring, ids);
            return;
        };
        let Some(mut data) = data else {
            self.send_some(slot, None, spring, ids);
            return;
        };
        let Some(bounds) = data.channel(Channel::Bounds) else {
            self.send_some(slot, Some(data), spring, ids);
            return;
        };
        match fold {
            FoldBounds::Unfold(fold_spring) => {
                if slot.is_none() {
                    let mut hidden = data.clone();
                    hidden.set_channel(Channel::Bounds, shut(bounds));
                    self.send(slot, hidden);
                }
                self.animate(slot, Channel::Bounds, bounds, curve(fold_spring), 0);
                ids.push(self.send_moving(slot, data, spring));
            }
            FoldBounds::Fold(fold_spring) => {
                let closed = shut(bounds);
                data.set_channel(Channel::Bounds, closed);
                self.animate(slot, Channel::Bounds, closed, curve(fold_spring), 0);
                ids.push(self.send(slot, data));
            }
        }
    }

    fn send_layer_shadow<M>(
        &mut self,
        node: &mut Node<M>,
        shadow: Option<NodeData>,
        recolor: Option<Spring>,
        spring: Option<Spring>,
        fold_bounds: Option<FoldBounds>,
        ids: &mut Vec<NodeId>,
    ) {
        if let (Some(recolor), Some(shadow_data)) = (recolor, shadow.as_ref()) {
            self.glide_color_on_existing(&mut node.sent.shadow, shadow_data, recolor);
        }
        self.send_foldable(&mut node.sent.shadow, shadow, spring, fold_bounds, ids);
    }

    fn send_layer_body<M>(
        &mut self,
        node: &mut Node<M>,
        spring: Option<Spring>,
        ids: &mut Vec<NodeId>,
    ) {
        if matches!(node.shown, Shown::CodeEditor(_)) {
            crate::code_editor::send_code_editor(self, node, ids);
            return;
        }
        if let Some(editor) = node.sent.code_editor.take() {
            for id in editor.into_ids() {
                self.destroy(id);
            }
        }
        self.send_content(node, spring, ids);
        self.blink(node, ids);
    }

    fn own<M>(
        &mut self,
        node: &mut Node<M>,
        drawn: bool,
        fold_bounds: Option<FoldBounds>,
        parent_surface: (meridian_canvas::Color, meridian_canvas::Color),
        ids: &mut Vec<NodeId>,
    ) -> usize {
        let whole = Rect {
            x: 0.0,
            y: 0.0,
            width: node.place.width,
            height: node.place.height,
        };
        let spring = node
            .look
            .spring
            .filter(|_| !(node.look.held_instant && self.held))
            .or(self.transition);
        let (glass, shadow, outer_rim, background, inset) =
            self.own_visuals(node, whole, parent_surface);
        let recolor = self.recolor.filter(|_| !self.mode.snap_color);
        if !inset {
            self.send_layer_shadow(node, shadow.clone(), recolor, spring, fold_bounds, ids);
        }
        if let (Some(recolor), Some(rim_data)) = (recolor, outer_rim.as_ref()) {
            self.glide_color_on_existing(&mut node.sent.outer_rim, rim_data, recolor);
        }
        self.send_some(&mut node.sent.outer_rim, outer_rim, spring, ids);
        if let (Some(recolor), Some(glass_data)) = (recolor, glass.as_ref()) {
            self.glide_color_on_existing(&mut node.sent.glass, glass_data, recolor);
        }
        self.send_foldable(&mut node.sent.glass, glass, spring, fold_bounds, ids);
        if node.sent.lens_flight == crate::lens::LensFlight::Armed
            && let Some((glass_id, _)) = node.sent.glass
        {
            let cookie = self.ids.cookie();
            node.sent.lens_flight = crate::lens::LensFlight::Active(cookie);
            self.push_animate(crate::lens::flight_animation(glass_id, cookie));
        }
        let was = node
            .sent
            .background
            .as_ref()
            .and_then(|(_, sent)| sent.channel(Channel::Bounds));
        self.send_background(node, whole, background, spring, fold_bounds, drawn, ids);
        self.update_wave(node, was);
        if inset {
            self.send_layer_shadow(node, shadow, recolor, spring, fold_bounds, ids);
        }
        let before = ids.len();
        self.send_layer_body(node, spring, ids);
        before
    }

    pub(super) fn surface_inner_rim<M>(
        &mut self,
        node: &mut Node<M>,
        whole: Rect,
        children: &mut Vec<NodeId>,
    ) {
        let look = &node.look;
        let touched = touched(node);
        let shown = !look.touched_only || touched.hovered || touched.pressed || touched.focused;
        let inner_rim = (!look.lens_only && shown)
            .then_some(look.surface_rim)
            .flatten()
            .map(|rim| {
                NodeData::Rim(Rim {
                    rect: whole,
                    radii: look.drawn_radii(whole.width, whole.height),
                    color: rim.inner_top(),
                    bottom: Some(rim.inner_bottom()),
                    outer: false,
                })
            });
        let spring = look
            .spring
            .filter(|_| !(look.held_instant && self.held))
            .or(self.transition);
        if let (Some(recolor), Some(rim_data)) = (
            self.recolor.filter(|_| !self.mode.snap_color),
            inner_rim.as_ref(),
        ) {
            self.glide_color_on_existing(&mut node.sent.inner_rim, rim_data, recolor);
        }
        self.send_some(&mut node.sent.inner_rim, inner_rim, spring, children);
    }

    fn own_visuals<M>(
        &self,
        node: &Node<M>,
        whole: Rect,
        (parent_foreground, parent_ground): (meridian_canvas::Color, meridian_canvas::Color),
    ) -> (
        Option<NodeData>,
        Option<NodeData>,
        Option<NodeData>,
        Option<NodeData>,
        bool,
    ) {
        if let Some((lens_glass, lens_fill, lens_shadow)) =
            crate::lens::lens_layer_visuals(node, whole)
        {
            return (
                Some(lens_glass),
                Some(lens_shadow),
                None,
                Some(lens_fill),
                false,
            );
        }
        let (look, place) = (&node.look, node.place);
        if look.lens_only {
            return (None, None, None, None, false);
        }
        let radii = look.drawn_radii(whole.width, whole.height);
        let shadow = look.box_shadow.map(|shadow| {
            NodeData::Shadow(Shadow {
                rect: whole,
                radii,
                offset: shadow.offset,
                blur: shadow.blur,
                spread: shadow.spread,
                color: shadow.color,
                inset: shadow.inset,
            })
        });
        let touched = touched(node);
        let shown = !look.touched_only || touched.hovered || touched.pressed || touched.focused;
        let outer_rim = look.surface_rim.filter(|_| shown).map(|rim| {
            NodeData::Rim(Rim {
                rect: whole,
                radii,
                color: rim.outer_color(),
                bottom: None,
                outer: true,
            })
        });
        let glass = look.glass.filter(|_| shown).map(|glass| {
            NodeData::Glass(Glass {
                rect: whole,
                radii,
                opacity: glass.opacity,
                contrast: glass.contrast,
                frost: glass.frost,
                fade: glass.fade,
                at_edge: glass.at_edge,
                behind_window: glass.behind_window,
            })
        });
        let background = background(
            look,
            touched,
            shown,
            place,
            self.foreground,
            parent_foreground,
            parent_ground,
        )
        .map(NodeData::Rectangle);
        let inset = look.box_shadow.is_some_and(|shadow| shadow.inset);
        (glass, shadow, outer_rim, background, inset)
    }

    fn glide_color_on_existing(&mut self, slot: &mut Slot, data: &NodeData, recolor: Spring) {
        let Some((id, sent)) = slot.as_mut() else {
            return;
        };
        if std::mem::discriminant(sent) != std::mem::discriminant(data) {
            return;
        }
        for channel in Channel::RECOLOR {
            if let (Some(was), Some(is)) = (sent.channel(channel), data.channel(channel))
                && was.map(f32::to_bits) != is.map(f32::to_bits)
            {
                self.push_animate(Animation {
                    node: *id,
                    channel,
                    target: is,
                    velocity: None,
                    curve: curve(recolor),
                    cookie: 0,
                });
                sent.set_channel(channel, is);
            }
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "background emission carries layout bounds, spring, fold state, and output ids"
    )]
    fn send_background<M>(
        &mut self,
        node: &mut Node<M>,
        whole: Rect,
        mut background: Option<NodeData>,
        spring: Option<Spring>,
        fold_bounds: Option<FoldBounds>,
        drawn: bool,
        ids: &mut Vec<NodeId>,
    ) {
        if let (Some(fold), Some(bg)) = (fold_bounds, background.as_mut())
            && let Some(bounds) = bg.channel(Channel::Bounds)
        {
            match fold {
                FoldBounds::Unfold(fold_spring) => {
                    if node.sent.background.is_none() {
                        let mut hidden = bg.clone();
                        hidden.set_channel(Channel::Bounds, shut(bounds));
                        self.send(&mut node.sent.background, hidden);
                    }
                    self.animate(
                        &mut node.sent.background,
                        Channel::Bounds,
                        bounds,
                        curve(fold_spring),
                        0,
                    );
                }
                FoldBounds::Fold(fold_spring) => {
                    let closed = shut(bounds);
                    bg.set_channel(Channel::Bounds, closed);
                    self.animate(
                        &mut node.sent.background,
                        Channel::Bounds,
                        closed,
                        curve(fold_spring),
                        0,
                    );
                }
            }
        }
        let own_recolor = node
            .look
            .recolor
            .map(|own| {
                if self.mode.recolor_all {
                    self.recolor.unwrap_or(own)
                } else {
                    own
                }
            })
            .filter(|_| !self.mode.snap_color);
        let Some(recolor) = own_recolor else {
            node.sent.background_leaving = None;
            if let Some(recolor) = self.recolor.filter(|_| !self.mode.snap_color)
                && let Some(background) = background
            {
                self.glide_color_on_existing(&mut node.sent.background, &background, recolor);
                ids.push(self.send_moving(&mut node.sent.background, background, spring));
                return;
            }
            self.send_some(&mut node.sent.background, background, spring, ids);
            return;
        };
        let Some(background) = background else {
            self.fade_out_background(node, whole, recolor, ids);
            return;
        };
        node.sent.background_leaving = None;
        let slot = &mut node.sent.background;
        self.prime_background_fade(slot, &background, drawn);
        if let Some(move_spring) = spring {
            if move_spring == recolor {
                ids.push(self.send_moving(slot, background, Some(move_spring)));
                return;
            }
            self.glide_color_on_existing(slot, &background, recolor);
            ids.push(self.send_moving(slot, background, Some(move_spring)));
        } else {
            ids.push(self.send_gliding(slot, background, Some(recolor), &Channel::RECOLOR));
        }
    }

    fn prime_background_fade(&mut self, slot: &mut Slot, background: &NodeData, drawn: bool) {
        let NodeData::Rectangle(rect) = background else {
            return;
        };
        if rect.color[3] <= 0.0 || rect.bottom.is_some() {
            return;
        }
        if drawn && slot.is_none() {
            let mut clear = *rect;
            clear.color[3] = 0.0;
            self.send(slot, NodeData::Rectangle(clear));
        } else if let Some((_, NodeData::Rectangle(prev))) = slot
            && prev.color[3] == 0.0
            && prev.color[..3]
                .iter()
                .zip(&rect.color[..3])
                .any(|(a, b)| a.to_bits() != b.to_bits())
        {
            let mut matched = *prev;
            matched.color = [rect.color[0], rect.color[1], rect.color[2], 0.0];
            self.send(slot, NodeData::Rectangle(matched));
        }
    }

    fn fade_out_background<M>(
        &mut self,
        node: &mut Node<M>,
        whole: Rect,
        recolor: Spring,
        ids: &mut Vec<NodeId>,
    ) {
        let radii = node.look.drawn_radii(whole.width, whole.height);
        let slot = &mut node.sent.background;
        let leaving = node.sent.background_leaving;
        match slot.as_ref() {
            Some((_, NodeData::Rectangle(prev))) if prev.color[3] > 0.0 => {
                let cookie = *node
                    .sent
                    .background_leaving
                    .get_or_insert_with(|| self.ids.cookie());
                let clear = NodeData::Rectangle(Rectangle {
                    rect: whole,
                    radii,
                    color: [prev.color[0], prev.color[1], prev.color[2], 0.0],
                    bottom: None,
                    border: None,
                });
                if let Some(target) = clear.channel(Channel::Color) {
                    self.animate(slot, Channel::Color, target, curve(recolor), cookie);
                }
                ids.push(self.send(slot, clear));
            }
            Some((_, NodeData::Rectangle(prev))) if leaving.is_some() => {
                let clear = NodeData::Rectangle(Rectangle {
                    rect: whole,
                    radii,
                    color: prev.color,
                    bottom: None,
                    border: None,
                });
                ids.push(self.send(slot, clear));
            }
            Some((id, _)) => {
                let id = *id;
                *slot = None;
                node.sent.background_leaving = None;
                self.destroy(id);
            }
            None => {
                node.sent.background_leaving = None;
            }
        }
    }

    fn update_wave<M>(&mut self, node: &mut Node<M>, was: Option<[f32; 4]>) {
        // A wave goes on about where the fill is laid out, which changing ends.
        let laid = node
            .sent
            .background
            .as_ref()
            .and_then(|(_, sent)| sent.channel(Channel::Bounds));
        if (node.sent.wave != node.look.wave || node.look.wave.is_some() && was != laid)
            && let Some(target) = laid
        {
            match node.look.wave {
                Some(wave) => {
                    let slot = &mut node.sent.background;
                    self.go_along(slot, Channel::Bounds, target, wave.curve());
                }
                None if node.sent.wave.is_some() && !self.mode.snap_layout => {
                    let slot = &mut node.sent.background;
                    self.go_along(slot, Channel::Bounds, target, curve(Spring::QUICK));
                }
                None => {}
            }
        }
        node.sent.wave = node.look.wave;
    }

    fn send_content<M>(
        &mut self,
        node: &mut Node<M>,
        spring: Option<Spring>,
        ids: &mut Vec<NodeId>,
    ) {
        let content = self.content(node);
        let mut sent = std::mem::take(&mut node.sent.content).into_iter();
        for data in content {
            let mut slot = sent.next();
            let id = if let Some(recolor) = self.recolor.filter(|_| !self.mode.snap_color) {
                self.glide_color_on_existing(&mut slot, &data, recolor);
                self.send_moving(&mut slot, data, spring)
            } else {
                self.send_moving(&mut slot, data, spring)
            };
            ids.push(id);
            node.sent.content.extend(slot);
        }
        for (id, _) in sent {
            self.destroy(id);
        }
    }

    pub(super) fn fade_loaded_picture<M>(
        &mut self,
        node: &mut Node<M>,
        drawn: bool,
        opacity: [f32; 4],
    ) {
        if !matches!(node.shown, Shown::Picture(_)) {
            return;
        }
        let loaded = !node.sent.content.is_empty();
        if drawn
            && loaded
            && !node.sent.picture_loaded
            && let Some(fade_spring) = node.look.fade_on_load
            && let Some((_, mut current)) = node.sent.group.clone()
        {
            let target_opacity = current.channel(Channel::Opacity).unwrap_or(opacity);
            current.set_channel(Channel::Opacity, [0.0; 4]);
            self.send(&mut node.sent.group, current);
            self.animate(
                &mut node.sent.group,
                Channel::Opacity,
                target_opacity,
                curve(fade_spring),
                0,
            );
        }
        node.sent.picture_loaded = loaded;
    }

    fn blink<M>(&mut self, node: &mut Node<M>, ids: &mut Vec<NodeId>) {
        let place = node.place;
        let (caret, length) = match &mut node.shown {
            Shown::Entry(field) if node.touched.typing && !field.read_only => {
                (self.caret(field, place), field.text.as_str().len())
            }
            _ => (None, 0),
        };
        if let Some(id) = self.update_caret(&mut node.sent, caret, length) {
            ids.push(id);
        }
    }

    pub(crate) fn update_caret(
        &mut self,
        sent: &mut crate::tree::Sent,
        caret: Option<NodeData>,
        revision: usize,
    ) -> Option<NodeId> {
        let Some(caret) = caret else {
            if let Some((id, _)) = sent.caret.take() {
                self.destroy(id);
            }
            sent.blinking_since = None;
            return None;
        };
        let moved =
            sent.caret.as_ref().is_none_or(|(_, was)| *was != caret) || sent.caret_text != revision;
        sent.caret_text = revision;
        let color = match &caret {
            NodeData::Rectangle(rectangle) => rectangle.color,
            _ => unreachable!("a caret is a rectangle"),
        };
        let caret_id = if moved {
            if let Some((id, _)) = sent.caret.take() {
                self.destroy(id);
            }
            let mut slot = None;
            let id = self.send_moving(&mut slot, caret, None);
            let blink = Curve::Sweep {
                span: [0.0, 0.0, 0.0, -color[3]],
                travel: BLINK_FADE,
                wait: BLINK_WAIT,
            };
            self.go_along(&mut slot, Channel::Color, color, blink);
            sent.caret = slot;
            sent.blinking_since = Some(self.now);
            Some(id)
        } else {
            sent.caret.as_ref().map(|(id, _)| *id)
        };
        if let Some(since) = sent.blinking_since {
            let until = since + BLINK_FOR;
            if self.now < until {
                self.blinks_until = Some(self.blinks_until.map_or(until, |due| due.min(until)));
            } else {
                sent.blinking_since = None;
                self.go_along(&mut sent.caret, Channel::Color, color, curve(Spring::QUICK));
            }
        }
        caret_id
    }
}

fn raise_dragged_children<M>(node: &Node<M>, children: &mut Vec<NodeId>) {
    if !node.touched_within {
        return;
    }
    let dragged: Vec<NodeId> = node
        .children
        .iter()
        .filter(|child| child.touched.lens_drag_x.is_some())
        .filter_map(|child| child.sent.group.as_ref().map(|(id, _)| *id))
        .collect();
    if dragged.is_empty() {
        return;
    }
    let mut raised = Vec::with_capacity(dragged.len());
    children.retain(|&id| {
        if dragged.contains(&id) {
            raised.push(id);
            false
        } else {
            true
        }
    });
    children.extend(raised);
}
