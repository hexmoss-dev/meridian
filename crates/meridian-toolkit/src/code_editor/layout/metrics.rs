//! Block-indexed soft-wrap height tracking and unwrapped line width tracking
//! for [`super::LineLayoutCache`].

use std::{collections::HashMap, ops::Range};

use super::{OVERSCAN_LINES, PAD_Y, ShapedLine};
use crate::code_editor::buffer::CodeBuffer;

// Groups wrapped line heights into 128-line blocks so single-line exact-height
// updates flush O(N / 128) block prefix sums instead of all N lines.
pub(super) const HEIGHT_BLOCK: usize = 128;

pub(super) struct WrappedHeights {
    buffer_version: u64,
    wrap_width_bits: u32,
    line_height_bits: u32,
    char_advance_bits: u32,
    tab_width: usize,
    pad_top: f32,
    pad_bottom: f32,
    pub(super) heights: Vec<f32>,
    block_sums: Vec<f64>,
    block_tops: Vec<f64>,
    dirty_block: Option<usize>,
    #[cfg(test)]
    pub(super) full_syncs: u64,
}

impl Default for WrappedHeights {
    fn default() -> Self {
        Self {
            buffer_version: 0,
            wrap_width_bits: 0,
            line_height_bits: 0,
            char_advance_bits: 0,
            tab_width: 0,
            pad_top: PAD_Y,
            pad_bottom: PAD_Y,
            heights: Vec::new(),
            block_sums: Vec::new(),
            block_tops: Vec::new(),
            dirty_block: None,
            #[cfg(test)]
            full_syncs: 0,
        }
    }
}

impl WrappedHeights {
    pub(super) fn set_padding(&mut self, pad_top: f32, pad_bottom: f32) {
        if self.pad_top.to_bits() != pad_top.to_bits() {
            self.pad_top = pad_top;
            if !self.block_tops.is_empty() {
                self.dirty_block = Some(0);
            }
        }
        self.pad_bottom = pad_bottom;
    }

    pub(super) fn sync(
        &mut self,
        buffer: &CodeBuffer,
        wrap_width: f32,
        line_height: f32,
        char_advance: f32,
        shaped_lines: Option<&HashMap<usize, ShapedLine>>,
    ) {
        let key = (
            buffer.version(),
            wrap_width.to_bits(),
            line_height.to_bits(),
            char_advance.to_bits(),
            buffer.tab_width(),
        );
        let same_geometry = self.wrap_width_bits == key.1
            && self.line_height_bits == key.2
            && self.char_advance_bits == key.3
            && self.tab_width == key.4
            && self.heights.len() == buffer.line_count();
        if same_geometry && self.buffer_version == key.0 {
            self.flush_tops();
            return;
        }
        let chars_per_row = (wrap_width / char_advance.max(1.0)).floor().max(1.0) as usize;
        if same_geometry
            && let Some(edited_line) = buffer.single_line_edit_from(self.buffer_version)
            && edited_line < self.heights.len()
        {
            self.buffer_version = key.0;
            let text = buffer.line(edited_line).unwrap_or("");
            let rows = estimate_wrapped_rows(text, chars_per_row, buffer.tab_width());
            let _ = self.set_exact(edited_line, rows as f32 * line_height);
            self.flush_tops();
            return;
        }
        self.buffer_version = key.0;
        self.wrap_width_bits = key.1;
        self.line_height_bits = key.2;
        self.char_advance_bits = key.3;
        self.tab_width = key.4;
        #[cfg(test)]
        {
            self.full_syncs += 1;
        }
        self.rebuild_all(
            buffer,
            chars_per_row,
            line_height,
            key.4,
            shaped_lines.filter(|lines| !lines.is_empty()),
        );
    }

