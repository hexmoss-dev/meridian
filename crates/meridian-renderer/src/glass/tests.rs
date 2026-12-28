use super::*;

#[test]
fn evened_areas_halve_evenly_and_stay_on_the_output() {
    let output = Rectangle::from_size((800, 500).into());
    let area = evened(Rectangle::new((5, 7).into(), (100, 30).into()), 16, output);
    assert_eq!(area.size, (112, 32).into());
    assert!(output.contains_rect(area));

    let at_edge = evened(Rectangle::new((780, 0).into(), (20, 20).into()), 16, output);
    assert_eq!(at_edge, Rectangle::new((768, 0).into(), (32, 32).into()));
}

#[test]
fn clearer_glass_is_halved_fewer_times_and_spreads_less() {
    let near = |(halvings, spread): (u32, f32), wanted: (u32, f32)| {
        halvings == wanted.0 && (spread - wanted.1).abs() < 1e-4
    };
    assert!(near(thinned(4, 0.0, 1.0), (4, 1.0)));
    assert!(near(thinned(3, 0.0, 1.0), (3, 1.0)));
    let mid_drop = CLEAREST * 0.5 * (0.42 + 0.58 * 0.5);
    let mid_bar_sigma = (GAUSSIAN_AT_ONE * 2f64.powf(3.0 - mid_drop - 1.0)) as f32;
    assert!((3.2..=4.0).contains(&mid_bar_sigma));
    assert!(near(thinned(3, 0.5, 1.0), (0, mid_bar_sigma)));
    // Card (frost = 4) at clarity = 0.5 has logical_halvings ~2.72 >= 2.4 so it stays on Dual Kawase.
    assert_eq!(thinned(4, 0.5, 1.0).0, 3);
    // At 1.75x and 2x scale, default clarity = 0.25 keeps frost = 3 on Dual Kawase
    // (halvings = 4, quarter-res pyramid) while frost = 2 uses half-res Gaussian.
    for scale in [1.75, 2.0] {
        let menu_default = thinned(3, 0.25, scale);
        assert_eq!(
            menu_default.0, 4,
            "frost=3 clarity=0.25 scale={scale}: expected Kawase halvings=4, got {menu_default:?}"
        );
        let pill_default = thinned(2, 0.25, scale);
        assert!(
            is_half_gaussian(pill_default.0, pill_default.1),
            "frost=2 clarity=0.25 scale={scale}: expected HalfGaussian, got {pill_default:?}"
        );
    }
    assert!(!is_half_gaussian(
        thinned(2, 0.25, 1.0).0,
        thinned(2, 0.25, 1.0).1
    ));
    assert!(near(thinned(3, 0.5, 2.0), (0, mid_bar_sigma * 2.0)));
    assert!(is_half_gaussian(
        thinned(3, 0.5, 2.0).0,
        thinned(3, 0.5, 2.0).1
    ));
    assert_eq!(thinned(4, 0.5, 2.0).0, 4);
    // At clarity = 1.0, both frost = 3 and frost = 4 reach crystal Gaussian
    // blur across 1x and HiDPI scales, while frost = 2 stays crisp (~2.06 logical px)
    // at default clarity = 0.25 so curved bevel refraction reads cleanly.
    let clear_card_logical = GAUSSIAN_AT_ONE * 2f64.powf(4.0 - CLEAREST - 1.0);
    let clear_bar_logical = GAUSSIAN_AT_ONE * 2f64.powf(3.0 - CLEAREST - 1.0);
    assert!((1.1..=1.6).contains(&clear_card_logical));
    for scale in [1.0, 1.75, 2.0] {
        let card = thinned(4, 1.0, scale);
        let bar = thinned(3, 1.0, scale);
        let pill_default = thinned(2, 0.25, scale);
        let pill_clear = thinned(2, 1.0, scale);
        assert!(
            near(card, (0, (clear_card_logical * scale) as f32)),
            "frost=4 scale={scale}: got {card:?}"
        );
        assert!(
            near(bar, (0, (clear_bar_logical * scale) as f32)),
            "frost=3 scale={scale}: got {bar:?}"
        );
        assert_eq!(pill_default.0, 0);
        let pill_logical = f64::from(pill_default.1) / scale;
        assert!(
            (1.5..=2.5).contains(&pill_logical),
            "frost=2 clarity=0.25 scale={scale}: logical sigma {pill_logical:.2} outside 1.5..=2.5"
        );
        assert!(
            near(pill_clear, (0, (MIN_SIGMA * scale) as f32)),
            "frost=2 clarity=1.0 scale={scale}: got {pill_clear:?}"
        );
    }
    // Never drops below the minimum full-res Gaussian deviation.
    assert!(near(thinned(1, 1.0, 1.0), (0, MIN_SIGMA as f32)));
    assert!(near(thinned(4, 3.0, 1.0), (0, clear_card_logical as f32)));
    // HiDPI scales add log2(scale) halvings so logical blur stays matched.
    assert!(near(thinned(3, 0.0, 2.0), (4, 1.0)));
    assert!(reach(0, 2.5) >= 8);
    assert!(reach(0, 7.0) > reach(0, 4.0));
    assert!(reach(0, 12.0) < reach(4, 0.7));
    assert!(reach(3, 1.0) >= 32);
    assert!(reach(4, 1.0) >= 68);
    assert!(reach(5, 1.0) >= 140);
    assert!(reach(4, 0.5) < reach(4, 1.0));
    assert!(near(thinned(0, 0.0, 1.0), (0, 0.0)));
    assert!(near(thinned(0, 0.5, 2.0), (0, 0.0)));
    assert!(near(thinned(0, 1.0, 2.0), (0, 0.0)));
    assert_eq!(reach(0, 0.0), 0);
}

