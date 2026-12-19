//! Numbers, paths and elements as the theme's SVGs write them.

use std::fmt::Write as _;

/// Formats `value` in shortest round-trip form (for example `3` for `3.0`).
pub fn num(value: f64) -> String {
    if value == 0.0 {
        return if value.is_sign_negative() { "-0" } else { "0" }.to_owned();
    }
    format!("{value}")
}

/// Formats `value` with a decimal point even for whole numbers (for example `28.0`).
pub fn float(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{value:.1}")
    } else {
        num(value)
    }
}

/// `value` to six significant digits, trailing zeros dropped.
pub fn g(value: f64) -> String {
    significant(value, 6)
}

/// `value` to `digits` significant digits, trailing zeros dropped.
pub fn significant(value: f64, digits: i32) -> String {
    if value == 0.0 {
        return num(value);
    }
    let scientific = format!(
        "{value:.*e}",
        usize::try_from(digits - 1).expect("a digit or more")
    );
    let exponent: i32 = scientific
        .rsplit_once('e')
        .and_then(|(_, exponent)| exponent.parse().ok())
        .expect("a number in scientific notation has an exponent");
    assert!(
        (-4..digits).contains(&exponent),
        "{value} is out of the range icons are drawn in"
    );
    let decimals = usize::try_from(digits - 1 - exponent).expect("at most a few decimals");
    let fixed = format!("{value:.decimals$}");
    if fixed.contains('.') {
        fixed.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        fixed
    }
}

/// `value` rounded to hundredths, as briefly as it reads.
pub fn f2(value: f64) -> String {
    let rounded: f64 = format!("{value:.2}")
        .parse()
        .expect("a formatted number reads back");
    g(rounded)
}

fn arc(cx: f64, cy: f64, r: f64, start: f64) -> Vec<String> {
    (0..10)
        .map(|step| {
            let angle = (start + f64::from(step) * 10.0).to_radians();
            let (sin, cos) = angle.sin_cos();
            let x = cos.abs().powf(2.0 / 3.0).copysign(cos);
            let y = sin.abs().powf(2.0 / 3.0).copysign(sin);
            format!("{} {}", f2(cx + x * r), f2(cy + y * r))
        })
        .collect()
}

/// A rectangle with continuous corners of radius `r`.
pub fn rr(x: f64, y: f64, w: f64, h: f64, r: f64) -> String {
    folded(x, y, w, h, r, 0.0)
}

/// A rectangle with continuous corners, its top right cut `fold` deep for
/// a page's fold.
pub fn folded(x: f64, y: f64, w: f64, h: f64, r: f64, fold: f64) -> String {
    let r = r.min(w / 2.0).min(h / 2.0);
    let mut rest = arc(x + w - r, y + h - r, r, 0.0);
    rest.extend(arc(x + r, y + h - r, r, 90.0));
    rest.extend(arc(x + r, y + r, r, 180.0));
    if fold == 0.0 {
        let mut points = arc(x + w - r, y + r, r, 270.0);
        points.extend(rest);
        return format!("M{}Z", points.join("L"));
    }
    let fillet = (fold * 0.14).min(1.6);
    let max_arm = (w - r - fold).min(h - r - fold).max(0.0) * 0.45;
    let arm = (fillet * (std::f64::consts::SQRT_2 - 1.0)).min(max_arm);
    let step = arm * std::f64::consts::FRAC_1_SQRT_2;
    let cut_x = x + w - fold;
    let right = x + w;
    let cut_y = y + fold;
    format!(
        "M{} {}Q{} {} {} {}L{} {}Q{} {} {} {}L{}Z",
        f2(cut_x - arm),
        f2(y),
        f2(cut_x),
        f2(y),
        f2(cut_x + step),
        f2(y + step),
        f2(right - step),
        f2(cut_y - step),
        f2(right),
        f2(cut_y),
        f2(right),
        f2(cut_y + arm),
        rest.join("L")
    )
}

