use std::ops::Range;

use parley::{FontData, Layout, Line, PositionedLayoutItem};

use crate::elide::ELLIPSIS;

/// Glyphs of one face at one size, at a point in its variation space.
#[derive(Debug, Clone)]
pub struct Run {
    pub font: FontData,
    /// The face's variation coordinates, normalized, as 2.14 fixed.
    pub coords: Vec<i16>,
    /// In logical pixels.
    pub size: f32,
    /// Synthetic oblique slant in degrees, positive leaning right.
    pub skew: f32,
    /// Synthetic bold outline thickening.
    pub embolden: bool,
    /// Line bounds in logical pixels from the top of the text.
    pub top: f32,
    pub bottom: f32,
    pub glyphs: Vec<Glyph>,
}

/// A glyph and where its pen is, its baseline down from the top of the
/// text, in logical pixels, with the byte range of its cluster in the text.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glyph {
    pub id: u32,
    pub x: f32,
    pub y: f32,
    pub start: usize,
    pub end: usize,
}

impl Glyph {
    #[must_use]
    pub const fn text(&self) -> Range<usize> {
        self.start..self.end
    }
}

/// An atomic inline object embedded at a `U+FFFC` character in text, aligned
/// on the line's text baseline.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InlineBoxSpec {
    pub id: u64,
    /// UTF-8 byte offset of the `U+FFFC` placeholder in the text string.
    pub index: usize,
    pub width: f32,
    /// Height above the text baseline in logical pixels.
    pub ascent: f32,
    /// Depth below the text baseline in logical pixels.
    pub descent: f32,
}

/// Laid-out position of an [`InlineBoxSpec`] in logical pixels from the
/// top-left of its [`Set`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlacedInlineBox {
    pub id: u64,
    /// UTF-8 byte offset of the `U+FFFC` placeholder in the text string.
    pub index: usize,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// Baseline offset down from [`Self::y`] (`y + baseline` is the line baseline).
    pub baseline: f32,
    /// Line vertical bounds from the top of the [`Set`].
    pub line_top: f32,
    pub line_bottom: f32,
}

/// Text set: how much room it takes, in logical pixels, its first line's
/// baseline down from the top, its glyphs, cluster spots, and any laid-out
/// inline boxes.
#[derive(Debug, Clone, Default)]
pub struct Set {
    pub width: f32,
    pub height: f32,
    pub baseline: Option<f32>,
    pub runs: Vec<Run>,
    pub spots: Vec<Spot>,
    pub inline_boxes: Vec<PlacedInlineBox>,
}

