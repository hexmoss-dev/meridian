use std::time::Instant;

use meridian_canvas::{Edit, NodeId};
use meridian_style::Style;
use meridian_text::Typesetter;
use wayland_client::Proxy;

use crate::{
    app::{Drawn, KeysHeld, On},
    display::Display,
    draw::{DrawMode, Drawing, Fade},
    focus,
    input::{self, Frame},
    tree::Node,
};

impl Drawn {
    #[expect(
        clippy::too_many_arguments,
        reason = "what is drawn, where, and with what"
    )]
    pub(in crate::app) fn draw<M: 'static>(
        &mut self,
        on: On<'_>,
        root: &mut Node<M>,
        gone: &mut Vec<Node<M>>,
        fade: Option<Fade>,
        display: &Display,
        typesetter: &mut Typesetter,
        style: &Style,
    ) -> bool {
        self.draw_in(on, root, gone, fade, display, typesetter, style, style)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "what is drawn, where, and with what"
    )]
    pub(in crate::app) fn draw_in<M: 'static>(
        &mut self,
        on: On<'_>,
        root: &mut Node<M>,
        gone: &mut Vec<Node<M>>,
        fade: Option<Fade>,
        display: &Display,
        typesetter: &mut Typesetter,
        style: &Style,
        base_style: &Style,
    ) -> bool {
        let (width, height) = on.size;
        if self.keys == KeysHeld::ForDrawing {
            self.keys = KeysHeld::Drawn;
        }
        self.prepare_frame(&on, root, display, typesetter);
        let resized = on.snap_on_resize && self.size.is_some_and(|was| was != on.size);
        let snap_reshape = on.snap_layout && !on.track_arrivals;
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
                transition: corner_morph.filter(|_| !resized && !snap_reshape),
                recolor: None,
                parent_fade: None,
                held: false,
                hover_revealed: false,
                afresh: prev_style != Some(*style),
                leaving: frame_leaving(scheme_changed, snap_reshape, resized),
                mode: DrawMode {
                    pace: self.fingers.motion_pace(),
                    track_arrivals: on.track_arrivals,
                    snap_layout: on.snap_layout || resized,
                    snap_resize_transitions: snap_reshape,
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
            if scheme_changed || snap_reshape {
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
            base_style,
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
}

fn frame_leaving(scheme_changed: bool, snap_reshape: bool, resized: bool) -> crate::draw::Leaving {
    if scheme_changed || snap_reshape {
        crate::draw::Leaving::Canceled
    } else if resized {
        crate::draw::Leaving::Resize
    } else {
        crate::draw::Leaving::Allowed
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
