use super::*;

#[test]
fn the_named_accents_are_nearest_to_themselves() {
    for (index, preset) in NAMED.iter().enumerate() {
        assert_eq!(nearest(&NAMED, preset.color), index, "{}", preset.name);
    }
    assert_eq!(NAMED[nearest(&NAMED, 0x808080)].name, "slate");
    assert_eq!(NAMED[nearest(&NAMED, 0x3584e4)].name, "blue");
    assert_eq!(NAMED[nearest(&NAMED, 0xe0664f)].name, "orange");
}

#[test]
fn other_toolkits_are_told_an_accent_they_know() {
    let names: Vec<(&str, &str)> = NAMED
        .iter()
        .map(|preset| (preset.name, told(preset.name)))
        .collect();
    assert_eq!(
        names,
        [
            ("teal", "teal"),
            ("blue", "blue"),
            ("violet", "purple"),
            ("pink", "pink"),
            ("orange", "orange"),
            ("amber", "yellow"),
            ("green", "green"),
            ("slate", "slate"),
        ]
    );
    assert_eq!(nearest_known(0x808080), "slate");
    assert_eq!(nearest_known(0x7856d8), "purple");
    assert_eq!(told("unknown"), "teal");
}

#[test]
fn white_text_reads_on_the_named_accents() {
    for preset in &NAMED {
        assert_eq!(foreground(preset.color), "#ffffff", "{}", preset.name);
    }
    assert_eq!(foreground(0xffee00), "rgba(0, 0, 0, 0.8)");
}

fn near(first: u32, second: u32) -> bool {
    first
        .to_be_bytes()
        .iter()
        .zip(second.to_be_bytes())
        .all(|(first, second)| first.abs_diff(second) <= 2)
}

#[test]
fn greys_lean_towards_the_accent_s_hue() {
    let teal = named("teal");
    assert!(near(grey(teal, 0.976, 0.0042), 0xf4f8f8));
    assert!(near(grey(teal, 0.204, 0.0076), 0x131818));
    let (_, _, slate) = Oklab::of(grey(named("slate"), 0.5, 0.02)).lch();
    let (_, _, wanted) = Oklab::of(named("slate")).lch();
    assert!(hue_distance(slate, wanted) < 0.05);
}

fn assert_tone_ramp(tones: IconTones, source: u32, label: &str) {
    let order = [
        tones.ink,
        tones.deep,
        tones.base,
        tones.light,
        tones.fold,
        tones.page,
        tones.pale,
    ];
    let lightness: Vec<f32> = order.iter().map(|&tone| Oklab::of(tone).l).collect();
    assert!(lightness.is_sorted(), "{label}: {lightness:?}");
    assert!(
        Oklab::of(tones.pale).l < 0.97 && Oklab::of(tones.ink).l > 0.3,
        "{label}"
    );
    let (_, _, wanted) = Oklab::of(source).lch();
    for tone in [tones.deep, tones.base, tones.light] {
        let (_, _, hue) = Oklab::of(tone).lch();
        assert!(hue_distance(hue, wanted) < 0.05, "{label}: {tone:06x}");
    }
}

#[test]
fn an_icon_s_tones_keep_its_hue_from_deep_to_pale() {
    for preset in &NAMED {
        let tones = icon_tones(preset.color);
        assert_tone_ramp(tones, preset.color, preset.name);
        let (_, base_chroma, _) = Oklab::of(tones.base).lch();
        if preset.name == "slate" {
            assert!(
                base_chroma < 0.035,
                "slate folder base chroma too high: {base_chroma}"
            );
        } else {
            assert!(
                base_chroma > 0.085,
                "{}: folder base chroma too washed out: {base_chroma}",
                preset.name
            );
        }
    }

    for wallpaper in [0xd6362f_u32, 0x1aa6b7, 0xd4a017] {
        assert_tone_ramp(
            icon_tones(wallpaper),
            wallpaper,
            &format!("{wallpaper:06x}"),
        );
    }

    let neutral = icon_tones(0x808080);
    assert!(Oklab::of(neutral.base).lch().1 < 0.005);
}

