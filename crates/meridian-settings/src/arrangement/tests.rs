use meridian_displays::arrangement::{Head, Mode};

use super::*;

fn setup(name: &str, width: i32, height: i32, x: i32) -> Setup {
    let mode = Mode {
        width,
        height,
        refresh: 60000,
        preferred: true,
    };
    Setup::of(&Head {
        name: name.to_owned(),
        modes: vec![mode],
        current: Some(mode),
        enabled: true,
        x,
        scale: 1.0,
        ..Head::default()
    })
}

#[test]
fn a_display_dropped_below_another_lines_up_with_it() {
    let setups = [
        setup("DP-1", 1920, 1080, 0),
        setup("DP-2", 1920, 1080, 1920),
    ];
    assert_eq!(place_near(&setups, 1, 100, 1200), Some((0, 1080)));
}

#[test]
fn a_display_dropped_over_another_goes_to_its_nearest_side_lined_up() {
    let setups = [setup("DP-1", 1920, 1080, 0), setup("DP-2", 1280, 720, 1920)];
    assert_eq!(place_near(&setups, 1, 1500, 300), Some((1920, 360)));
}

#[test]
fn the_layout_starts_at_the_origin() {
    let mut setups = vec![setup("DP-1", 1920, 1080, 0), setup("DP-2", 1920, 1080, 0)];
    setups[1].x = -1920;
    setups[1].y = -100;
    let normalized = normalized(&setups);
    assert_eq!(
        normalized
            .iter()
            .map(|setup| (setup.x, setup.y))
            .collect::<Vec<_>>(),
        [(1920, 100), (0, 0)]
    );
}