    fn rebuild_all(
        &mut self,
        buffer: &CodeBuffer,
        chars_per_row: usize,
        line_height: f32,
        tab_width: usize,
        shaped_lines: Option<&HashMap<usize, ShapedLine>>,
    ) {
        let count = buffer.line_count();
        let num_blocks = count.div_ceil(HEIGHT_BLOCK);
        self.heights.clear();
        self.heights.reserve(count);
        self.block_sums.clear();
        self.block_sums.reserve(num_blocks);
        self.block_tops.clear();
        self.block_tops.reserve(num_blocks + 1);
        let mut total = f64::from(self.pad_top);
        self.block_tops.push(total);
        let mut block_acc = 0.0_f64;
        let mut in_block = 0_usize;
        for idx in 0..count {
            let exact = shaped_lines.and_then(|lines| {
                let line = lines.get(&idx)?;
                (line.line_version == buffer.line_version(idx).unwrap_or(0)
                    && line.tab_width == tab_width
                    && line.preedit_hash == 0
                    && line.wrap_width_bits == Some(self.wrap_width_bits))
                .then(|| line.editable.height())
            });
            let height = exact.unwrap_or_else(|| {
                let text = buffer.line(idx).unwrap_or("");
                let rows = estimate_wrapped_rows(text, chars_per_row, tab_width);
                rows as f32 * line_height
            });
            self.heights.push(height);
            block_acc += f64::from(height);
            in_block += 1;
            if in_block == HEIGHT_BLOCK {
                self.block_sums.push(block_acc);
                total += block_acc;
                self.block_tops.push(total);
                block_acc = 0.0;
                in_block = 0;
            }
        }
        if in_block > 0 {
            self.block_sums.push(block_acc);
            total += block_acc;
            self.block_tops.push(total);
        }
        self.dirty_block = None;
    }

    pub(super) fn set_exact(&mut self, line_idx: usize, height: f32) -> bool {
        let Some(slot) = self.heights.get_mut(line_idx) else {
            return false;
        };
        if slot.to_bits() == height.to_bits() {
            return false;
        }
        let old = *slot;
        *slot = height;
        let block = line_idx / HEIGHT_BLOCK;
        self.block_sums[block] =
            (self.block_sums[block] + (f64::from(height) - f64::from(old))).max(0.0);
        self.dirty_block = Some(self.dirty_block.map_or(block, |prev| prev.min(block)));
        true
    }

    fn flush_tops(&mut self) {
        let Some(from_block) = self.dirty_block.take() else {
            return;
        };
        let num_blocks = self.block_sums.len();
        if self.block_tops.len() != num_blocks + 1 {
            self.block_tops
                .resize(num_blocks + 1, f64::from(self.pad_top));
        }
        let start = from_block.min(num_blocks);
        if start == 0 {
            self.block_tops[0] = f64::from(self.pad_top);
        }
        let mut acc = self.block_tops[start];
        for block in start..num_blocks {
            acc += self.block_sums[block];
            self.block_tops[block + 1] = acc;
        }
    }

    pub(super) fn line_top_f64(&mut self, line_idx: usize) -> f64 {
        self.flush_tops();
        if line_idx >= self.heights.len() {
            return self
                .block_tops
                .last()
                .copied()
                .unwrap_or(f64::from(self.pad_top));
        }
        let block = line_idx / HEIGHT_BLOCK;
        let mut acc = self.block_tops[block];
        for &height in &self.heights[(block * HEIGHT_BLOCK)..line_idx] {
            acc += f64::from(height);
        }
        acc
    }

    pub(super) fn line_top(&mut self, line_idx: usize) -> f32 {
        self.line_top_f64(line_idx) as f32
    }

    pub(super) fn total_height(&mut self) -> f32 {
        self.flush_tops();
        (self
            .block_tops
            .last()
            .copied()
            .unwrap_or(f64::from(self.pad_top))
            + f64::from(self.pad_bottom)) as f32
    }

