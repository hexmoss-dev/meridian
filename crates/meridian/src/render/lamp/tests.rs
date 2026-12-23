use super::*;

fn shown(bend: &Bend, at: (f64, f64)) -> bool {
    let down = bend.down_at(at.1);
    let (top, bottom) = (bend.row_at(0.0), bend.row_at(1.0));
    let row = at.1.clamp(top, bottom);
    let sides = bend.sides_at(row);
    let next = bend.sides_at(row + 1.0);
    let lean = [next[0] - sides[0], next[1] - sides[1]];
    let squeeze = ((sides[1] - sides[0]) / bend.frame_size[0]).max(1e-3);
    let mut x = (at.0 - sides[0]) / squeeze;
    if at.0 < sides[0] {
        x /= (1.0 + lean[0] * lean[0]).sqrt();
    } else if at.0 > sides[1] {
        x = bend.frame_size[0] + (at.0 - sides[1]) / (1.0 + lean[1] * lean[1]).sqrt() / squeeze;
    }
    let y = if at.1 < top {
        (at.1 - top) / squeeze
    } else if at.1 > bottom {
        bend.frame_size[1] + (at.1 - bottom) / squeeze
    } else {
        down * bend.frame_size[1]
    };
    // Edges blend over about a pixel either way.
    let inside = |at: f64, origin: f64, size: f64| {
        let from = (at - origin) * squeeze;
        from > -1.0 && from < size * squeeze + 1.0
    };
    inside(x, bend.picture_origin[0], bend.picture_size[0])
        && inside(y, bend.picture_origin[1], bend.picture_size[1])
}

#[test]
fn every_pixel_the_bent_window_shows_is_in_a_band() {
    let bounds = Rectangle::<i32, Physical>::new((0, 0).into(), (900, 800).into());
    for along in [0.05, 0.2, 0.35, 0.5, 0.65, 0.8, 0.95] {
        let bend = Bend {
            frame_origin: [150.0, 60.0],
            frame_size: [500.0, 360.0],
            icon_origin: [620.0, 740.0],
            icon_size: [40.0, 40.0],
            picture_origin: [-30.0, -20.0],
            picture_size: [560.0, 420.0],
            funnel: smoothstep(0.0, 0.4, along),
            pour: smoothstep(0.2, 1.0, along),
        };
        let strips = strips(&bend, bounds);
        let mut drawn = 0;
        for y in 0..bounds.size.h {
            for x in 0..bounds.size.w {
                let at = (f64::from(x) + 0.5, f64::from(y) + 0.5);
                if !shown(&bend, at) {
                    continue;
                }
                drawn += 1;
                let banded = strips.iter().flatten().any(|strip| {
                    (strip.loc.x..strip.loc.x + strip.size.w).contains(&x)
                        && (strip.loc.y..strip.loc.y + strip.size.h).contains(&y)
                });
                assert!(banded, "{along}: ({x}, {y}) is shown in no band");
            }
        }
        assert!(drawn > 0, "{along}: nothing shown");
        let banded: i32 = strips
            .iter()
            .flatten()
            .map(|strip| strip.size.w * strip.size.h)
            .sum();
        let whole = bounds.size.w * bounds.size.h;
        assert!(banded * 2 < whole, "{along}: {banded} of {whole} banded");
    }
}
