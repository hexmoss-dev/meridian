//! Top-center edge hover and drag sensing inside the panel surface for the
//! Connectivity Shelf.

use meridian_toolkit::{
    DragData, DropData, DropEvent, DropPhase, View, WidgetInput, surface::Output,
};

use super::{Bars, Message, look::FLOATING_BAR_TOP_OFFSET};
use crate::{
    connectivity_shelf::state::{in_top_center_drag, in_top_center_edge},
    edge::Look,
};

#[derive(Clone)]
pub(super) enum BarEvent {
    Changed,
    EdgePointer {
        output: String,
        width: f32,
        top_offset: f32,
        at: Option<(f32, f32)>,
    },
    EdgeDragEnter(String),
    EdgeDragLeave,
    EdgeDrop(String, DropData),
}

pub(crate) fn attach_edge_sensor<M: 'static>(
    view: View<M>,
    output_width: f32,
    on_pointer: impl Fn(Option<(f32, f32)>) -> M + 'static,
    on_drag_over: impl Fn() -> M + 'static,
    on_drag_leave: impl Fn() -> M + 'static,
    on_drop: impl Fn(DropData) -> M + 'static,
) -> View<M> {
    view.on_pointer(on_pointer)
        .on_drop(move |event: DropEvent| {
            if !matches!(event.carried, DragData::Files | DragData::Text(_)) {
                return None;
            }
            match event.phase {
                DropPhase::Over if in_top_center_drag(output_width, event.x) => {
                    Some(on_drag_over())
                }
                DropPhase::Left => Some(on_drag_leave()),
                DropPhase::Dropped(data) if in_top_center_drag(output_width, event.x) => {
                    Some(on_drop(data))
                }
                DropPhase::Over | DropPhase::Dropped(_) => None,
            }
        })
}

pub(crate) fn edge_top_offset(look: Look) -> f32 {
    if look.floats() {
        FLOATING_BAR_TOP_OFFSET
    } else {
        0.0
    }
}

impl Bars {
    pub(super) fn with_connectivity_edge(
        &self,
        output: &Output,
        look: Look,
        bar: View<Message>,
    ) -> View<Message> {
        if !self.shell.connectivity.snapshot().enabled {
            return bar;
        }
        let output_width = output.width as f32;
        let top_offset = edge_top_offset(look);
        let pointer_output = output.name.clone();
        let drag_output = output.name.clone();
        let drop_output = output.name.clone();
        attach_edge_sensor(
            bar,
            output_width,
            move |at| {
                Message::Connectivity(BarEvent::EdgePointer {
                    output: pointer_output.clone(),
                    width: output_width,
                    top_offset,
                    at,
                })
            },
            move || Message::Connectivity(BarEvent::EdgeDragEnter(drag_output.clone())),
            || Message::Connectivity(BarEvent::EdgeDragLeave),
            move |data| Message::Connectivity(BarEvent::EdgeDrop(drop_output.clone(), data)),
        )
    }

    pub(super) fn connectivity_bar_heard(&mut self, event: BarEvent) -> bool {
        match event {
            BarEvent::Changed => {
                if !self.shell.connectivity.snapshot().enabled {
                    self.connectivity_edge_hovered = None;
                }
                self.center.maybe_place_connectivity(&self.sender);
                true
            }
            BarEvent::EdgePointer {
                output,
                width,
                top_offset,
                at,
            } => {
                self.update_connectivity_edge_hover(&output, width, top_offset, at);
                false
            }
            BarEvent::EdgeDragEnter(output) => {
                self.shell.connectivity.edge_drag_enter(Some(output));
                false
            }
            BarEvent::EdgeDragLeave => {
                self.shell.connectivity.edge_drag_leave();
                false
            }
            BarEvent::EdgeDrop(output, data) => {
                self.shell.connectivity.edge_drop(Some(output), data);
                false
            }
        }
    }

    fn update_connectivity_edge_hover(
        &mut self,
        output: &str,
        width: f32,
        top_offset: f32,
        at: Option<(f32, f32)>,
    ) {
        let in_zone = at.is_some_and(|(x, y)| in_top_center_edge(width, top_offset, x, y));
        let was_here = self.connectivity_edge_hovered.as_deref() == Some(output);
        if in_zone && !was_here {
            self.connectivity_edge_hovered = Some(output.to_owned());
            self.shell
                .connectivity
                .edge_hover(Some(output.to_owned()), true);
        } else if !in_zone && was_here {
            self.connectivity_edge_hovered = None;
            self.shell
                .connectivity
                .edge_hover(Some(output.to_owned()), false);
        }
    }
}