    pub(super) fn line_at_y(&mut self, y: f32) -> usize {
        self.flush_tops();
        let count = self.heights.len();
        if count <= 1 || y <= self.pad_top {
            return 0;
        }
        let y64 = f64::from(y);
        let num_blocks = self.block_sums.len();
        let block = self.block_tops[1..=num_blocks].partition_point(|&bottom| bottom <= y64);
        if block >= num_blocks {
            return count - 1;
        }
        let start = block * HEIGHT_BLOCK;
        let end = (start + HEIGHT_BLOCK).min(count);
        let mut acc = self.block_tops[block];
        for (offset, &height) in self.heights[start..end].iter().enumerate() {
            acc += f64::from(height);
            if acc > y64 {
                return start + offset;
            }
        }
        (end - 1).min(count - 1)
    }

    pub(super) fn visible_range(&mut self, scroll_y: f32, viewport_h: f32) -> Range<usize> {
        self.flush_tops();
        let count = self.heights.len();
        if count == 0 {
            return 0..0;
        }
        let num_blocks = self.block_sums.len();
        let first = self.first_bottom_at_least(f64::from(scroll_y), count, num_blocks);
        let last = self.first_top_greater_than(f64::from(scroll_y + viewport_h), count, num_blocks);
        first.saturating_sub(OVERSCAN_LINES)..last.saturating_add(OVERSCAN_LINES).min(count)
    }

    fn first_bottom_at_least(&self, y64: f64, count: usize, num_blocks: usize) -> usize {
        let block = self.block_tops[1..=num_blocks].partition_point(|&bottom| bottom < y64);
        if block >= num_blocks {
            return count;
        }
        let start = block * HEIGHT_BLOCK;
        let end = (start + HEIGHT_BLOCK).min(count);
        let mut acc = self.block_tops[block];
        for (offset, &height) in self.heights[start..end].iter().enumerate() {
            acc += f64::from(height);
            if acc >= y64 {
                return start + offset;
            }
        }
        end
    }

    fn first_top_greater_than(&self, limit64: f64, count: usize, num_blocks: usize) -> usize {
        let block = self.block_tops[1..=num_blocks].partition_point(|&bottom| bottom <= limit64);
        if block >= num_blocks {
            return count;
        }
        let start = block * HEIGHT_BLOCK;
        let end = (start + HEIGHT_BLOCK).min(count);
        let mut acc = self.block_tops[block];
        for (offset, &height) in self.heights[start..end].iter().enumerate() {
            if acc > limit64 {
                return start + offset;
            }
            acc += f64::from(height);
        }
        end
    }
}

#[derive(Default)]
pub(super) struct UnwrappedWidths {
    buffer_version: u64,
    char_advance_bits: u32,
    tab_width: usize,
    widths: Vec<f32>,
    pub(super) max_width: f32,
}

impl UnwrappedWidths {
    pub(super) fn sync(
        &mut self,
        buffer: &CodeBuffer,
        char_advance: f32,
        shaped_lines: &HashMap<usize, ShapedLine>,
    ) {
        let tab_width = buffer.tab_width();
        let key = (buffer.version(), char_advance.to_bits(), tab_width);
        let same_geometry = self.char_advance_bits == key.1
            && self.tab_width == key.2
            && self.widths.len() == buffer.line_count();
        if same_geometry && self.buffer_version == key.0 {
            return;
        }
        if same_geometry
            && let Some(edited_line) = buffer.single_line_edit_from(self.buffer_version)
            && edited_line < self.widths.len()
        {
            self.buffer_version = key.0;
            let text = buffer.line(edited_line).unwrap_or("");
            let est = estimate_display_cols(text, tab_width) as f32 * char_advance;
            let _ = self.set_exact(edited_line, est);
            return;
        }
        self.buffer_version = key.0;
        self.char_advance_bits = key.1;
        self.tab_width = key.2;
        let count = buffer.line_count();
        self.widths.clear();
        self.widths.reserve(count);
        let shaped_lines = (!shaped_lines.is_empty()).then_some(shaped_lines);
        let mut max_w = 0.0_f32;
        for idx in 0..count {
            let exact = shaped_lines.and_then(|lines| {
                let line = lines.get(&idx)?;
                (line.line_version == buffer.line_version(idx).unwrap_or(0)
                    && line.tab_width == tab_width
                    && line.preedit_hash == 0
                    && line.wrap_width_bits.is_none())
                .then(|| line.editable.width())
            });
            let width = exact.unwrap_or_else(|| {
                let text = buffer.line(idx).unwrap_or("");
                estimate_display_cols(text, tab_width) as f32 * char_advance
            });
            max_w = max_w.max(width);
            self.widths.push(width);
        }
        self.max_width = max_w;
    }

