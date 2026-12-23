use super::*;

#[test]
fn the_picture_is_held_then_fades_away() {
    let started = Instant::now();
    let fade = ThemeFade::held(Vec::new(), Vec::new(), HOLD, 1.0, started);
    assert_eq!(fade.alpha(started + HOLD / 2), Some(1.0));
    let fading = fade
        .alpha(started + HOLD + Duration::from_millis(150))
        .unwrap();
    assert!(fading > 0.0 && fading < 0.5, "{fading}");
    assert_eq!(fade.alpha(started + HOLD + Duration::from_secs(2)), None);
}

#[test]
fn a_picture_turns_back_as_far_as_its_display_turned() {
    assert_eq!(
        turned(Transform::Normal, Transform::_90),
        Some(Transform::_90)
    );
    assert_eq!(
        turned(Transform::_90, Transform::Normal),
        Some(Transform::_270)
    );
    assert_eq!(
        turned(Transform::_270, Transform::_90),
        Some(Transform::_180)
    );
    assert_eq!(turned(Transform::Flipped, Transform::_90), None);
}

#[test]
fn only_what_apps_draw_differently_fades() {
    let look = Look::default();
    assert!(restyled(
        &look,
        &Look {
            dark: true,
            ..look.clone()
        }
    ));
    assert!(!restyled(
        &look,
        &Look {
            cursor_size: 48,
            ..look.clone()
        }
    ));
    assert!(restyled(
        &look,
        &Look {
            surface_tint: 0.0,
            ..look.clone()
        }
    ));
    assert!(!restyled(
        &Look {
            surface_tint: 0.05,
            ..look.clone()
        },
        &Look {
            surface_tint: 0.12,
            ..look.clone()
        }
    ));
    assert!(restyled(
        &look,
        &Look {
            glass_tint: 0.08,
            ..look.clone()
        }
    ));
    assert!(!restyled(
        &Look {
            glass_tint: 0.05,
            ..look.clone()
        },
        &Look {
            glass_tint: 0.12,
            ..look.clone()
        }
    ));
    assert!(restyled(
        &look,
        &Look {
            colored_window_buttons: true,
            ..look.clone()
        }
    ));
    assert!(!restyled(
        &look,
        &Look {
            corner_scale: 2.0,
            ..look.clone()
        }
    ));
}
