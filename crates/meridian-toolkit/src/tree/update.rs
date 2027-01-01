//! Nodes made from views, and matched with the views of the next describe.

mod matching;
mod shown;

use std::{
    collections::{HashSet, VecDeque},
    time::Instant,
};

use meridian_canvas::Point;

#[cfg(debug_assertions)]
use self::matching::warn_duplicate_sibling_keys;
use self::{
    matching::{matched, same_site, sort},
    shown::{
        live_image_drifted, split, update_label, update_lazy_grid, update_lazy_list,
        update_picture, update_scroll, update_stack,
    },
};
use super::{
    Departing, Expiry, Holds, Node, Place, Sent, Shapes, Shown, Touched, popover::PopoverStyler,
};
use crate::view::{Alternate, Kind, Layout, Look, Pictured, View};

impl<M> Node<M> {
    pub(super) fn sort(&self) -> u8 {
        match self.shown {
            Shown::Boxed { .. } => 0,
            Shown::Overlay => 1,
            Shown::Label(_) => 2,
            Shown::Empty => 3,
            Shown::Grid { .. } => 4,
            Shown::Stack { .. } => 5,
            Shown::Icon(_) => 6,
            Shown::Scroll(_) => 7,
            Shown::LazyGrid(_) => 8,
            Shown::Entry(_) => 9,
            Shown::Picture(_) => 10,
            Shown::Spinner => 11,
            Shown::Path(_) => 12,
            Shown::Marquee(_) => 13,
            Shown::Centred(_) => 14,
            Shown::Columns { .. } => 15,
            Shown::Form(_) => 16,
            Shown::Wrap { .. } => 17,
            Shown::LazyList(_) => 18,
            Shown::Levels(_) => 19,
            Shown::CodeEditor(_) => 20,
            Shown::RichText(_) => 21,
            Shown::SidePanel(_) => 22,
        }
    }

    pub(crate) fn new(view: View<M>) -> Self {
        Self::new_with_popover_styler(view, None)
    }

    pub(crate) fn new_with_popover_styler(
        view: View<M>,
        styler: Option<PopoverStyler<'_, M>>,
    ) -> Self {
        let (root, children) = Self::new_shell(view, styler);
        if children.is_empty() {
            return root;
        }
        let mut stack = vec![(root, children.into_iter())];
        loop {
            let Some((mut parent, mut iter)) = stack.pop() else {
                unreachable!("non-empty build stack");
            };
            if let Some(child_view) = iter.next() {
                let (child, grandchildren) = Self::new_shell(child_view, styler);
                if grandchildren.is_empty() {
                    parent.children.push(child);
                    stack.push((parent, iter));
                } else {
                    stack.push((parent, iter));
                    stack.push((child, grandchildren.into_iter()));
                }
            } else {
                parent.sum();
                if let Some((grandparent, _)) = stack.last_mut() {
                    grandparent.children.push(parent);
                } else {
                    return parent;
                }
            }
        }
    }

