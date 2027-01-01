use super::*;

#[test]
fn color_loupe_adds_optical_rim_and_card_shadow_only_when_glass_is_on() {
    let mut renderer = renderer::open_test_software();
    let assets = Assets::default();
    let output_size = Size::from((400, 300));
    let source = vec![Element::new(
        Id::new(),
        Rectangle::from_size(output_size),
        Draw::Solid([0.2, 0.5, 0.85, 1.0]),
    )];
    let ids = CardIds::default();
    let look = Look {
        dark: true,
        ..Look::default()
    };

    let plain = elements(
        &mut renderer,
        &assets,
        &source,
        Point::from((100, 100)),
        (Point::default(), output_size, Scale::from(1.0)),
        &Target::SDR,
        &ids,
        (&look, false),
    )
    .expect("plain loupe");
    assert_eq!(plain.len(), 1, "glass-off loupe must emit only the loupe");

    let glass_els = elements(
        &mut renderer,
        &assets,
        &source,
        Point::from((100, 100)),
        (Point::default(), output_size, Scale::from(1.0)),
        &Target::SDR,
        &ids,
        (&look, true),
    )
    .expect("glass loupe");
    assert!(
        glass_els.len() > 2,
        "glass-on loupe must emit specular rim, loupe, and card shadow slices"
    );
    assert_eq!(
        glass_els[0].id, ids.rim,
        "frontmost element must be optical rim"
    );
    assert_eq!(
        glass_els[1].geometry, plain[0].geometry,
        "loupe interior geometry must stay identical with glass on"
    );

    let center = glass_els[1].geometry.loc
        + Point::from((
            glass_els[1].geometry.size.w / 2,
            glass_els[1].geometry.size.h / 2,
        ));
    // Render both and verify interior picked-cell pixel stays identical (undistorted).
    let render = |renderer: &mut Renderer, els: Vec<OutputElement>, name: &'static str| {
        let tex = renderer::texture(renderer, name, (output_size.w, output_size.h)).unwrap();
        let mut scene = els;
        scene.extend(source.clone());
        scene::draw_into(
            renderer,
            &tex,
            scene,
            output_size,
            Transform::Normal,
            [0.0; 4],
        )
        .unwrap();
        renderer
            .read(
                &tex,
                meridian_vulkan::Region {
                    x: center.x.cast_unsigned(),
                    y: center.y.cast_unsigned(),
                    width: 1,
                    height: 1,
                },
            )
            .and_then(|rb| rb.rgba())
            .unwrap()
    };
    assert_eq!(
        render(&mut renderer, plain, "loupe-plain"),
        render(&mut renderer, glass_els, "loupe-glass"),
        "glass-on rim and shadow must not distort interior nearest-neighbor pixels"
    );
}

#[test]
fn text_loupe_optical_pill_passes_refraction_uniform() {
    use meridian_vulkan::Params as _;

    let mut renderer = renderer::open_test_software();
    let assets = Assets::default();
    let output_size = Size::from((400, 300));
    let source = vec![Element::new(
        Id::new(),
        Rectangle::from_size(output_size),
        Draw::Solid([0.85, 0.85, 0.85, 1.0]),
    )];
    let ids = CardIds::default();
    let view = View {
        source: Rectangle::new((100.0, 100.0).into(), (80.0, 24.0).into()),
        pill: Rectangle::new((80.0, 40.0).into(), (120.0, 36.0).into()),
        alpha: 1.0,
    };
    let optics = Optics { clarity: 0.6 };
    let refraction = optics.refraction();
    let pill_phys = view.pill.to_physical(Scale::from(1.0));
    let radius = view.pill.size.h / 2.0;
    let placed = Placed {
        rect: pill_phys,
        radii: [radius; 4],
        opacity: 1.0,
        fade: 0.0,
        scale: 1.0,
        at_edge: [false; 4],
    };
    let (bezel, bend) = placed.bevel(refraction);
    let expected = glass::Params {
        bezel: bezel as f32,
        bend: bend as f32,
        runs_on: [0.0; 4],
        upright: 0.0,
        scale: 1.0,
        rimmed: 1.0,
        lens: 1.0,
        refraction,
        ..pane_params_in(
            (120.0, 36.0).into(),
            (0.0, 0.0),
            (120.0, 36.0),
            ([radius; 4], 0.0),
            Contrast::Clear,
            0.6,
            1.0,
            false,
        )
    };
    let mut expected_bytes = vec![0u8; glass::Params::SIZE];
    expected.write(&mut expected_bytes);
    for dark in [false, true] {
        let look = Look {
            dark,
            ..Look::default()
        };
        let els = text_elements(
            &mut renderer,
            &assets,
            &source,
            view,
            &ids,
            (Point::default(), Scale::from(1.0)),
            &Target::SDR,
            &look,
            Some(optics),
        )
        .expect("optical text loupe");
        let Draw::Effect { params, .. } = &els[0].draw else {
            panic!("expected glass effect on optical pill");
        };
        assert_eq!(
            &params[..],
            &expected_bytes[..],
            "optical_pill (dark={dark}) must emit Contrast::Clear with clarity-derived refraction"
        );
    }
}

fn loupe_input_texture(element: &OutputElement) -> &Texture {
    match &element.draw {
        Draw::Effect {
            input: Input::Texture(sampled),
            ..
        }
        | Draw::Texture(sampled) => &sampled.image,
        other => panic!("expected textured loupe draw, got {other:?}"),
    }
}

