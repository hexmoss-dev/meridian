use std::collections::{HashSet, VecDeque};

use meridian_eis::Area;

use super::{MAX_WAITING, enqueue_waiting, map_point, track_emulated_code};
use crate::net::input::Input;

#[test]
fn map_point_stays_inside_half_open_area_and_rejects_non_finite() {
    let area = Area {
        left: 0.0,
        top: 0.0,
        width: 1440.0,
        height: 900.0,
    };
    let (x, y) = map_point(area, 1.0, 1.0).expect("edge point maps");
    assert!(x >= 0.0 && f64::from(x) < 1440.0, "x={x}");
    assert!(y >= 0.0 && f64::from(y) < 900.0, "y={y}");

    assert_eq!(map_point(area, 0.0, 0.0), Some((0.0, 0.0)));
    assert_eq!(map_point(area, f32::NAN, 0.5), None);
    assert_eq!(map_point(area, 0.5, f32::INFINITY), None);
    assert_eq!(map_point(area, f32::NEG_INFINITY, 0.5), None);
}

#[test]
fn track_emulated_code_mutates_only_after_send_succeeds() {
    let mut keys = HashSet::new();
    assert!(!track_emulated_code(&mut keys, 30, true, false));
    assert!(!keys.contains(&30));

    assert!(track_emulated_code(&mut keys, 30, true, true));
    assert!(keys.contains(&30));

    assert!(!track_emulated_code(&mut keys, 30, false, false));
    assert!(keys.contains(&30));

    assert!(track_emulated_code(&mut keys, 30, false, true));
    assert!(!keys.contains(&30));
}

#[test]
fn enqueue_waiting_preserves_releases_under_motion_flood() {
    let mut waiting = VecDeque::new();
    let release = Input::Key {
        code: 30,
        pressed: false,
    };
    let touch_up = Input::TouchUp { finger: 1 };
    enqueue_waiting(&mut waiting, &[release, touch_up, Input::LetGo]);

    let flood: Vec<Input> = (0..(MAX_WAITING * 2))
        .map(|i| Input::PointerTo {
            x: (i as f32) / 1000.0,
            y: 0.5,
        })
        .collect();
    enqueue_waiting(&mut waiting, &flood);

    assert_eq!(waiting.len(), MAX_WAITING);
    assert!(waiting.contains(&release));
    assert!(waiting.contains(&touch_up));
    assert!(waiting.contains(&Input::LetGo));
}
