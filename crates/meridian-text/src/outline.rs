use skrifa::{
    FontRef, GlyphId, MetadataProvider,
    instance::{Location, NormalizedCoord, Size},
    outline::{DrawSettings, OutlinePen},
};

use crate::{Run, Set};

const ONE: i16 = 1 << 14;
const TOLERANCE: f32 = 0.05;
const MAX_STEPS: f32 = 1024.0;

/// Flattens every vector glyph outline in `set` into non-horizontal line
/// segments `[x0, y0, x1, y1]` in the logical pixel space of `set`.
pub fn outline_segments(set: &Set) -> Vec<[f32; 4]> {
    let mut lines = Vec::new();
    for run in &set.runs {
        append_run_outlines(run, &mut lines);
    }
    lines
}

fn append_run_outlines(run: &Run, lines: &mut Vec<[f32; 4]>) {
    if run.glyphs.is_empty() || !run.size.is_finite() || run.size <= 0.0 {
        return;
    }
    let Ok(font) = FontRef::from_index(run.font.data.data(), run.font.index) else {
        return;
    };
    let mut location = Location::new(run.coords.len());
    for (dst, &coord) in location.coords_mut().iter_mut().zip(&run.coords) {
        *dst = NormalizedCoord::from_bits(coord.clamp(-ONE, ONE));
    }
    let outlines = font.outline_glyphs();
    let shear = run.skew.to_radians().tan();
    for glyph in &run.glyphs {
        let Some(glyph_outline) = outlines.get(GlyphId::new(glyph.id)) else {
            continue;
        };
        let settings = DrawSettings::unhinted(Size::new(run.size), &location);
        let mut pen = SegmentPen::new((glyph.x, glyph.y), shear, lines);
        if glyph_outline.draw(settings, &mut pen).is_ok() {
            pen.close_contour();
        }
    }
}

struct SegmentPen<'a> {
    origin: (f32, f32),
    shear: f32,
    start: (f32, f32),
    at: (f32, f32),
    open: bool,
    lines: &'a mut Vec<[f32; 4]>,
}

impl<'a> SegmentPen<'a> {
    fn new(origin: (f32, f32), shear: f32, lines: &'a mut Vec<[f32; 4]>) -> Self {
        Self {
            origin,
            shear,
            start: origin,
            at: origin,
            open: false,
            lines,
        }
    }

    fn map(&self, gx: f32, gy: f32) -> (f32, f32) {
        (self.origin.0 + gx + gy * self.shear, self.origin.1 - gy)
    }

    fn push_line(&mut self, to: (f32, f32)) {
        let from = self.at;
        if (from.1 - to.1).abs() > f32::EPSILON {
            self.lines.push([from.0, from.1, to.0, to.1]);
        }
        self.at = to;
    }

    fn close_contour(&mut self) {
        if self.open {
            let start = self.start;
            self.push_line(start);
            self.open = false;
        }
    }
}

impl OutlinePen for SegmentPen<'_> {
    fn move_to(&mut self, gx: f32, gy: f32) {
        self.close_contour();
        let point = self.map(gx, gy);
        self.start = point;
        self.at = point;
        self.open = true;
    }

    fn line_to(&mut self, gx: f32, gy: f32) {
        let point = self.map(gx, gy);
        self.push_line(point);
    }

    fn quad_to(&mut self, cx: f32, cy: f32, gx: f32, gy: f32) {
        let from = self.at;
        let ctrl = self.map(cx, cy);
        let to = self.map(gx, gy);
        let bend = (from.0 - 2.0 * ctrl.0 + to.0).hypot(from.1 - 2.0 * ctrl.1 + to.1);
        let steps = (bend / (4.0 * TOLERANCE))
            .sqrt()
            .ceil()
            .clamp(1.0, MAX_STEPS);
        for step in 1..=steps as u32 {
            let t = step as f32 / steps;
            let u = 1.0 - t;
            self.push_line((
                u * u * from.0 + 2.0 * u * t * ctrl.0 + t * t * to.0,
                u * u * from.1 + 2.0 * u * t * ctrl.1 + t * t * to.1,
            ));
        }
    }

    fn curve_to(&mut self, c1x: f32, c1y: f32, c2x: f32, c2y: f32, gx: f32, gy: f32) {
        let from = self.at;
        let c1 = self.map(c1x, c1y);
        let c2 = self.map(c2x, c2y);
        let to = self.map(gx, gy);
        let bend = (from.0 - 2.0 * c1.0 + c2.0)
            .hypot(from.1 - 2.0 * c1.1 + c2.1)
            .max((c1.0 - 2.0 * c2.0 + to.0).hypot(c1.1 - 2.0 * c2.1 + to.1));
        let steps = (0.75 * bend / TOLERANCE)
            .sqrt()
            .ceil()
            .clamp(1.0, MAX_STEPS);
        for step in 1..=steps as u32 {
            let t = step as f32 / steps;
            let u = 1.0 - t;
            let (w0, w1, w2, w3) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            self.push_line((
                w0 * from.0 + w1 * c1.0 + w2 * c2.0 + w3 * to.0,
                w0 * from.1 + w1 * c1.1 + w2 * c2.1 + w3 * to.1,
            ));
        }
    }

    fn close(&mut self) {
        self.close_contour();
    }
}

#[cfg(test)]
mod tests;
