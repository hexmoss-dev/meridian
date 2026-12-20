//! Canvas overlay nodes for touch text selection handles and the floating
//! touch action pill bar.

use meridian_canvas::{
    Color, Edit, FillRule, Group, NodeData, NodeId, Paint, Path, PathElement, Point, Rect,
    Rectangle,
};

use super::{Drawing, Slot};
use crate::{
    focus::{
        CARET_DROP_Y, HANDLE_RADIUS, HandleKind, TextAction, TouchBarAction, TouchBarLayout,
        VisibleHandle,
    },
    tree::{Node, Shown},
    view::Axis,
};

pub(crate) struct TouchBarDraw<'a> {
    pub(crate) node: Node<()>,
    pub(crate) layout: &'a TouchBarLayout,
    pub(crate) pressed: Option<TextAction>,
}

const CIRCLE_K: f32 = 0.552_284_8;
const STEM_WIDTH: f32 = 2.0;

#[derive(Default)]
pub(crate) struct TouchOverlay {
    root_group: Slot,
    children: Vec<NodeId>,
    handles: Vec<Slot>,
    bar: Option<Node<()>>,
    bar_layout: Option<TouchBarLayout>,
}

impl Drawing<'_> {
    pub(crate) fn apply_touch_overlay(
        &mut self,
        overlay: &mut TouchOverlay,
        content_root: NodeId,
        current_root: &mut Option<NodeId>,
        handles: &[VisibleHandle],
        bar: Option<TouchBarDraw<'_>>,
        accent: Color,
    ) -> NodeId {
        if handles.is_empty() && bar.is_none() {
            self.clear_touch_overlay(overlay, current_root);
            return content_root;
        }
        let handle_nodes = build_handle_nodes(handles, accent);
        let mut children = Vec::with_capacity(1 + handle_nodes.len() + usize::from(bar.is_some()));
        children.push(content_root);
        self.sync_handle_slots(&mut overlay.handles, handle_nodes, &mut children);
        if let Some(bar_id) = self.sync_bar_node(overlay, bar) {
            children.push(bar_id);
        }
        let group = self.send(&mut overlay.root_group, NodeData::Group(Group::default()));
        if *current_root != Some(group) {
            self.edits.push(Edit::Root(Some(group)));
            *current_root = Some(group);
        }
        if overlay.children != children {
            self.edits.push(Edit::Children {
                group,
                children: children.clone(),
            });
            overlay.children = children;
        }
        group
    }

    pub(crate) fn clear_touch_overlay(
        &mut self,
        overlay: &mut TouchOverlay,
        current_root: &mut Option<NodeId>,
    ) {
        if let Some((group, _)) = overlay.root_group.take() {
            if !overlay.children.is_empty() {
                self.edits.push(Edit::Children {
                    group,
                    children: Vec::new(),
                });
                overlay.children.clear();
            }
            self.destroy(group);
            if *current_root == Some(group) {
                *current_root = None;
            }
        }
        for (id, _) in overlay.handles.drain(..).flatten() {
            self.destroy(id);
        }
        if let Some(bar) = overlay.bar.take() {
            self.forget(bar);
        }
        overlay.bar_layout = None;
    }

    fn sync_handle_slots(
        &mut self,
        slots: &mut Vec<Slot>,
        nodes: Vec<NodeData>,
        out: &mut Vec<NodeId>,
    ) {
        let count = nodes.len();
        if slots.len() < count {
            slots.resize_with(count, || None);
        }
        for (slot, data) in slots.iter_mut().zip(nodes) {
            out.push(self.send(slot, data));
        }
        for (id, _) in slots.drain(count..).flatten() {
            self.destroy(id);
        }
    }

    fn sync_bar_node(
        &mut self,
        overlay: &mut TouchOverlay,
        bar: Option<TouchBarDraw<'_>>,
    ) -> Option<NodeId> {
        let Some(TouchBarDraw {
            node: next_node,
            layout: bar_layout,
            pressed,
        }) = bar
        else {
            if let Some(old) = overlay.bar.take() {
                self.forget(old);
            }
            overlay.bar_layout = None;
            return None;
        };
        let same_look = overlay.bar.as_ref().is_some_and(|cur| {
            cur.look.glass == next_node.look.glass
                && cur.look.fill == next_node.look.fill
                && cur.look.foreground == next_node.look.foreground
                && cur.look.border == next_node.look.border
        });
        let same_layout =
            same_look && overlay.bar_layout.as_ref() == Some(bar_layout) && !self.afresh;
        if !same_layout {
            if let Some(old) = overlay.bar.take() {
                self.forget(old);
            }
            overlay.bar = Some(next_node);
            overlay.bar_layout = Some(bar_layout.clone());
        }
        let bar = overlay.bar.as_mut()?;
        mark_bar_pressed(bar, &bar_layout.actions, pressed);
        Some(self.node(bar, None).0)
    }
}

