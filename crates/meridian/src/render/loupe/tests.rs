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
    let optics = Optics {
        clarity: 0.6,
        refraction: 0.75,
        bend: Bend::Inward,
    };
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
    let (bezel, bend) = placed.bevel(0.75, Bend::Inward);
    let expected = glass::Params {
        bezel: bezel as f32,
        bend: bend as f32,
        runs_on: [0.0; 4],
        upright: 0.0,
        bends_outward: 0.0,
        scale: 1.0,
        rimmed: 1.0,
        lens: 1.0,
        refraction: 0.75,
        ..pane_params_in(
            (120.0, 36.0).into(),
            (0.0, 0.0),
            (120.0, 36.0),
            ([radius; 4], 0.0),
            Contrast::Adaptive,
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
            "optical_pill (dark={dark}) must emit Contrast::Adaptive with optics refraction"
        );
    }
}
