//! Retained rich-text node state, layout, selection, hover, and keyboard handling.

use std::ops::Range;

use meridian_text::{Breaks, Justify, Set, Typesetter};

use super::{
    RichTextSpec,
    layout::{
        PreparedDoc, SpotIndex, layout_equal, merged_spot_boxes, select_word_range, spot_byte_at,
    },
};
use crate::{
    layout::{
        LabelKey,
        text::{next_word_boundary, prev_word_boundary},
    },
    tree::Place,
    view::{Align, Axis, Keystroke},
};

pub(crate) struct RichTextNode<M> {
    pub(crate) spec: RichTextSpec<M>,
    pub(crate) doc: PreparedDoc,
    pub(crate) whole: Option<Set>,
    pub(crate) whole_spots: SpotIndex,
    pub(crate) fitted: Option<(f32, Set)>,
    pub(crate) fitted_spots: SpotIndex,
    pub(crate) selection: Option<(usize, usize)>,
    pub(crate) hovered_link: Option<usize>,
    pub(crate) hovered_href: Option<String>,
}

impl<M> RichTextNode<M> {
    pub(crate) fn new(spec: RichTextSpec<M>) -> Self {
        let doc = PreparedDoc::from_runs(&spec.runs);
        Self {
            spec,
            doc,
            whole: None,
            whole_spots: SpotIndex::default(),
            fitted: None,
            fitted_spots: SpotIndex::default(),
            selection: None,
            hovered_link: None,
            hovered_href: None,
        }
    }

    pub(crate) fn update_spec(&mut self, next: RichTextSpec<M>) -> (bool, bool) {
        let runs_changed = self.spec.runs.len() != next.runs.len()
            || self
                .spec
                .runs
                .iter()
                .zip(&next.runs)
                .any(|(left, right)| !left.segment().layout_eq(right.segment()));
        let layout_changed = (runs_changed && !layout_equal(&self.spec.runs, &next.runs))
            || self.spec.font != next.font
            || self.spec.wrap != next.wrap
            || self.spec.centred != next.centred;
        let drawn_changed = layout_changed
            || runs_changed
            || self.spec.color != next.color
            || self.spec.selectable != next.selectable
            || self.spec.highlights != next.highlights
            || self.spec.active_highlight != next.active_highlight
            || self.spec.accent_color.map(f32::to_bits) != next.accent_color.map(f32::to_bits);
        self.spec = next;
        if layout_changed {
            self.doc = PreparedDoc::from_runs(&self.spec.runs);
            self.whole = None;
            self.fitted = None;
            self.selection = None;
            self.hovered_link = None;
        } else if drawn_changed {
            if runs_changed {
                self.doc = PreparedDoc::from_runs(&self.spec.runs);
            }
            if !self.spec.selectable {
                self.selection = None;
            }
            if self
                .hovered_link
                .is_some_and(|idx| idx >= self.doc.links.len())
            {
                self.hovered_link = None;
            }
        }
        (layout_changed, drawn_changed)
    }

    pub(crate) fn retypeset(&mut self) {
        self.whole = None;
        self.fitted = None;
    }

    pub(crate) fn plain_text(&self) -> &str {
        &self.doc.plain_text
    }

    pub(crate) fn has_links(&self) -> bool {
        !self.doc.links.is_empty()
    }

    pub(crate) fn has_link_handler(&self) -> bool {
        self.spec.on_link.is_some() && !self.doc.links.is_empty()
    }

    fn whole(&mut self, typesetter: &mut Typesetter) -> &Set {
        let Self {
            spec,
            doc,
            whole,
            whole_spots,
            ..
        } = self;
        whole.get_or_insert_with(|| {
            let set = typesetter.set_rich(
                &doc.shaped_text,
                &spec.font,
                None,
                Breaks::Anywhere,
                Justify::Start,
                &doc.style_spans,
                &doc.inline_boxes,
            );
            *whole_spots = SpotIndex::from_spots(&set.spots);
            set
        })
    }

    pub(crate) fn measure(
        &mut self,
        axis: Axis,
        for_size: Option<f32>,
        typesetter: &mut Typesetter,
    ) -> (f32, f32) {
        match axis {
            Axis::Down => {
                let height = match for_size {
                    Some(width) if self.spec.wrap => {
                        self.fit(width, typesetter);
                        self.shown().map_or(0.0, |set| set.height)
                    }
                    _ => self.whole(typesetter).height,
                };
                (height.ceil(), height.ceil())
            }
            Axis::Across => {
                let natural = self.whole(typesetter).width.ceil();
                let least = if self.spec.wrap {
                    typesetter
                        .narrowest_rich(
                            &self.doc.shaped_text,
                            &self.spec.font,
                            Breaks::Anywhere,
                            &self.doc.style_spans,
                            &self.doc.inline_boxes,
                        )
                        .ceil()
                        .min(natural)
                } else {
                    natural
                };
                (least, natural.max(least))
            }
        }
    }