    fn new_shell(view: View<M>, styler: Option<PopoverStyler<'_, M>>) -> (Self, Vec<View<M>>) {
        let (kind, kept) = match view.kind {
            Kind::Kept(making) => {
                let (made, kept) = making.make();
                (Kind::Overlay(vec![made]), Some(kept))
            }
            kind => (kind, None),
        };
        let (shown, children) = split(kind);
        #[cfg(debug_assertions)]
        warn_duplicate_sibling_keys(&children);
        let left_out = view.layout.for_left_out;
        let shapes = view.alternate.map(|alternate| {
            Box::new(Shapes {
                when: alternate.when,
                other: (alternate.layout, alternate.look),
                taken: false,
            })
        });
        let owned_open = view.look.owned_turn.map(|(open, _)| open);
        let mut node = Self {
            key: view.key,
            site: view.site,
            shown,
            layout: view.layout,
            look: view.look.into_look(),
            shapes,
            handlers: view.handlers,
            children: Vec::with_capacity(children.len()),
            place: Place::default(),
            touched: Touched::default(),
            focus_asked: false,
            focus_typing: false,
            reveal: false,
            revealed: false,
            revealed_centered: false,
            sent: Sent::default(),
            leaving: None,
            departing: Vec::new(),
            popover: None,
            closed_popover: None,
            tooltip: None,
            rest: None,
            expiry: None,
            window: None,
            scroll_bounds: None,
            cut_spring: None,
            stuck: None,
            glide: None,
            dropped: Vec::new(),
            measured: VecDeque::new(),
            laid_in: None,
            restless: false,
            touched_within: false,
            hover_told: false,
            pointer_told: false,
            holds: Holds::default(),
            told_size: None,
            left_out,
            told_left_out: None,
            told_past_top: None,
            told_place: None,
            slide: None,
            kept,
            owned_open,
            spatial_pose_weight: 1.0,
            pose_instant: false,
            tab_drag_snapshot: None,
        };
        node.repopover(view.popover, view.popover_options, styler);
        node.expiry = node
            .handlers
            .expires_after()
            .map(|after| Expiry::At(Instant::now() + after));
        node.sum();
        (node, children)
    }

    fn is_laid_out(&self, handlers: Option<&crate::view::Handlers<M>>) -> bool {
        let run = handlers.and_then(|h| h.run.as_deref());
        self.popover.is_some()
            || matches!(&self.shown, Shown::CodeEditor(editor) if editor.spec.has_callbacks())
            || handlers.is_some_and(|h| {
                h.placed.is_some()
                    || h.sized.is_some()
                    || h.left_out.is_some()
                    || h.middle_fit.is_some()
                    || h.scrolled.is_some()
                    || h.scrolled_bounds.is_some()
                    || h.scrolled_past_top.is_some()
                    || h.turned.is_some()
            })
            || run.is_some_and(|r| {
                r.placed.is_some()
                    || r.sized.is_some()
                    || r.left_out.is_some()
                    || r.middle_fit.is_some()
                    || r.scrolled_past_top.is_some()
            })
    }

    fn has_height_for_width(&self) -> bool {
        self.layout.leaves_out
            || self.layout.aspect_fit.is_some()
            || match &self.shown {
                Shown::Label(text) => text.label.wrap,
                Shown::RichText(rich) => rich.spec.wrap,
                Shown::Entry(field) => field.lines,
                Shown::LazyGrid(lazy) => lazy.fit.is_some(),
                Shown::Columns { .. } | Shown::Wrap { .. } | Shown::Form(_) => true,
                Shown::Scroll(scrolled) => scrolled.paged.is_some(),
                _ => false,
            }
    }

