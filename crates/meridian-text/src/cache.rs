use std::collections::{HashMap, VecDeque};

use parley::{FontFamilyName, FontStyle, Layout, setting::Tag};

use crate::{Breaks, Font, Set, font::Role};

// Holds the full emoji catalog and typical UI labels/headers on a surface without unbounded growth.
pub(crate) const MAX_CACHED_SETS: usize = 2048;

// Keeps long paragraphs or pasted text out of the shaping cache.
pub(crate) const MAX_CACHED_TEXT_BYTES: usize = 256;

// Holds shaped parley layouts for wrapped and ellipsized paragraphs so interactive
// resizes re-break lines without repeating font resolution and HarfRust shaping.
pub(crate) const MAX_CACHED_LAYOUTS: usize = 512;
pub(crate) const MAX_CACHED_LAYOUT_BYTES: usize = 512;

// Holds distinct font sizes and faces queried for single-line height without unbounded growth.
const MAX_CACHED_LINE_HEIGHTS: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StyleKey {
    Normal,
    Italic,
    Oblique(Option<u32>),
}

impl StyleKey {
    fn from_style(style: FontStyle) -> Self {
        match style {
            FontStyle::Normal => Self::Normal,
            FontStyle::Italic => Self::Italic,
            FontStyle::Oblique(angle) => Self::Oblique(angle.map(f32::to_bits)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FontKey {
    role: Role,
    size: u32,
    weight: u32,
    style: StyleKey,
    width: u32,
    tabular: bool,
    overrides: u8,
    stack: Box<[FontFamilyName<'static>]>,
    variations: Box<[(Tag, u32)]>,
    features: Box<[(Tag, u16)]>,
}

impl FontKey {
    pub(crate) fn from_font(font: &Font) -> Self {
        Self {
            role: font.role,
            size: font.size.to_bits(),
            weight: font.weight.value().to_bits(),
            style: StyleKey::from_style(font.style),
            width: font.width.ratio().to_bits(),
            tabular: font.tabular,
            overrides: font.overrides,
            stack: font.stack.as_ref().into(),
            variations: font
                .variations
                .iter()
                .map(|variation| (variation.tag, variation.value.to_bits()))
                .collect(),
            features: font
                .features
                .iter()
                .map(|feature| (feature.tag, feature.value))
                .collect(),
        }
    }

    pub(crate) fn matches(&self, font: &Font) -> bool {
        self.role == font.role
            && self.size == font.size.to_bits()
            && self.weight == font.weight.value().to_bits()
            && self.style == StyleKey::from_style(font.style)
            && self.width == font.width.ratio().to_bits()
            && self.tabular == font.tabular
            && self.overrides == font.overrides
            && self.stack.as_ref() == font.stack.as_ref()
            && self.variations.len() == font.variations.len()
            && self
                .variations
                .iter()
                .zip(&font.variations)
                .all(|(&(tag, bits), variation)| {
                    tag == variation.tag && bits == variation.value.to_bits()
                })
            && self.features.len() == font.features.len()
            && self
                .features
                .iter()
                .zip(&font.features)
                .all(|(&(tag, value), feature)| tag == feature.tag && value == feature.value)
    }
}

type LayoutBucket = Vec<(FontKey, Breaks, Layout<()>)>;

#[derive(Default)]
pub(crate) struct SetCache {
    entries: HashMap<Box<str>, Vec<(FontKey, Set)>>,
    order: VecDeque<(Box<str>, FontKey)>,
    layouts: HashMap<Box<str>, LayoutBucket>,
    layout_order: VecDeque<(Box<str>, FontKey, Breaks)>,
    line_heights: VecDeque<(FontKey, f32)>,
}

impl SetCache {
    pub(crate) fn line_height(&self, font: &Font) -> Option<f32> {
        self.line_heights
            .iter()
            .find_map(|(key, height)| key.matches(font).then_some(*height))
    }

    pub(crate) fn insert_line_height(&mut self, font: &Font, height: f32) {
        if let Some((_, existing)) = self
            .line_heights
            .iter_mut()
            .find(|(key, _)| key.matches(font))
        {
            *existing = height;
            return;
        }
        while self.line_heights.len() >= MAX_CACHED_LINE_HEIGHTS {
            self.line_heights.pop_front();
        }
        self.line_heights
            .push_back((FontKey::from_font(font), height));
    }

    pub(crate) fn get(&self, text: &str, font: &Font) -> Option<&Set> {
        if text.len() > MAX_CACHED_TEXT_BYTES {
            return None;
        }
        self.entries
            .get(text)?
            .iter()
            .find_map(|(key, set)| key.matches(font).then_some(set))
    }

    pub(crate) fn insert(&mut self, text: &str, font: &Font, set: Set) {
        self.insert_with_limit(text, font, set, MAX_CACHED_SETS);
    }

    fn insert_with_limit(&mut self, text: &str, font: &Font, set: Set, limit: usize) {
        if text.len() > MAX_CACHED_TEXT_BYTES || limit == 0 {
            return;
        }
        if let Some(bucket) = self.entries.get_mut(text)
            && let Some((_, existing)) = bucket.iter_mut().find(|(key, _)| key.matches(font))
        {
            *existing = set;
            return;
        }
        while self.order.len() >= limit {
            self.evict_oldest();
        }
        let key = FontKey::from_font(font);
        let text_key: Box<str> = text.into();
        if let Some(bucket) = self.entries.get_mut(text) {
            bucket.push((key.clone(), set));
        } else {
            self.entries
                .insert(text_key.clone(), vec![(key.clone(), set)]);
        }
        self.order.push_back((text_key, key));
    }

    fn evict_oldest(&mut self) {
        let Some((text, key)) = self.order.pop_front() else {
            return;
        };
        let empty = self.entries.get_mut(text.as_ref()).is_some_and(|bucket| {
            if let Some(at) = bucket.iter().position(|(stored, _)| *stored == key) {
                bucket.swap_remove(at);
            }
            bucket.is_empty()
        });
        if empty {
            self.entries.remove(text.as_ref());
        }
    }

    pub(crate) fn layout(&self, text: &str, font: &Font, breaks: Breaks) -> Option<Layout<()>> {
        if text.len() > MAX_CACHED_LAYOUT_BYTES {
            return None;
        }
        self.layouts
            .get(text)?
            .iter()
            .find_map(|(key, stored_breaks, layout)| {
                (*stored_breaks == breaks && key.matches(font)).then(|| layout.clone())
            })
    }

    pub(crate) fn insert_layout(
        &mut self,
        text: &str,
        font: &Font,
        breaks: Breaks,
        layout: Layout<()>,
    ) {
        self.insert_layout_with_limit(text, font, breaks, layout, MAX_CACHED_LAYOUTS);
    }

    fn insert_layout_with_limit(
        &mut self,
        text: &str,
        font: &Font,
        breaks: Breaks,
        layout: Layout<()>,
        limit: usize,
    ) {
        if text.len() > MAX_CACHED_LAYOUT_BYTES || limit == 0 {
            return;
        }
        if let Some(bucket) = self.layouts.get_mut(text)
            && let Some((_, _, existing)) = bucket
                .iter_mut()
                .find(|(key, stored_breaks, _)| *stored_breaks == breaks && key.matches(font))
        {
            *existing = layout;
            return;
        }
        while self.layout_order.len() >= limit {
            self.evict_oldest_layout();
        }
        let key = FontKey::from_font(font);
        let text_key: Box<str> = text.into();
        if let Some(bucket) = self.layouts.get_mut(text) {
            bucket.push((key.clone(), breaks, layout));
        } else {
            self.layouts
                .insert(text_key.clone(), vec![(key.clone(), breaks, layout)]);
        }
        self.layout_order.push_back((text_key, key, breaks));
    }

    fn evict_oldest_layout(&mut self) {
        let Some((text, key, breaks)) = self.layout_order.pop_front() else {
            return;
        };
        let empty = self.layouts.get_mut(text.as_ref()).is_some_and(|bucket| {
            if let Some(at) = bucket
                .iter()
                .position(|(stored, stored_breaks, _)| *stored_breaks == breaks && *stored == key)
            {
                bucket.swap_remove(at);
            }
            bucket.is_empty()
        });
        if empty {
            self.layouts.remove(text.as_ref());
        }
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.layouts.clear();
        self.layout_order.clear();
        self.line_heights.clear();
    }
}

#[cfg(test)]
mod tests;
