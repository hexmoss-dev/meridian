//! What changed on an output since the frame its buffer last showed, from
//! comparing the elements drawn then with those drawn now.
//!
//! Damage comes from the draw data itself, not from elements saying they
//! changed: an element drawn differently in any way damages where it was
//! and where it is. Content that changes in place, a client drawing into
//! the same buffer, damages only where its history says it changed.

use std::{
    collections::{HashMap, VecDeque},
    hash::{BuildHasherDefault, Hasher},
    ops::Range,
};

use crate::geometry::{Physical, Rectangle, Size, Transform};

use super::{Element, Held, Id, Image, View};

/// The most frames back a buffer's age is followed; an older buffer is
/// drawn whole.
const KEPT_FRAMES: usize = 4;
const MAX_RECTS: usize = 32;
const MAX_RECTS_SORTED: usize = MAX_RECTS * 8;
/// Past this many opaque rectangles in a frame, or this many pieces of the
/// output left uncovered by them, small opaque elements stop being added so
/// tracking stays bounded, while already collected occlusion stays active and
/// large window/pane covers still cull what lies underneath them.
const MAX_OPAQUE_RECTS: usize = 64;
const MAX_LARGE_OPAQUE_RECTS: usize = 32;
const MAX_UNCOVERED: usize = 256;
// Minimum area (64x64 px) for an opaque rect to keep fragmenting uncovered
// pieces once half the uncovered budget is used.
const SMALL_OPAQUE_PIXELS: i64 = 4096;
// Minimum area (256x256 px) for a full-window or pane cover to bypass the
// small-widget opaque cap so occluded windows and wallpaper stay culled.
const LARGE_OPAQUE_PIXELS: i64 = 65_536;

type Rect = Rectangle<i32, Physical>;

type Key = (Id, u32);

#[derive(Default)]
struct IdHasher(u64);

impl Hasher for IdHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.write_u64(u64::from(byte));
        }
    }

    fn write_u64(&mut self, value: u64) {
        self.0 = (self.0.rotate_left(5) ^ value).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }

    fn write_u32(&mut self, value: u32) {
        self.write_u64(u64::from(value));
    }
}

type Map<K, V> = HashMap<K, V, BuildHasherDefault<IdHasher>>;

#[derive(Debug)]
struct Shown {
    at: usize,
    key: Key,
    counts: (Option<u64>, Option<u64>),
    visible: Range<usize>,
}

/// Follows what an output showed from frame to frame, keeping each
/// frame's elements by reference during comparison, avoiding copies. What
/// they hold for the GPU goes with the frame planned: a client's buffer
/// kept here would stay its client's to wait for while nothing is drawn.
#[derive(Debug)]
pub struct Tracker<T> {
    last: Vec<Element<T>>,
    shown: Vec<Shown>,
    visible_pool: Vec<Rect>,
    by_key: Map<Key, usize>,
    last_opaque: Vec<Rect>,
    frames: VecDeque<Vec<Rect>>,
    slots: Vec<Option<Vec<Rect>>>,
    size: Option<Size<i32, Physical>>,
    clear: Option<[u32; 4]>,
    view: Option<[u64; 3]>,
    transform: Option<Transform>,
    instances: Map<Id, u32>,
    next_shown: Vec<Shown>,
    opaque_scratch: Vec<Rect>,
    uncovered_scratch: Vec<Rect>,
    subtract_scratch: Vec<Rect>,
    visible_scratch: Vec<Rect>,
    was_scratch: Vec<Option<usize>>,
    showing_scratch: Vec<bool>,
    held_scratch: Vec<Option<Held>>,
    draw_rects_pool: Vec<Rect>,
    draw_ranges_scratch: Vec<(usize, Range<usize>)>,
}

