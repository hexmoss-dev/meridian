//! Recessed closed-path folder emblems rendered in two passes (pale bottom
//! ridge catch-light and ink-to-deep vertical gradient) and shared contour
//! geometry helpers.

use std::fmt::Write as _;

use crate::{
    draw::{circ, f2, involute_gear, stop_color},
    tones::{Tones, class},
};

/// The colors a recessed folder emblem is drawn in.
pub struct Ink {
    ink: String,
    deep: String,
    pale: String,
}

impl Ink {
    /// Recessed ink on a folder's front, following the accent.
    pub fn accent(tones: &Tones) -> Self {
        Self {
            ink: tones.ink.clone(),
            deep: tones.deep.clone(),
            pale: tones.pale.clone(),
        }
    }

    /// A recessed closed-path emblem using even-odd fill for non-overlapping
    /// outer contours and interior cutouts.
    pub fn emblem(&self, d: &str) -> String {
        self.emblem_with(d, "evenodd")
    }

    /// A recessed closed-path emblem using non-zero fill so clockwise unioned
    /// subpaths merge cleanly without punching holes.
    pub fn emblem_nonzero(&self, d: &str) -> String {
        self.emblem_with(d, "nonzero")
    }

    fn emblem_with(&self, d: &str, rule: &str) -> String {
        let top = stop_color(&self.ink, Some(class::INK));
        let bottom = stop_color(&self.deep, Some(class::DEEP));
        format!(
            r#"<defs><linearGradient id="em" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" {top}/><stop offset="100%" {bottom}/></linearGradient></defs><path class="{pale_class}" d="{d}" fill="{pale}" fill-opacity="0.28" fill-rule="{rule}" transform="translate(0 0.8)"/><path d="{d}" fill="url(#em)" fill-rule="{rule}"/>"#,
            pale_class = class::PALE,
            pale = self.pale,
        )
    }
}

/// A closed polygon with quadratic-filleted corners preserving vertex winding.
pub fn rounded_poly(points: &[(f64, f64)], corner_r: f64) -> String {
    let count = points.len();
    let mut d = String::new();
    for index in 0..count {
        let prev = points[(index + count - 1) % count];
        let curr = points[index];
        let next = points[(index + 1) % count];
        let (ax, ay) = (prev.0 - curr.0, prev.1 - curr.1);
        let (bx, by) = (next.0 - curr.0, next.1 - curr.1);
        let (la, lb) = (ax.hypot(ay), bx.hypot(by));
        let radius = corner_r.min(la * 0.45).min(lb * 0.45);
        let (sx, sy) = (curr.0 + (ax / la) * radius, curr.1 + (ay / la) * radius);
        let (ex, ey) = (curr.0 + (bx / lb) * radius, curr.1 + (by / lb) * radius);
        let cmd = if index == 0 { "M" } else { "L" };
        let _ = write!(
            d,
            "{cmd}{} {}Q{} {} {} {}",
            f2(sx),
            f2(sy),
            f2(curr.0),
            f2(curr.1),
            f2(ex),
            f2(ey),
        );
    }
    d.push('Z');
    d
}

/// A clockwise circle as two arcs, matching `draw::rr` winding for `nonzero` unions.
pub fn circ_cw(cx: f64, cy: f64, r: f64) -> String {
    format!(
        "M{} {}a{r} {r} 0 1 1 {} 0a{r} {r} 0 1 1 {} 0Z",
        f2(cx - r),
        f2(cy),
        f2(2.0 * r),
        f2(-2.0 * r),
        r = f2(r)
    )
}

/// A clockwise round-capped capsule segment from `(x0, y0)` to `(x1, y1)`.
pub fn capsule(x0: f64, y0: f64, x1: f64, y1: f64, width: f64) -> String {
    let (dx, dy) = (x1 - x0, y1 - y0);
    let len = dx.hypot(dy);
    let r = width / 2.0;
    let (nx, ny) = (dy / len * r, -dx / len * r);
    let rad = f2(r);
    format!(
        "M{} {}L{} {}A{rad} {rad} 0 0 1 {} {}L{} {}A{rad} {rad} 0 0 1 {} {}Z",
        f2(x0 + nx),
        f2(y0 + ny),
        f2(x1 + nx),
        f2(y1 + ny),
        f2(x1 - nx),
        f2(y1 - ny),
        f2(x0 - nx),
        f2(y0 - ny),
        f2(x0 + nx),
        f2(y0 + ny),
    )
}

pub fn on_circle(cx: f64, cy: f64, r: f64, degrees: f64) -> (f64, f64) {
    let (sin, cos) = degrees.to_radians().sin_cos();
    (cx + r * cos, cy + r * sin)
}

/// A clockwise round-capped circular arc band about `(cx, cy)` from `from`
/// to `to` degrees.
pub fn arc_band(cx: f64, cy: f64, r: f64, width: f64, from: f64, to: f64) -> String {
    let half = width / 2.0;
    let (outer, inner) = (r + half, r - half);
    let o0 = on_circle(cx, cy, outer, from);
    let o1 = on_circle(cx, cy, outer, to);
    let i1 = on_circle(cx, cy, inner, to);
    let i0 = on_circle(cx, cy, inner, from);
    let large = u8::from(to - from > 180.0);
    let (ro, ri, rc) = (f2(outer), f2(inner), f2(half));
    format!(
        "M{} {}A{ro} {ro} 0 {large} 1 {} {}A{rc} {rc} 0 0 1 {} {}A{ri} {ri} 0 {large} 0 {} {}A{rc} {rc} 0 0 1 {} {}Z",
        f2(o0.0),
        f2(o0.1),
        f2(o1.0),
        f2(o1.1),
        f2(i1.0),
        f2(i1.1),
        f2(i0.0),
        f2(i0.1),
        f2(o0.0),
        f2(o0.1),
    )
}

/// An eight-tooth filleted gear with a hole in its middle.
pub fn gear(cx: f64, cy: f64, outer: f64, inner: f64, hole: f64) -> String {
    involute_gear(cx, cy, inner, outer, 8) + &circ(cx, cy, hole)
}