    pub(super) fn holds_itself(&self) -> Holds {
        let seeks = self.reveal
            || self.revealed
            || self.revealed_centered
            || matches!(&self.shown, Shown::LazyGrid(lazy)
                if lazy.scroll_to.is_some_and(|(generation, _)| lazy.scrolled != Some(generation)))
            || matches!(&self.shown, Shown::LazyList(lazy)
                if lazy.scroll_to.is_some_and(|(generation, _)| lazy.scrolled != Some(generation)));
        let handlers = self.handlers.get();
        Holds {
            asks: self.focus_asked,
            anchors: self.popover.is_some() || self.tooltip.is_some(),
            seeks,
            breaks: self.shapes.is_some()
                || matches!(
                    self.shown,
                    Shown::Stack {
                        narrow: Some(_),
                        ..
                    }
                ),
            held_scaled: self.look.held_scale.is_some() || self.look.held_lens.is_some(),
            expires: self.expiry.is_some(),
            modal: self.handlers.modal(),
            autofocus: self.handlers.autofocus(),
            take_focus: self.handlers.take_focus(),
            shortcuts: handlers.is_some_and(|h| {
                !h.shortcuts.is_empty() || h.run.as_deref().is_some_and(|r| !r.shortcuts.is_empty())
            }),
            opened_by: handlers.is_some_and(|h| h.opened_by.is_some()),
            handles: self.popover.is_some()
                || matches!(self.shown, Shown::Levels(_) | Shown::CodeEditor(_))
                || handlers.is_some_and(|h| {
                    h.dynamic_cursor.is_some()
                        || h.access.as_deref().is_some_and(|a| a.terminal.is_some())
                        || h.direct.as_deref().is_some_and(|d| d.ime.is_some())
                }),
            pressable: self.handlers.pressable()
                || matches!(self.shown, Shown::Entry(_) | Shown::CodeEditor(_)),
            pointer_hover: handlers.is_some_and(|h| h.pointer.is_some() || h.hover.is_some())
                || matches!(&self.shown, Shown::RichText(rich) if rich.has_links() || rich.spec.on_hover_link.is_some()),
            tooltip: handlers.is_some_and(|h| h.tooltip.is_some()),
            laid_out: self.is_laid_out(handlers),
            scroll: matches!(self.shown, Shown::Scroll(_)),
            lazy_list: matches!(self.shown, Shown::LazyList(_)),
            entry: matches!(self.shown, Shown::Entry(_) | Shown::CodeEditor(_))
                || matches!(&self.shown, Shown::Label(text) if text.label.selectable)
                || matches!(&self.shown, Shown::RichText(rich) if rich.spec.selectable),
            submenu: self.has_submenu_popover(),
            direct_pointer: handlers.is_some_and(|h| {
                h.direct.as_deref().is_some_and(|d| d.pointer.is_some())
                    || h.run.as_deref().is_some_and(|r| r.touch_activity.is_some())
            }),
            pointer_lock: handlers.is_some_and(|h| {
                h.relative_pointer.is_some()
                    || h.pointer_lock.is_some()
                    || h.direct
                        .as_deref()
                        .is_some_and(|d| d.relative_pointer.is_some())
            }),
            height_for_width: self.has_height_for_width(),
            live_aspect: matches!(self.shown, Shown::Picture(Pictured::Live { .. }))
                || (self.layout.aspect_fit.is_some()
                    && matches!(self.shown, Shown::Picture(Pictured::File { .. }))),
            solid: self.handlers.solid(),
            touch_slop: handlers.is_some_and(crate::view::Handlers::has_touch_slop),
            folds: self.look.folds
                || self.shapes.as_ref().is_some_and(|s| s.other.1.folds)
                || !self.departing.is_empty(),
            expands: [false; 2],
        }
    }

    /// Syncs live `FrameSink` nodes against their current `(ImageId, size, transform)`
    /// state, invalidating layout on `aspect_fit` size/axis-swap changes and draw
    /// caches on any live frame drift without rebuilding `App::body()`.
    pub(crate) fn sync_live_aspect(&mut self) -> bool {
        let (layout_changed, draw_changed) = self.sync_live_pictures(true);
        layout_changed || draw_changed
    }

    fn sync_live_pictures(&mut self, visible: bool) -> (bool, bool) {
        if !self.holds.live_aspect {
            return (false, false);
        }
        let mut layout_changed = false;
        let mut draw_changed = false;
        let drawn_place = self.sent.group.is_some().then_some(self.place);
        if let Shown::Picture(Pictured::Live {
            sink,
            transform,
            measured,
            ..
        }) = &mut self.shown
        {
            let effective = Pictured::compose_transform(sink.transform(), *transform);
            let current = Pictured::oriented_size(sink.size(), effective);
            let has_aspect_fit = self.layout.aspect_fit.is_some();
            if (visible || has_aspect_fit) && *measured != current {
                *measured = current;
                layout_changed |= has_aspect_fit;
                draw_changed |= visible;
            }
            if visible && live_image_drifted(sink, effective, drawn_place, &self.sent.content) {
                draw_changed = true;
            }
        }
        let Self {
            shown, children, ..
        } = self;
        for child in children.iter_mut() {
            let child_visible = visible && shown.shows(child);
            let (child_layout, child_draw) = child.sync_live_pictures(child_visible);
            layout_changed |= child_layout;
            draw_changed |= child_draw;
        }
        if layout_changed {
            self.measured.clear();
            self.laid_in = None;
        }
        if layout_changed || draw_changed {
            self.sent.drawn_from = None;
            self.sent.subtree_clean = false;
        }
        (layout_changed, draw_changed)
    }