/// Where a cluster of glyphs is drawn, in logical pixels from the top left
/// of the text, and the bytes of the text set it stands for: none, at the
/// cut, for an ellipsis put in. Its underline and strikethrough are where
/// its font has them.
#[derive(Debug, Clone, PartialEq)]
pub struct Spot {
    pub text: Range<usize>,
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
    pub underline: f32,
    pub underline_size: f32,
    pub strikethrough: f32,
    pub strikethrough_size: f32,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Kept {
    Whole,
    Start(usize),
    Ends(usize, usize),
}

impl Kept {
    pub(crate) fn of(self, range: Range<usize>, at: usize) -> Range<usize> {
        let line = match self {
            Self::Whole => range,
            Self::Start(kept) if range.start >= kept => kept..kept,
            Self::Start(kept) => range.start..range.end.min(kept),
            Self::Ends(start, _) if range.start < start => range.start..range.end.min(start),
            Self::Ends(start, _) if range.start < start + ELLIPSIS.len() => start..start,
            Self::Ends(start, end) => {
                let after = start + ELLIPSIS.len();
                (end + (range.start - after))..(end + range.end.saturating_sub(after))
            }
        };
        at + line.start..at + line.end
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct LineBand {
    width: f32,
    offset: f32,
    hanging: f32,
    is_rtl: bool,
    runs: (usize, usize),
    spots: (usize, usize),
    boxes: (usize, usize),
}

impl Set {
    pub(crate) fn add(&mut self, laid: &Layout<()>, kept: Kept, at: usize) {
        self.add_with_boxes_into(laid, kept, at, &[], None);
    }

    pub(crate) fn add_into(
        &mut self,
        laid: &Layout<()>,
        kept: Kept,
        at: usize,
        bands: Option<&mut Vec<LineBand>>,
    ) {
        self.add_with_boxes_into(laid, kept, at, &[], bands);
    }

    pub(crate) fn add_with_boxes(
        &mut self,
        laid: &Layout<()>,
        kept: Kept,
        at: usize,
        inline_boxes: &[InlineBoxSpec],
    ) {
        self.add_with_boxes_into(laid, kept, at, inline_boxes, None);
    }

    fn add_with_boxes_into(
        &mut self,
        laid: &Layout<()>,
        kept: Kept,
        at: usize,
        inline_boxes: &[InlineBoxSpec],
        bands: Option<&mut Vec<LineBand>>,
    ) {
        self.width = self.width.max(laid.width());
        self.runs(laid.lines(), kept, at, inline_boxes, laid.is_rtl(), bands);
        self.height += laid.height();
    }

    pub(crate) fn add_lines_into<'a>(
        &mut self,
        lines: impl Iterator<Item = Line<'a, ()>> + Clone,
        is_rtl: bool,
        at: usize,
        bands: Option<&mut Vec<LineBand>>,
    ) {
        for line in lines.clone() {
            let metrics = line.metrics();
            self.width = self.width.max(metrics.advance - metrics.hanging_advance);
        }
        self.runs(lines.clone(), Kept::Whole, at, &[], is_rtl, bands);
        self.height += lines
            .last()
            .map_or(0.0, |line| line.metrics().block_max_coord);
    }

    pub(crate) fn center_bands(&mut self, bands: &[LineBand]) {
        for band in bands {
            let base = if band.is_rtl { -band.hanging } else { 0.0 };
            let target = base + ((self.width - band.width) * 0.5).max(0.0);
            let dx = target - band.offset;
            if dx == 0.0 {
                continue;
            }
            for run in &mut self.runs[band.runs.0..band.runs.1] {
                for glyph in &mut run.glyphs {
                    glyph.x += dx;
                }
            }
            for spot in &mut self.spots[band.spots.0..band.spots.1] {
                spot.left += dx;
                spot.right += dx;
            }
            for boxed in &mut self.inline_boxes[band.boxes.0..band.boxes.1] {
                boxed.x += dx;
            }
        }
    }

    fn runs<'a>(
        &mut self,
        lines: impl Iterator<Item = Line<'a, ()>>,
        kept: Kept,
        at: usize,
        inline_boxes: &[InlineBoxSpec],
        is_rtl: bool,
        mut bands: Option<&mut Vec<LineBand>>,
    ) {
        let top = self.height;
        for line in lines {
            let run_start = self.runs.len();
            let spot_start = self.spots.len();
            let box_start = self.inline_boxes.len();
            let metrics = line.metrics();
            if self.baseline.is_none() {
                self.baseline = Some(top + metrics.baseline);
            }
            let line_top = top + metrics.block_min_coord;
            let line_bottom = top + metrics.block_max_coord;
            let mut current_run: Option<usize> = None;
            let mut glyph_ranges: Vec<Range<usize>> = Vec::new();
            let mut range_cursor = 0_usize;
            for item in line.items() {
                match item {
                    PositionedLayoutItem::InlineBox(boxed) => {
                        self.push_inline_box(
                            &boxed,
                            inline_boxes,
                            top,
                            (line_top, line_bottom),
                            at,
                        );
                    }
                    PositionedLayoutItem::GlyphRun(glyphs) => {
                        let run = glyphs.run();
                        if current_run != Some(run.index()) {
                            current_run = Some(run.index());
                            glyph_ranges.clear();
                            range_cursor = 0;
                            self.push_cluster_spots(
                                &glyphs,
                                top,
                                (line_top, line_bottom),
                                kept,
                                at,
                                &mut glyph_ranges,
                            );
                        }
                        self.push_glyph_run(
                            &glyphs,
                            top,
                            (line_top, line_bottom),
                            at,
                            &glyph_ranges,
                            &mut range_cursor,
                        );
                    }
                }
            }
            if let Some(bands) = bands.as_deref_mut() {
                bands.push(LineBand {
                    width: metrics.advance - metrics.hanging_advance,
                    offset: metrics.offset,
                    hanging: metrics.hanging_advance,
                    is_rtl,
                    runs: (run_start, self.runs.len()),
                    spots: (spot_start, self.spots.len()),
                    boxes: (box_start, self.inline_boxes.len()),
                });
            }
        }
    }