/// A plain rectangle, as a path.
pub fn rect(x: f64, y: f64, w: f64, h: f64) -> String {
    format!("M{} {}h{}v{}h{}z", num(x), num(y), num(w), num(h), num(-w))
}

/// A rectangle with continuous corners of `r`, or a plain one for none.
pub fn rounded(x: f64, y: f64, w: f64, h: f64, r: f64) -> String {
    if r > 0.0 {
        rr(x, y, w, h, r)
    } else {
        rect(x, y, w, h)
    }
}

/// A circle as two arcs.
pub fn circ(cx: f64, cy: f64, r: f64) -> String {
    format!(
        "M{} {}a{r} {r} 0 1 0 {} 0a{r} {r} 0 1 0 {} 0Z",
        f2(cx - r),
        f2(cy),
        f2(2.0 * r),
        f2(-2.0 * r),
        r = f2(r)
    )
}

/// A filled path.
pub fn fill(d: &str, colour: &str) -> String {
    format!(r#"<path d="{d}" fill="{colour}"/>"#)
}

/// A filled path marked with a tone class the session recolors.
pub fn fill_class(d: &str, colour: &str, class: &str) -> String {
    format!(r#"<path class="{class}" d="{d}" fill="{colour}"/>"#)
}

/// A filled path with more attributes after its fill.
pub fn fill_with(d: &str, colour: &str, extra: &str) -> String {
    format!(r#"<path d="{d}" fill="{colour}"{extra}/>"#)
}

/// A stroked path with round joins.
pub fn line(d: &str, colour: &str, width: f64, cap: &str) -> String {
    format!(
        r#"<path d="{d}" fill="none" stroke="{colour}" stroke-width="{}" stroke-linecap="{cap}" stroke-linejoin="round"/>"#,
        num(width)
    )
}

/// A whole icon `size` units across.
pub fn svg(body: &str, size: u32) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{size}" height="{size}" viewBox="0 0 {size} {size}">{body}</svg>
"#
    )
}

/// A `<stop>` attribute pair with optional live accent `-stop` class.
pub fn stop_color(colour: &str, class: Option<&str>) -> String {
    match class {
        Some(class) => format!(r#"class="{class}-stop" stop-color="{colour}""#),
        None => format!(r#"stop-color="{colour}""#),
    }
}

/// A contour-following inner top bevel clipped strictly inside `path_d`
/// and faded vertically so rounded corners and S-curves never notch.
pub fn inner_top_rim(
    id: &str,
    path_d: &str,
    colour: &str,
    top_opacity: f64,
    width: f64,
    class: Option<&str>,
) -> String {
    let stop = stop_color(colour, class);
    format!(
        r#"<defs><clipPath id="rc{id}"><path d="{path_d}"/></clipPath><linearGradient id="rg{id}" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" {stop} stop-opacity="{}"/><stop offset="38%" {stop} stop-opacity="0"/></linearGradient></defs><path d="{path_d}" fill="none" stroke="url(#rg{id})" stroke-width="{}" stroke-linejoin="round" clip-path="url(#rc{id})"/>"#,
        num(top_opacity),
        num(width)
    )
}

/// A bottom-weighted outer contour hairline that keeps lower edges crisp
/// on light and dark surfaces without fighting the inner top rim.
pub fn subtle_contour_stroke(
    id: &str,
    path_d: &str,
    colour: &str,
    top_opacity: f64,
    bottom_opacity: f64,
    width: f64,
    class: Option<&str>,
) -> String {
    let stop = stop_color(colour, class);
    format!(
        r#"<defs><linearGradient id="sc{id}" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" {stop} stop-opacity="{}"/><stop offset="100%" {stop} stop-opacity="{}"/></linearGradient></defs><path d="{path_d}" fill="none" stroke="url(#sc{id})" stroke-width="{}" stroke-linejoin="round"/>"#,
        num(top_opacity),
        num(bottom_opacity),
        num(width)
    )
}

/// A soft radial grounding shadow ellipse beneath an icon's base, marked
/// with `class="ground-shadow"` so keyline geometry checks measure only the
/// object silhouette.
pub fn ground_shadow(id: &str, cx: f64, cy: f64, rx: f64, ry: f64, opacity: f64) -> String {
    format!(
        r##"<defs><radialGradient id="sh{id}" cx="50%" cy="50%" r="50%"><stop offset="0%" stop-color="#000000" stop-opacity="{}"/><stop offset="75%" stop-color="#000000" stop-opacity="{}"/><stop offset="100%" stop-color="#000000" stop-opacity="0"/></radialGradient></defs><ellipse id="ground-shadow" class="ground-shadow" cx="{}" cy="{}" rx="{}" ry="{}" fill="url(#sh{id})"/>"##,
        num(opacity),
        f2(opacity * 0.25),
        f2(cx),
        f2(cy),
        f2(rx),
        f2(ry)
    )
}

/// An optically centroid-balanced rounded right-pointing play triangle.
pub fn optical_play_triangle(cx: f64, cy: f64, h: f64, r: f64) -> String {
    let w = h * 0.88;
    let x0 = cx - w * 0.42;
    let x1 = x0 + w;
    let y0 = cy - h / 2.0;
    let y1 = cy + h / 2.0;
    let dx = x1 - x0;
    let dy = h / 2.0;
    let hyp = dx.hypot(dy);
    let (ux, uy) = (dx / hyp, dy / hyp);
    format!(
        "M{} {}Q{} {} {} {}L{} {}Q{} {} {} {}L{} {}Q{} {} {} {}Z",
        f2(x0),
        f2(y0 + r),
        f2(x0),
        f2(y0),
        f2(x0 + ux * r),
        f2(y0 + uy * r),
        f2(x1 - ux * r),
        f2(cy - uy * r),
        f2(x1),
        f2(cy),
        f2(x1 - ux * r),
        f2(cy + uy * r),
        f2(x0 + ux * r),
        f2(y1 - uy * r),
        f2(x0),
        f2(y1),
        f2(x0),
        f2(y1 - r),
    )
}

/// A smoothly filleted 5-point star with quadratic corner arcs.
pub fn rounded_star(cx: f64, cy: f64, r_outer: f64, r_inner: f64, corner_r: f64) -> String {
    let verts: Vec<(f64, f64)> = (0..10)
        .map(|i| {
            let rad = (-90.0 + f64::from(i) * 36.0).to_radians();
            let rv = if i % 2 == 0 { r_outer } else { r_inner };
            (cx + rv * rad.cos(), cy + rv * rad.sin())
        })
        .collect();
    let n = verts.len();
    let mut d = String::new();
    for i in 0..n {
        let prev = verts[(i + n - 1) % n];
        let curr = verts[i];
        let next = verts[(i + 1) % n];
        let (v1x, v1y) = (prev.0 - curr.0, prev.1 - curr.1);
        let (v2x, v2y) = (next.0 - curr.0, next.1 - curr.1);
        let (l1, l2) = (v1x.hypot(v1y), v2x.hypot(v2y));
        let r = corner_r.min(l1 * 0.35).min(l2 * 0.35);
        let (p1x, p1y) = (curr.0 + (v1x / l1) * r, curr.1 + (v1y / l1) * r);
        let (p2x, p2y) = (curr.0 + (v2x / l2) * r, curr.1 + (v2y / l2) * r);
        let cmd = if i == 0 { "M" } else { "L" };
        let _ = write!(
            d,
            "{cmd}{} {}Q{} {} {} {}",
            f2(p1x),
            f2(p1y),
            f2(curr.0),
            f2(curr.1),
            f2(p2x),
            f2(p2y)
        );
    }
    d.push('Z');
    d
}

/// A bilaterally symmetric 3-loop harmonic trefoil curve auto-centered on `(cx, cy)`.
pub fn pdf_trefoil(cx: f64, cy: f64, a: f64, b: f64) -> String {
    const STEPS: usize = 96;
    let rot = -std::f64::consts::FRAC_PI_2;
    let (sin_r, cos_r) = rot.sin_cos();
    let mut raw = Vec::with_capacity(STEPS);
    let (mut min_x, mut max_x) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut min_y, mut max_y) = (f64::INFINITY, f64::NEG_INFINITY);
    for i in 0..STEPS {
        let t = (i as f64 / STEPS as f64) * std::f64::consts::TAU;
        let u = a * t.cos() + b * (2.0 * t).cos();
        let v = -a * t.sin() + b * (2.0 * t).sin();
        let x = u * cos_r - v * sin_r;
        let y = u * sin_r + v * cos_r;
        min_x = min_x.min(x);
        max_x = max_x.max(x);
        min_y = min_y.min(y);
        max_y = max_y.max(y);
        raw.push((x, y));
    }
    let ox = f64::midpoint(min_x, max_x);
    let oy = f64::midpoint(min_y, max_y);
    let points: Vec<String> = raw
        .into_iter()
        .map(|(x, y)| format!("{} {}", f2(cx + x - ox), f2(cy + y - oy)))
        .collect();
    format!("M{}Z", points.join("L"))
}

/// A smoothly filleted gear profile with `teeth` involute-style teeth.
pub fn involute_gear(cx: f64, cy: f64, r_inner: f64, r_outer: f64, teeth: u32) -> String {
    let step = std::f64::consts::TAU / f64::from(teeth);
    let pt = |r: f64, a: f64| format!("{} {}", f2(cx + r * a.cos()), f2(cy + r * a.sin()));
    let dr = r_outer - r_inner;
    let mut d = String::new();
    for i in 0..teeth {
        let base = f64::from(i) * step - std::f64::consts::FRAC_PI_2;
        let a0 = base - step * 0.26;
        let a1 = base - step * 0.14;
        let a2 = base + step * 0.14;
        let a3 = base + step * 0.26;
        let next0 = base + step - step * 0.26;
        if i == 0 {
            let _ = write!(d, "M{}", pt(r_inner, a0));
        }
        let _ = write!(
            d,
            "C{} {} {}A{} {} 0 0 1 {}C{} {} {}A{} {} 0 0 1 {}",
            pt(r_inner + dr * 0.35, a0 + step * 0.02),
            pt(r_outer - dr * 0.2, a1 - step * 0.02),
            pt(r_outer, a1),
            f2(r_outer),
            f2(r_outer),
            pt(r_outer, a2),
            pt(r_outer - dr * 0.2, a2 + step * 0.02),
            pt(r_inner + dr * 0.35, a3 - step * 0.02),
            pt(r_inner, a3),
            f2(r_inner),
            f2(r_inner),
            pt(r_inner, next0),
        );
    }
    d.push('Z');
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_read_as_the_drawings_wrote_them() {
        assert_eq!(f2(0.125), "0.12");
        assert_eq!(f2(12.345), "12.35");
        assert_eq!(f2(4.0), "4");
        assert_eq!(f2(-0.001), "-0");
        assert_eq!(g(0.783_201_4 * 5.5), "4.30761");
        assert_eq!(g(14.5), "14.5");
        assert_eq!(num(27.5), "27.5");
        assert_eq!(num(-7.0), "-7");
    }

    #[test]
    fn a_rounded_rectangle_starts_at_its_top_right_corner() {
        assert!(rr(4.0, 9.0, 24.0, 13.0, 4.5).starts_with("M23.5 9L24.9 9.05L25.7 9.18"));
        assert_eq!(
            circ(32.0, 38.0, 2.0),
            "M30 38a2 2 0 1 0 4 0a2 2 0 1 0 -4 0Z"
        );
    }
}
