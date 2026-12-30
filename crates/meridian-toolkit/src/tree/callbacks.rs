//! Layout, scroll, expiry, and animation-settle callbacks emitted by [`Node`].

use std::{cell::Cell, time::Instant};

use super::{CentredFit, Expiry, Node, Scrolled, Shown};
use crate::view::{Axis, Key, Placed, ScrollPastTop};

thread_local! {
    static ROOT_ORIGIN: Cell<(f32, f32)> = const { Cell::new((0.0, 0.0)) };
}

pub(crate) fn layout_root_origin() -> (f32, f32) {
    ROOT_ORIGIN.with(Cell::get)
}

impl<M> Node<M> {
    pub(crate) fn tell_laid_out(&mut self, told: &mut Vec<M>) {
        struct RootOriginGuard((f32, f32));
        impl Drop for RootOriginGuard {
            fn drop(&mut self) {
                ROOT_ORIGIN.with(|origin| origin.set(self.0));
            }
        }
        let previous = ROOT_ORIGIN.with(|origin| origin.replace((self.place.x, self.place.y)));
        let _guard = RootOriginGuard(previous);
        self.tell_laid_out_in(told, (0.0, 0.0));
    }

    fn tell_laid_out_in(&mut self, told: &mut Vec<M>, origin: (f32, f32)) {
        if !self.holds.laid_out {
            return;
        }
        let place = Placed {
            x: origin.0 + self.place.x,
            y: origin.1 + self.place.y,
            width: self.place.width,
            height: self.place.height,
        };
        if let Some(handlers) = self.handlers.get() {
            let run = handlers.run.as_deref();
            let run_placed = run.and_then(|r| r.placed.as_ref());
            if (handlers.placed.is_some() || run_placed.is_some()) && self.told_place != Some(place)
            {
                self.told_place = Some(place);
                if let Some(placed) = &handlers.placed {
                    told.push(placed(place));
                }
                if let Some(placed) = run_placed {
                    placed(place);
                }
            }
            let size = (self.place.width, self.place.height);
            let run_sized = run.and_then(|r| r.sized.as_ref());
            if (handlers.sized.is_some() || run_sized.is_some()) && self.told_size != Some(size) {
                self.told_size = Some(size);
                if let Some(sized) = &handlers.sized {
                    told.push(sized(size.0, size.1));
                }
                if let Some(sized) = run_sized {
                    sized(size.0, size.1);
                }
            }
            let run_left = run.and_then(|r| r.left_out.as_ref());
            if handlers.left_out.is_some() || run_left.is_some() {
                let left: Vec<usize> = self
                    .children
                    .iter()
                    .enumerate()
                    .filter(|(_, child)| child.left_out && !child.layout.for_left_out)
                    .map(|(at, _)| at)
                    .collect();
                if self.told_left_out.as_ref() != Some(&left) {
                    if let Some(left_out) = &handlers.left_out {
                        told.push(left_out(left.clone()));
                    }
                    if let Some(left_out) = run_left {
                        left_out(left.clone());
                    }
                    self.told_left_out = Some(left);
                }
            }
            if let Shown::Centred(fit) = &mut self.shown {
                Self::tell_middle_fit(
                    fit,
                    handlers.middle_fit.as_deref(),
                    run.and_then(|r| r.middle_fit.as_deref()),
                    told,
                );
            }
            if let Shown::Scroll(scrolled) = &mut self.shown {
                Self::tell_scroll(scrolled, handlers, told);
            }
        }
        self.tell_container_past_top(told);
        if let Shown::CodeEditor(editor) = &mut self.shown {
            editor.emit_callbacks(told);
        }
        for child in &mut self.children {
            child.tell_laid_out_in(told, (place.x, place.y));
        }
        if let Some(popover) = &mut self.popover {
            popover.root.tell_laid_out(told);
        }
    }

    pub(crate) fn tell_scroll_past_top(&mut self, told: &mut Vec<M>) {
        if !self.holds.laid_out
            || (!self.holds.scroll
                && !self.holds.entry
                && !self.holds.anchors
                && self.told_past_top.is_none_or(|state| !state.any()))
        {
            return;
        }
        if let Shown::Scroll(scrolled) = &mut self.shown
            && let Some(handlers) = self.handlers.get()
        {
            Self::tell_past_top(scrolled, handlers, told);
        } else {
            self.tell_container_past_top(told);
        }
        for child in &mut self.children {
            child.tell_scroll_past_top(told);
        }
        if let Some(popover) = &mut self.popover {
            popover.root.tell_scroll_past_top(told);
        }
    }

