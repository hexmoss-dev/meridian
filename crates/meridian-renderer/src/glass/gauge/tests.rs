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
    let grey = lightness(&[[0.22, 0.22, 0.22, 1.0]], 1.0, false);
    assert!((120..=136).contains(&grey), "{grey}");
    let half = lightness(&[[0.0, 0.0, 0.0, 1.0], [1.0; 4]], 1.0, false);
    assert_eq!(half, 128, "black beside white");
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
    assert_eq!(lightness(&[[0.25, 0.25, 0.25, 1.0]], 0.25, true), 255);
    assert_eq!(lightness(&[[0.20, 0.20, 0.20, 1.0]], 0.20, true), 255);
    assert_eq!(
        tint(&[[0.25, 0.25, 0.25, 1.0]], 0.25, true),
        [255, 255, 255]
    );
    assert_eq!(
        tint(&[[0.20, 0.20, 0.20, 1.0]], 0.20, true),
        [255, 255, 255]
    );
    // Pure red has higher weight in BT.2020 (0.2627) than Rec.709 (0.2126).
    let red_bt2020 = lightness(&[[0.20, 0.0, 0.0, 1.0]], 0.20, true);
    let red_rec709 = lightness(&[[0.20, 0.0, 0.0, 1.0]], 0.20, false);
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
    for dt_ms in [10_u64, 25, 50, 80, 99] {
        let shade = (dt_ms as f32) / 100.0;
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
            start + Duration::from_millis(95),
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
