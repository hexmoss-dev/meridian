use super::*;

fn target(width: f64, height: f64) -> Rectangle<f64, Physical> {
    Rectangle::from_size((width, height).into())
}

#[test]
fn a_stretched_picture_is_zoomed_on_a_display_turned_the_other_way() {
    let (_, dest) = placed(Placement::Stretched, (100, 50).into(), target(400.0, 300.0));
    assert_eq!(dest, target(400.0, 300.0), "stretched, turned alike");
    let (_, dest) = placed(Placement::Stretched, (100, 50).into(), target(400.0, 800.0));
    assert_eq!(
        dest,
        Rectangle::new((-600.0, 0.0).into(), (1600.0, 800.0).into())
    );
    let (_, dest) = placed(
        Placement::Stretched,
        (100, 100).into(),
        target(400.0, 800.0),
    );
    assert_eq!(
        dest,
        target(400.0, 800.0),
        "a square picture is turned neither way"
    );
}

#[test]
fn a_zoomed_picture_covers_the_output_and_stays_centred() {
    let (src, dest) = placed(Placement::Zoomed, (100, 50).into(), target(400.0, 400.0));
    assert_eq!(src, Rectangle::from_size((100.0, 50.0).into()));
    assert_eq!(
        dest,
        Rectangle::new((-200.0, 0.0).into(), (800.0, 400.0).into())
    );
}

#[test]
fn a_scaled_picture_fits_inside_the_output() {
    let (_, dest) = placed(Placement::Scaled, (100, 50).into(), target(400.0, 400.0));
    assert_eq!(
        dest,
        Rectangle::new((0.0, 100.0).into(), (400.0, 200.0).into())
    );
}

#[test]
fn tiles_repeat_from_the_corner_at_their_own_size() {
    let (src, dest) = placed(Placement::Tiled, (100, 50).into(), target(400.0, 300.0));
    assert_eq!(src, Rectangle::from_size((400.0, 300.0).into()));
    assert_eq!(dest, target(400.0, 300.0));
}

#[test]
fn warm_frosted_blurs_once_reuses_in_backing_and_clears_when_off() {
    use crate::outputs::{Mode, PhysicalProperties, Subpixel};

    let mut renderer = renderer::open_test_software();
    let output = Output::new(
        "TEST-WARM".to_owned(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: String::new(),
            model: String::new(),
            serial_number: String::new(),
        },
    );
    let mode = Mode {
        size: (64, 48).into(),
        refresh: 60_000,
    };
    output.add_mode(mode);
    output.set_preferred(mode);
    output.change_current_state(Some(mode), Some(Transform::Normal), None, None);

    let dark_scrim = crate::overview::backdrop_color(true);
    let light_scrim = crate::overview::backdrop_color(false);
    assert!(!needs_frosted(&renderer, &output, Some(dark_scrim)));
    assert!(!warm_frosted(&mut renderer, &output, Some(dark_scrim)).expect("unpainted warm"));

    let uploaded = Uploaded::default();
    let wallpaper = Wallpaper::default();
    let bounds = Rectangle::from_size((64, 48).into());
    let painted_elements = elements(
        &mut renderer,
        &uploaded,
        &output,
        &wallpaper,
        None,
        bounds,
        None,
    )
    .expect("paint wallpaper");
    assert_eq!(painted_elements.len(), 1);
    assert!(needs_frosted(&renderer, &output, Some(dark_scrim)));

    assert!(warm_frosted(&mut renderer, &output, Some(dark_scrim)).expect("first warm"));
    renderer.flush().expect("flush warmed blur");
    assert!(has_pyramid(&output));
    assert!(!needs_frosted(&renderer, &output, Some(dark_scrim)));
    assert!(
        !warm_frosted(&mut renderer, &output, Some(dark_scrim)).expect("second warm idempotent")
    );
    let info = painted_info(&renderer, &output).expect("painted info after warm");
    let dark_frosted = info.frosted.expect("frosted wallpaper in painted_info");

    // Switching overview scrim (dark -> light) invalidates and re-bakes frosted.
    assert!(needs_frosted(&renderer, &output, Some(light_scrim)));
    assert!(warm_frosted(&mut renderer, &output, Some(light_scrim)).expect("light scrim re-warm"));
    renderer.flush().expect("flush light scrim blur");
    let light_info = painted_info(&renderer, &output).expect("painted info after light warm");
    let light_frosted = light_info.frosted.expect("light frosted present");
    assert_ne!(light_frosted.id, dark_frosted.id);

    let warmed = backing(
        &mut renderer,
        &uploaded,
        Some(light_scrim),
        &output,
        &wallpaper,
        None,
        bounds,
        2,
    )
    .expect("backing after warm")
    .expect("backing present");
    let frosted_id = warmed.frosted.expect("frosted texture present").0;
    assert_eq!(frosted_id, light_frosted.id);
    let repeated = backing(
        &mut renderer,
        &uploaded,
        Some(light_scrim),
        &output,
        &wallpaper,
        None,
        bounds,
        2,
    )
    .expect("repeated backing")
    .expect("backing present");
    assert_eq!(repeated.frosted.expect("frosted kept").0, frosted_id);

    assert!(needs_frosted(&renderer, &output, None));
    assert!(!warm_frosted(&mut renderer, &output, None).expect("clear blur"));
    assert!(!has_pyramid(&output));
    assert!(!needs_frosted(&renderer, &output, None));
    assert!(needs_frosted(&renderer, &output, Some(dark_scrim)));
    assert!(warm_frosted(&mut renderer, &output, Some(dark_scrim)).expect("re-warm after clear"));
    assert!(has_pyramid(&output));
    renderer.flush().expect("flush re-warmed blur");

    forget(&output);
    assert!(!has_pyramid(&output));
    assert!(painted_info(&renderer, &output).is_none());
}