    pub(super) fn set_exact(&mut self, line_idx: usize, width: f32) -> bool {
        let Some(slot) = self.widths.get_mut(line_idx) else {
            return false;
        };
        if slot.to_bits() == width.to_bits() {
            return false;
        }
        let prev_max = self.max_width;
        let was_max = *slot >= self.max_width;
        *slot = width;
        if width >= self.max_width {
            self.max_width = width;
        } else if was_max {
            self.max_width = self.widths.iter().copied().fold(0.0, f32::max);
        }
        self.max_width.to_bits() != prev_max.to_bits()
    }

    pub(super) fn clear(&mut self) {
        self.buffer_version = 0;
        self.char_advance_bits = 0;
        self.tab_width = 0;
        self.widths.clear();
        self.max_width = 0.0;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct VbarScope {
    pub(super) buffer_version: u64,
    pub(super) tab_width: usize,
    pub(super) width_bits: u32,
    pub(super) height_bits: u32,
    pub(super) top_inset_bits: u32,
    pub(super) bottom_inset_bits: u32,
    pub(super) gutter_width_bits: u32,
    pub(super) word_wrap: bool,
}

impl VbarScope {
    pub(super) const UNSET: Self = Self {
        buffer_version: u64::MAX,
        tab_width: 0,
        width_bits: 0,
        height_bits: 0,
        top_inset_bits: 0,
        bottom_inset_bits: 0,
        gutter_width_bits: 0,
        word_wrap: false,
    };
}

pub(super) fn estimate_wrapped_rows(text: &str, chars_per_row: usize, tab_width: usize) -> usize {
    let limit = chars_per_row.max(1);
    let tab_width = tab_width.max(1);
    let mut rows = 1_usize;
    let mut col = 0_usize;
    let mut chars = text.chars().peekable();
    while let Some(&ch) = chars.peek() {
        if ch.is_whitespace() {
            chars.next();
            let advance = if ch == '\t' {
                tab_width - (col % tab_width)
            } else {
                1
            };
            if col + advance > limit && col > 0 {
                rows += 1;
                col = 0;
            } else {
                col += advance;
            }
            continue;
        }
        let mut word_len = 0_usize;
        while let Some(&next) = chars.peek() {
            if next.is_whitespace() {
                break;
            }
            chars.next();
            word_len += 1;
        }
        if col > 0 && col + word_len > limit {
            rows += 1;
            col = 0;
        }
        if word_len > limit {
            rows += (word_len - 1) / limit;
            col = (word_len - 1) % limit + 1;
        } else {
            col += word_len;
        }
    }
    rows
}

pub(super) fn estimate_display_cols(text: &str, tab_width: usize) -> usize {
    let bytes = text.as_bytes();
    if bytes.iter().all(|&byte| byte < 0x80 && byte != b'\t') {
        return bytes.len();
    }
    let tab_width = tab_width.max(1);
    let mut cols = 0_usize;
    for ch in text.chars() {
        if ch == '\t' {
            cols += tab_width - (cols % tab_width);
        } else {
            cols += 1;
        }
    }
    cols
}
