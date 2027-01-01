//! The views a component last described, kept: where each was laid out
//! and what it was sent to the compositor as, so that a new description
//! changes only what differs.

mod callbacks;
mod lazy;
mod owned;
mod popover;
mod scrolled;
mod shown;
mod side_panel;
mod update;

pub(crate) use self::callbacks::layout_root_origin;
pub(crate) use self::lazy::{Lazy, LazyRows};
pub(crate) use self::popover::Popover;
pub(crate) use self::shown::{CentredFit, Fitted, How, Shown, Text};
#[cfg(any(test, all(feature = "testing", feature = "own-drawing")))]
pub(crate) use self::side_panel::SIDEBAR_SHRINK_DEADBAND;
pub(crate) use self::side_panel::SidePanel;

use std::{
    any::Any,
    collections::{HashMap, VecDeque},
    panic::Location,
    time::{Duration, Instant},
};

use meridian_canvas::{Curve, NodeData, NodeId, Point};
use meridian_motion::Spring;

use crate::{
    draw::DrawnFrom,
    view::{
        Axis, HandlerBox, Key, Layout, Leap, Look, Placed, ScrollOffsetTarget, Slide, Wave, When,
    },
};

#[derive(Clone, Copy)]
pub(crate) enum Measured {
    Size {
        axis: Axis,
        for_size: Option<f32>,
        surface: u32,
        result: (f32, f32),
    },
    Baseline {
        for_width: Option<f32>,
        given_height: Option<f32>,
        surface: u32,
        result: Option<f32>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct Place {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) width: f32,
    pub(crate) height: f32,
}

pub(crate) const MAX_SCROLL_ANCHORS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ScrollAnchor {
    pub(crate) key: Key,
    pub(crate) start: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Scrolled {
    pub(crate) axis: Axis,
    pub(crate) offset: f32,
    pub(crate) most: f32,
    pub(crate) shown: f32,
    pub(crate) laid: f32,
    pub(crate) laid_glide: Option<(u32, u32)>,
    pub(crate) laid_page: Option<(usize, bool, bool)>,
    pub(crate) glide: Option<Glide>,
    pub(crate) snap_glide: bool,
    pub(crate) grows: Option<f32>,
    pub(crate) told: Option<f32>,
    pub(crate) told_bounds: Option<(u32, u32, u32)>,
    pub(crate) told_past_top: Option<bool>,
    pub(crate) paged: Option<Paged>,
    pub(crate) bar: Bar,
    pub(crate) bar_ends: (f32, f32),
    /// Base start bar clearance before adding any pinned header's height.
    pub(crate) base_bar_start: f32,
    pub(crate) covered: f32,
    /// Base top clearance before adding any pinned header's height.
    pub(crate) base_covered: f32,
    pub(crate) covered_bottom: f32,
    pub(crate) laid_covered_bottom: f32,
    pub(crate) clip_top: bool,
    pub(crate) overscroll: f32,
    /// Laid-out height of the optional pinned header (`children[1]`).
    pub(crate) pinned_height: f32,
    pub(crate) scroll_to: Option<ScrollOffsetTarget>,
    pub(crate) applied_target: Option<Key>,
    pub(crate) preserve_anchor: bool,
    pub(crate) hide_scrollbar: bool,
    pub(crate) cross_bleed: (f32, f32),
    pub(crate) edge_fade: f32,
    pub(crate) anchors: Vec<ScrollAnchor>,
    pub(crate) pace: crate::draw::Pace,
}

/// How long a scroll view's bar stays after its content stops moving, or
/// after the pointer leaves it.
pub(crate) const BAR_REST: Duration = Duration::from_secs(1);
pub(crate) const BAR_SLIM: f32 = 4.0;
pub(crate) const BAR_WIDE: f32 = 8.0;
/// How far the thumb keeps from the view's edges, and further from its
/// ends unless told otherwise, clear of the rounded corners of what the
/// view is in.
pub(crate) const BAR_ROOM: f32 = 3.0;
pub(crate) const BAR_ENDS: f32 = 12.0;
/// The shortest and longest its thumb gets: as long as the share of its
/// content that shows, kept short.
pub(crate) const BAR_SHORTEST: f32 = 32.0;
pub(crate) const BAR_LONGEST: f32 = 64.0;
pub(crate) const BAR_REACH: f32 = 14.0;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct Bar {
    /// Until when it shows since the wheel, a touchpad or the pointer last
    /// moved its content: fingers scroll with no bar.
    pub(crate) until: Option<Instant>,
    pub(crate) gliding: bool,
    pub(crate) hovered: bool,
    pub(crate) held: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Paged {
    pub(crate) asked: usize,
    pub(crate) turning: bool,
    pub(crate) page: usize,
    pub(crate) told: usize,
    pub(crate) laid: bool,
    pub(crate) held: bool,
    pub(crate) notched: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Glide {
    pub(crate) from: f32,
    pub(crate) to: f32,
    pub(crate) velocity: Option<f32>,
    pub(crate) carried: f32,
    pub(crate) pace: f64,
    pub(crate) style: meridian_motion::MotionStyle,
    pub(crate) curve: Curve,
    pub(crate) since: Instant,
    pub(crate) cookie: Option<u32>,
}

#[derive(Default)]
pub(crate) struct Sent {
    pub(crate) group: Option<(NodeId, NodeData)>,
    pub(crate) shadow: Option<(NodeId, NodeData)>,
    pub(crate) outer_rim: Option<(NodeId, NodeData)>,
    pub(crate) glass: Option<(NodeId, NodeData)>,
    pub(crate) background: Option<(NodeId, NodeData)>,
    pub(crate) inner_rim: Option<(NodeId, NodeData)>,
    pub(crate) background_leaving: Option<u32>,
    pub(crate) settled_cookies: Vec<(meridian_canvas::Channel, u32)>,
    pub(crate) settled_armed: bool,
    pub(crate) settled_now: bool,
    pub(crate) subtree_settled_now: bool,
    pub(crate) subtree_undrawn_focusable: bool,
    pub(crate) budget_skipped: bool,
    pub(crate) content: Vec<(NodeId, NodeData)>,
    pub(crate) code_editor: Option<Box<crate::code_editor::SentCodeEditor>>,
    pub(crate) ring_group: Option<(NodeId, NodeData)>,
    pub(crate) ring: Option<(NodeId, NodeData)>,
    pub(crate) band: Option<(NodeId, NodeData)>,
    pub(crate) children: Vec<NodeId>,
    pub(crate) cut: Option<(NodeId, NodeData)>,
    pub(crate) cut_children: Vec<NodeId>,
    pub(crate) bar: SentBar,
    pub(crate) refusals: u32,
    pub(crate) attention: u32,
    pub(crate) attention_node: Option<(NodeId, NodeData)>,
    pub(crate) attention_cookie: Option<u32>,
    pub(crate) lens_flight: crate::lens::LensFlight,
    pub(crate) leap: Option<Leap>,
    pub(crate) wave: Option<Wave>,
    pub(crate) slide: Option<Slide>,
    pub(crate) arrival: Option<Key>,
    pub(crate) transition: Option<(Key, Option<std::time::Instant>)>,
    pub(crate) fold_transition: Option<(Spring, std::time::Instant)>,
    pub(crate) starting_fold: Option<Spring>,
    pub(crate) sunk: bool,
    pub(crate) hovered_lift: bool,
    pub(crate) held: bool,
    pub(crate) insensitive: bool,
    pub(crate) hover_reveal: crate::draw::HoverReveal,
    pub(crate) picture_loaded: bool,
    pub(crate) stack_shown: Option<usize>,
    pub(crate) stack_slide_dir: f32,
    pub(crate) turned: bool,
    pub(crate) turn_until: Option<Instant>,
    pub(crate) pose_hidden: bool,
    pub(crate) skip_remount_fade_in: bool,
    pub(crate) pulse: Option<([f32; 4], Option<u32>)>,
    pub(crate) listed: bool,
    pub(crate) drawn_from: Option<DrawnFrom>,
    pub(crate) subtree_clean: bool,
    pub(crate) index: Option<Box<NodeIndex>>,
    pub(crate) caret: Option<(NodeId, NodeData)>,
    pub(crate) caret_text: usize,
    pub(crate) blinking_since: Option<Instant>,
}

#[derive(Default)]
pub(crate) struct NodeIndex {
    pub(crate) valid: bool,
    entries: HashMap<NodeId, (u32, u16)>,
    steps: Vec<usize>,
    scrolls: Vec<(NodeId, u32, u16)>,
}

impl NodeIndex {
    pub(crate) fn path(&self, id: NodeId) -> Option<&[usize]> {
        let &(start, len) = self.entries.get(&id)?;
        let start = start as usize;
        self.steps.get(start..start + usize::from(len))
    }

    pub(crate) fn scrolls(&self) -> impl Iterator<Item = (NodeId, &[usize])> {
        self.scrolls.iter().filter_map(|&(id, start, len)| {
            let start = start as usize;
            Some((id, self.steps.get(start..start + usize::from(len))?))
        })
    }

    fn rebuild<M>(&mut self, root: &Node<M>) {
        self.entries.clear();
        self.steps.clear();
        self.scrolls.clear();
        let mut stack = Vec::new();
        self.record(root, &mut stack);
        self.valid = true;
    }

    fn record<M>(&mut self, node: &Node<M>, stack: &mut Vec<usize>) {
        if let Some((id, _)) = node.sent.group
            && let (Ok(start), Ok(len)) =
                (u32::try_from(self.steps.len()), u16::try_from(stack.len()))
        {
            self.steps.extend_from_slice(stack);
            self.entries.insert(id, (start, len));
            if matches!(node.shown, Shown::Scroll(_)) {
                self.scrolls.push((id, start, len));
            }
        }
        for (idx, child) in node.children.iter().enumerate() {
            stack.push(idx);
            self.record(child, stack);
            stack.pop();
        }
    }
}

impl Sent {
    pub(crate) fn invalidate_index(&mut self) {
        if let Some(index) = self.index.as_deref_mut() {
            index.valid = false;
        }
    }
}

#[derive(Default)]
pub(crate) struct SentBar {
    pub(crate) group: Option<(NodeId, NodeData)>,
    pub(crate) fill: Option<(NodeId, NodeData)>,
    pub(crate) children: Vec<NodeId>,
}

/// What a view or one in it holds that a walk of the tree each frame
/// looks for, so that the walk goes only where it is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Holds {
    pub(crate) asks: bool,
    pub(crate) anchors: bool,
    pub(crate) seeks: bool,
    pub(crate) breaks: bool,
    pub(crate) held_scaled: bool,
    pub(crate) expires: bool,
    pub(crate) modal: bool,
    pub(crate) autofocus: bool,
    pub(crate) take_focus: bool,
    pub(crate) shortcuts: bool,
    pub(crate) opened_by: bool,
    pub(crate) handles: bool,
    pub(crate) pressable: bool,
    pub(crate) pointer_hover: bool,
    pub(crate) tooltip: bool,
    pub(crate) laid_out: bool,
    pub(crate) scroll: bool,
    pub(crate) lazy_list: bool,
    pub(crate) entry: bool,
    pub(crate) submenu: bool,
    pub(crate) direct_pointer: bool,
    pub(crate) pointer_lock: bool,
    pub(crate) height_for_width: bool,
    pub(crate) live_aspect: bool,
    pub(crate) solid: bool,
    pub(crate) touch_slop: bool,
    pub(crate) folds: bool,
    pub(crate) expands: [bool; 2],
}

impl Holds {
    fn with(self, other: Self) -> Self {
        Self {
            asks: self.asks || other.asks,
            anchors: self.anchors || other.anchors,
            seeks: self.seeks || other.seeks,
            breaks: self.breaks || other.breaks,
            held_scaled: self.held_scaled || other.held_scaled,
            expires: self.expires || other.expires,
            modal: self.modal || other.modal,
            autofocus: self.autofocus || other.autofocus,
            take_focus: self.take_focus || other.take_focus,
            shortcuts: self.shortcuts || other.shortcuts,
            opened_by: self.opened_by || other.opened_by,
            handles: self.handles || other.handles,
            pressable: self.pressable || other.pressable,
            pointer_hover: self.pointer_hover || other.pointer_hover,
            tooltip: self.tooltip || other.tooltip,
            laid_out: self.laid_out || other.laid_out,
            scroll: self.scroll || other.scroll,
            lazy_list: self.lazy_list || other.lazy_list,
            entry: self.entry || other.entry,
            submenu: self.submenu || other.submenu,
            direct_pointer: self.direct_pointer || other.direct_pointer,
            pointer_lock: self.pointer_lock || other.pointer_lock,
            height_for_width: self.height_for_width || other.height_for_width,
            live_aspect: self.live_aspect || other.live_aspect,
            solid: self.solid || other.solid,
            touch_slop: self.touch_slop || other.touch_slop,
            folds: self.folds || other.folds,
            expands: [
                self.expands[0] || other.expands[0],
                self.expands[1] || other.expands[1],
            ],
        }
    }
}

pub(crate) struct Shapes {
    pub(crate) when: When,
    pub(crate) other: (Layout, Look),
    pub(crate) taken: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Touched {
    pub(crate) hovered: bool,
    pub(crate) pressed: bool,
    pub(crate) held: bool,
    pub(crate) focused: bool,
    pub(crate) taking: bool,
    pub(crate) typing: bool,
    pub(crate) holds_focus: bool,
    pub(crate) lens_stretch: u16,
    pub(crate) lens_drag_x: Option<u32>,
    pub(crate) torn_off: bool,
}

pub(crate) struct InBarDragSnapshot<M> {
    pub(crate) ended: Option<M>,
    pub(crate) refused: Option<M>,
    pub(crate) detach: Option<M>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rest {
    Since(Instant),
    Long,
    Pressed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Expiry {
    At(Instant),
    Held,
}

pub(crate) struct Departing<M> {
    pub(crate) at: usize,
    pub(crate) spring: Spring,
    pub(crate) node: Node<M>,
    pub(crate) cookie: Option<u32>,
    pub(crate) shift: Point,
    pub(crate) slide_out: bool,
}

pub(crate) struct Node<M> {
    pub(crate) key: Option<Key>,
    pub(crate) site: &'static Location<'static>,
    pub(crate) shown: Shown<M>,
    pub(crate) layout: Layout,
    pub(crate) look: Look,
    pub(crate) handlers: HandlerBox<M>,
    pub(crate) children: Vec<Node<M>>,
    pub(crate) place: Place,
    pub(crate) touched: Touched,
    pub(crate) focus_asked: bool,
    pub(crate) focus_typing: bool,
    pub(crate) reveal: bool,
    pub(crate) revealed: bool,
    pub(crate) revealed_centered: bool,
    pub(crate) sent: Sent,
    pub(crate) leaving: Option<u32>,
    pub(crate) departing: Vec<Departing<M>>,
    pub(crate) popover: Option<Box<Popover<M>>>,
    pub(crate) closed_popover: Option<Box<Popover<M>>>,
    pub(crate) tooltip: Option<Box<Popover<M>>>,
    pub(crate) rest: Option<Rest>,
    pub(crate) expiry: Option<Expiry>,
    pub(crate) window: Option<(Axis, f32, f32)>,
    pub(crate) scroll_bounds: Option<crate::view::Insets>,
    pub(crate) cut_spring: Option<Spring>,
    pub(crate) stuck: Option<meridian_canvas::Sticky>,
    pub(crate) glide: Option<(Curve, Option<[f32; 4]>, u32)>,
    /// A lazy grid's cells let go of since it was last drawn.
    pub(crate) dropped: Vec<Node<M>>,
    /// Its measures since it or what is in it last changed, the surface's
    /// width 0 where no view in it is shaped by that.
    pub(crate) measured: VecDeque<Measured>,
    pub(crate) laid_in: Option<[u32; 3]>,
    pub(crate) restless: bool,
    pub(crate) touched_within: bool,
    pub(crate) hover_told: bool,
    pub(crate) pointer_told: bool,
    pub(crate) holds: Holds,
    pub(crate) shapes: Option<Box<Shapes>>,
    pub(crate) told_size: Option<(f32, f32)>,
    pub(crate) left_out: bool,
    pub(crate) told_left_out: Option<Vec<usize>>,
    pub(crate) told_past_top: Option<crate::view::ScrollPastTop>,
    pub(crate) told_place: Option<Placed>,
    pub(crate) slide: Option<Slide>,
    pub(crate) kept: Option<Box<dyn Any>>,
    pub(crate) owned_open: Option<bool>,
    pub(crate) spatial_pose_weight: f32,
    pub(crate) pose_instant: bool,
    pub(crate) tab_drag_snapshot: Option<Box<InBarDragSnapshot<M>>>,
}

impl<M> Node<M> {
    pub(crate) fn focusable(&self) -> bool {
        self.handlers.focusable().unwrap_or(
            self.handlers.pressable()
                || matches!(self.shown, Shown::Entry(_) | Shown::CodeEditor(_))
                || matches!(&self.shown, Shown::Label(text) if text.label.selectable)
                || matches!(&self.shown, Shown::RichText(rich) if rich.spec.selectable),
        )
    }

    pub(crate) fn tab_focusable(&self) -> bool {
        self.handlers.focusable().unwrap_or(
            self.handlers.pressable()
                || matches!(self.shown, Shown::Entry(_) | Shown::CodeEditor(_)),
        )
    }

    pub(crate) fn swap_shape(&mut self) {
        let Some(shapes) = &mut self.shapes else {
            return;
        };
        std::mem::swap(&mut self.layout, &mut shapes.other.0);
        std::mem::swap(&mut self.look, &mut shapes.other.1);
        shapes.taken = !shapes.taken;
        self.measured.clear();
        self.laid_in = None;
        self.sent.drawn_from = None;
        self.sent.subtree_clean = false;
    }

    fn computed_holds(&self) -> Holds {
        let mut holds = self
            .children
            .iter()
            .fold(self.holds_itself(), |holds, child| holds.with(child.holds));
        for axis in 0..2 {
            let child_expands = holds.expands[axis];
            let own = self.layout.expand[axis].unwrap_or(child_expands);
            let alternate = self
                .shapes
                .as_ref()
                .is_some_and(|shapes| shapes.other.0.expand[axis].unwrap_or(child_expands));
            holds.expands[axis] = own || alternate;
        }
        holds
    }

    pub(crate) fn compute_undrawn_focusable(&self) -> bool {
        if self.handlers.insensitive() {
            return false;
        }
        let takes = self.focusable() || self.handlers.autofocus() || self.focus_asked;
        if takes && self.sent.group.is_none() && !self.sent.budget_skipped {
            return true;
        }
        self.children
            .iter()
            .filter(|child| self.shown.shows(child))
            .any(|child| child.sent.subtree_undrawn_focusable)
    }

    pub(crate) fn sum(&mut self) {
        self.holds = self.computed_holds();
        self.sent.subtree_undrawn_focusable = self.compute_undrawn_focusable();
    }

    #[cfg(any(test, feature = "verify-layout"))]
    pub(crate) fn sums_cover(&self) -> bool {
        let afresh = self.computed_holds();
        let covers = |kept: bool, held: bool| kept || !held;
        covers(self.holds.asks, afresh.asks)
            && covers(self.holds.anchors, afresh.anchors)
            && covers(self.holds.seeks, afresh.seeks)
            && covers(self.holds.modal, afresh.modal)
            && covers(self.holds.autofocus, afresh.autofocus)
            && covers(self.holds.take_focus, afresh.take_focus)
            && covers(self.holds.shortcuts, afresh.shortcuts)
            && covers(self.holds.opened_by, afresh.opened_by)
            && covers(self.holds.handles, afresh.handles)
            && covers(self.holds.pressable, afresh.pressable)
            && covers(self.holds.pointer_hover, afresh.pointer_hover)
            && covers(self.holds.tooltip, afresh.tooltip)
            && covers(self.holds.laid_out, afresh.laid_out)
            && covers(self.holds.scroll, afresh.scroll)
            && covers(self.holds.lazy_list, afresh.lazy_list)
            && covers(self.holds.entry, afresh.entry)
            && covers(self.holds.submenu, afresh.submenu)
            && covers(self.holds.direct_pointer, afresh.direct_pointer)
            && covers(self.holds.pointer_lock, afresh.pointer_lock)
            && covers(self.holds.height_for_width, afresh.height_for_width)
            && covers(self.holds.solid, afresh.solid)
            && covers(self.holds.folds, afresh.folds)
            && covers(self.holds.expands[0], afresh.expands[0])
            && covers(self.holds.expands[1], afresh.expands[1])
            && self.children.iter().all(Self::sums_cover)
    }

    pub(crate) fn ask_focus_keyed(&mut self, key: Key, typing: bool) -> bool {
        if self.key == Some(key) {
            self.focus_asked = true;
            self.focus_typing = typing;
            self.sum();
            return true;
        }
        let found = self
            .children
            .iter_mut()
            .any(|child| child.ask_focus_keyed(key, typing));
        if found {
            self.sum();
        }
        found
    }

    pub(crate) fn reveal_keyed(&mut self, key: Key, centered: bool) -> bool {
        if self.key == Some(key) {
            if centered {
                self.revealed_centered = true;
            } else {
                self.revealed = true;
            }
            self.sum();
            return true;
        }
        let found = self
            .children
            .iter_mut()
            .any(|child| child.reveal_keyed(key, centered));
        if found {
            self.sum();
        }
        found
    }

    pub(crate) fn retypeset(&mut self) {
        self.measured.clear();
        self.laid_in = None;
        self.sent.drawn_from = None;
        self.sent.subtree_clean = false;
        match &mut self.shown {
            Shown::Label(text) => {
                text.whole = None;
                text.fitted = None;
            }
            Shown::Entry(field) => field.retypeset(),
            Shown::CodeEditor(editor) => editor.retypeset(),
            Shown::RichText(rich) => rich.retypeset(),
            _ => {}
        }
        for child in &mut self.children {
            child.retypeset();
        }
        for popover in [
            &mut self.popover,
            &mut self.closed_popover,
            &mut self.tooltip,
        ]
        .into_iter()
        .flatten()
        {
            popover.root.retypeset();
        }
    }

    pub(crate) fn arrived(&mut self) {
        self.focus_asked = self.handlers.take_focus();
        for child in &mut self.children {
            child.arrived();
        }
        self.sum();
    }

    pub(crate) fn unsend(&mut self) {
        self.sent = Sent::default();
        self.leaving = None;
        self.departing.clear();
        self.dropped.clear();
        self.glide = None;
        if let Shown::Scroll(scrolled) = &mut self.shown {
            scrolled.glide = None;
        }
        if let Some(popover) = &mut self.popover {
            popover.root.unsend();
            popover.gone.clear();
        }
        if let Some(tooltip) = &mut self.tooltip {
            tooltip.root.unsend();
            tooltip.gone.clear();
        }
        for child in &mut self.children {
            child.unsend();
        }
        self.sent.subtree_undrawn_focusable = self.compute_undrawn_focusable();
    }

    pub(crate) fn rebuild_index(&mut self) {
        let mut index = self.sent.index.take().unwrap_or_default();
        index.rebuild(self);
        self.sent.index = Some(index);
    }
}

#[cfg(test)]
mod tests;
