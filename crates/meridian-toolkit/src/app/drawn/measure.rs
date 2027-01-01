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

/// Critically damped ~212 ms spring crossfading adaptive glass foreground ink,
/// symbolic icons, and inset fills when backdrop polarity shifts live.
pub(crate) const GLASS_RECOLOR: meridian_motion::Spring = meridian_motion::Spring::QUICK;

pub(in crate::app) struct GaugeSync<'a> {
    pub(in crate::app) active: bool,
    pub(in crate::app) preserve_polarity: bool,
    pub(in crate::app) gauged: &'a mut Option<crate::app::glass::GaugeRect>,
    pub(in crate::app) polarity: &'a mut meridian_style::BackdropPolarity,
    pub(in crate::app) snap: &'a mut bool,
}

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
        self.draw_with_gauge(
            on,
            root,
            gone,
            fade,
            display,
            typesetter,
            (style, base_style),
            None,
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "what is drawn, where, and with optional atomic glass gauge sync"
    )]
    pub(in crate::app) fn draw_with_gauge<M: 'static>(
        &mut self,
        on: On<'_>,
        root: &mut Node<M>,
        gone: &mut Vec<Node<M>>,
        fade: Option<Fade>,
        display: &Display,
        typesetter: &mut Typesetter,
        (style, base_style): (&Style, &Style),
        gauge: Option<GaugeSync<'_>>,
    ) -> bool {
        let (width, height) = on.size;
        let now = Instant::now();
        if self.keys == KeysHeld::ForDrawing {
            self.keys = KeysHeld::Drawn;
        }
        self.prepare_frame(&on, root, display, typesetter, style, fade.is_some());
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
            let transition = style_transition(prev_style.as_ref(), style, on.snap_glass_ink);
            let (signals, link) = draw_signals_and_link(style);
            let mut drawing = Drawing {
                typesetter: &mut *typesetter,
                fonts: &mut *fonts,
                pictures: &mut asking,
                ids: &mut self.ids,
                edits: &mut edits,
                signals,
                foreground: style.card.foreground,
                ground: style.dialog.background,
                focus_ring: style.focus_ring(),
                selection: style.selection(),
                link,
                default_link: link,
                transition: transition
                    .corner_morph
                    .filter(|_| !resized && !snap_reshape),
                recolor: transition.recolor,
                parent_fade: None,
                held: false,
                hover_revealed: false,
                afresh: prev_style != Some(*style),
                leaving: frame_leaving(transition.scheme_changed, snap_reshape, resized),
                mode: DrawMode {
                    pace: self.fingers.motion_pace(),
                    track_arrivals: on.track_arrivals,
                    snap_layout: on.snap_layout || resized,
                    snap_resize_transitions: snap_reshape,
                    snap_color: transition.snap_color,
                    recolor_all: transition.recolor.is_some(),
                    corner_morph: transition.corner_morph,
                    touch_reveal: self.fingers.touch_active() || !display.has_pointer(),
                    root_drawn: false,
                },
                scale: on.surface.scale(),
                now,
                blinks_until: None,
                surface: Some(on.surface.wl_surface().id()),
            };
            for node in gone.drain(..) {
                drawing.forget(node);
            }
            if transition.scheme_changed || snap_reshape {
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
            retire_probe_node(&mut self.pending_probe_destroy, &mut drawing, on.shows);
            self.blinks_until = drawing.blinks_until;
            asking.finish(display);
            faded
        };
        self.sent |= !edits.is_empty();
        submit_frame_edits(&on, root, &edits, gauge);
        on.surface.want_cursor(self.fingers.cursor(root));
        on.surface
            .set_text_loupe(on.shows.then(|| self.focus.text_loupe()).flatten());
        self.ids.sent();
        self.content_origin = (on.content.x, on.content.y);
        self.popovers(
            on.parent,
            on.content,
            on.surface.scale(),
            now,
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
        style: &Style,
        fading: bool,
    ) {
        self.allocate_with_file_pictures(on, root, display, typesetter);
        if let Some(crate::app::Parent::Window(surface)) = on.parent {
            super::opaque::sync_window_opaque(surface, root, style, on.shows, fading, on.content);
        }
        if let Some(layer) = on.solid {
            let mut solid = Vec::new();
            input::solid(root, Frame::SURFACE, &mut solid);
            layer.reach_solid(solid);
        }
        self.fingers.mark(root);
        self.focus.mark(root);
        if let Some(rect) = on.surface.take_occluded() {
            let handled = self.focus.focused().is_none_or(|id| {
                focus::scroll_focused_clear_of_occlusion(root, id, rect, typesetter).0
            });
            on.surface.ack_occlusion(handled);
        }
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

fn draw_signals_and_link(style: &Style) -> ([meridian_canvas::Color; 3], meridian_canvas::Color) {
    if style.glass {
        (
            [
                style.glass_success().color,
                style.glass_warning().color,
                style.glass_destructive().color,
            ],
            style.glass_accent().color,
        )
    } else {
        (
            [style.success.color, style.warning.color, style.error.color],
            style.accent.color,
        )
    }
}

struct StyleTransition {
    scheme_changed: bool,
    snap_color: bool,
    recolor: Option<meridian_motion::Spring>,
    corner_morph: Option<meridian_motion::Spring>,
}

fn style_transition(prev: Option<&Style>, next: &Style, snap_glass_ink: bool) -> StyleTransition {
    let scheme_changed = prev.is_some_and(|was| was.scheme != next.scheme);
    let only_glass_ink_changed = prev.is_some_and(|was| {
        was.glass_dark_ink() != next.glass_dark_ink()
            && was.for_glass_polarity(next.glass_dark_ink()) == *next
    });
    let style_changed = prev.is_some_and(|was| was != next);
    let smooth_glass_recolor = only_glass_ink_changed && !snap_glass_ink;
    let corner_changed =
        prev.is_some_and(|was| was.corner_scale.to_bits() != next.corner_scale.to_bits());
    StyleTransition {
        scheme_changed,
        snap_color: style_changed && !smooth_glass_recolor,
        recolor: smooth_glass_recolor.then_some(GLASS_RECOLOR),
        corner_morph: (corner_changed && !scheme_changed).then_some(meridian_motion::Spring::QUICK),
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

fn submit_frame_edits<M>(
    on: &On<'_>,
    root: &Node<M>,
    edits: &[Edit],
    gauge: Option<GaugeSync<'_>>,
) {
    if !edits.is_empty()
        || on.surface.pending()
        || crate::surface::has_pending_commit(on.surface.wl_surface())
    {
        if let Some(mut sync) = gauge {
            stage_adaptive_gauge(on.surface, root, on.size, &mut sync);
        }
        on.surface.edit(edits);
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

fn retire_probe_node(pending: &mut Option<NodeId>, drawing: &mut Drawing<'_>, shows: bool) {
    let Some(probe_node) = pending.take() else {
        return;
    };
    if !shows {
        drawing.edits.push(Edit::Root(None));
    }
    drawing.edits.push(Edit::Destroy(probe_node));
    drawing.ids.release(probe_node);
}

fn stage_adaptive_gauge<M>(
    surface: &dyn crate::surface::Showing,
    root: &Node<M>,
    size: (u32, u32),
    sync: &mut GaugeSync<'_>,
) {
    let wanted = sync
        .active
        .then(|| crate::app::glass::active_glass_bounds(root, size))
        .flatten();
    if crate::app::glass::gauge_rect_drifted(*sync.gauged, wanted) {
        surface.stage_gauge_rect(wanted);
        *sync.gauged = wanted;
        if wanted.is_none() {
            if !sync.preserve_polarity {
                sync.polarity.reset();
            }
            *sync.snap = false;
        }
    }
}