impl<T> Default for Tracker<T> {
    fn default() -> Self {
        Self {
            last: Vec::new(),
            shown: Vec::new(),
            visible_pool: Vec::new(),
            by_key: Map::default(),
            last_opaque: Vec::new(),
            frames: VecDeque::new(),
            slots: Vec::new(),
            size: None,
            clear: None,
            view: None,
            transform: None,
            instances: Map::default(),
            next_shown: Vec::new(),
            opaque_scratch: Vec::new(),
            uncovered_scratch: Vec::new(),
            subtract_scratch: Vec::new(),
            visible_scratch: Vec::new(),
            was_scratch: Vec::new(),
            showing_scratch: Vec::new(),
            held_scratch: Vec::new(),
            draw_rects_pool: Vec::new(),
            draw_ranges_scratch: Vec::new(),
        }
    }
}

/// What a frame draws: the damage, and over it each element to draw,
/// bottom first, with the rectangles it is drawn over; the clear color
/// under the rectangles no element covers opaque; and what those elements
/// hold for the GPU, to hand to the frame drawing them.
#[derive(Debug)]
pub struct Drawn<'a, T> {
    pub damage: Vec<Rect>,
    pub draws: Vec<(&'a Element<T>, &'a [Rect])>,
    pub clear: Vec<Rect>,
    pub held: Vec<Held>,
}

impl<T> Drawn<'_, T> {
    pub fn is_empty(&self) -> bool {
        self.damage.is_empty()
    }
}

impl<T> Tracker<T> {
    /// The elements of the last frame planned, topmost first.
    pub fn elements(&self) -> &[Element<T>] {
        &self.last
    }

    /// What changed in the last frame drawn, against the one before.
    pub fn last_damage(&self) -> Option<&[Rect]> {
        self.frames.front().map(Vec::as_slice)
    }
}

impl<T: Image> Tracker<T> {
    /// Forgets what was drawn, so the next frame draws everything: for a
    /// frame that failed to draw after it was planned.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Records the output transform for subsequent frames, resetting damage
    /// history whenever the orientation changes.
    pub fn set_transform(&mut self, transform: Transform) {
        if self.size.is_some() && self.transform.unwrap_or(Transform::Normal) != transform {
            self.reset();
        }
        self.transform = Some(transform);
    }

