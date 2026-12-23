use meridian_canvas::{Color, Glyph, NodeData, Point, Rect, Rectangle};
use meridian_style::alpha;
use meridian_text::{Set, Spot};

use super::super::{Drawing, look::underlines};
use crate::view;

type ColorBucket<'a> = (Color, Vec<&'a Spot>);

impl Drawing<'_> {
    pub(crate) fn styled_glyphs(
        &mut self,
        set: &Set,
        origin: Point,
        base_color: Color,
        links: &[std::ops::Range<usize>],
        spans: &[view::TextSpan],
        dim: f32,
    ) -> Vec<NodeData> {
        let Some((band_start, band_end)) = visible_byte_range(&set.spots) else {
            return self.glyphs(set, origin, base_color);
        };
        let mut visible_links: Vec<&std::ops::Range<usize>> = links
            .iter()
            .filter(|link| link.start < band_end && link.end > band_start)
            .collect();
        let mut visible_spans: Vec<(usize, &view::TextSpan)> = spans
            .iter()
            .enumerate()
            .filter(|(_, span)| {
                (span.color.is_some() || span.underline)
                    && span.range.start < band_end
                    && span.range.end > band_start
            })
            .collect();
        if visible_links.is_empty() && visible_spans.is_empty() {
            return self.glyphs(set, origin, base_color);
        }
        visible_links.sort_unstable_by_key(|link| link.start);
        visible_spans.sort_unstable_by_key(|&(order, span)| (span.range.start, order));
        let link_color = alpha(self.link, dim);
        let underline_buckets = classify_underlines(
            &set.spots,
            &visible_links,
            &visible_spans,
            base_color,
            self.foreground,
            link_color,
            dim,
        );
        let (plain, colored_buckets) = partition_runs(
            set,
            &visible_links,
            &visible_spans,
            base_color,
            self.foreground,
            link_color,
            dim,
        );
        if colored_buckets.is_empty() && underline_buckets.is_empty() {
            return self.glyphs(set, origin, base_color);
        }
        let mut nodes = self.glyphs(&plain, origin, base_color);
        for (bucket_color, colored) in &colored_buckets {
            nodes.extend(self.glyphs(colored, origin, *bucket_color));
        }
        for (line_color, spots) in &underline_buckets {
            nodes.extend(
                underlines(spots)
                    .into_iter()
                    .map(|(left, right, top, size)| {
                        NodeData::Rectangle(Rectangle {
                            rect: Rect {
                                x: origin.x + left,
                                y: origin.y + top,
                                width: right - left,
                                height: size,
                            },
                            radii: [0.0; 4],
                            color: *line_color,
                            bottom: None,
                            border: None,
                        })
                    }),
            );
        }
        nodes
    }
}

fn visible_byte_range(spots: &[Spot]) -> Option<(usize, usize)> {
    spots
        .iter()
        .filter(|spot| !spot.text.is_empty())
        .fold(None, |bounds, spot| {
            Some(match bounds {
                Some((lo, hi)) => (lo.min(spot.text.start), hi.max(spot.text.end)),
                None => (spot.text.start, spot.text.end),
            })
        })
}

pub(crate) fn push_bucket<'a>(buckets: &mut Vec<ColorBucket<'a>>, color: Color, spot: &'a Spot) {
    let key = color.map(f32::to_bits);
    if let Some((_, list)) = buckets
        .iter_mut()
        .find(|(existing, _)| existing.map(f32::to_bits) == key)
    {
        list.push(spot);
    } else {
        buckets.push((color, vec![spot]));
    }
}

pub(crate) struct PaintedRun {
    pub(crate) font: meridian_text::FontData,
    pub(crate) coords: Vec<i16>,
    pub(crate) size: f32,
    pub(crate) skew: f32,
    pub(crate) embolden: bool,
    pub(crate) color: Option<Color>,
    pub(crate) glyphs: Vec<Glyph>,
}

pub(crate) struct PaintedUnderline {
    pub(crate) left: f32,
    pub(crate) right: f32,
    pub(crate) top: f32,
    pub(crate) size: f32,
    pub(crate) color: Option<Color>,
}

pub(crate) fn prepare_painted_spans(
    set: &Set,
    spans: &[view::TextSpan],
) -> (Vec<PaintedRun>, Vec<PaintedUnderline>) {
    let plain_runs = || {
        set.runs
            .iter()
            .filter(|run| !run.glyphs.is_empty())
            .map(|run| PaintedRun {
                font: run.font.clone(),
                coords: run.coords.clone(),
                size: run.size,
                skew: run.skew,
                embolden: run.embolden,
                color: None,
                glyphs: canvas_glyphs(&run.glyphs),
            })
            .collect()
    };
    if spans.is_empty() {
        return (plain_runs(), Vec::new());
    }
    let Some((band_start, band_end)) = visible_byte_range(&set.spots) else {
        return (plain_runs(), Vec::new());
    };
    let mut visible_spans: Vec<(usize, &view::TextSpan)> = spans
        .iter()
        .enumerate()
        .filter(|(_, span)| {
            (span.color.is_some() || span.underline)
                && span.range.start < band_end
                && span.range.end > band_start
        })
        .collect();
    if visible_spans.is_empty() {
        return (plain_runs(), Vec::new());
    }
    visible_spans.sort_unstable_by_key(|&(order, span)| (span.range.start, order));
    let painted_underlines = prepare_painted_underlines(&set.spots, &visible_spans);
    let painted_runs = prepare_painted_runs(set, &visible_spans);
    (painted_runs, painted_underlines)
}

