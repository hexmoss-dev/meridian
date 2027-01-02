use super::*;

#[test]
fn a_wide_bar_is_halved_down_to_a_few_texels() {
    let bar = Size::from((1200, 120));
    assert_eq!(halvings(bar), 6);
    assert_eq!(backdrop_size(bar), Size::from((128, 32)));
    assert_eq!(halvings(backdrop_size(bar)), 2);
    let small = Size::from((4, 4));
    assert_eq!(halvings(small), 1);
    assert_eq!(backdrop_size(small), small);
}

#[test]
fn backdrop_size_caps_longest_side_and_preserves_thin_strips() {
    assert_eq!(backdrop_size((2880, 1800).into()), (128, 80).into());
    assert_eq!(backdrop_size((2880, 32).into()), (128, 32).into());
    assert_eq!(backdrop_size((1920, 12).into()), (128, 12).into());
    assert_eq!(backdrop_size((32, 2880).into()), (32, 128).into());
    assert_eq!(backdrop_size((64, 64).into()), (64, 64).into());
}

#[test]
fn mid_grey_in_light_is_judged_about_half_as_light_as_white() {
    assert_eq!(lightness(&[[1.0; 4]], 1.0, false), 255);
    assert_eq!(lightness(&[[0.0, 0.0, 0.0, 1.0]], 1.0, false), 0);
    let mid = 0.22_f32.powf(1.0 / 2.2);
    let grey = lightness(&[[mid, mid, mid, 1.0]], 1.0, false);
    assert!((120..=136).contains(&grey), "{grey}");
    let half = lightness(&[[0.0, 0.0, 0.0, 1.0], [1.0; 4]], 1.0, false);
    assert_eq!(half, 128, "black beside white");

    // A 60/40 white+black split sits at mean 153 inside the deadband; the
    // variance bias resolves it to dark glass without disturbing uniform gray
    // or predominantly white pages.
    let mut split_60_40 = vec![[1.0; 4]; 6];
    split_60_40.extend(vec![[0.0, 0.0, 0.0, 1.0]; 4]);
    assert!(
        lightness(&split_60_40, 1.0, false) <= LIGHT_INK_THRESHOLD,
        "60/40 split should resolve out of the deadband into dark glass"
    );
    let uniform_mid = 152.0_f32 / 255.0;
    assert_eq!(
        lightness(
            &[[uniform_mid, uniform_mid, uniform_mid, 1.0]; 10],
            1.0,
            false
        ),
        152
    );
    let mut mostly_white = vec![[1.0; 4]; 17];
    mostly_white.extend(vec![[0.0, 0.0, 0.0, 1.0]; 3]);
    assert!(lightness(&mostly_white, 1.0, false) >= 210);
}

#[test]
fn a_header_s_tint_is_its_own_colour_past_what_is_on_it() {
    // #242424 in light, a white title and a blue button among it.
    let header = [0.0134, 0.0134, 0.0134, 1.0];
    let mut texels = vec![header; 7];
    texels.push([1.0; 4]);
    texels.push([0.0, 0.1, 0.9, 1.0]);
    assert_eq!(tint(&texels, 1.0, false), [36, 36, 36]);
    assert_eq!(tint(&[], 1.0, false), [0, 0, 0]);
}