    pub(crate) fn sync_picture_aspect(
        &mut self,
        query: &mut impl FnMut(&std::path::Path, bool, (f32, f32)) -> Option<(u32, u32)>,
    ) -> bool {
        if !self.holds.live_aspect {
            return false;
        }
        let mut changed = false;
        if let Some(bounds) = self.layout.aspect_fit
            && let Shown::Picture(Pictured::File {
                path,
                fitted,
                measured,
            }) = &mut self.shown
        {
            let current = query(path, !*fitted, bounds);
            if *measured != current {
                *measured = current;
                changed = true;
            }
        }
        let Self {
            shown, children, ..
        } = self;
        for child in children.iter_mut() {
            if shown.shows(child) {
                changed |= child.sync_picture_aspect(query);
            }
        }
        if changed {
            if let Shown::LazyList(lazy) = &mut self.shown {
                lazy.clear_collapsed_heights();
            }
            self.measured.clear();
            self.laid_in = None;
            self.sent.drawn_from = None;
            self.sent.subtree_clean = false;
        }
        changed
    }

    /// Takes on `layout` and `look`, and `alternate` for while its
    /// condition holds, keeping the one of them it has now: whether that is
    /// laid out otherwise than it was, and whether its look changed.
    fn reshape(
        &mut self,
        layout: Layout,
        look: Look,
        alternate: Option<Box<Alternate>>,
    ) -> (bool, bool) {
        let taken = self.shapes.as_ref().is_some_and(|shapes| shapes.taken);
        let (layout, look, shapes) = match alternate {
            Some(alternate) if taken => (
                alternate.layout,
                alternate.look,
                Some(Box::new(Shapes {
                    when: alternate.when,
                    other: (layout, look),
                    taken,
                })),
            ),
            Some(alternate) => (
                layout,
                look,
                Some(Box::new(Shapes {
                    when: alternate.when,
                    other: (alternate.layout, alternate.look),
                    taken,
                })),
            ),
            None => (layout, look, None),
        };
        let when = |shapes: &Option<Box<Shapes>>| shapes.as_ref().map(|shapes| shapes.when);
        let layout_changed = self.layout != layout || when(&self.shapes) != when(&shapes);
        let look_changed = self.look != look;
        self.layout = layout;
        self.look = look;
        self.shapes = shapes;
        (layout_changed, look_changed)
    }

    pub(crate) fn update(&mut self, view: View<M>, gone: &mut Vec<Self>) -> bool {
        self.update_with_popover_styler(view, gone, None)
    }

    pub(crate) fn update_with_popover_styler(
        &mut self,
        view: View<M>,
        gone: &mut Vec<Self>,
        styler: Option<PopoverStyler<'_, M>>,
    ) -> bool {
        let (changed, structure_changed) = self.update_with(view, gone, false, styler);
        if structure_changed {
            self.sent.invalidate_index();
        }
        changed
    }

    fn update_with(
        &mut self,
        view: View<M>,
        gone: &mut Vec<Self>,
        slide_out: bool,
        styler: Option<PopoverStyler<'_, M>>,
    ) -> (bool, bool) {
        let was_scroll = matches!(self.shown, Shown::Scroll(_));
        let (mut changed, children) = self.update_self(view, gone, styler);
        let mut structure_changed = was_scroll != matches!(self.shown, Shown::Scroll(_));
        let child_slide_out =
            matches!(&self.shown, Shown::Scroll(scrolled) if scrolled.paged.is_some());
        if let Some(children) = children {
            let (children_changed, children_restructured) =
                self.update_children(children, gone, slide_out, child_slide_out, styler);
            changed |= children_changed;
            structure_changed |= children_restructured;
        }
        if changed {
            self.measured.clear();
            self.laid_in = None;
        }
        if changed
            || self.sent.drawn_from.is_none()
            || self.children.iter().any(|child| !child.sent.subtree_clean)
        {
            self.sent.subtree_clean = false;
        }
        self.sum();
        (changed, structure_changed)
    }

