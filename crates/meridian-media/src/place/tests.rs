use super::*;

fn close(found: (f64, f64), expected: (f64, f64)) {
    assert!(
        (found.0 - expected.0).abs() < 1e-3 && (found.1 - expected.1).abs() < 1e-3,
        "{found:?} is not {expected:?}"
    );
}

#[test]
fn a_whole_display_maps_pixel_for_pixel() {
    let place = place(Transform::Normal, (1920, 1080), None, (1920, 1080));
    close(place.source_of((0, 0), (1920, 1080)), (0.5, 0.5));
    close(
        place.source_of((1919, 1079), (1920, 1080)),
        (1919.5, 1079.5),
    );
}

#[test]
fn a_selection_starts_at_its_corner() {
    let area = Area {
        x: 100.0,
        y: 50.0,
        width: 640.0,
        height: 480.0,
    };
    let place = place(Transform::Normal, (1920, 1080), Some(area), (640, 480));
    close(place.source_of((0, 0), (1920, 1080)), (100.5, 50.5));
}

#[test]
fn a_display_turned_a_quarter_comes_out_upright() {
    // Upright 1080 wide and 1920 high; the buffer is 1920 by 1080.
    let place = place(Transform::_90, (1920, 1080), None, (1080, 1920));
    // The upright top left corner is the buffer's bottom left.
    close(place.source_of((0, 0), (1920, 1080)), (0.5, 1079.5));
    // Upright top right is the buffer's top left.
    close(place.source_of((1079, 0), (1920, 1080)), (0.5, 0.5));
}

#[test]
fn a_window_grown_since_the_start_is_shrunk_to_fit_and_centred() {
    // Was 800 by 600; is now 1600 by 600.
    let place = place(Transform::Normal, (1600, 600), None, (800, 600));
    // Half as large, so 150 rows of black above and below.
    close(place.source_of((0, 150), (1600, 600)), (1.0, 1.0));
    let above = place.source_of((0, 0), (1600, 600));
    assert!(above.1 < 0.0);
}