fn test_pyramid_output(name: &str, size: (i32, i32)) -> Output {
    use crate::outputs::{Mode, PhysicalProperties, Subpixel};

    let output = Output::new(
        name.to_owned(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: String::new(),
            model: String::new(),
            serial_number: String::new(),
        },
    );
    let mode = Mode {
        size: size.into(),
        refresh: 60_000,
    };
    output.add_mode(mode);
    output.set_preferred(mode);
    output.change_current_state(Some(mode), Some(Transform::Normal), Some(1.0), None);
    output
}

#[test]
fn wallpaper_upsampled_cache_quantizes_spread_and_caps_lru() {
    let mut renderer = renderer::open_test_software();
    let output = test_pyramid_output("TEST-PYRAMID-LRU", (128, 96));
    let uploaded = Uploaded::default();
    let bounds = Rectangle::from_size((128, 96).into());
    let wp = Wallpaper {
        primary: [0.8, 0.1, 0.1, 1.0],
        ..Wallpaper::default()
    };
    let _ =
        elements(&mut renderer, &uploaded, &output, &wp, None, bounds, None).expect("first paint");
    let t0 = Instant::now();
    let sample = sample_blur(&mut renderer, &output, (4, 0.72), t0)
        .expect("lazy pyramid")
        .expect("sampled");
    assert!(has_pyramid(&output));
    assert_eq!(sample.sharp.size(), (128, 96));
    assert_eq!(sample.blur.size(), (32, 24));
    assert_eq!(upsampled_cache_len(&output), 1);

    // Spread quantization reuses the same LRU texture within a 0.05 bin.
    let same_bin = sample_blur(&mut renderer, &output, (4, 0.71), t0)
        .expect("quantized reuse")
        .expect("sampled");
    assert!(same_bin.blur.same(&sample.blur));
    assert_eq!(upsampled_cache_len(&output), 1);

    // Same-frame second distinct tier fills the second LRU slot without clobbering.
    let half_res = sample_blur(&mut renderer, &output, (3, 0.80), t0)
        .expect("half res")
        .expect("sampled");
    assert_eq!(half_res.blur.size(), (64, 48));
    assert_eq!(upsampled_cache_len(&output), 2);

    for step in 1..=12 {
        let spread = (step as f32 * 0.08).min(1.0);
        let t = t0 + Duration::from_millis(u64::from(step));
        let got = sample_blur(&mut renderer, &output, (3 + (step % 2), spread), t)
            .expect("lru fill")
            .expect("sampled");
        assert!(
            got.blur.size().0 <= 64 && got.blur.size().1 <= 48,
            "upsampled wallpaper must never allocate full-res 128x96 texture: {:?}",
            got.blur.size()
        );
    }
    assert!(upsampled_cache_len(&output) <= MAX_UPSAMPLED_ENTRIES);

    clear_frosted(&output);
    assert!(!has_pyramid(&output));
    assert_eq!(upsampled_cache_len(&output), 0);
}