    /// Plans a frame of `elements`, topmost first, on an output `size`
    /// large whose buffer showed what was drawn `age` frames ago (none for
    /// a buffer never drawn into), cleared to `clear` where nothing is.
    /// The elements are kept to compare the next frame with.
    pub fn frame(
        &mut self,
        elements: Vec<Element<T>>,
        size: Size<i32, Physical>,
        age: usize,
        clear: [f32; 4],
    ) -> Drawn<'_, T> {
        self.plan(elements, size, age, clear, None, true)
    }

    /// Like [`Self::frame`], restricting the returned damage, draws, and clear
    /// rectangles to `within` while keeping full-area frame history. Returns
    /// whether any planned damage extended outside `within`.
    pub fn frame_within(
        &mut self,
        elements: Vec<Element<T>>,
        size: Size<i32, Physical>,
        age: usize,
        clear: [f32; 4],
        within: Rect,
    ) -> (Drawn<'_, T>, bool) {
        let (drawn, skipped_outside, _) =
            self.frame_within_extra(elements, size, age, clear, (within, within), &[]);
        (drawn, skipped_outside)
    }

    /// Plans a frame restricted to `within`, also drawing `extra` rectangles
    /// inside `within` (such as newly exposed strips when `within` grows).
    /// Returns `(drawn, skipped_outside, outside_hits_guard)`.
    pub(crate) fn frame_within_extra(
        &mut self,
        elements: Vec<Element<T>>,
        size: Size<i32, Physical>,
        age: usize,
        clear: [f32; 4],
        (within, guard): (Rect, Rect),
        extra: &[Rect],
    ) -> (Drawn<'_, T>, bool, bool) {
        let (mut total, has_held) = self.plan_history(elements, size, age, clear, None, true);
        let skipped_outside = total.iter().any(|rect| !within.contains_rect(*rect));
        let outside_hits_guard = skipped_outside && {
            let guard_border = Rect::subtract_rects_many([guard], [within]);
            !guard_border.is_empty()
                && total
                    .iter()
                    .any(|rect| guard_border.iter().any(|border| rect.overlaps(*border)))
        };
        if skipped_outside {
            total.retain_mut(|rect| match rect.intersection(within) {
                Some(clipped) => {
                    *rect = clipped;
                    true
                }
                None => false,
            });
        }
        for rect in extra.iter().filter_map(|rect| rect.intersection(within)) {
            total.push(rect);
        }
        if total.len() > 1 {
            total = shaped(total, within);
        }
        if total.is_empty() {
            self.held_scratch.clear();
            return (empty_drawn(), skipped_outside, outside_hits_guard);
        }
        (
            self.finish_drawn(total, None, has_held),
            skipped_outside,
            outside_hits_guard,
        )
    }

    /// Like [`Self::frame`], planning for optional magnified `view`.
    pub fn frame_view(
        &mut self,
        elements: Vec<Element<T>>,
        size: Size<i32, Physical>,
        age: usize,
        clear: [f32; 4],
        view: Option<View>,
    ) -> Drawn<'_, T> {
        self.plan(elements, size, age, clear, view, true)
    }

    /// The same, but nothing to draw when nothing changed since the last
    /// frame, however far behind that buffer is: for a display showing
    /// the last frame already.
    pub fn changed_frame(
        &mut self,
        elements: Vec<Element<T>>,
        size: Size<i32, Physical>,
        age: usize,
        clear: [f32; 4],
    ) -> Drawn<'_, T> {
        self.plan(elements, size, age, clear, None, false)
    }

    /// Like [`Self::changed_frame`], planning for optional magnified `view`.
    pub fn changed_frame_view(
        &mut self,
        elements: Vec<Element<T>>,
        size: Size<i32, Physical>,
        age: usize,
        clear: [f32; 4],
        view: Option<View>,
    ) -> Drawn<'_, T> {
        self.plan(elements, size, age, clear, view, false)
    }

    /// Plans a frame into swapchain `slot` (with `fresh` true when the slot
    /// holds no valid frame yet), replaying only the damage accumulated for
    /// that slot even when it sat unused for more than `KEPT_FRAMES` frames.
    pub fn slot_frame(
        &mut self,
        elements: Vec<Element<T>>,
        size: Size<i32, Physical>,
        slot: usize,
        fresh: bool,
        clear: [f32; 4],
    ) -> Drawn<'_, T> {
        self.plan_slot(elements, size, slot, fresh, clear, None, true)
    }

    /// Like [`Self::slot_frame`], planning for optional magnified `view`.
    pub fn slot_frame_view(
        &mut self,
        elements: Vec<Element<T>>,
        size: Size<i32, Physical>,
        slot: usize,
        fresh: bool,
        clear: [f32; 4],
        view: Option<View>,
    ) -> Drawn<'_, T> {
        self.plan_slot(elements, size, slot, fresh, clear, view, true)
    }

    /// Like [`Self::slot_frame`], returning nothing when nothing changed
    /// since the last frame.
    pub fn changed_slot_frame(
        &mut self,
        elements: Vec<Element<T>>,
        size: Size<i32, Physical>,
        slot: usize,
        fresh: bool,
        clear: [f32; 4],
    ) -> Drawn<'_, T> {
        self.plan_slot(elements, size, slot, fresh, clear, None, false)
    }

    /// Like [`Self::changed_slot_frame`], planning for optional magnified `view`.
    pub fn changed_slot_frame_view(
        &mut self,
        elements: Vec<Element<T>>,
        size: Size<i32, Physical>,
        slot: usize,
        fresh: bool,
        clear: [f32; 4],
        view: Option<View>,
    ) -> Drawn<'_, T> {
        self.plan_slot(elements, size, slot, fresh, clear, view, false)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "slot frame planning parameters mirror plan_slot"
    )]
    fn plan_slot(
        &mut self,
        elements: Vec<Element<T>>,
        size: Size<i32, Physical>,
        slot: usize,
        fresh: bool,
        clear: [f32; 4],
        view: Option<View>,
        catch_up: bool,
    ) -> Drawn<'_, T> {
        let output = Rect::from_size(size);
        let clear_bits = clear.map(f32::to_bits);
        let view_bits = view.map(View::bits);
        let (damage, reset) = self.frame_damage(&elements, size, clear_bits, view);
        if reset {
            self.slots.clear();
        }
        if self.slots.len() <= slot {
            self.slots.resize_with(slot + 1, || None);
        }
        let total = if damage.is_empty() && !catch_up {
            Vec::new()
        } else if fresh {
            vec![output]
        } else if let Some(pending) = &self.slots[slot] {
            if pending.is_empty() {
                damage.clone()
            } else {
                shaped(
                    damage
                        .iter()
                        .copied()
                        .chain(pending.iter().copied())
                        .collect(),
                    output,
                )
            }
        } else {
            vec![output]
        };

        let has_held = self.commit_frame(elements, size, clear_bits, view_bits);
        if total.is_empty() {
            self.held_scratch.clear();
            return empty_drawn();
        }
        for (other, pending) in self.slots.iter_mut().enumerate() {
            if other == slot {
                *pending = Some(Vec::new());
            } else if let Some(rects) = pending {
                if rects.is_empty() {
                    rects.clone_from(&damage);
                } else {
                    rects.extend_from_slice(&damage);
                    *rects = shaped(std::mem::take(rects), output);
                }
            }
        }
        self.frames.push_front(damage);
        self.frames.truncate(KEPT_FRAMES);
        self.finish_drawn_view(total, has_held, size, view)
    }

    fn plan_history(
        &mut self,
        elements: Vec<Element<T>>,
        size: Size<i32, Physical>,
        age: usize,
        clear: [f32; 4],
        view: Option<View>,
        catch_up: bool,
    ) -> (Vec<Rect>, bool) {
        let output = Rect::from_size(size);
        let clear_bits = clear.map(f32::to_bits);
        let view_bits = view.map(View::bits);
        let (damage, reset) = self.frame_damage(&elements, size, clear_bits, view);
        if reset {
            self.frames.clear();
        }
        let total = if damage.is_empty() && !catch_up {
            Vec::new()
        } else if age == 0 || self.frames.len() + 1 < age {
            vec![output]
        } else if age == 1 {
            damage.clone()
        } else {
            let older = self.frames.iter().take(age - 1).flatten().copied();
            shaped(damage.iter().copied().chain(older).collect(), output)
        };

        let has_held = self.commit_frame(elements, size, clear_bits, view_bits);
        if total.is_empty() {
            self.held_scratch.clear();
            return (total, false);
        }
        self.frames.push_front(damage);
        self.frames.truncate(KEPT_FRAMES);
        (total, has_held)
    }

    fn plan(
        &mut self,
        elements: Vec<Element<T>>,
        size: Size<i32, Physical>,
        age: usize,
        clear: [f32; 4],
        view: Option<View>,
        catch_up: bool,
    ) -> Drawn<'_, T> {
        let (total, has_held) = self.plan_history(elements, size, age, clear, view, catch_up);
        if total.is_empty() {
            return empty_drawn();
        }
        self.finish_drawn_view(total, has_held, size, view)
    }

    fn frame_damage(
        &mut self,
        elements: &[Element<T>],
        size: Size<i32, Physical>,
        clear_bits: [u32; 4],
        view: Option<View>,
    ) -> (Vec<Rect>, bool) {
        let output = Rect::from_size(size);
        let view_bits = view.map(View::bits);
        let reset =
            self.size != Some(size) || self.clear != Some(clear_bits) || self.view != view_bits;
        let clip = view
            .and_then(|view| view.to_source_rect(output, size))
            .unwrap_or(output);
        if reset {
            self.collect_visible(elements, clip);
            let damage = if output.is_empty() {
                Vec::new()
            } else {
                vec![output]
            };
            return (damage, true);
        }
        let mut damage = self.compared(elements, clip);
        damage.retain_mut(|rect| rect.intersection(clip).map(|on| *rect = on).is_some());
        if let Some(view) = view {
            damage = map_to_screen(&damage, view, size);
        }
        if !damage.is_empty() {
            damage = shaped(damage, output);
        }
        (damage, false)
    }

    fn commit_frame(
        &mut self,
        elements: Vec<Element<T>>,
        size: Size<i32, Physical>,
        clear_bits: [u32; 4],
        view_bits: Option<[u64; 3]>,
    ) -> bool {
        self.size = Some(size);
        self.clear = Some(clear_bits);
        self.view = view_bits;
        std::mem::swap(&mut self.last_opaque, &mut self.opaque_scratch);
        self.last = elements;
        self.held_scratch.clear();
        let has_held = self.last.iter().any(|element| element.held.is_some());
        if has_held {
            self.held_scratch
                .extend(self.last.iter_mut().map(|element| element.held.take()));
        }
        std::mem::swap(&mut self.shown, &mut self.next_shown);
        self.by_key.clear();
        self.by_key.extend(
            self.shown
                .iter()
                .enumerate()
                .map(|(rank, shown)| (shown.key, rank)),
        );
        has_held
    }

    fn finish_drawn_view(
        &mut self,
        mut total: Vec<Rect>,
        has_held: bool,
        size: Size<i32, Physical>,
        view: Option<View>,
    ) -> Drawn<'_, T> {
        let Some(view) = view else {
            return self.finish_drawn(total, None, has_held);
        };
        let output = Rect::from_size(size);
        let Some(source_clip) = view.to_source_rect(output, size) else {
            self.held_scratch.clear();
            return empty_drawn();
        };
        coalesce_adjacent(&mut total);
        if total.len() == 1 && total[0] == output {
            return self.finish_drawn(total, Some(&[source_clip]), has_held);
        }
        let source_rects: Vec<Rect> = total
            .iter()
            .filter_map(|&rect| view.to_source_rect(rect, size))
            .collect();
        let mut plan_over = shaped(source_rects, source_clip);
        coalesce_adjacent(&mut plan_over);
        if plan_over.is_empty() {
            self.held_scratch.clear();
            return empty_drawn();
        }
        self.finish_drawn(total, Some(&plan_over), has_held)
    }

    fn finish_drawn(
        &mut self,
        damage: Vec<Rect>,
        plan_over: Option<&[Rect]>,
        has_held: bool,
    ) -> Drawn<'_, T> {
        let over = plan_over.unwrap_or(&damage);
        let mut clear = over.to_vec();
        Rect::subtract_rects_into(
            &mut clear,
            &mut self.subtract_scratch,
            self.last_opaque.iter().copied(),
        );
        self.draw_rects_pool.clear();
        self.draw_ranges_scratch.clear();
        let mut held = Vec::new();
        for shown in self.shown.iter().rev() {
            let start = self.draw_rects_pool.len();
            let visible = &self.visible_pool[shown.visible.clone()];
            for a in over {
                for b in visible {
                    if let Some(hit) = a.intersection(*b) {
                        self.draw_rects_pool.push(hit);
                    }
                }
            }
            if self.draw_rects_pool.len() > start {
                self.draw_ranges_scratch
                    .push((shown.at, start..self.draw_rects_pool.len()));
                if has_held && let Some(item) = self.held_scratch[shown.at].take() {
                    held.push(item);
                }
            }
        }
        self.held_scratch.clear();
        let last = &self.last;
        let pool = &self.draw_rects_pool;
        let draws = self
            .draw_ranges_scratch
            .iter()
            .map(|(at, range)| (&last[*at], &pool[range.clone()]))
            .collect();
        Drawn {
            damage,
            draws,
            clear,
            held,
        }
    }

    fn element_visible(&mut self, on: Rect, hole: Option<Rect>) -> Option<Range<usize>> {
        self.visible_scratch.clear();
        if self.opaque_scratch.is_empty() {
            self.visible_scratch.push(on);
        } else {
            self.visible_scratch.extend(
                self.uncovered_scratch
                    .iter()
                    .filter_map(|rect| rect.intersection(on)),
            );
        }
        if let Some(hole) = hole {
            Rect::subtract_rects_into(
                &mut self.visible_scratch,
                &mut self.subtract_scratch,
                [hole],
            );
        }
        if self.visible_scratch.is_empty() {
            return None;
        }
        let start = self.visible_pool.len();
        self.visible_pool.extend_from_slice(&self.visible_scratch);
        Some(start..self.visible_pool.len())
    }

    fn reset_visible_scratch(&mut self, clip: Rect) {
        self.visible_pool.clear();
        self.next_shown.clear();
        self.opaque_scratch.clear();
        self.uncovered_scratch.clear();
        if !clip.is_empty() {
            self.uncovered_scratch.push(clip);
        }
        self.instances.clear();
    }

    fn accept_opaque_rect(&self, area: i64, small_open: bool, skip_tiny: bool) -> bool {
        let total_cap = MAX_OPAQUE_RECTS + MAX_LARGE_OPAQUE_RECTS;
        if area >= LARGE_OPAQUE_PIXELS {
            return self.opaque_scratch.len() < total_cap;
        }
        small_open
            && !(skip_tiny && area < SMALL_OPAQUE_PIXELS)
            && self.opaque_scratch.len() < MAX_OPAQUE_RECTS
    }

    fn prune_covered_opaque(&mut self, mut old_len: usize) {
        let mut i = 0;
        while i < old_len {
            let rect = self.opaque_scratch[i];
            let covered = self.opaque_scratch[old_len..]
                .iter()
                .any(|&large| large.contains_rect(rect));
            if covered {
                old_len -= 1;
                self.opaque_scratch.swap(i, old_len);
                self.opaque_scratch.swap_remove(old_len);
            } else {
                i += 1;
            }
        }
    }

    fn add_opaque(&mut self, element: &Element<T>, on: Rect) {
        if element.opaque.is_empty() {
            return;
        }
        let small_open = self.opaque_scratch.len() < MAX_OPAQUE_RECTS
            && self.uncovered_scratch.len() <= MAX_UNCOVERED;
        let skip_tiny = self.uncovered_scratch.len() > MAX_UNCOVERED / 2;
        let added_from = self.opaque_scratch.len();
        let mut added_large = false;
        for rect in element
            .opaque
            .iter()
            .filter_map(|rect| rect.intersection(on))
        {
            let area = i64::from(rect.size.w) * i64::from(rect.size.h);
            if !self.accept_opaque_rect(area, small_open, skip_tiny) {
                continue;
            }
            added_large |= area >= LARGE_OPAQUE_PIXELS;
            self.opaque_scratch.push(rect);
        }
        if self.opaque_scratch.len() > added_from {
            Rect::subtract_rects_into(
                &mut self.uncovered_scratch,
                &mut self.subtract_scratch,
                self.opaque_scratch[added_from..].iter().copied(),
            );
            if added_large {
                self.prune_covered_opaque(added_from);
            }
        }
    }

    fn collect_visible(&mut self, elements: &[Element<T>], clip: Rect) {
        self.reset_visible_scratch(clip);
        for (at, element) in elements.iter().enumerate() {
            if self.uncovered_scratch.is_empty() {
                break;
            }
            let Some(area) = element.area() else {
                continue;
            };
            let Some(on) = area.intersection(clip) else {
                continue;
            };
            let instance = self.instances.entry(element.id).or_insert(0);
            let key = (element.id, *instance);
            *instance += 1;
            let hole = element.rotation.is_none().then_some(element.hole).flatten();
            let Some(visible) = self.element_visible(on, hole) else {
                continue;
            };
            self.add_opaque(element, on);
            self.next_shown.push(Shown {
                at,
                key,
                counts: element.content_counts(),
                visible,
            });
        }
    }

    fn compared(&mut self, elements: &[Element<T>], clip: Rect) -> Vec<Rect> {
        let mut damage = Vec::new();
        self.reset_visible_scratch(clip);
        self.was_scratch.clear();
        for (at, element) in elements.iter().enumerate() {
            if self.uncovered_scratch.is_empty() {
                break;
            }
            let Some(area) = element.area() else {
                continue;
            };
            let Some(on) = area.intersection(clip) else {
                continue;
            };
            let instance = self.instances.entry(element.id).or_insert(0);
            let key = (element.id, *instance);
            *instance += 1;
            let hole = element.rotation.is_none().then_some(element.hole).flatten();
            let Some(visible) = self.element_visible(on, hole) else {
                continue;
            };
            let counts = element.content_counts();
            let rank = self.by_key.get(&key).copied();
            match rank.map(|rank| (&self.shown[rank], &self.last[self.shown[rank].at])) {
                Some((kept, before)) if element.same_as(before) => {
                    if counts != kept.counts {
                        damage.extend(
                            element
                                .content_damage_for(kept.counts)
                                .unwrap_or_else(|| vec![area]),
                        );
                    }
                }
                Some((_, before)) => {
                    damage.extend([Some(area), before.area()].into_iter().flatten());
                }
                None => damage.push(area),
            }
            self.add_opaque(element, on);
            self.was_scratch.push(rank);
            self.next_shown.push(Shown {
                at,
                key,
                counts,
                visible,
            });
        }
        damage.extend(reordered(&self.was_scratch, elements, &self.next_shown));
        self.showing_scratch.clear();
        self.showing_scratch.resize(self.shown.len(), false);
        for rank in self.was_scratch.iter().flatten() {
            self.showing_scratch[*rank] = true;
        }
        damage.extend(
            self.shown
                .iter()
                .zip(self.showing_scratch.iter().copied())
                .filter(|(_, showing)| !showing)
                .filter_map(|(gone, _)| self.last[gone.at].area()),
        );
        self.visible_scratch.clear();
        self.visible_scratch.extend_from_slice(&self.last_opaque);
        Rect::subtract_rects_into(
            &mut self.visible_scratch,
            &mut self.subtract_scratch,
            self.opaque_scratch.iter().copied(),
        );
        damage.extend_from_slice(&self.visible_scratch);
        damage
    }
}