fn mark_bar_pressed(
    node: &mut Node<()>,
    actions: &[TouchBarAction],
    pressed: Option<TextAction>,
) -> bool {
    if matches!(
        node.shown,
        Shown::Boxed {
            axis: Axis::Across,
            ..
        }
    ) && node.children.len() == actions.len()
    {
        let mut dirty = false;
        for (child, item) in node.children.iter_mut().zip(actions) {
            let is_pressed = pressed == Some(item.action);
            if child.touched.pressed != is_pressed {
                child.touched.pressed = is_pressed;
                child.sent.subtree_clean = false;
                dirty = true;
            }
        }
        if dirty {
            node.sent.subtree_clean = false;
        }
        return dirty;
    }
    let mut dirty = false;
    for child in &mut node.children {
        dirty |= mark_bar_pressed(child, actions, pressed);
    }
    if dirty {
        node.sent.subtree_clean = false;
    }
    dirty
}

fn build_handle_nodes(handles: &[VisibleHandle], accent: Color) -> Vec<NodeData> {
    let mut nodes = Vec::with_capacity(handles.len() * 2);
    for handle in handles {
        let anchor = handle.anchor;
        if handle.kind != HandleKind::Caret {
            nodes.push(NodeData::Rectangle(Rectangle {
                rect: Rect {
                    x: anchor.x - STEM_WIDTH * 0.5,
                    y: anchor.top,
                    width: STEM_WIDTH,
                    height: anchor.height,
                },
                radii: [1.0; 4],
                color: accent,
                bottom: None,
                border: None,
            }));
        }
        nodes.push(teardrop_path(
            handle.kind,
            (anchor.x, anchor.top + anchor.height),
            accent,
        ));
    }
    nodes
}

fn teardrop_path(kind: HandleKind, (ax, ay): (f32, f32), color: Color) -> NodeData {
    let r = HANDLE_RADIUS;
    let k = r * CIRCLE_K;
    let pt = |x, y| Point { x, y };
    let elements = match kind {
        HandleKind::Caret => {
            let cy = ay + CARET_DROP_Y;
            vec![
                PathElement::Move(pt(ax, ay)),
                PathElement::Cubic(pt(ax + 3.0, ay + 4.0), pt(ax + r, cy - 4.5), pt(ax + r, cy)),
                PathElement::Cubic(pt(ax + r, cy + k), pt(ax + k, cy + r), pt(ax, cy + r)),
                PathElement::Cubic(pt(ax - k, cy + r), pt(ax - r, cy + k), pt(ax - r, cy)),
                PathElement::Cubic(pt(ax - r, cy - 4.5), pt(ax - 3.0, ay + 4.0), pt(ax, ay)),
                PathElement::Close,
            ]
        }
        HandleKind::Start => {
            let (cx, cy) = (ax - r, ay + r);
            vec![
                PathElement::Move(pt(ax, ay)),
                PathElement::Line(pt(ax, cy)),
                PathElement::Cubic(pt(ax, cy + k), pt(cx + k, cy + r), pt(cx, cy + r)),
                PathElement::Cubic(pt(cx - k, cy + r), pt(cx - r, cy + k), pt(cx - r, cy)),
                PathElement::Cubic(pt(cx - r, cy - k), pt(cx - k, ay), pt(cx, ay)),
                PathElement::Line(pt(ax, ay)),
                PathElement::Close,
            ]
        }
        HandleKind::End => {
            let (cx, cy) = (ax + r, ay + r);
            vec![
                PathElement::Move(pt(ax, ay)),
                PathElement::Line(pt(cx, ay)),
                PathElement::Cubic(pt(cx + k, ay), pt(cx + r, cy - k), pt(cx + r, cy)),
                PathElement::Cubic(pt(cx + r, cy + k), pt(cx + k, cy + r), pt(cx, cy + r)),
                PathElement::Cubic(pt(cx - k, cy + r), pt(ax, cy + k), pt(ax, cy)),
                PathElement::Line(pt(ax, ay)),
                PathElement::Close,
            ]
        }
    };
    NodeData::Path(Path {
        elements,
        paint: Paint::Fill {
            rule: FillRule::NonZero,
            color,
        },
    })
}