fn canvas_glyphs(glyphs: &[meridian_text::Glyph]) -> Vec<Glyph> {
    glyphs
        .iter()
        .map(|glyph| Glyph {
            id: glyph.id,
            offset: Point {
                x: glyph.x,
                y: glyph.y,
            },
        })
        .collect()
}

fn opt_color_key(color: Option<Color>) -> Option<[u32; 4]> {
    color.map(|c| c.map(f32::to_bits))
}

fn prepare_painted_underlines(
    spots: &[Spot],
    spans: &[(usize, &view::TextSpan)],
) -> Vec<PaintedUnderline> {
    if !spans.iter().any(|(_, span)| span.underline) {
        return Vec::new();
    }
    let ranges: Vec<std::ops::Range<usize>> = spots.iter().map(|spot| spot.text.clone()).collect();
    let resolved = resolve_ranges(&ranges, &[], spans, [0.0; 4], [0.0; 4], 1.0);
    let mut buckets: Vec<(Option<Color>, Vec<&Spot>)> = Vec::new();
    for (spot, entry) in spots.iter().zip(resolved) {
        let Some((color, true)) = entry else {
            continue;
        };
        let key = opt_color_key(color);
        if let Some((_, list)) = buckets
            .iter_mut()
            .find(|(existing, _)| opt_color_key(*existing) == key)
        {
            list.push(spot);
        } else {
            buckets.push((color, vec![spot]));
        }
    }
    let mut out = Vec::new();
    for (color, bucket_spots) in &buckets {
        for (left, right, top, size) in underlines(bucket_spots) {
            out.push(PaintedUnderline {
                left,
                right,
                top,
                size,
                color: *color,
            });
        }
    }
    out
}

fn prepare_painted_runs(set: &Set, spans: &[(usize, &view::TextSpan)]) -> Vec<PaintedRun> {
    let ranges: Vec<std::ops::Range<usize>> = set
        .runs
        .iter()
        .flat_map(|run| run.glyphs.iter().map(meridian_text::Glyph::text))
        .collect();
    let resolved = resolve_ranges(&ranges, &[], spans, [0.0; 4], [0.0; 4], 1.0);
    let mut out = Vec::new();
    let mut cursor = 0_usize;
    for run in &set.runs {
        if run.glyphs.is_empty() {
            continue;
        }
        let mut buckets: Vec<(Option<Color>, Vec<Glyph>)> = Vec::new();
        for glyph in &run.glyphs {
            let color = resolved[cursor].and_then(|(c, _)| c);
            cursor += 1;
            let canvas_glyph = Glyph {
                id: glyph.id,
                offset: Point {
                    x: glyph.x,
                    y: glyph.y,
                },
            };
            let key = opt_color_key(color);
            if let Some((_, list)) = buckets
                .iter_mut()
                .find(|(existing, _)| opt_color_key(*existing) == key)
            {
                list.push(canvas_glyph);
            } else {
                buckets.push((color, vec![canvas_glyph]));
            }
        }
        for (color, glyphs) in buckets {
            out.push(PaintedRun {
                font: run.font.clone(),
                coords: run.coords.clone(),
                size: run.size,
                skew: run.skew,
                embolden: run.embolden,
                color,
                glyphs,
            });
        }
    }
    out
}

fn resolve_ranges(
    ranges: &[std::ops::Range<usize>],
    links: &[&std::ops::Range<usize>],
    spans: &[(usize, &view::TextSpan)],
    foreground: Color,
    link_color: Color,
    dim: f32,
) -> Vec<Option<(Option<Color>, bool)>> {
    let mut order: Vec<usize> = (0..ranges.len())
        .filter(|&i| !ranges[i].is_empty())
        .collect();
    order.sort_unstable_by_key(|&i| ranges[i].start);

    let mut resolved: Vec<Option<(Option<Color>, bool)>> = vec![None; ranges.len()];
    let mut link_cursor = 0_usize;
    let mut span_cursor = 0_usize;
    let mut active_links: Vec<&std::ops::Range<usize>> = Vec::new();
    let mut active_spans: Vec<(usize, &view::TextSpan)> = Vec::new();

    for idx in order {
        let range = &ranges[idx];
        while link_cursor < links.len() && links[link_cursor].start <= range.start {
            if links[link_cursor].end > range.start {
                active_links.push(links[link_cursor]);
            }
            link_cursor += 1;
        }
        active_links.retain(|link| link.end > range.start);
        let is_link = active_links.iter().any(|link| link.end >= range.end);

        while span_cursor < spans.len() && spans[span_cursor].1.range.start <= range.start {
            if spans[span_cursor].1.range.end > range.start {
                active_spans.push(spans[span_cursor]);
            }
            span_cursor += 1;
        }
        active_spans.retain(|(_, span)| span.range.end > range.start);
        resolved[idx] = if is_link {
            let color = resolve_spot_span(&active_spans, range, foreground, dim)
                .and_then(|(c, _)| c)
                .unwrap_or(link_color);
            Some((Some(color), true))
        } else {
            resolve_spot_span(&active_spans, range, foreground, dim)
        };
    }
    resolved
}