fn map_to_screen(damage: &[Rect], view: View, size: Size<i32, Physical>) -> Vec<Rect> {
    damage
        .iter()
        .filter_map(|&rect| view.to_screen_rect(rect, size))
        .collect()
}

fn merge_adjacent(a: Rect, b: Rect) -> Option<Rect> {
    if a.loc.y == b.loc.y && a.size.h == b.size.h {
        if a.loc.x + a.size.w == b.loc.x {
            return Some(Rect::new(a.loc, (a.size.w + b.size.w, a.size.h).into()));
        }
        if b.loc.x + b.size.w == a.loc.x {
            return Some(Rect::new(b.loc, (a.size.w + b.size.w, a.size.h).into()));
        }
    }
    if a.loc.x == b.loc.x && a.size.w == b.size.w {
        if a.loc.y + a.size.h == b.loc.y {
            return Some(Rect::new(a.loc, (a.size.w, a.size.h + b.size.h).into()));
        }
        if b.loc.y + b.size.h == a.loc.y {
            return Some(Rect::new(b.loc, (a.size.w, a.size.h + b.size.h).into()));
        }
    }
    None
}

fn coalesce_adjacent(rects: &mut Vec<Rect>) {
    let mut i = 0;
    while i < rects.len() {
        let mut merged = false;
        for j in (i + 1)..rects.len() {
            if let Some(combined) = merge_adjacent(rects[i], rects[j]) {
                rects[i] = combined;
                rects.swap_remove(j);
                merged = true;
                break;
            }
        }
        if !merged {
            i += 1;
        }
    }
}