    pub(crate) fn fit(&mut self, width: f32, typesetter: &mut Typesetter) {
        let natural = self.whole(typesetter).width.ceil();
        let fits_whole = width >= natural
            && (!self.spec.wrap || (!self.spec.centred && !self.doc.shaped_text.contains('\n')));
        if !self.spec.wrap || fits_whole {
            self.fitted = None;
        } else if self
            .fitted
            .as_ref()
            .is_none_or(|(fitted, _)| fitted.to_bits() != width.to_bits())
        {
            let justify = if self.spec.centred {
                Justify::Centre
            } else {
                Justify::Start
            };
            let set = typesetter.set_rich(
                &self.doc.shaped_text,
                &self.spec.font,
                Some(width),
                Breaks::Anywhere,
                justify,
                &self.doc.style_spans,
                &self.doc.inline_boxes,
            );
            self.fitted_spots = SpotIndex::from_spots(&set.spots);
            self.fitted = Some((width, set));
        }
    }

    pub(crate) fn shown(&self) -> Option<&Set> {
        self.fitted
            .as_ref()
            .map(|(_, set)| set)
            .or(self.whole.as_ref())
    }

    pub(crate) fn shown_spots(&self) -> Option<(&Set, &SpotIndex)> {
        if let Some((_, set)) = &self.fitted {
            Some((set, &self.fitted_spots))
        } else {
            self.whole.as_ref().map(|set| (set, &self.whole_spots))
        }
    }

    pub(crate) fn origin(
        &self,
        width: f32,
        height: f32,
        aligned: [Align; 2],
    ) -> Option<(f32, f32)> {
        let set = self.shown()?;
        let room_x = (width - set.width).max(0.0);
        let x = if self.spec.centred && self.fitted.is_none() {
            (room_x / 2.0).floor()
        } else {
            match aligned[0] {
                Align::Start | Align::Fill | Align::Baseline => 0.0,
                Align::End => room_x.floor(),
                Align::Center => (room_x / 2.0).floor(),
                Align::Fraction(share) => (room_x * share.clamp(0.0, 1.0)).floor(),
            }
        };
        let room_y = (height - set.height).max(0.0);
        let y = vertical_origin(aligned[1], room_y);
        Some((x, y))
    }

    pub(crate) fn baseline(
        &mut self,
        width: Option<f32>,
        height: f32,
        aligned: [Align; 2],
        typesetter: &mut Typesetter,
    ) -> Option<f32> {
        let set = match width {
            Some(width) => {
                self.fit(width, typesetter);
                self.shown()?
            }
            None => self.whole(typesetter),
        };
        let baseline = set.baseline?;
        let room_y = (height - set.height).max(0.0);
        Some(vertical_origin(aligned[1], room_y) + baseline)
    }

    pub(crate) fn link_at(&self, (x, y): (f32, f32)) -> Option<usize> {
        let spot = self.shown()?.spots.iter().find(|spot| {
            !spot.text.is_empty()
                && (spot.left..spot.right).contains(&x)
                && (spot.top..spot.bottom).contains(&y)
        })?;
        self.doc.links.iter().position(|link| {
            link.shaped.start <= spot.text.start && spot.text.end <= link.shaped.end
        })
    }

    pub(crate) fn link_href_at(&self, local: (f32, f32)) -> Option<&str> {
        let idx = self.link_at(local)?;
        self.doc.links.get(idx).map(|entry| entry.href.as_str())
    }

    pub(crate) fn update_hover(
        &mut self,
        local: Option<(f32, f32)>,
        place: Place,
        aligned: [Align; 2],
    ) -> (bool, Option<M>) {
        let next_idx = local.and_then(|(x, y)| {
            let (ox, oy) = self.origin(place.width, place.height, aligned)?;
            self.link_at((x - ox, y - oy))
        });
        let visual_changed = self.hovered_link != next_idx;
        self.hovered_link = next_idx;
        let next_href = next_idx
            .and_then(|idx| self.doc.links.get(idx))
            .map(|entry| entry.href.clone());
        let msg = if self.hovered_href == next_href {
            None
        } else {
            self.hovered_href.clone_from(&next_href);
            self.spec.on_hover_link.as_ref().map(|cb| cb(next_href))
        };
        (visual_changed, msg)
    }

    pub(crate) fn byte_at(&self, point: (f32, f32)) -> usize {
        self.shown().map_or(0, |set| {
            spot_byte_at(set, self.doc.shaped_text.len(), point)
        })
    }

    pub(crate) fn point(&mut self, local: (f32, f32), extend: bool) {
        let at = self.byte_at(local);
        let anchor = if extend {
            self.selection.map_or(at, |(anchor, _)| anchor)
        } else {
            at
        };
        self.selection = Some((anchor, at));
    }

    pub(crate) fn set_selection(&mut self, anchor: usize, caret: usize) {
        let len = self.doc.shaped_text.len();
        let anchor = self.doc.shaped_text.floor_char_boundary(anchor.min(len));
        let caret = self.doc.shaped_text.floor_char_boundary(caret.min(len));
        self.selection = Some((anchor, caret));
    }