    fn update_self(
        &mut self,
        view: View<M>,
        gone: &mut Vec<Self>,
        styler: Option<PopoverStyler<'_, M>>,
    ) -> (bool, Option<Vec<View<M>>>) {
        self.site = view.site;
        let (kind, as_it_was) = self.unkept(view.kind);
        let old_flight = self.look.held_lens.and_then(|lens| lens.flight_key);
        let (mut changed, look_changed) =
            self.reshape(view.layout, view.look.into_look(), view.alternate);
        let new_flight = self.look.held_lens.and_then(|lens| lens.flight_key);
        let mut flight_dirty = false;
        if self.sent.group.is_some()
            && old_flight.is_some()
            && new_flight.is_some()
            && old_flight != new_flight
        {
            self.sent.lens_flight = crate::lens::LensFlight::Armed;
            flight_dirty = true;
        } else if self.look.held_lens.is_none()
            && self.sent.lens_flight != crate::lens::LensFlight::Idle
        {
            self.sent.lens_flight = crate::lens::LensFlight::Idle;
            flight_dirty = true;
        }
        match self.look.owned_turn {
            Some((initial, _)) => {
                self.owned_open.get_or_insert(initial);
            }
            None => {
                self.owned_open = None;
            }
        }
        let was_insensitive = self.handlers.insensitive();
        let was_popover_owned = self.popover.as_ref().is_some_and(|p| p.options.owned);
        if view.handlers.expires_after().is_none() {
            self.expiry = None;
        } else if self.handlers.expires_after().is_none() {
            self.expiry = view
                .handlers
                .expires_after()
                .map(|after| Expiry::At(Instant::now() + after));
        }
        let cleared_tooltip = if view.handlers.tooltip().is_none() {
            self.rest = None;
            self.tooltip.take().is_some()
        } else {
            false
        };
        self.handlers = view.handlers;
        self.repopover(view.popover, view.popover_options, styler);
        let mut draw_dirty = changed
            || look_changed
            || flight_dirty
            || cleared_tooltip
            || was_insensitive != self.handlers.insensitive()
            || was_popover_owned != self.popover.as_ref().is_some_and(|p| p.options.owned);
        let (shown_changed, shown_dirty, children) = self.update_kind(kind, gone);
        changed |= shown_changed;
        draw_dirty |= shown_dirty;
        if draw_dirty {
            self.sent.drawn_from = None;
            self.sent.subtree_clean = false;
        }
        // A lazy grid's cells and a lazy list's rows are made as they are laid out.
        let children = (!matches!(self.shown, Shown::LazyGrid(_) | Shown::LazyList(_))
            && !as_it_was)
            .then_some(children);
        (changed, children)
    }

    fn update_kind(&mut self, kind: Kind<M>, gone: &mut Vec<Self>) -> (bool, bool, Vec<View<M>>) {
        match (&mut self.shown, kind) {
            (Shown::RichText(rich), Kind::RichText(spec)) => {
                let (changed, dirty) = rich.update_spec(*spec);
                (changed, dirty, Vec::new())
            }
            (Shown::CodeEditor(editor), Kind::CodeEditor(spec)) => {
                let (changed, dirty) = editor.update_spec(*spec);
                (changed, dirty, Vec::new())
            }
            (_, kind) => {
                let (shown, children) = split(kind);
                let (changed, dirty) = self.update_shown(shown, &children, gone);
                (changed, dirty, children)
            }
        }
    }