fn reordered<T>(was: &[Option<usize>], elements: &[Element<T>], shown: &[Shown]) -> Vec<Rect> {
    // Kept in order, as nearly every frame is: nothing swapped.
    if was.iter().flatten().is_sorted() {
        return Vec::new();
    }
    if was.iter().flatten().count() > MAX_RECTS_SORTED {
        return around_swapped(was, elements, shown).into_iter().collect();
    }
    let mut damage = Vec::new();
    for (above, top) in shown.iter().enumerate() {
        let Some(top_was) = was[above] else {
            continue;
        };
        for (below, under) in shown.iter().enumerate().skip(above + 1) {
            if was[below].is_some_and(|under_was| under_was < top_was)
                && let (Some(top), Some(under)) =
                    (elements[top.at].area(), elements[under.at].area())
                && let Some(overlap) = top.intersection(under)
            {
                damage.push(overlap);
            }
        }
    }
    damage
}

fn around_swapped<T>(
    was: &[Option<usize>],
    elements: &[Element<T>],
    shown: &[Shown],
) -> Option<Rect> {
    let mut min_after = usize::MAX;
    let mut around: Option<Rect> = None;
    for (element, was) in shown.iter().zip(was).rev() {
        let Some(was) = *was else {
            continue;
        };
        if min_after < was
            && let Some(area) = elements[element.at].area()
        {
            around = Some(around.map_or(area, |around| around.merge(area)));
        }
        min_after = min_after.min(was);
    }
    around
}

