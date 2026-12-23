use super::*;

fn points(step: Step) -> Vec<(f32, f32)> {
    match step {
        Step::Move(x, y) | Step::Line(x, y) => vec![(x, y)],
        Step::Quad(x1, y1, x, y) => vec![(x1, y1), (x, y)],
        Step::Cubic(x1, y1, x2, y2, x, y) => vec![(x1, y1), (x2, y2), (x, y)],
        Step::Close => Vec::new(),
    }
}

#[test]
#[expect(
    clippy::allow_attributes,
    reason = "float_cmp in tests differs across clippy versions"
)]
#[allow(clippy::float_cmp, reason = "widths in quarters of a unit are exact")]
fn from_24_pixels_strokes_are_as_wide_on_the_screen_as_on_a_24_grid() {
    // 1.5 pixels at 16; 1.5 at 24 and 2 at 32, not 2.25 and 3.
    let on_screen = |size: u32| width(size) * f32::from(u16::try_from(size).unwrap()) / GRID;
    assert_eq!(on_screen(16), 1.5);
    assert_eq!(on_screen(24), 1.5);
    assert_eq!(on_screen(32), 2.0);
    assert_eq!(width(23), WIDTH);
}

#[test]
fn every_widget_icon_is_drawn() {
    for (name, _) in WIDGETS {
        assert!(strokes(name).is_some(), "{name}");
    }
    assert!(strokes("go-next").is_none());
    assert!(strokes("folder-symbolic").is_none());
}

#[test]
fn strokes_start_with_a_move_and_stay_clear_of_the_edges() {
    let margin = WIDTH / 2.0;
    for (name, _) in WIDGETS {
        for stroke in strokes(name).unwrap() {
            assert!(matches!(stroke[0], Step::Move(..)), "{name}");
            for (x, y) in stroke.iter().copied().flat_map(points) {
                assert!(
                    (margin..=GRID - margin).contains(&x) && (margin..=GRID - margin).contains(&y),
                    "{name}: {x},{y}"
                );
            }
        }
    }
}