fn classify_underlines<'a>(
    spots: &'a [Spot],
    links: &[&std::ops::Range<usize>],
    spans: &[(usize, &view::TextSpan)],
    base_color: Color,
    foreground: Color,
    link_color: Color,
    dim: f32,
) -> Vec<ColorBucket<'a>> {
    if links.is_empty() && !spans.iter().any(|(_, span)| span.underline) {
        return Vec::new();
    }
    let ranges: Vec<std::ops::Range<usize>> = spots.iter().map(|spot| spot.text.clone()).collect();
    let resolved = resolve_ranges(&ranges, links, spans, foreground, link_color, dim);
    let mut underline_buckets = Vec::new();
    for (spot, entry) in spots.iter().zip(resolved) {
        if let Some((color, true)) = entry {
            push_bucket(&mut underline_buckets, color.unwrap_or(base_color), spot);
        }
    }
    underline_buckets
}

fn resolve_spot_span(
    active: &[(usize, &view::TextSpan)],
    range: &std::ops::Range<usize>,
    foreground: Color,
    dim: f32,
) -> Option<(Option<Color>, bool)> {
    let mut chosen: Option<(usize, Color)> = None;
    let mut underlined = false;
    for &(ord, span) in active {
        if span.range.end < range.end {
            continue;
        }
        if let Some(paint) = span.color
            && chosen.is_none_or(|(prev, _)| ord >= prev)
        {
            chosen = Some((ord, alpha(paint.over(foreground), dim)));
        }
        underlined |= span.underline;
    }
    (chosen.is_some() || underlined).then(|| (chosen.map(|(_, c)| c), underlined))
}

fn color_bucket_index(buckets: &mut Vec<(Color, Set)>, color: Color, template: &Set) -> usize {
    let key = color.map(f32::to_bits);
    if let Some(idx) = buckets
        .iter()
        .position(|(existing, _)| existing.map(f32::to_bits) == key)
    {
        return idx;
    }
    buckets.push((
        color,
        Set {
            width: template.width,
            height: template.height,
            baseline: template.baseline,
            runs: Vec::new(),
            spots: Vec::new(),
            inline_boxes: Vec::new(),
        },
    ));
    buckets.len() - 1
}

fn partition_runs(
    set: &Set,
    links: &[&std::ops::Range<usize>],
    spans: &[(usize, &view::TextSpan)],
    base_color: Color,
    foreground: Color,
    link_color: Color,
    dim: f32,
) -> (Set, Vec<(Color, Set)>) {
    let ranges: Vec<std::ops::Range<usize>> = set
        .runs
        .iter()
        .flat_map(|run| run.glyphs.iter().map(meridian_text::Glyph::text))
        .collect();
    let resolved = resolve_ranges(&ranges, links, spans, foreground, link_color, dim);
    let base_key = base_color.map(f32::to_bits);
    let mut plain = Set {
        width: set.width,
        height: set.height,
        baseline: set.baseline,
        runs: Vec::new(),
        spots: Vec::new(),
        inline_boxes: Vec::new(),
    };
    let mut colored: Vec<(Color, Set)> = Vec::new();
    let mut cursor = 0_usize;

    for run in &set.runs {
        let mut plain_glyphs = Vec::new();
        let mut bucket_glyphs: Vec<Vec<meridian_text::Glyph>> = vec![Vec::new(); colored.len()];
        for glyph in &run.glyphs {
            let entry = resolved[cursor];
            cursor += 1;
            if let Some((Some(color), _)) = entry
                && color.map(f32::to_bits) != base_key
            {
                let idx = color_bucket_index(&mut colored, color, set);
                if bucket_glyphs.len() < colored.len() {
                    bucket_glyphs.resize_with(colored.len(), Vec::new);
                }
                bucket_glyphs[idx].push(*glyph);
            } else {
                plain_glyphs.push(*glyph);
            }
        }
        if !plain_glyphs.is_empty() {
            let mut next = run.clone();
            next.glyphs = plain_glyphs;
            plain.runs.push(next);
        }
        for ((_, bucket_set), glyphs) in colored.iter_mut().zip(bucket_glyphs) {
            if !glyphs.is_empty() {
                let mut next = run.clone();
                next.glyphs = glyphs;
                bucket_set.runs.push(next);
            }
        }
    }
    (plain, colored)
}