    fn scroll_past_top(&self, in_table_band: bool) -> ScrollPastTop {
        if !self.holds.scroll && !self.holds.entry {
            return ScrollPastTop::default();
        }
        if matches!(
            &self.shown,
            Shown::Scroll(scrolled) if scrolled.axis == Axis::Down && scrolled.offset > 0.5
        ) {
            return if in_table_band {
                ScrollPastTop {
                    plain: false,
                    table_band: true,
                    has_table_band: true,
                }
            } else {
                ScrollPastTop::plain(true)
            };
        }
        if matches!(
            &self.shown,
            Shown::CodeEditor(editor) if editor.scroll_offset().1 > 0.5
        ) {
            return ScrollPastTop::plain(true);
        }
        let table_band_here = in_table_band
            || self
                .children
                .iter()
                .any(|child| child.key == Some(Key::of(crate::table::HEADER_BAND_KEY)));
        let mut state = ScrollPastTop {
            has_table_band: table_band_here,
            ..ScrollPastTop::default()
        };
        for child in &self.children {
            let child_state = child.scroll_past_top(table_band_here);
            state.plain |= child_state.plain;
            state.table_band |= child_state.table_band;
            state.has_table_band |= child_state.has_table_band;
            if state.plain && state.table_band {
                break;
            }
        }
        state
    }

    fn tell_container_past_top(&mut self, told: &mut Vec<M>) {
        if matches!(self.shown, Shown::Scroll(_)) {
            return;
        }
        let has_cb = self.handlers.get().is_some_and(|handlers| {
            handlers.scrolled_past_top.is_some()
                || handlers
                    .run
                    .as_deref()
                    .is_some_and(|run| run.scrolled_past_top.is_some())
        });
        if !has_cb {
            return;
        }
        let past_top = self.scroll_past_top(false);
        if self.told_past_top == Some(past_top) {
            return;
        }
        self.told_past_top = Some(past_top);
        if let Some(handlers) = self.handlers.get() {
            if let Some(cb) = &handlers.scrolled_past_top {
                told.push(cb(past_top));
            }
            if let Some(run) = handlers
                .run
                .as_deref()
                .and_then(|run| run.scrolled_past_top.as_ref())
            {
                run(past_top);
            }
        }
    }

    fn tell_past_top(
        scrolled: &mut Scrolled,
        handlers: &crate::view::Handlers<M>,
        told: &mut Vec<M>,
    ) {
        let run_past_top = handlers
            .run
            .as_deref()
            .and_then(|run| run.scrolled_past_top.as_ref());
        if handlers.scrolled_past_top.is_some() || run_past_top.is_some() {
            let past_top = scrolled.offset > 0.5;
            if scrolled.told_past_top != Some(past_top) {
                scrolled.told_past_top = Some(past_top);
                let state = ScrollPastTop::plain(past_top);
                if let Some(cb) = &handlers.scrolled_past_top {
                    told.push(cb(state));
                }
                if let Some(run) = run_past_top {
                    run(state);
                }
            }
        }
    }

    fn tell_scroll(
        scrolled: &mut Scrolled,
        handlers: &crate::view::Handlers<M>,
        told: &mut Vec<M>,
    ) {
        if let Some(scrolled_to) = &handlers.scrolled
            && scrolled.told.map(f32::to_bits) != Some(scrolled.offset.to_bits())
        {
            scrolled.told = Some(scrolled.offset);
            told.push(scrolled_to(scrolled.offset));
        }
        if let Some(bounds_cb) = &handlers.scrolled_bounds {
            let key = (
                scrolled.offset.to_bits(),
                scrolled.shown.to_bits(),
                scrolled.most.to_bits(),
            );
            if scrolled.told_bounds != Some(key) {
                scrolled.told_bounds = Some(key);
                told.push(bounds_cb(crate::view::ScrollBounds {
                    offset: scrolled.offset,
                    viewport: scrolled.shown,
                    content: scrolled.shown + scrolled.most,
                    max_offset: scrolled.most,
                    at_end: scrolled.offset >= scrolled.most - 0.5,
                }));
            }
        }
        Self::tell_past_top(scrolled, handlers, told);
        let settling =
            handlers.turned_on_settle && scrolled.glide.is_some_and(|glide| glide.cookie.is_some());
        if let Some(turned) = &handlers.turned
            && let Some(paged) = &mut scrolled.paged
            && !paged.held
            && !settling
            && paged.told != paged.page
        {
            paged.told = paged.page;
            told.push(turned(paged.page));
        }
    }

    fn tell_middle_fit(
        fit: &mut CentredFit,
        handler: Option<&dyn Fn(f32, f32) -> M>,
        run: Option<&dyn Fn(f32, f32)>,
        told: &mut Vec<M>,
    ) {
        if handler.is_none() && run.is_none() {
            return;
        }
        let key = (fit.middle_available.to_bits(), fit.middle_natural.to_bits());
        if fit.told == Some(key) {
            return;
        }
        fit.told = Some(key);
        if let Some(handler) = handler {
            told.push(handler(fit.middle_available, fit.middle_natural));
        }
        if let Some(run) = run {
            run(fit.middle_available, fit.middle_natural);
        }
    }