#[test]
fn app_icon_tones_lift_chromatic_accents_while_keeping_slate_restrained() {
    for preset in &NAMED {
        let folder = icon_tones(preset.color);
        let app = app_icon_tones(preset.color);
        assert_tone_ramp(app, preset.color, preset.name);

        let (_, folder_chroma, _) = Oklab::of(folder.base).lch();
        let (_, app_chroma, _) = Oklab::of(app.base).lch();
        let (_, folder_light_chroma, _) = Oklab::of(folder.light).lch();
        let (_, app_light_chroma, _) = Oklab::of(app.light).lch();
        if preset.name == "slate" {
            assert!(
                folder_chroma < app_chroma && app_chroma < 0.045,
                "slate chroma out of bounds: folder={folder_chroma}, app={app_chroma}"
            );
        } else {
            assert!(
                app_chroma > folder_chroma,
                "{}: app base chroma {app_chroma} not richer than folder {folder_chroma}",
                preset.name
            );
            assert!(
                app_light_chroma > folder_light_chroma * 1.25,
                "{}: app light chroma {app_light_chroma} not clearly richer than folder {folder_light_chroma}",
                preset.name
            );
        }
    }

    let neutral = app_icon_tones(0x808080);
    assert!(Oklab::of(neutral.base).lch().1 < 0.005);
}

#[test]
fn a_fill_under_white_text_is_darkened_only_as_far_as_it_reads() {
    let teal = under_white(named("teal"), 4.5);
    assert!(near(teal, 0x008486), "{teal:06x}");
    assert!(1.05 / (luminance(channels(teal)) + 0.05) >= 4.5);
    assert_eq!(under_white(0x123456, 4.5), 0x123456);
    for preset in &NAMED {
        let fill = under_white(preset.color, 4.5);
        assert!(
            1.05 / (luminance(channels(fill)) + 0.05) >= 4.5,
            "{}",
            preset.name
        );
    }
}

#[test]
fn a_colour_set_lighter_or_darker_keeps_its_hue() {
    let teal = named("teal");
    assert!(near(at_lightness(teal, 0.85), 0x7be1e3));
    assert!((lightness(at_lightness(teal, 0.45)) - 0.45).abs() < 0.01);
    let (_, _, red) = Oklab::of(at_lightness(0xd6362f, 0.5)).lch();
    assert!(hue_distance(red, Oklab::of(0xd6362f).lch().2) < 0.05);
}

#[test]
fn resolving_falls_back_on_the_named_accent() {
    let wallpaper = ("#112233", "#445566");
    assert_eq!(resolve(false, "blue", wallpaper, false), 0x2f6fed);
    assert_eq!(resolve(true, "blue", wallpaper, false), 0x112233);
    assert_eq!(resolve(true, "blue", wallpaper, true), 0x445566);
    assert_eq!(resolve(true, "pink", ("", ""), true), 0xd6406b);
    assert_eq!(resolve(true, "unknown", ("#nope", "#nope"), true), 0x0f8b8d);
}

#[test]
fn oklab_goes_there_and_back() {
    for preset in &NAMED {
        assert_eq!(
            Oklab::of(preset.color).color(),
            preset.color,
            "{}",
            preset.name
        );
    }
}

#[test]
fn color_spaces_round_trip() {
    for color in [
        0x000000_u32,
        0xffffff,
        0x808080,
        0x3584e4,
        0x0f8b8d,
        0xe0552b,
        0xd6406b,
    ] {
        let [_, red, green, blue] = color.to_be_bytes();
        let rgb = [red, green, blue].map(|channel| f64::from(channel) / 255.0);
        for channel in rgb {
            assert!((linear_to_srgb(srgb_to_linear(channel)) - channel).abs() < 1e-12);
        }
        let (hue, saturation, lightness) = srgb_to_hsl(rgb);
        let via_lightness = hsl_to_srgb(hue, saturation, lightness);
        let (hue, saturation, value) = srgb_to_hsv(rgb);
        let via_value = hsv_to_srgb(hue, saturation, value);
        let (ok_l, ok_c, ok_h) = srgb_to_oklch(rgb);
        let via_oklch = oklch_to_srgb(ok_l, ok_c, ok_h);
        for index in 0..3 {
            assert!(
                (via_lightness[index] - rgb[index]).abs() < 1e-12,
                "hsl {color:06x}"
            );
            assert!(
                (via_value[index] - rgb[index]).abs() < 1e-12,
                "hsv {color:06x}"
            );
            assert!(
                (via_oklch[index] - rgb[index]).abs() < 1e-6,
                "oklch {color:06x}"
            );
        }
    }
}