    fn push_inline_box(
        &mut self,
        boxed: &parley::PositionedInlineBox,
        specs: &[InlineBoxSpec],
        top: f32,
        (line_top, line_bottom): (f32, f32),
        at: usize,
    ) {
        let Some(spec) = specs.iter().find(|spec| spec.id == boxed.id) else {
            return;
        };
        let baseline = boxed.baseline.unwrap_or(boxed.height);
        let box_y = top + boxed.y;
        let baseline_y = box_y + baseline;
        let byte_start = at + spec.index;
        self.inline_boxes.push(PlacedInlineBox {
            id: boxed.id,
            index: byte_start,
            x: boxed.x,
            y: box_y,
            width: boxed.width,
            height: boxed.height,
            baseline,
            line_top,
            line_bottom,
        });
        self.spots.push(Spot {
            text: byte_start..(byte_start + '\u{FFFC}'.len_utf8()),
            left: boxed.x,
            right: boxed.x + boxed.width,
            top: line_top,
            bottom: line_bottom,
            underline: baseline_y + 2.0,
            underline_size: 1.0,
            strikethrough: baseline_y - baseline * 0.35,
            strikethrough_size: 1.0,
        });
    }

    fn push_cluster_spots(
        &mut self,
        glyphs: &parley::GlyphRun<'_, ()>,
        top: f32,
        (line_top, line_bottom): (f32, f32),
        kept: Kept,
        at: usize,
        glyph_ranges: &mut Vec<Range<usize>>,
    ) {
        let run = glyphs.run();
        let font_metrics = run.font_metrics();
        let baseline_y = top + glyphs.baseline();
        let strike_size = if font_metrics.strikethrough_size > 0.0 {
            font_metrics.strikethrough_size
        } else {
            (run.font_size() / 18.0).max(1.0)
        };
        let strike_offset = if font_metrics.strikethrough_offset == 0.0 {
            font_metrics.ascent * 0.5
        } else {
            font_metrics.strikethrough_offset
        };
        let mut x = glyphs.offset();
        for cluster in run.visual_clusters() {
            let right = x + cluster.advance();
            let range = kept.of(cluster.text_range(), at);
            self.spots.push(Spot {
                text: range.clone(),
                left: x,
                right,
                top: line_top,
                bottom: line_bottom,
                underline: baseline_y - font_metrics.underline_offset,
                underline_size: font_metrics.underline_size,
                strikethrough: baseline_y - strike_offset,
                strikethrough_size: strike_size,
            });
            for _ in cluster.glyphs() {
                glyph_ranges.push(range.clone());
            }
            x = right;
        }
    }

    fn push_glyph_run(
        &mut self,
        glyphs: &parley::GlyphRun<'_, ()>,
        top: f32,
        (line_top, line_bottom): (f32, f32),
        at: usize,
        glyph_ranges: &[Range<usize>],
        range_cursor: &mut usize,
    ) {
        let run = glyphs.run();
        let positioned = glyphs
            .positioned_glyphs()
            .map(|glyph| {
                let range = glyph_ranges.get(*range_cursor).cloned().unwrap_or(at..at);
                *range_cursor += 1;
                Glyph {
                    id: glyph.id,
                    x: glyph.x,
                    y: top + glyph.y,
                    start: range.start,
                    end: range.end,
                }
            })
            .collect();
        let synthesis = run.synthesis();
        self.runs.push(Run {
            font: run.font().clone(),
            coords: run
                .normalized_coords()
                .iter()
                .map(|coord| coord.to_bits())
                .collect(),
            size: run.font_size(),
            skew: synthesis.skew().unwrap_or(0.0),
            embolden: synthesis.embolden(),
            top: line_top,
            bottom: line_bottom,
            glyphs: positioned,
        });
    }
}
