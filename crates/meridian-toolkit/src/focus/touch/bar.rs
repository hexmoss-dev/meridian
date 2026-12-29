use meridian_canvas::{NodeId, Rect};
use meridian_style::Style;
use meridian_text::Typesetter;

use super::super::text::{TextAction, TextCapabilities};
use crate::{
    button::button,
    i18n::tr,
    input::Frame,
    navigation::{CAPSULE_ROOM, floating_surface},
    tree::{Node, Place, Shown},
    view::{Axis, Insets, View},
};

const BAR_GAP: f32 = 10.0;
const BAR_BELOW_GAP: f32 = 24.0;
const BAR_MARGIN: f32 = 8.0;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TouchBarAction {
    pub(crate) action: TextAction,
    pub(crate) label: String,
    pub(crate) rect: Rect,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TouchBarLayout {
    pub(crate) node: NodeId,
    pub(crate) rect: Rect,
    pub(crate) actions: Vec<TouchBarAction>,
}

pub(crate) fn touch_bar_actions(caps: TextCapabilities) -> Vec<TextAction> {
    let mut actions = Vec::with_capacity(4);
    if caps.editable && !caps.secret && caps.has_selection {
        actions.push(TextAction::Cut);
    }
    if !caps.secret && caps.has_selection {
        actions.push(TextAction::Copy);
    }
    if caps.editable {
        actions.push(TextAction::Paste);
    }
    if !caps.is_empty {
        actions.push(TextAction::SelectAll);
    }
    actions
}

fn action_label(action: TextAction) -> String {
    match action {
        TextAction::Cut => tr!("cut"),
        TextAction::Copy => tr!("copy"),
        TextAction::Paste => tr!("paste"),
        TextAction::SelectAll => tr!("select-all"),
    }
}

pub(crate) fn build_touch_bar_view<M: 'static>(actions: &[TextAction]) -> View<M> {
    use crate::WidgetMotion;

    let buttons = actions.iter().map(|&action| {
        button(action_label(action))
            .on_toolbar()
            .on_glass()
            .press_scale()
    });
    let mut view = floating_surface(
        crate::row(buttons).spacing(CAPSULE_ROOM),
        Insets::all(CAPSULE_ROOM),
    );
    view.look_mut().glass_scope = Some(crate::view::GlassScope::Scheme);
    view
}

fn place_bar_rect(anchor: Rect, (width, height): (f32, f32), viewport: Rect) -> Rect {
    let min_x = viewport.x + BAR_MARGIN;
    let max_x = (viewport.x + viewport.width - width - BAR_MARGIN).max(min_x);
    let x = (anchor.x + anchor.width * 0.5 - width * 0.5).clamp(min_x, max_x);
    let min_y = viewport.y + BAR_MARGIN;
    let max_y = (viewport.y + viewport.height - height - BAR_MARGIN).max(min_y);
    let above_y = anchor.y - BAR_GAP - height;
    let y = if above_y >= min_y {
        above_y
    } else {
        (anchor.y + anchor.height + BAR_BELOW_GAP).clamp(min_y, max_y)
    };
    Rect {
        x,
        y,
        width,
        height,
    }
}

pub(super) fn layout_touch_bar(
    target: NodeId,
    actions: &[TextAction],
    anchor: Rect,
    viewport: Rect,
    typesetter: &mut Typesetter,
    style: Option<&Style>,
) -> (Node<()>, TouchBarLayout) {
    let view = match style {
        Some(style) => crate::density::with_style(style, || {
            let mut view = build_touch_bar_view(actions);
            view.in_style(style);
            view
        }),
        None => build_touch_bar_view(actions),
    };
    let mut node = Node::new(view);
    let width = node
        .measure(Axis::Across, None, typesetter)
        .1
        .ceil()
        .max(1.0);
    let height = node
        .measure(Axis::Down, Some(width), typesetter)
        .1
        .ceil()
        .max(1.0);
    let rect = place_bar_rect(anchor, (width, height), viewport);
    node.allocate_root(
        Place {
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
        },
        typesetter,
    );
    let mut rects = Vec::with_capacity(actions.len());
    collect_bar_button_rects(&node, Frame::SURFACE, actions.len(), &mut rects);
    let items = actions
        .iter()
        .enumerate()
        .map(|(idx, &action)| TouchBarAction {
            action,
            label: action_label(action),
            rect: rects.get(idx).copied().unwrap_or(rect),
        })
        .collect();
    (
        node,
        TouchBarLayout {
            node: target,
            rect,
            actions: items,
        },
    )
}

fn collect_bar_button_rects<M>(node: &Node<M>, parent: Frame, count: usize, out: &mut Vec<Rect>) {
    let frame = parent.of(node);
    if matches!(
        node.shown,
        Shown::Boxed {
            axis: Axis::Across,
            ..
        }
    ) && node.children.len() == count
    {
        for child in &node.children {
            let child_frame = frame.within(node).of(child);
            out.push(Rect {
                x: child_frame.x,
                y: child_frame.y,
                width: child.place.width * child_frame.scale,
                height: child.place.height * child_frame.scale,
            });
        }
        return;
    }
    for (idx, child) in node.children.iter().enumerate() {
        collect_bar_button_rects(child, frame.within_child(node, idx), count, out);
        if !out.is_empty() {
            return;
        }
    }
}