#[test]
fn kawase_to_gaussian_handoff_stays_monotonic_across_scales() {
    // Approximate physical sigma: Kawase doubles per halving around
    // ~2.15 px at (2, 0.5); verify reach and logical blur never jump up
    // across Dual Kawase -> half-res Gaussian -> full-res Gaussian.
    let approx_logical_sigma = |(halvings, spread): (u32, f32), scale: f64| -> f64 {
        if halvings == 0 {
            f64::from(spread) / scale
        } else {
            let eff_h = f64::from(halvings) + f64::from(spread).log2();
            (2.15 * 2f64.powf(eff_h - 1.0)) / scale
        }
    };
    for frost in [3, 4] {
        for scale in [1.0, 1.75, 2.0] {
            let mut prev_sigma = f64::INFINITY;
            let mut prev_reach = i32::MAX;
            let mut saw_kawase = false;
            let mut saw_half_gaussian = false;
            let mut saw_full_gaussian = false;
            for step in 0..=100 {
                let clarity = f64::from(step) / 100.0;
                let (halvings, spread) = thinned(frost, clarity, scale);
                saw_kawase |= halvings > 0;
                saw_half_gaussian |= halvings == 0 && spread > FULL_RES_GAUSSIAN_MAX_SIGMA;
                saw_full_gaussian |= halvings == 0 && spread <= FULL_RES_GAUSSIAN_MAX_SIGMA;
                let sigma = approx_logical_sigma((halvings, spread), scale);
                let r = reach(halvings, spread);
                assert!(
                    sigma <= prev_sigma + 0.06,
                    "frost={frost} scale={scale} c={clarity:.2}: sigma jumped {prev_sigma:.3} -> {sigma:.3} ({halvings}, {spread})"
                );
                assert!(
                    r <= prev_reach,
                    "frost={frost} scale={scale} c={clarity:.2}: reach jumped {prev_reach} -> {r} ({halvings}, {spread})"
                );
                prev_sigma = sigma;
                prev_reach = r;
            }
            assert!(
                saw_kawase && saw_half_gaussian && saw_full_gaussian,
                "frost={frost} scale={scale}: kawase={saw_kawase} half_g={saw_half_gaussian} full_g={saw_full_gaussian}"
            );
        }
    }
}

#[test]
fn an_output_too_small_to_even_takes_all_of_it() {
    let output = Rectangle::from_size((50, 50).into());
    let area = evened(output, 64, output);
    assert_eq!(area, output);
}

#[test]
fn blur_unit_locks_half_gaussian_and_pyramid_boundaries() {
    assert_eq!(blur_unit(0, 0.0), 1);
    assert_eq!(blur_unit(0, 2.5), 1);
    assert_eq!(blur_unit(0, 3.0), 1);
    assert_eq!(blur_unit(0, 3.5), 2);
    assert_eq!(blur_unit(0, 6.2), 2);
    assert_eq!(blur_unit(0, 8.0), 2);
    assert_eq!(blur_unit(1, 1.0), 2);
    assert_eq!(blur_unit(3, 0.7), 8);
    assert_eq!(blur_unit(4, 0.72), 16);
}