fn read_gauge(
    renderer: &mut Renderer,
    gauge: &mut Gauge,
    below: &[OutputElement],
    clear: [f32; 4],
    now: Instant,
) -> [u8; 3] {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if let Some(reading) = gauge.measure(renderer, below, clear, now) {
            return reading;
        }
        assert!(Instant::now() < deadline, "gauge readback timed out");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn large_gauge_downscales_backdrop_while_keeping_physical_area() {
    let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
    let area = Rectangle::from_size((2880, 1800).into());
    let gauge = Gauge::new(&mut gpu.renderer, area, Measure::Light).expect("gauge");
    assert_eq!(gauge.area(), area);
    let (behind, _) = gauge.backdrop.behind();
    assert_eq!(behind.size(), (128, 80));
    assert!(behind.size().0 <= 128 && behind.size().1 <= 128);
    assert_eq!(gauge.backdrop.halvings, 2);
    assert_eq!(gauge.backdrop.smallest().size(), (32, 20));
}

#[test]
fn light_gauge_measures_dark_light_and_partial_updates_at_full_area() {
    use crate::scene::{Draw, Element, Id};

    let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
    let area = Rectangle::from_size((2880, 1800).into());
    let mut gauge = Gauge::new(&mut gpu.renderer, area, Measure::Light).expect("gauge");
    let solid = |id, rect, color| Element::new(id, rect, Draw::Solid(color));
    let (bg_id, panel_id) = (Id::new(), Id::new());
    let start = Instant::now();
    let mut sample = |below: &[OutputElement], dt_ms| {
        read_gauge(
            &mut gpu.renderer,
            &mut gauge,
            below,
            [0.0; 4],
            start + Duration::from_millis(dt_ms),
        )[0]
    };

    let dark = solid(bg_id, area, [0.0, 0.0, 0.0, 1.0]);
    let light = sample(&[dark], 0);
    assert!(light <= 2, "expected dark reading, got {light}");

    let white_bg = solid(bg_id, area, [1.0, 1.0, 1.0, 1.0]);
    let light = sample(std::slice::from_ref(&white_bg), 150);
    assert!(light >= 253, "expected light reading, got {light}");

    let right_half = solid(
        panel_id,
        Rectangle::new((1440, 0).into(), (1440, 1800).into()),
        [0.0, 0.0, 0.0, 1.0],
    );
    let light = sample(&[right_half.clone(), white_bg.clone()], 300);
    assert!(
        (118..=138).contains(&light),
        "expected half-lit reading after right-half partial update, got {light}"
    );

    let unaligned = solid(
        Id::new(),
        Rectangle::new((100, 100).into(), (1300, 1600).into()),
        [0.0, 0.0, 0.0, 1.0],
    );
    let light = sample(&[unaligned, right_half, white_bg], 450);
    assert!(
        light < 64,
        "expected mostly dark reading after unaligned partial update, got {light}"
    );
}

#[test]
fn tint_gauge_measures_thin_strip_without_crushing_height() {
    use crate::scene::{Draw, Element, Id};

    let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
    let area = Rectangle::from_size((2880, 32).into());
    let mut gauge = Gauge::new(&mut gpu.renderer, area, Measure::Tint).expect("gauge");
    assert_eq!(gauge.area(), area);
    assert_eq!(gauge.backdrop.behind().0.size(), (128, 32));
    assert_eq!(gauge.backdrop.smallest().size(), (32, 8));

    let header = [0.25_f32, 0.05, 0.5, 1.0];
    let expected = [64_u8, 13, 128];
    let accent = Element::new(
        Id::new(),
        Rectangle::new((0, 0).into(), (200, 32).into()),
        Draw::Solid([1.0, 1.0, 1.0, 1.0]),
    );
    let bar = Element::new(Id::new(), area, Draw::Solid(header));
    let reading = read_gauge(
        &mut gpu.renderer,
        &mut gauge,
        &[accent, bar],
        [0.0; 4],
        Instant::now(),
    );
    for (got, want) in reading.iter().zip(expected) {
        assert!(
            got.abs_diff(want) <= 4,
            "expected tint near {expected:?}, got {reading:?}"
        );
    }
}

#[test]
fn gauge_idle_due_is_none_once_backdrop_settles() {
    use crate::scene::{Draw, Element, Id};

    let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
    let area = Rectangle::from_size((256, 128).into());
    let mut gauge = Gauge::new(&mut gpu.renderer, area, Measure::Light).expect("gauge");
    let bg = Element::new(Id::new(), area, Draw::Solid([0.8, 0.8, 0.8, 1.0]));
    let start = Instant::now();
    let light = read_gauge(
        &mut gpu.renderer,
        &mut gauge,
        std::slice::from_ref(&bg),
        [0.0; 4],
        start,
    )[0];
    assert!(light >= 200, "expected bright reading, got {light}");
    assert_eq!(
        gauge.due(),
        None,
        "settled gauge must not schedule idle frames when backdrop is unchanged"
    );
    assert_eq!(
        gauge.measure(
            &mut gpu.renderer,
            std::slice::from_ref(&bg),
            [0.0; 4],
            start + Duration::from_millis(500),
        ),
        None
    );
    assert_eq!(gauge.due(), None);
}

#[test]
fn hdr_gauge_normalizes_sdr_white_at_800_and_1000_nits() {
    use crate::{
        color::Description,
        scene::{Draw, Element, Id},
    };

    // Unit-level HDR normalization: 800-nit (white = 0.25) and 1000-nit (white = 0.20).
    let enc_800 = 0.25_f32.powf(1.0 / 2.2);
    let enc_1000 = 0.20_f32.powf(1.0 / 2.2);
    assert_eq!(
        lightness(&[[enc_800, enc_800, enc_800, 1.0]], 0.25, true),
        255
    );
    assert_eq!(
        lightness(&[[enc_1000, enc_1000, enc_1000, 1.0]], 0.20, true),
        255
    );
    assert_eq!(
        tint(&[[0.25, 0.25, 0.25, 1.0]], 0.25, true),
        [255, 255, 255]
    );
    assert_eq!(
        tint(&[[0.20, 0.20, 0.20, 1.0]], 0.20, true),
        [255, 255, 255]
    );
    // Pure red has higher weight in BT.2020 (0.2627) than Rec.709 (0.2126).
    let red_bt2020 = lightness(&[[enc_1000, 0.0, 0.0, 1.0]], 0.20, true);
    let red_rec709 = lightness(&[[enc_1000, 0.0, 0.0, 1.0]], 0.20, false);
    assert!(
        red_bt2020 > red_rec709,
        "BT.2020 luminance should weight red higher than Rec.709: {red_bt2020} vs {red_rec709}"
    );

    let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
    let area = Rectangle::from_size((256, 64).into());
    for (peak, expected_white) in [(800.0_f64, 0.25_f32), (1000.0_f64, 0.20_f32)] {
        let target = Target::of(Description::hdr(0.0, peak, 200.0));
        assert!((target.white() - expected_white).abs() < 1e-4);
        let mut gauge =
            Gauge::for_target(&mut gpu.renderer, area, Measure::Light, &target).expect("hdr gauge");
        assert!(gauge.matches_target(&target));
        assert!(!gauge.matches_target(&Target::SDR));
        assert_eq!(
            gauge.backdrop.behind().0.format().fourcc,
            DrmFourcc::Abgr16161616f as u32,
            "HDR gauge backdrop must allocate FP16"
        );
        let white_sdr = target.color([1.0, 1.0, 1.0, 1.0]);
        let bg = Element::new(Id::new(), area, Draw::Solid(white_sdr));
        let light = read_gauge(
            &mut gpu.renderer,
            &mut gauge,
            std::slice::from_ref(&bg),
            [0.0; 4],
            Instant::now(),
        )[0];
        assert!(
            light >= 253,
            "HDR {peak}-nit white SDR window must gauge near 255 (>= 158), got {light}"
        );
    }
}

#[test]
fn gauge_skips_gpu_draws_within_every_and_retargets_area_in_place() {
    use crate::scene::{Draw, Element, Id};

    assert_eq!(EVERY, Duration::from_millis(33));
    let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
    let area = Rectangle::from_size((1200, 120).into());
    let mut gauge = Gauge::new(&mut gpu.renderer, area, Measure::Light).expect("gauge");
    let bg_id = Id::new();
    let start = Instant::now();
    let dark = Element::new(bg_id, area, Draw::Solid([0.0, 0.0, 0.0, 1.0]));
    let first = read_gauge(
        &mut gpu.renderer,
        &mut gauge,
        std::slice::from_ref(&dark),
        [0.0; 4],
        start,
    )[0];
    assert!(first <= 2);
    let draws_after_first = gauge.backdrop.history.count();
    let initial_tex = gauge.backdrop.behind().0.clone();

    // Changing content inside EVERY must not run GPU draws, while scheduling a wake at start + EVERY.
    for dt_ms in [5_u64, 12, 20, 32] {
        let shade = (dt_ms as f32) / 33.0;
        let bright = Element::new(bg_id, area, Draw::Solid([shade, shade, shade, 1.0]));
        assert_eq!(
            gauge.measure(
                &mut gpu.renderer,
                std::slice::from_ref(&bright),
                [0.0; 4],
                start + Duration::from_millis(dt_ms),
            ),
            None
        );
        assert_eq!(
            gauge.backdrop.history.count(),
            draws_after_first,
            "dt={dt_ms} ms must skip GPU backdrop draws inside EVERY"
        );
        assert_eq!(gauge.due(), Some(start + EVERY));
    }

    // Retargeting to an animated width with identical downscaled size (128x32)
    // must keep the texture and cadence throttle intact.
    let animated = Rectangle::new((20, 0).into(), (1160, 120).into());
    assert!(gauge.set_area(animated));
    assert_eq!(gauge.area(), animated);
    assert!(gauge.backdrop.behind().0.same(&initial_tex));
    assert_eq!(gauge.due(), Some(start + EVERY));

    let white = Element::new(bg_id, animated, Draw::Solid([1.0, 1.0, 1.0, 1.0]));
    assert_eq!(
        gauge.measure(
            &mut gpu.renderer,
            std::slice::from_ref(&white),
            [0.0; 4],
            start + Duration::from_millis(30),
        ),
        None
    );
    assert_eq!(gauge.backdrop.history.count(), draws_after_first);

    // Once EVERY elapses, a single draw + readback picks up the latest content.
    let updated = read_gauge(
        &mut gpu.renderer,
        &mut gauge,
        std::slice::from_ref(&white),
        [0.0; 4],
        start + EVERY,
    )[0];
    assert!(updated >= 253, "expected white after EVERY, got {updated}");
    assert_eq!(gauge.backdrop.history.count(), draws_after_first + 1);
    assert_eq!(gauge.due(), None);
}

#[test]
fn gauge_poll_ready_harvests_without_measure_and_separates_next_measure_due() {
    use crate::scene::{Draw, Element, Id};

    let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
    let area = Rectangle::from_size((128, 64).into());
    let mut gauge = Gauge::new(&mut gpu.renderer, area, Measure::Light).expect("gauge");
    let bg_id = Id::new();
    let white = Element::new(bg_id, area, Draw::Solid([1.0, 1.0, 1.0, 1.0]));
    let start = Instant::now();

    assert_eq!(
        gauge.measure(
            &mut gpu.renderer,
            std::slice::from_ref(&white),
            [0.0; 4],
            start,
        ),
        None
    );
    assert!(gauge.reading_seq().is_some());
    assert_eq!(gauge.next_measure_due(), None);

    let deadline = Instant::now() + Duration::from_secs(2);
    let light = loop {
        if let Some([light, ..]) = gauge.poll_ready() {
            break light;
        }
        assert!(Instant::now() < deadline, "poll_ready timed out");
        std::thread::sleep(Duration::from_millis(2));
    };
    assert!(light >= 253, "expected white from poll_ready, got {light}");
    assert_eq!(gauge.reading_seq(), None);
    assert_eq!(gauge.next_measure_due(), None);

    let black = Element::new(bg_id, area, Draw::Solid([0.0, 0.0, 0.0, 1.0]));
    assert_eq!(
        gauge.measure(
            &mut gpu.renderer,
            std::slice::from_ref(&black),
            [0.0; 4],
            start + Duration::from_millis(10),
        ),
        None
    );
    assert_eq!(gauge.next_measure_due(), Some(start + EVERY));
}

#[test]
fn light_gauge_matches_across_checkerboard_and_macro_split_spatial_frequencies() {
    use crate::{
        geometry::Transform,
        scene::{Draw, Element, Id, Sampled},
    };

    let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
    let area = Rectangle::from_size((128, 64).into());
    let mut bytes = Vec::with_capacity(128 * 64 * 4);
    for y in 0..64u32 {
        for x in 0..128u32 {
            let white = ((x / 2) + (y / 2)).is_multiple_of(2);
            let v = if white { 255u8 } else { 0u8 };
            bytes.extend_from_slice(&[v, v, v, 255]);
        }
    }
    let tex = gpu
        .renderer
        .import_memory(
            &bytes,
            u32::from_le_bytes(*b"AB24"),
            (128, 64),
            128 * 4,
            false,
        )
        .expect("checkerboard uploads");
    let checker_el = Element::new(
        Id::new(),
        area,
        Draw::Texture(Sampled {
            image: tex,
            src: Rectangle::from_size((128.0, 64.0).into()),
            transform: Transform::Normal,
            content: None,
        }),
    );
    let mut checker_gauge = Gauge::new(&mut gpu.renderer, area, Measure::Light).expect("gauge");
    let checker = read_gauge(
        &mut gpu.renderer,
        &mut checker_gauge,
        &[checker_el],
        [0.0; 4],
        Instant::now(),
    )[0];

    let left = Element::new(
        Id::new(),
        Rectangle::new((0, 0).into(), (64, 64).into()),
        Draw::Solid([1.0, 1.0, 1.0, 1.0]),
    );
    let right = Element::new(
        Id::new(),
        Rectangle::new((64, 0).into(), (64, 64).into()),
        Draw::Solid([0.0, 0.0, 0.0, 1.0]),
    );
    let mut split_gauge = Gauge::new(&mut gpu.renderer, area, Measure::Light).expect("gauge");
    let macro_split = read_gauge(
        &mut gpu.renderer,
        &mut split_gauge,
        &[left, right],
        [0.0; 4],
        Instant::now(),
    )[0];

    assert!(
        checker.abs_diff(macro_split) <= 14,
        "50/50 checkerboard ({checker}) and macro split ({macro_split}) must agree perceptually without +58-point linear distortion"
    );
    assert!(
        checker <= 138 && macro_split <= 138,
        "50/50 white+black splits must resolve to dark glass (<= 138): checker={checker}, macro_split={macro_split}"
    );
}

#[test]
fn light_gauge_emits_immediately_when_crossing_polarity_threshold_within_step() {
    use crate::scene::{Draw, Element, Id};

    let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
    let area = Rectangle::from_size((128, 64).into());
    let mut gauge = Gauge::new(&mut gpu.renderer, area, Measure::Light).expect("gauge");
    let bg_id = Id::new();
    let start = Instant::now();
    let solid = |v: u8| {
        let f = f32::from(v) / 255.0;
        Element::new(bg_id, area, Draw::Solid([f, f, f, 1.0]))
    };

    let first = read_gauge(
        &mut gpu.renderer,
        &mut gauge,
        &[solid(162)],
        [0.0; 4],
        start,
    )[0];
    assert_eq!(first, 162);

    // Delta is 5 (< STEP = 6), but crosses DARK_INK_THRESHOLD (166): must emit immediately.
    let crossed_up = read_gauge(
        &mut gpu.renderer,
        &mut gauge,
        &[solid(167)],
        [0.0; 4],
        start + EVERY,
    )[0];
    assert_eq!(crossed_up, 167);
    assert_eq!(gauge.due(), None);

    // Move into deadband at 141, then cross LIGHT_INK_THRESHOLD (138) by delta 5 (< STEP = 6).
    let in_band = read_gauge(
        &mut gpu.renderer,
        &mut gauge,
        &[solid(141)],
        [0.0; 4],
        start + 2 * EVERY,
    )[0];
    assert_eq!(in_band, 141);

    let crossed_down = read_gauge(
        &mut gpu.renderer,
        &mut gauge,
        &[solid(136)],
        [0.0; 4],
        start + 3 * EVERY,
    )[0];
    assert_eq!(crossed_down, 136);
    assert_eq!(gauge.due(), None);
}

#[test]
fn gauge_tags_reduction_textures_under_gauge_backdrop_not_blur() {
    let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
    let area = Rectangle::from_size((256, 64).into());
    let _light = Gauge::new(&mut gpu.renderer, area, Measure::Light).expect("light gauge");
    let _tint = Gauge::new(&mut gpu.renderer, area, Measure::Tint).expect("tint gauge");

    let (held, _) = gpu.renderer.gpu_memory();
    assert!(
        held.iter().all(|bucket| bucket.what != "blur"),
        "gauge reduction textures must not be accounted under blur: {held:?}"
    );
    assert!(
        held.iter()
            .any(|bucket| bucket.what == "gauge backdrop" && bucket.textures > 2),
        "expected gauge input and reduction textures under gauge backdrop: {held:?}"
    );
}