#[test]
fn color_loupe_reuses_cached_texture_across_frames() {
    let mut renderer = renderer::open_test_software();
    let assets = Assets::default();
    let output_size = Size::from((400, 300));
    let ids = CardIds::default();
    let look = Look::default();

    let red_source = vec![Element::new(
        Id::new(),
        Rectangle::from_size(output_size),
        Draw::Solid([0.9, 0.1, 0.1, 1.0]),
    )];
    let blue_source = vec![Element::new(
        Id::new(),
        Rectangle::from_size(output_size),
        Draw::Solid([0.1, 0.2, 0.9, 1.0]),
    )];

    let first = elements(
        &mut renderer,
        &assets,
        &red_source,
        Point::from((100, 100)),
        (Point::default(), output_size, Scale::from(1.0)),
        &Target::SDR,
        &ids,
        (&look, false),
    )
    .expect("first color loupe");
    let first_tex = loupe_input_texture(&first[0]).clone();
    let second = elements(
        &mut renderer,
        &assets,
        &blue_source,
        Point::from((120, 120)),
        (Point::default(), output_size, Scale::from(1.0)),
        &Target::SDR,
        &ids,
        (&look, false),
    )
    .expect("second color loupe");
    assert!(
        first_tex.same(loupe_input_texture(&second[0])),
        "color loupe must reuse its cached texture across frames"
    );
}

#[test]
fn text_loupe_reuses_cached_texture_updates_damage_and_reallocates_for_hdr() {
    use crate::{color::Description, scene::Tracker};

    let mut renderer = renderer::open_test_software();
    let assets = Assets::default();
    let output_size = Size::from((400, 300));
    let ids = CardIds::default();
    let look = Look::default();

    let red_source = vec![Element::new(
        Id::new(),
        Rectangle::from_size(output_size),
        Draw::Solid([0.9, 0.1, 0.1, 1.0]),
    )];
    let blue_source = vec![Element::new(
        Id::new(),
        Rectangle::from_size(output_size),
        Draw::Solid([0.1, 0.2, 0.9, 1.0]),
    )];

    let view = View {
        source: Rectangle::new((100.0, 100.0).into(), (80.0, 24.0).into()),
        pill: Rectangle::new((80.0, 40.0).into(), (120.0, 36.0).into()),
        alpha: 1.0,
    };
    let text_first = text_elements(
        &mut renderer,
        &assets,
        &red_source,
        view,
        &ids,
        (Point::default(), Scale::from(1.0)),
        &Target::SDR,
        &look,
        None,
    )
    .expect("first text loupe");
    let text_first_tex = loupe_input_texture(&text_first[1]).clone();
    let mut tracker = Tracker::default();
    let drawn1 = tracker.frame(text_first, output_size, 0, [0.0; 4]);
    assert!(
        !drawn1.damage.is_empty(),
        "first text loupe frame must report damage"
    );

    let text_second = text_elements(
        &mut renderer,
        &assets,
        &blue_source,
        view,
        &ids,
        (Point::default(), Scale::from(1.0)),
        &Target::SDR,
        &look,
        None,
    )
    .expect("second text loupe");
    assert!(
        text_first_tex.same(loupe_input_texture(&text_second[1])),
        "text loupe must reuse its cached texture when size and format match"
    );
    let drawn2 = tracker.frame(text_second, output_size, 1, [0.0; 4]);
    assert!(
        !drawn2.damage.is_empty(),
        "reused text loupe texture must still signal damage when redrawn with new content"
    );

    let hdr = Target::of(Description::hdr(0.013, 1000.0, 203.0));
    let text_hdr = text_elements(
        &mut renderer,
        &assets,
        &blue_source,
        view,
        &ids,
        (Point::default(), Scale::from(1.0)),
        &hdr,
        &look,
        None,
    )
    .expect("hdr text loupe");
    assert!(
        !text_first_tex.same(loupe_input_texture(&text_hdr[1])),
        "text loupe must reallocate when target format changes from SDR to HDR"
    );
}

#[test]
fn loupe_records_shared_dmabuf_into_open_run() {
    use crate::backend::Gpu;

    let Ok(mut gpu) = Gpu::any() else {
        return;
    };
    let Ok((_dmabuf, shared)) = gpu.shared_target((64, 64)) else {
        return;
    };
    let ended = scene::draw_into(
        &mut gpu.renderer,
        &shared,
        vec![Element::new(
            Id::new(),
            Rectangle::from_size((64, 64).into()),
            Draw::Solid([0.2, 0.8, 0.3, 1.0]),
        )],
        (64, 64).into(),
        Transform::Normal,
        [0.0; 4],
    )
    .expect("paint shared dmabuf");
    ended.wait(None).expect("wait shared paint");
    gpu.renderer.cleanup();
    assert!(!gpu.renderer.running());

    let ids = CardIds::default();
    let look = Look::default();
    let shared_source = vec![Element::new(
        Id::new(),
        Rectangle::from_size((64, 64).into()),
        Draw::Texture(whole(&shared)),
    )];
    let _els = elements(
        &mut gpu.renderer,
        &gpu.assets,
        &shared_source,
        Point::from((32, 32)),
        (Point::default(), (64, 64).into(), Scale::from(1.0)),
        &Target::SDR,
        &ids,
        (&look, false),
    )
    .expect("loupe over shared dmabuf");
    assert!(
        !gpu.renderer.running(),
        "loupe capture must record into the open run without flushing early"
    );
    gpu.renderer.flush().expect("flush loupe");
}