fn empty_drawn<'a, T>() -> Drawn<'a, T> {
    Drawn {
        damage: Vec::new(),
        draws: Vec::new(),
        clear: Vec::new(),
        held: Vec::new(),
    }
}

fn shaped(mut rects: Vec<Rect>, output: Rect) -> Vec<Rect> {
    rects.retain_mut(|rect| match rect.intersection(output) {
        Some(on) => {
            *rect = on;
            true
        }
        None => false,
    });
    if rects.is_empty() {
        return rects;
    }
    if rects.len() > MAX_RECTS_SORTED {
        let around = rects.into_iter().reduce(Rect::merge).unwrap_or(output);
        return vec![around];
    }
    rects.sort_by_key(|rect| std::cmp::Reverse(rect.size.w * rect.size.h));
    let mut kept: Vec<Rect> = Vec::with_capacity(rects.len());
    for rect in rects {
        if !kept.iter().any(|bigger| bigger.contains_rect(rect)) {
            kept.push(rect);
        }
    }
    if kept.len() > MAX_RECTS {
        let around = kept.iter().copied().reduce(Rect::merge).unwrap_or(output);
        return vec![around];
    }
    // Apart, as each is drawn over on its own: where two overlapped, what is
    // translucent would be blended in twice.
    let mut apart: Vec<Rect> = Vec::with_capacity(kept.len());
    let mut piece = Vec::new();
    let mut scratch = Vec::new();
    for rect in kept {
        piece.clear();
        piece.push(rect);
        Rect::subtract_rects_into(&mut piece, &mut scratch, apart.iter().copied());
        apart.extend_from_slice(&piece);
    }
    apart
}

#[cfg(test)]
mod tests;