    pub(crate) fn word_span_at(&self, local: (f32, f32)) -> (usize, usize) {
        let at = self.byte_at(local);
        select_word_range(&self.doc.shaped_text, at).unwrap_or((at, at))
    }

    pub(crate) fn line_span_at(&self, local: (f32, f32)) -> (usize, usize) {
        let at = self.byte_at(local);
        crate::layout::text::line_span(&self.doc.shaped_text, at)
    }

    pub(crate) fn select_word(&mut self) -> (usize, usize) {
        let at = self
            .selection
            .map_or(0, |(_, caret)| caret.min(self.doc.shaped_text.len()));
        if let Some(range) = select_word_range(&self.doc.shaped_text, at) {
            self.selection = Some(range);
            return range;
        }
        (at, at)
    }

    pub(crate) fn select_line(&mut self) -> (usize, usize) {
        let at = self
            .selection
            .map_or(0, |(_, caret)| caret.min(self.doc.shaped_text.len()));
        if self.doc.shaped_text.is_empty() {
            self.selection = None;
            return (0, 0);
        }
        let range = crate::layout::text::line_span(&self.doc.shaped_text, at);
        self.selection = Some(range);
        range
    }

    pub(crate) fn clear_selection(&mut self) -> bool {
        self.selection.take().is_some_and(|(a, b)| a != b)
    }

    pub(crate) fn select_all(&mut self) {
        let len = self.doc.shaped_text.len();
        self.selection = (len > 0).then_some((0, len));
    }

    pub(crate) fn selected_range(&self) -> Option<Range<usize>> {
        let (anchor, caret) = self.selection?;
        let len = self.doc.shaped_text.len();
        let (start, end) = (anchor.min(caret).min(len), anchor.max(caret).min(len));
        (start < end).then_some(start..end)
    }

    pub(crate) fn selected_text(&self) -> Option<String> {
        let range = self.selected_range()?;
        Some(self.doc.extract_plain(&self.spec.runs, range))
    }

    pub(crate) fn caret_point_at(&self, byte: usize) -> Option<(f32, f32, f32)> {
        crate::layout::text::spot_caret_point(self.shown()?, byte)
    }

    pub(crate) fn selection_boxes(&self) -> Vec<[f32; 4]> {
        let (Some(range), Some((set, spot_index))) = (self.selected_range(), self.shown_spots())
        else {
            return Vec::new();
        };
        merged_spot_boxes(&set.spots, spot_index, &[range])
    }

    pub(crate) fn key(&mut self, keystroke: &Keystroke) -> LabelKey {
        if !keystroke.pressed {
            return LabelKey::Passed;
        }
        let mods = &keystroke.modifiers;
        let ctrl = mods.control && !mods.alt && !mods.logo;
        let sym = keystroke.latin_keysym.unwrap_or(keystroke.keysym);
        if ctrl && matches!(sym, crate::Keysym::c | crate::Keysym::C) {
            return self
                .selected_text()
                .map_or(LabelKey::Passed, LabelKey::Copy);
        }
        if ctrl && matches!(sym, crate::Keysym::a | crate::Keysym::A) {
            self.select_all();
            return LabelKey::Changed;
        }
        if keystroke.keysym == crate::Keysym::Escape && self.selected_range().is_some() {
            self.selection = None;
            return LabelKey::Changed;
        }
        if mods.shift && !mods.alt && !mods.logo {
            return self.shift_extend(keystroke.keysym, mods.control);
        }
        LabelKey::Passed
    }

    fn shift_extend(&mut self, keysym: crate::Keysym, by_word: bool) -> LabelKey {
        let text = self.doc.shaped_text.as_str();
        let (anchor, caret) = self.selection.unwrap_or((0, 0));
        let caret = text.floor_char_boundary(caret.min(text.len()));
        let next = match keysym {
            crate::Keysym::Left | crate::Keysym::KP_Left if by_word => {
                prev_word_boundary(text, caret)
            }
            crate::Keysym::Right | crate::Keysym::KP_Right if by_word => {
                next_word_boundary(text, caret)
            }
            crate::Keysym::Left | crate::Keysym::KP_Left => text[..caret]
                .char_indices()
                .next_back()
                .map_or(0, |(idx, _)| idx),
            crate::Keysym::Right | crate::Keysym::KP_Right => text[caret..]
                .chars()
                .next()
                .map_or(text.len(), |ch| caret + ch.len_utf8()),
            crate::Keysym::Home | crate::Keysym::KP_Home => 0,
            crate::Keysym::End | crate::Keysym::KP_End => text.len(),
            _ => return LabelKey::Passed,
        };
        self.selection = Some((anchor, next));
        LabelKey::Changed
    }
}

fn vertical_origin(align: Align, room_y: f32) -> f32 {
    match align {
        Align::Start | Align::Fill | Align::Baseline => 0.0,
        Align::End => room_y.floor(),
        Align::Center => (room_y / 2.0).floor(),
        Align::Fraction(share) => (room_y * share.clamp(0.0, 1.0)).floor(),
    }
}