    fn update_shown(
        &mut self,
        shown: Shown<M>,
        children: &[View<M>],
        gone: &mut Vec<Self>,
    ) -> (bool, bool) {
        if let Some(pair) = update_stack(&mut self.shown, &shown, children) {
            return pair;
        }
        match (&mut self.shown, shown) {
            (Shown::Label(text), Shown::Label(new)) => update_label(text, *new),
            (Shown::RichText(rich), Shown::RichText(new)) => rich.update_spec(new.spec),
            (Shown::Entry(field), Shown::Entry(new)) => (field.redescribed(&new), true),
            (Shown::CodeEditor(editor), Shown::CodeEditor(new)) => editor.update_spec(new.spec),
            (Shown::Scroll(scrolled), Shown::Scroll(new)) => update_scroll(scrolled, &new),
            (Shown::LazyGrid(lazy), Shown::LazyGrid(new)) => (update_lazy_grid(lazy, *new), true),
            (Shown::LazyList(lazy), Shown::LazyList(new)) => (update_lazy_list(lazy, *new), true),
            // How a form's part is laid out is its form's fit to say.
            (Shown::Form(fitted), Shown::Form(new)) => {
                if fitted.same_part(new) {
                    (false, false)
                } else {
                    *fitted = new;
                    (true, true)
                }
            }
            (Shown::Picture(old), Shown::Picture(new)) => update_picture(
                self.layout.aspect_fit.is_some(),
                self.sent.group.is_some().then_some(self.place),
                &self.sent.content,
                old,
                new,
            ),
            (Shown::SidePanel(old), Shown::SidePanel(new)) => {
                let changed = !old.lays_out_as(new);
                old.update_from(new);
                (changed, false)
            }
            (Shown::Centred(_), Shown::Centred(_)) => (false, false),
            (shown, new) => {
                let changed = !shown.lays_out_as(&new);
                let mut dirty = !shown.drawn_as(&new);
                *shown = new;
                if matches!(self.shown, Shown::LazyGrid(_) | Shown::LazyList(_)) {
                    gone.append(&mut self.children);
                    dirty = true;
                }
                (changed, dirty)
            }
        }
    }

    fn unkept(&mut self, kind: Kind<M>) -> (Kind<M>, bool) {
        match kind {
            Kind::Kept(making) if self.kept.as_deref().is_some_and(|kept| making.same(kept)) => {
                (Kind::Overlay(Vec::new()), true)
            }
            Kind::Kept(making) => {
                let (made, kept) = making.make();
                self.kept = Some(kept);
                (Kind::Overlay(vec![made]), false)
            }
            kind => {
                self.kept = None;
                (kind, false)
            }
        }
    }

    fn update_children(
        &mut self,
        views: Vec<View<M>>,
        gone: &mut Vec<Self>,
        slide_out: bool,
        child_slide_out: bool,
        styler: Option<PopoverStyler<'_, M>>,
    ) -> (bool, bool) {
        #[cfg(debug_assertions)]
        warn_duplicate_sibling_keys(&views);
        // Each in its place, as most are from one generation to the next:
        // the nodes are large, and moving them out and back cost more than
        // the rest of taking on what is described.
        let in_place = self.children.len() == views.len()
            && self.children.iter().zip(&views).all(|(node, view)| {
                node.sort() == sort(&view.kind)
                    && node.key == view.key
                    && same_site(node.site, view.site)
            });
        if in_place {
            let mut changed = false;
            let mut structure_changed = false;
            for (node, view) in self.children.iter_mut().zip(views) {
                let (c, s) = node.update_with(view, gone, child_slide_out, styler);
                changed |= c;
                structure_changed |= s;
            }
            if !self.departing.is_empty() && self.children.iter().any(has_remount_fade_descendant) {
                self.prune_hoisted_departing(gone);
            }
            return (changed, structure_changed);
        }
        (
            self.update_children_reordered(views, gone, slide_out, child_slide_out, styler),
            true,
        )
    }