    pub(crate) fn expire(&mut self, now: Instant, told: &mut Vec<M>) -> Option<Instant>
    where
        M: Clone,
    {
        if !self.holds.expires {
            return None;
        }
        let mut due = None;
        if let (Some(expiry), Some(after)) = (self.expiry, self.handlers.expires_after()) {
            let at = match expiry {
                _ if self.touched.hovered || self.touched_within => None,
                Expiry::Held => Some(now + after),
                Expiry::At(at) => Some(at),
            };
            self.expiry = match at {
                None => Some(Expiry::Held),
                Some(at) if at <= now => {
                    if let Some(handlers) = self.handlers.get() {
                        if let Some((_, expired)) = &handlers.expires {
                            told.push(expired.clone());
                        } else if let Some((_, expired)) =
                            handlers.run.as_deref().and_then(|r| r.expires.as_ref())
                        {
                            expired();
                        }
                    }
                    None
                }
                Some(at) => {
                    due = Some(at);
                    Some(Expiry::At(at))
                }
            };
        }
        let due = self
            .children
            .iter_mut()
            .filter_map(|child| child.expire(now, told))
            .chain(due)
            .min();
        self.sum();
        due
    }

    pub(crate) fn settle(&mut self, cookie: u32, gone: &mut Vec<Self>, told: &mut Vec<M>)
    where
        M: Clone,
    {
        let mut changed = false;
        if self.sent.background_leaving == Some(cookie) {
            self.sent.background_leaving = None;
            self.sent.drawn_from = None;
            changed = true;
        }
        if let Some(pos) = self
            .sent
            .settled_cookies
            .iter()
            .position(|&(_, pending)| pending == cookie)
        {
            self.sent.settled_cookies.swap_remove(pos);
            if self.sent.settled_cookies.is_empty()
                && let Some(message) = self.handlers.get().and_then(|h| h.settled.clone())
            {
                told.push(message);
            }
            changed = true;
        }
        if self.sent.attention_cookie == Some(cookie) {
            self.sent.attention_cookie = None;
            self.sent.drawn_from = None;
            changed = true;
        }
        if self.sent.lens_flight == crate::lens::LensFlight::Active(cookie) {
            self.sent.lens_flight = crate::lens::LensFlight::Idle;
            self.sent.drawn_from = None;
            changed = true;
        }
        let mut at = 0;
        while at < self.departing.len() {
            if self.departing[at].cookie == Some(cookie) {
                gone.push(self.departing.remove(at).node);
                changed = true;
            } else {
                at += 1;
            }
        }
        if let Shown::Scroll(scrolled) = &mut self.shown
            && scrolled
                .glide
                .is_some_and(|glide| glide.cookie == Some(cookie))
        {
            scrolled.glide = None;
            if let Some(turned) = self.handlers.get().and_then(|h| h.turned.as_ref())
                && let Some(paged) = &mut scrolled.paged
                && !paged.held
                && paged.told != paged.page
            {
                paged.told = paged.page;
                told.push(turned(paged.page));
            }
            changed = true;
        }
        for child in &mut self.children {
            if child.leaving == Some(cookie) {
                child.leaving = None;
                changed = true;
            }
            child.settle(cookie, gone, told);
            if !child.sent.subtree_clean {
                changed = true;
            }
        }
        if changed {
            self.sent.subtree_clean = false;
        }
    }

    pub(crate) fn settle_departing(&mut self, cookie: u32, gone: &mut Vec<Self>) {
        let mut changed = false;
        let mut at = 0;
        while at < self.departing.len() {
            if self.departing[at].cookie == Some(cookie) {
                gone.push(self.departing.remove(at).node);
                changed = true;
            } else {
                at += 1;
            }
        }
        for child in &mut self.children {
            if child.leaving == Some(cookie) {
                child.leaving = None;
                changed = true;
            }
            child.settle_departing(cookie, gone);
            if !child.sent.subtree_clean {
                changed = true;
            }
        }
        if changed {
            self.sent.subtree_clean = false;
        }
    }

    pub(crate) fn tell_settled(&mut self, told: &mut Vec<M>)
    where
        M: Clone,
    {
        if !std::mem::take(&mut self.sent.subtree_settled_now) {
            return;
        }
        if std::mem::take(&mut self.sent.settled_now)
            && let Some(message) = self.handlers.get().and_then(|h| h.settled.clone())
        {
            told.push(message);
        }
        for child in &mut self.children {
            child.tell_settled(told);
        }
    }
}
