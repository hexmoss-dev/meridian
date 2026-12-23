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
    assert_eq!(lightness(&[[1.0; 4]]), 255);
    assert_eq!(lightness(&[[0.0, 0.0, 0.0, 1.0]]), 0);
    let grey = lightness(&[[0.22, 0.22, 0.22, 1.0]]);
    assert!((120..=136).contains(&grey), "{grey}");
    let half = lightness(&[[0.0, 0.0, 0.0, 1.0], [1.0; 4]]);
    assert_eq!(half, 128, "black beside white");
}

#[test]
fn a_header_s_tint_is_its_own_colour_past_what_is_on_it() {
    // #242424 in light, a white title and a blue button among it.
    let header = [0.0134, 0.0134, 0.0134, 1.0];
    let mut texels = vec![header; 7];
    texels.push([1.0; 4]);
    texels.push([0.0, 0.1, 0.9, 1.0]);
    assert_eq!(tint(&texels), [36, 36, 36]);
    assert_eq!(tint(&[]), [0, 0, 0]);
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