    fn update_children_reordered(
        &mut self,
        views: Vec<View<M>>,
        gone: &mut Vec<Self>,
        slide_out: bool,
        child_slide_out: bool,
        styler: Option<PopoverStyler<'_, M>>,
    ) -> bool {
        self.sent.drawn_from = None;
        self.sent.subtree_clean = false;
        let matched = matched(&self.children, &views);
        let mut kept: Vec<Option<Self>> = std::mem::take(&mut self.children)
            .into_iter()
            .map(Some)
            .collect();
        let mut changed = kept.len() != views.len();
        let mut mounted_keys = Vec::new();
        for ((at, view), found) in views.into_iter().enumerate().zip(matched) {
            let found = found.and_then(|found| {
                changed |= found != at;
                kept[found].take()
            });
            let child = if let Some(mut node) = found {
                changed |= node.update_with(view, gone, child_slide_out, styler).0;
                node
            } else if let Some(mut node) = self.reclaim_departing(&view) {
                changed = true;
                let _ = node.update_with(view, gone, child_slide_out, styler);
                node.sent.drawn_from = None;
                node.sent.subtree_clean = false;
                node
            } else {
                changed = true;
                let mut node = Self::new_with_popover_styler(view, styler);
                node.arrived();
                if !self.departing.is_empty()
                    && let Some(key) = node.key
                {
                    mounted_keys.push(key);
                }
                node
            };
            self.children.push(child);
        }
        self.prune_departing(slide_out, &mounted_keys, gone);
        let has_live_remount_fader = self.children.iter().any(has_remount_fade_descendant);
        if has_live_remount_fader {
            self.prune_hoisted_departing(gone);
        }
        self.retire_removed_children(kept, slide_out, has_live_remount_fader, gone);
        changed
    }

    fn reclaim_departing(&mut self, view: &View<M>) -> Option<Self> {
        let key = view.key?;
        if !view.look.fade_reversible {
            return None;
        }
        let target_sort = sort(&view.kind);
        let idx = self.departing.iter().position(|dep| {
            !dep.slide_out
                && dep.node.key == Some(key)
                && dep.node.sort() == target_sort
                && same_site(dep.node.site, view.site)
        })?;
        Some(self.departing.remove(idx).node)
    }

    fn prune_hoisted_departing(&mut self, gone: &mut Vec<Self>) {
        gone.extend(
            self.departing
                .extract_if(.., |dep| dep.node.look.fade_across_remount)
                .map(|dep| dep.node),
        );
    }

    fn retire_removed_children(
        &mut self,
        kept: Vec<Option<Self>>,
        slide_out: bool,
        has_live_remount_fader: bool,
        gone: &mut Vec<Self>,
    ) {
        let crossfade = match self.shown {
            Shown::Stack {
                crossfade, slide, ..
            } => crossfade.or(slide.map(|(spring, _)| spring)),
            _ => None,
        };
        let suppress_depart = self.handlers.get().is_some_and(|h| h.dragged_by_handle);
        let live_len = self.children.len();
        let mut had_drawn_remount_fader = false;
        for (at, node) in kept.into_iter().enumerate() {
            let Some(mut node) = node else { continue };
            if suppress_depart {
                gone.push(node);
                continue;
            }
            if slide_out && node.sent.group.is_some() && at >= live_len {
                self.departing.push(departing_entry(
                    at,
                    meridian_motion::Spring::SMOOTH,
                    node,
                    true,
                ));
                continue;
            }
            if let Some(spring) = (node.look.spring)
                .or(node.look.fade.map(|fade| fade.spring))
                .or(crossfade)
                .filter(|_| node.sent.group.is_some())
            {
                self.departing
                    .push(departing_entry(at, spring, node, false));
                continue;
            }
            if has_live_remount_fader {
                had_drawn_remount_fader |= has_drawn_remount_fade_descendant(&node);
            } else {
                extract_hoisted_departing(
                    &mut node,
                    Point::default(),
                    live_len,
                    &mut self.departing,
                );
            }
            gone.push(node);
        }
        if has_live_remount_fader && had_drawn_remount_fader {
            for child in &mut self.children {
                clear_remount_fade_in(child);
            }
        }
    }