#[test]
fn wallpaper_upsampled_cache_reuses_in_place_on_clarity_drag_and_expires_after_ttl() {
    let mut renderer = renderer::open_test_software();
    let output = test_pyramid_output("TEST-PYRAMID-TTL", (128, 96));
    let uploaded = Uploaded::default();
    let bounds = Rectangle::from_size((128, 96).into());
    let wp = Wallpaper {
        primary: [0.8, 0.1, 0.1, 1.0],
        ..Wallpaper::default()
    };
    let _ =
        elements(&mut renderer, &uploaded, &output, &wp, None, bounds, None).expect("first paint");
    let t0 = Instant::now();
    let q0 = sample_blur(&mut renderer, &output, (4, 0.95), t0)
        .expect("quarter 0")
        .expect("sampled");
    assert_eq!(q0.blur.size(), (32, 24));
    let count0 = q0.history.count();

    // Subsequent frame at a new spread bin reuses the exact same Texture
    // in place and bumps its history count for damage tracking.
    let t1 = t0 + Duration::from_millis(16);
    let q1 = sample_blur(&mut renderer, &output, (4, 0.60), t1)
        .expect("quarter 1")
        .expect("sampled");
    assert!(
        q1.blur.same(&q0.blur),
        "clarity drag across spread bins must reuse existing upsampled texture in place"
    );
    assert!(
        q1.history.count() > count0,
        "in-place upsample overwrite must bump history count"
    );
    assert_eq!(upsampled_cache_len(&output), 1);

    // Half-res tier (halvings=3 -> halvings=2) also reuses in place.
    let t2 = t1 + Duration::from_millis(16);
    let h0 = sample_blur(&mut renderer, &output, (3, 0.90), t2)
        .expect("half 0")
        .expect("sampled");
    assert_eq!(h0.blur.size(), (64, 48));
    let t3 = t2 + Duration::from_millis(16);
    let h1 = sample_blur(&mut renderer, &output, (2, 0.70), t3)
        .expect("half 1")
        .expect("sampled");
    assert!(h1.blur.same(&h0.blur));
    assert_eq!(upsampled_cache_len(&output), 2);

    // Idle TTL expires upsampled textures past 30 s while keeping the base
    // downsample pyramid resident.
    let deadline = kept_until(&output).expect("ttl deadline");
    assert!(deadline >= t1 + UPSAMPLED_TTL);
    let_go_of_kept(&output, t3 + Duration::from_secs(10));
    assert_eq!(upsampled_cache_len(&output), 2);
    let_go_of_kept(&output, t3 + UPSAMPLED_TTL + Duration::from_secs(1));
    assert_eq!(upsampled_cache_len(&output), 0);
    assert!(kept_until(&output).is_none());
    assert!(has_pyramid(&output));
}

#[test]
fn wallpaper_pyramid_invalidates_on_change_and_skips_during_fade() {
    let mut renderer = renderer::open_test_software();
    let output = test_pyramid_output("TEST-PYRAMID", (128, 96));
    let uploaded = Uploaded::default();
    let bounds = Rectangle::from_size((128, 96).into());
    let t0 = Instant::now();
    let first = Wallpaper {
        primary: [0.8, 0.1, 0.1, 1.0],
        ..Wallpaper::default()
    };
    let _ = elements(
        &mut renderer,
        &uploaded,
        &output,
        &first,
        None,
        bounds,
        None,
    )
    .expect("first paint");
    let _ = sample_blur(&mut renderer, &output, (4, 0.72), t0)
        .expect("rebuild pyramid")
        .expect("sampled");
    assert!(has_pyramid(&output));

    // Changing wallpaper with an active fade invalidates the pyramid and
    // suspends fast-path sampling until the crossfade finishes.
    let second = Wallpaper {
        primary: [0.1, 0.2, 0.8, 1.0],
        ..Wallpaper::default()
    };
    let _ = elements(
        &mut renderer,
        &uploaded,
        &output,
        &second,
        None,
        bounds,
        Some(0.5),
    )
    .expect("fading paint");
    assert!(!has_pyramid(&output));
    assert!(
        painted_info(&renderer, &output)
            .expect("painted info")
            .fading
    );
    assert!(
        sample_blur(&mut renderer, &output, (4, 0.72), t0)
            .expect("fading sample")
            .is_none()
    );

    let _ = elements(
        &mut renderer,
        &uploaded,
        &output,
        &second,
        None,
        bounds,
        None,
    )
    .expect("settled paint");
    assert!(
        !painted_info(&renderer, &output)
            .expect("settled info")
            .fading
    );
    assert!(
        sample_blur(&mut renderer, &output, (4, 0.72), t0)
            .expect("post-fade sample")
            .is_some()
    );
    assert!(has_pyramid(&output));
}

#[test]
fn wallpaper_geometry_matches_exact_physical_mode_at_fractional_scales() {
    use crate::outputs::{Mode, PhysicalProperties, Subpixel};

    let mut renderer = renderer::open_test_software();
    let output = Output::new(
        "DSI-1".to_owned(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: String::new(),
            model: String::new(),
            serial_number: String::new(),
        },
    );
    let mode = Mode {
        size: (1800, 2880).into(),
        refresh: 120_000,
    };
    output.add_mode(mode);
    output.set_preferred(mode);
    for (transform, scale, expected) in [
        (Transform::_90, 1.75, (2880, 1800)),
        (Transform::_270, 2.75, (2880, 1800)),
    ] {
        output.change_current_state(Some(mode), Some(transform), Some(scale), None);
        let bounds = crate::shell::output_area(&output);
        let drawn = elements(
            &mut renderer,
            &Uploaded::default(),
            &output,
            &Wallpaper::default(),
            None,
            bounds,
            None,
        )
        .expect("paint wallpaper");
        assert_eq!(drawn.len(), 1);
        assert_eq!(drawn[0].geometry, Rectangle::from_size(expected.into()));
    }
}