#[test]
fn a_picture_s_accent_is_its_main_hue_set_apart_from_it() {
    let (green, red, grey) = ([30, 160, 40], [200, 30, 30], [128, 128, 128]);
    let mut pixels = vec![green; 400];
    pixels.extend([red; 100]);
    pixels.extend([grey; 1100]);
    for dark in [false, true] {
        let accent = from_pixels(&pixels, 40, dark).unwrap();
        assert_eq!(NAMED[nearest(&NAMED, accent)].name, "green");
        assert!(text_contrast(accent) >= 4.5);
        for [red, green, blue] in [green, red, grey] {
            let part = Oklab::of(u32::from_be_bytes([0, red, green, blue]));
            assert!(Oklab::of(accent).distance(part) >= 0.2);
        }
        assert_eq!(from_pixels(&[grey; 1000], 40, dark), None);
        assert_eq!(from_pixels(&[[250, 250, 252]; 1000], 40, dark), None);
    }
}

#[test]
fn a_picture_s_accent_is_darker_for_the_light_style() {
    let blue = vec![[15, 20, 70]; 1600];
    let lightness = |dark| Oklab::of(from_pixels(&blue, 40, dark).unwrap()).l;
    assert!(lightness(false) + 0.2 < lightness(true));
}

#[test]
fn non_finite_inputs_return_finite_tints_and_terminate_in_gamut() {
    use std::{sync::mpsc, thread, time::Duration};

    assert!(glass_tint(f64::NAN).is_finite());
    assert!(surface_tint(f64::NAN).is_finite());

    let (done_tx, done_rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = grey(0x336699, 0.5, f32::NAN);
        let _ = grey(0x336699, 0.5, f32::INFINITY);
        let _ = grey(0x336699, f32::NAN, 0.1);
        let _ = done_tx.send(());
    });
    done_rx
        .recv_timeout(Duration::from_millis(300))
        .expect("in_gamut must terminate on non-finite chroma");
}

#[test]
fn parse_rejects_sign_prefix_and_srgb_to_hsl_guards_out_of_gamut() {
    assert_eq!(parse("#+12345"), None);
    assert_eq!(parse("#-12345"), None);
    assert!(srgb_to_hsl([1.2, 1.0, 0.8]).1.is_finite());
    assert!(srgb_to_hsl([-0.2, 0.0, 0.2]).1.is_finite());
}

#[test]
fn under_white_matches_linear_scan_across_presets_and_edges() {
    let reference = |color: u32, contrast: f32| {
        let reads = |candidate: u32| 1.05 / (luminance(channels(candidate)) + 0.05) >= contrast;
        if reads(color) {
            return color;
        }
        let lightness = Oklab::of(color).l;
        (1..=500)
            .map(|step| at_lightness(color, lightness - step as f32 * 0.002))
            .find(|&darker| reads(darker))
            .unwrap_or(0)
    };
    let mut samples: Vec<u32> = NAMED.iter().map(|preset| preset.color).collect();
    samples.extend([
        0x000000, 0xffffff, 0x808080, 0xff0000, 0x00ff00, 0x0000ff, 0xffff00, 0x00ffff, 0xff00ff,
        0xd73431, 0x26a269, 0xcd9309, 0xd6362f, 0x2ec27e, 0xe5a50a, 0x123456, 0xf5f6f9,
    ]);
    for r in (0..=255_u32).step_by(51) {
        for g in (0..=255_u32).step_by(51) {
            for b in (0..=255_u32).step_by(51) {
                samples.push((r << 16) | (g << 8) | b);
            }
        }
    }
    for color in samples {
        for contrast in [3.0_f32, 4.5, 6.8, 7.0, 25.0] {
            assert_eq!(
                under_white(color, contrast),
                reference(color, contrast),
                "color={color:06x} contrast={contrast}"
            );
        }
    }
}