    fn prune_departing(
        &mut self,
        slide_out: bool,
        mounted_keys: &[crate::view::Key],
        gone: &mut Vec<Self>,
    ) {
        if self.departing.is_empty() || (!slide_out && mounted_keys.is_empty()) {
            return;
        }
        // Sliding-out pages at occupied slots and fading nodes whose key just
        // remounted would overlap the live replacement.
        let live = self.children.len();
        let key_set: Option<HashSet<crate::view::Key>> =
            (mounted_keys.len() > 8).then(|| mounted_keys.iter().copied().collect());
        let matches_mounted = |key: Option<crate::view::Key>| {
            key.is_some_and(|key| match &key_set {
                Some(set) => set.contains(&key),
                None => mounted_keys.contains(&key),
            })
        };
        gone.extend(
            self.departing
                .extract_if(.., |dep| {
                    (slide_out && dep.slide_out && dep.at < live) || matches_mounted(dep.node.key)
                })
                .map(|dep| dep.node),
        );
    }
}

fn departing_entry<M>(
    at: usize,
    spring: meridian_motion::Spring,
    node: Node<M>,
    slide_out: bool,
) -> Departing<M> {
    Departing {
        at,
        spring,
        node,
        cookie: None,
        shift: Point::default(),
        slide_out,
    }
}

fn shift_hoisted_node<M>(node: &mut Node<M>, origin: Point) {
    node.place.x += origin.x;
    node.place.y += origin.y;
    node.sent.drawn_from = None;
    node.sent.subtree_clean = false;
}

fn has_remount_fade_descendant<M>(node: &Node<M>) -> bool {
    node.look.fade_across_remount || node.children.iter().any(has_remount_fade_descendant)
}

fn has_drawn_remount_fade_descendant<M>(node: &Node<M>) -> bool {
    (node.look.fade_across_remount && node.sent.group.is_some())
        || node.children.iter().any(has_drawn_remount_fade_descendant)
}

fn clear_remount_fade_in<M>(node: &mut Node<M>) {
    if node.look.fade_across_remount && node.sent.group.is_none() {
        node.sent.skip_remount_fade_in = true;
    }
    for child in &mut node.children {
        clear_remount_fade_in(child);
    }
}

fn extract_hoisted_departing<M>(
    node: &mut Node<M>,
    origin: Point,
    hoist_at: usize,
    out: &mut Vec<Departing<M>>,
) {
    if matches!(node.shown, Shown::Scroll(_)) {
        return;
    }
    let here = Point {
        x: origin.x + node.place.x,
        y: origin.y + node.place.y,
    };
    let mut idx = 0;
    while idx < node.children.len() {
        if node.children[idx].look.fade_across_remount
            && node.children[idx].sent.group.is_some()
            && let Some(fade) = node.children[idx].look.fade
        {
            let mut hoisted = node.children.remove(idx);
            shift_hoisted_node(&mut hoisted, here);
            out.push(departing_entry(hoist_at, fade.spring, hoisted, false));
            continue;
        }
        extract_hoisted_departing(&mut node.children[idx], here, hoist_at, out);
        idx += 1;
    }
    let mut dep_idx = 0;
    while dep_idx < node.departing.len() {
        if node.departing[dep_idx].node.look.fade_across_remount
            && node.departing[dep_idx].node.sent.group.is_some()
        {
            let mut dep = node.departing.remove(dep_idx);
            shift_hoisted_node(&mut dep.node, here);
            dep.at = hoist_at;
            out.push(dep);
            continue;
        }
        extract_hoisted_departing(&mut node.departing[dep_idx].node, here, hoist_at, out);
        dep_idx += 1;
    }
}

#[cfg(test)]
mod tests;