#[test]
fn released_picture_keeps_painted_identity_and_preserves_drawn_on_change() {
    let mut renderer = renderer::open_test_software();
    let output = test_pyramid_output("TEST-RELEASE", (64, 48));
    let uploaded = Uploaded::default();
    let bounds = Rectangle::from_size((64, 48).into());
    let picture = Arc::new(Picture::new(8, 8, vec![0xFF; 8 * 8 * 4]));
    let zoomed = Wallpaper {
        placement: Placement::Zoomed,
        ..Wallpaper::default()
    };

    let drawn = elements(
        &mut renderer,
        &uploaded,
        &output,
        &zoomed,
        Some(&picture),
        bounds,
        None,
    )
    .expect("initial paint");
    assert_eq!(drawn.len(), 1);
    assert!(uploaded.has_texture());
    assert!(is_painted(
        &output,
        renderer.device(),
        &zoomed,
        &picture,
        bounds
    ));
    let first_id = painted_info(&renderer, &output)
        .expect("painted info")
        .desktop;

    picture.release_pixels();
    uploaded.clear();
    assert!(!uploaded.has_texture());
    assert!(is_painted(
        &output,
        renderer.device(),
        &zoomed,
        &picture,
        bounds
    ));

    // Unchanged paint skips uploading even after pixels and Uploaded are cleared.
    let reused = elements(
        &mut renderer,
        &uploaded,
        &output,
        &zoomed,
        Some(&picture),
        bounds,
        None,
    )
    .expect("reused paint");
    assert_eq!(reused.len(), 1);
    assert_eq!(
        painted_info(&renderer, &output)
            .expect("painted info")
            .desktop,
        first_id
    );
    assert!(!uploaded.has_texture());

    // Changing placement before async reload completes keeps prior drawn.now intact.
    let scaled = Wallpaper {
        placement: Placement::Scaled,
        ..Wallpaper::default()
    };
    assert!(!is_painted(
        &output,
        renderer.device(),
        &scaled,
        &picture,
        bounds
    ));
    let preserved = elements(
        &mut renderer,
        &uploaded,
        &output,
        &scaled,
        Some(&picture),
        bounds,
        None,
    )
    .expect("needs reload keeps prior texture");
    assert_eq!(preserved.len(), 1);
    assert_eq!(
        painted_info(&renderer, &output)
            .expect("painted info")
            .desktop,
        first_id
    );
    assert!(!uploaded.has_texture());
}

#[test]
fn wallpaper_pyramid_serves_frost2_half_gaussian_and_frost3_quarter_kawase() {
    let mut renderer = renderer::open_test_software();
    let output = test_pyramid_output("TEST-PYRAMID-TIERS", (128, 96));
    let uploaded = Uploaded::default();
    let bounds = Rectangle::from_size((128, 96).into());
    let wp = Wallpaper {
        primary: [0.2, 0.4, 0.7, 1.0],
        ..Wallpaper::default()
    };
    let _ = elements(&mut renderer, &uploaded, &output, &wp, None, bounds, None).expect("paint");
    let t0 = Instant::now();

    let frost2 = meridian_renderer::glass::thinned(2, 0.25, 1.75);
    assert!(meridian_renderer::glass::is_half_gaussian(
        frost2.0, frost2.1
    ));
    let bar_sample = sample_blur(&mut renderer, &output, frost2, t0)
        .expect("frost 2 half gaussian")
        .expect("sampled");
    assert_eq!(bar_sample.blur.size(), (64, 48));

    let frost3 = meridian_renderer::glass::thinned(3, 0.25, 1.75);
    assert_eq!(frost3.0, 4);
    let menu_sample = sample_blur(&mut renderer, &output, frost3, t0)
        .expect("frost 3 kawase")
        .expect("sampled");
    assert_eq!(menu_sample.blur.size(), (32, 24));

    // A spread right above FULL_RES_GAUSSIAN_MAX_SIGMA clamps above the
    // half-res threshold instead of rounding down and failing validation.
    let edge_sigma = meridian_renderer::glass::FULL_RES_GAUSSIAN_MAX_SIGMA + 0.01;
    let edge_sample = sample_blur(
        &mut renderer,
        &output,
        (0, edge_sigma),
        t0 + Duration::from_millis(16),
    )
    .expect("edge half gaussian")
    .expect("sampled");
    assert_eq!(edge_sample.blur.size(), (64, 48));
}
