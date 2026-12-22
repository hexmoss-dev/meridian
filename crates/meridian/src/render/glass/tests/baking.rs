use super::super::*;
use super::{behind_window_found, docked_band_found, intra_window_found, render_region_rgba};

fn loupe_glass_scene(
    whole: Rectangle<i32, Physical>,
    top_rect: Rectangle<i32, Physical>,
    dock_rect: Rectangle<i32, Physical>,
    [top_id, dock_id, bg_id]: [Id; 3],
    bg_color: [f32; 4],
) -> (Vec<Found>, Vec<OutputElement>) {
    let pane_glass = || Glass {
        shapes: Vec::new(),
        contrast: Contrast::Dark,
        frost: 3,
        bends: true,
    };
    let found = vec![
        Found {
            index: 0,
            behind: 2,
            behind_end: None,
            behind_window: false,
            glass: pane_glass(),
            placed: vec![Placed {
                rect: top_rect.to_f64(),
                radii: [0.0; 4],
                opacity: 1.0,
                fade: 0.0,
                scale: 1.75,
                at_edge: [true, true, false, true],
            }],
            room: None,
            within: None,
            clip: None,
            app: false,
            content_stamp: None,
            stretched: false,
            min_backdrop: None,
        },
        Found {
            index: 1,
            behind: 2,
            behind_end: None,
            behind_window: false,
            glass: pane_glass(),
            placed: vec![Placed {
                rect: dock_rect.to_f64(),
                radii: [42.0; 4],
                opacity: 1.0,
                fade: 0.0,
                scale: 1.75,
                at_edge: [false; 4],
            }],
            room: None,
            within: None,
            clip: None,
            app: false,
            content_stamp: None,
            stretched: false,
            min_backdrop: None,
        },
    ];
    let elements = vec![
        OutputElement::new(top_id, top_rect, Draw::Solid([0.0; 4])),
        OutputElement::new(dock_id, dock_rect, Draw::Solid([0.0; 4])),
        OutputElement::new(bg_id, whole, Draw::Solid(bg_color)),
    ];
    (found, elements)
}

#[test]
fn magnified_view_culls_off_viewport_glass_and_caches_baked_pane_texture() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((2880, 1800).into());
    let top_rect = Rectangle::new((0, 0).into(), (2880, 48).into());
    let dock_rect = Rectangle::new((890, 1620).into(), (1100, 130).into());
    let optics = GlassOptics::default();
    let ids = [Id::new(), Id::new(), Id::new()];
    let [top_id, dock_id, _] = ids;
    let bg = [0.05, 0.34, 0.38, 1.0];
    let mut panes = Panes::default();

    // Warm 1x frame so both top panel and dock have cached backdrops.
    let (found, mut elements) = loupe_glass_scene(whole, top_rect, dock_rect, ids, bg);
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.75),
        found,
        ([0.0, 0.0, 0.0, 1.0], optics),
        (None, None),
        &mut panes,
        &mut elements,
    );
    let top_gen_before = panes.surfaces[&top_id].backdrop.history.count();

    // Zoom 3.8x over the dock only.
    let zoom_a = View::normalized(Point::from((900.0, 1320.0)), 3.8, whole.size);
    let (found, mut elements) = loupe_glass_scene(whole, top_rect, dock_rect, ids, bg);
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.75),
        found,
        ([0.0, 0.0, 0.0, 1.0], optics),
        (zoom_a, None),
        &mut panes,
        &mut elements,
    );
    assert!(panes.surfaces.contains_key(&top_id));
    assert_eq!(
        panes.surfaces[&top_id].backdrop.history.count(),
        top_gen_before
    );
    let dock_baked_el = elements
        .iter()
        .find(|el| el.geometry == dock_rect && matches!(el.draw, Draw::Texture(_)))
        .expect("magnified dock must emit cached 1x texture element");
    assert!(
        !dock_baked_el.opaque.is_empty(),
        "opaque interior preserved for culling behind baked glass"
    );
    assert!(
        elements
            .iter()
            .all(|el| !matches!(el.draw, Draw::Effect { .. })),
        "magnified pass must not invoke glass::SHADER per magnified fragment"
    );
    let bake_count_1 = panes.slots[&dock_id].baked[0]
        .as_ref()
        .expect("baked slot")
        .history
        .count();

    // Pan 4 px over static dock: cached baked texture is reused with zero re-bake.
    let zoom_b = View::normalized(Point::from((904.0, 1320.0)), 3.8, whole.size);
    let (found, mut elements) = loupe_glass_scene(whole, top_rect, dock_rect, ids, bg);
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.75),
        found,
        ([0.0, 0.0, 0.0, 1.0], optics),
        (zoom_b, None),
        &mut panes,
        &mut elements,
    );
    let bake_count_2 = panes.slots[&dock_id].baked[0]
        .as_ref()
        .expect("baked slot")
        .history
        .count();
    assert_eq!(
        bake_count_1, bake_count_2,
        "panning over static glass must reuse baked texture without re-baking"
    );

    // Reset back to 1.0x: baked textures are freed and live shader panes return.
    let (found, mut elements) = loupe_glass_scene(whole, top_rect, dock_rect, ids, bg);
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.75),
        found,
        ([0.0, 0.0, 0.0, 1.0], optics),
        (None, None),
        &mut panes,
        &mut elements,
    );
    assert!(
        panes.slots[&dock_id].baked.is_empty(),
        "returning to 1.0x must release cached baked glass textures"
    );
    assert!(
        elements
            .iter()
            .any(|el| matches!(el.draw, Draw::Effect { .. })),
        "1.0x rendering restores direct glass shader elements"
    );
}

#[test]
fn build_pane_attaches_sharp_backdrop_for_frosted_glass_and_tracks_behind_in_bake_key() {
    let mut renderer = renderer::open_test_software();
    let area = Rectangle::from_size((128, 128).into());
    let frosted_backdrop = Backdrop::new(&mut renderer, area, (3, 1.0)).expect("frosted");
    let lens_backdrop = Backdrop::new(&mut renderer, area, (0, 0.0)).expect("lens");
    let shape = Placed {
        rect: Rectangle::new((16.0, 16.0).into(), (96.0, 96.0).into()),
        radii: [16.0; 4],
        opacity: 1.0,
        fade: 0.0,
        scale: 1.0,
        at_edge: [false; 4],
    };
    let window_clip = WindowClip {
        clip: None,
        normalize_alpha: false,
    };
    let frosted_glass = Glass {
        shapes: Vec::new(),
        contrast: Contrast::Dark,
        frost: 3,
        bends: true,
    };
    let lens_glass = Glass {
        frost: 0,
        ..frosted_glass.clone()
    };
    let optics = Optics::default();

    let frosted_view =
        BackdropView::from_backdrop(Id::new(), &frosted_backdrop, frosted_backdrop.area);
    assert!(sharp_backdrop(&frosted_view, frosted_glass.frost).is_some());
    let frosted_els = build_pane(
        &frosted_view,
        (Id::new(), Id::new()),
        shape,
        &frosted_glass,
        (optics, 0.5, true),
        window_clip,
        1.0,
        None,
    )
    .elements_for_sharp(
        &Target::SDR,
        sharp_backdrop(&frosted_view, frosted_glass.frost),
    );
    assert!(matches!(
        frosted_els[0].draw,
        Draw::Effect {
            input: crate::scene::Input::DualTexture { .. },
            ..
        }
    ));
    let lens_view = BackdropView::from_backdrop(Id::new(), &lens_backdrop, lens_backdrop.area);
    assert!(sharp_backdrop(&lens_view, lens_glass.frost).is_none());
    let lens_els = build_pane(
        &lens_view,
        (Id::new(), Id::new()),
        shape,
        &lens_glass,
        (optics, 0.5, true),
        window_clip,
        1.0,
        None,
    )
    .elements_for_sharp(&Target::SDR, sharp_backdrop(&lens_view, lens_glass.frost));
    assert!(matches!(
        lens_els[0].draw,
        Draw::Effect {
            input: crate::scene::Input::Texture(_),
            ..
        }
    ));

    let backdrop_id = Id::new();
    let key_a = BakeKey::of(
        area,
        (backdrop_id, area, 1, 1),
        DrmFourcc::Abgr8888,
        &shape,
        &frosted_glass,
        (optics, 0.5, true),
        window_clip,
        &Target::SDR,
        false,
    );
    let key_b = BakeKey::of(
        area,
        (backdrop_id, area, 1, 2),
        DrmFourcc::Abgr8888,
        &shape,
        &frosted_glass,
        (optics, 0.5, true),
        window_clip,
        &Target::SDR,
        false,
    );
    assert_ne!(
        key_a, key_b,
        "baked pane cache key must invalidate when behind_history advances"
    );
}

fn render_full_blur_pill_rgba(
    renderer: &mut Renderer,
    [whole, card_rect, pill_rect, full_area]: [Rectangle<i32, Physical>; 4],
    card_color: [f32; 4],
    optics: GlassOptics,
) -> Vec<u8> {
    let mut full_backdrop =
        Backdrop::new(renderer, full_area, thinned(3, optics.app.clarity, 1.0)).unwrap();
    full_backdrop
        .update(
            renderer,
            &[OutputElement::new(
                Id::new(),
                card_rect,
                Draw::Solid(card_color),
            )],
            full_area,
            [0.0; 4],
        )
        .unwrap();
    let mut full_scene = Pane {
        id: Id::new(),
        inside_id: Id::new(),
        blur: full_backdrop.blurred().clone(),
        history: full_backdrop.history.clone(),
        area: full_backdrop.area,
        shape: Placed {
            rect: pill_rect.to_f64(),
            radii: [20.0; 4],
            opacity: 1.0,
            fade: 0.0,
            scale: 1.0,
            at_edge: [false; 4],
        },
        contrast: Contrast::Light,
        clarity: optics.app.clarity as f32,
        refraction: optics.app.refraction as f32,
        bend: optics.app.bend,
        white: 1.0,
        rimmed: true,
        lens: false,
        clip: None,
        normalize_alpha: true,
        behind: None,
    }
    .elements_for_sharp(
        &Target::SDR,
        sharp_backdrop(
            &BackdropView::from_backdrop(Id::new(), &full_backdrop, full_backdrop.area),
            3,
        ),
    );
    full_scene.push(OutputElement::new(
        Id::new(),
        card_rect,
        Draw::Solid(card_color),
    ));
    render_region_rgba(renderer, "full-check", whole, pill_rect, full_scene)
}

#[test]
fn uniform_solid_backdrop_fast_path_matches_full_blur_and_promotes_cleanly() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((600, 400).into());
    let card_rect = Rectangle::new((40, 40).into(), (520, 320).into());
    let pill_rect = Rectangle::new((180, 140).into(), (240, 80).into());
    let optics = GlassOptics::default();
    let card_color = [0.22, 0.25, 0.30, 1.0];

    let pill_id = Id::new();
    let mut solid_elements = vec![
        OutputElement::new(
            pill_id,
            Rectangle::new(pill_rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(Id::new(), card_rect, Draw::Solid(card_color)),
    ];
    let mut panes = Panes::default();
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        vec![intra_window_found(0, 2, pill_rect, card_rect, 1.0)],
        ([0.0, 0.0, 0.0, 1.0], optics),
        (None, None),
        &mut panes,
        &mut solid_elements,
    );
    let solid_backdrop = &panes.surfaces[&pill_id].backdrop;
    assert!(
        solid_backdrop.is_solid(),
        "uniform opaque solid below must use 1x1 solid backdrop fast path"
    );
    assert_eq!(solid_backdrop.blurred().size(), (1, 1));
    assert_eq!(solid_backdrop.behind().0.size(), (1, 1));
    let full_area = solid_backdrop.area;
    let solid_rgba = render_region_rgba(
        &mut renderer,
        "solid-check",
        whole,
        pill_rect,
        solid_elements,
    );
    let full_rgba = render_full_blur_pill_rgba(
        &mut renderer,
        [whole, card_rect, pill_rect, full_area],
        card_color,
        optics,
    );
    let max_diff = solid_rgba
        .iter()
        .zip(&full_rgba)
        .map(|(&a, &b)| a.abs_diff(b))
        .max()
        .unwrap_or(0);
    assert!(
        max_diff <= 2,
        "solid-backdrop fast path must match full Kawase blur pixel-for-pixel (max diff {max_diff})"
    );

    let mut mixed_elements = vec![
        OutputElement::new(
            pill_id,
            Rectangle::new(pill_rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(
            Id::new(),
            Rectangle::new((200, 150).into(), (40, 40).into()),
            Draw::Solid([0.9, 0.1, 0.1, 1.0]),
        ),
        OutputElement::new(Id::new(), card_rect, Draw::Solid(card_color)),
    ];
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        vec![intra_window_found(0, 3, pill_rect, card_rect, 1.0)],
        ([0.0, 0.0, 0.0, 1.0], optics),
        (None, None),
        &mut panes,
        &mut mixed_elements,
    );
    assert!(
        !panes.surfaces[&pill_id].backdrop.is_solid(),
        "non-uniform content inside needed area must promote to full Backdrop"
    );
    assert!(panes.surfaces[&pill_id].backdrop.behind().0.size().0 > 1);
}

#[test]
fn uniform_solid_below_rejects_holed_and_clipped_elements_and_composites_translucent_layers() {
    let needed = Rectangle::new((100, 100).into(), (120, 60).into());
    let cover = Rectangle::new((40, 40).into(), (300, 200).into());

    let mut holed = OutputElement::new(Id::new(), cover, Draw::Solid([0.2, 0.3, 0.4, 1.0]));
    holed.hole = Some(Rectangle::new((120, 110).into(), (40, 40).into()));
    assert_eq!(
        uniform_solid_below(&[holed], needed, [0.0; 4]),
        None,
        "element with a hole overlapping needed must not match uniform solid fast path"
    );

    let cover_logical = Rectangle::<f64, Logical>::new((40.0, 40.0).into(), (300.0, 200.0).into());
    let mut clipped_rounded = meridian_renderer::rounded::RoundedRect::new(
        Id::new(),
        cover_logical,
        [0.2, 0.3, 0.4, 1.0],
        meridian_renderer::rounded::Radii::all(12.0),
        1.0,
    )
    .element(Scale::from(1.0));
    clipped_rounded.clip = Some(Rectangle::new((40, 40).into(), (100, 200).into()));
    assert_eq!(
        uniform_solid_below(&[clipped_rounded], needed, [0.0; 4]),
        None,
        "rounded_rect clipped narrower than needed must not match even if opaque was wider"
    );

    let base = meridian_renderer::rounded::RoundedRect::new(
        Id::new(),
        cover_logical,
        [0.2, 0.4, 0.6, 1.0],
        meridian_renderer::rounded::Radii::all(12.0),
        1.0,
    )
    .element(Scale::from(1.0));
    let mut wash = OutputElement::new(Id::new(), cover, Draw::Solid([1.0, 0.0, 0.0, 1.0]));
    wash.alpha = 0.5;
    let combined = uniform_solid_below(&[wash, base], needed, [0.0; 4])
        .expect("translucent solid over opaque rounded cover must match");
    assert!((combined[0] - 0.6).abs() < 1e-5);
    assert!((combined[1] - 0.2).abs() < 1e-5);
    assert!((combined[2] - 0.3).abs() < 1e-5);
    assert!((combined[3] - 1.0).abs() < 1e-5);
}

#[test]
fn hdr_solid_below_bypasses_srgb_solid_backdrop_fast_path() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((400, 300).into());
    let pill_rect = Rectangle::new((40, 40).into(), (120, 40).into());
    let pill_id = Id::new();
    let mut panes = Panes::default();
    let mut elements = vec![
        OutputElement::new(
            pill_id,
            Rectangle::new(pill_rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(Id::new(), whole, Draw::Solid([0.5, 0.5, 0.5, 1.0])),
    ];
    let found = vec![Found {
        index: 0,
        behind: 1,
        behind_end: None,
        behind_window: false,
        glass: Glass {
            shapes: Vec::new(),
            contrast: Contrast::Dark,
            frost: 3,
            bends: true,
        },
        placed: vec![Placed {
            rect: pill_rect.to_f64(),
            radii: [12.0; 4],
            opacity: 1.0,
            fade: 0.0,
            scale: 1.0,
            at_edge: [false; 4],
        }],
        room: None,
        within: None,
        clip: None,
        app: false,
        content_stamp: None,
        stretched: false,
        min_backdrop: None,
    }];
    let hdr = Target::of(crate::color::Description::hdr(0.013, 1000.0, 203.0));
    glaze_all(
        &mut renderer,
        (&hdr, whole, 1.0),
        found,
        ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
        (None, None),
        &mut panes,
        &mut elements,
    );
    assert!(
        !panes.surfaces[&pill_id].backdrop.is_solid(),
        "HDR targets must not apply sRGB pow(2.2) solid fast path to already-converted HDR colors"
    );
}

#[test]
fn scaled_intra_window_backdrop_reuses_baked_blur_across_shrinking_scales() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((2880, 1800).into());
    let optics = GlassOptics::default();
    let header_id = Id::new();
    let tile_id = Id::new();
    let floor_id = Id::new();
    let mut panes = Panes::default();

    let make_frame = |s: f64| {
        let win_w = (1200.0 * s).round() as i32;
        let win_h = (800.0 * s).round() as i32;
        let win_rect = Rectangle::new((200, 120).into(), (win_w, win_h).into());
        let band_rect = Rectangle::new(win_rect.loc, (win_w, (64.0 * s).round() as i32).into());
        let mut hdr_mark = OutputElement::new(
            header_id,
            Rectangle::new(band_rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        );
        hdr_mark.clip = Some(win_rect);
        let elements = vec![
            hdr_mark,
            OutputElement::new(
                tile_id,
                Rectangle::new(
                    (band_rect.loc.x + 12, band_rect.loc.y + 8).into(),
                    ((200.0 * s).round() as i32, (48.0 * s).round() as i32).into(),
                ),
                Draw::Solid([0.9, 0.15, 0.15, 1.0]),
            ),
            OutputElement::new(floor_id, win_rect, Draw::Solid([0.14, 0.16, 0.19, 1.0])),
        ];
        let mut item = docked_band_found(0, 3, band_rect, win_rect, 2.0 * s);
        item.content_stamp = Some(55);
        item.stretched = (s - 1.0).abs() > 1e-6;
        (vec![item], elements)
    };

    let (found0, mut els0) = make_frame(1.0);
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 2.0),
        found0,
        ([0.0; 4], optics),
        (None, None),
        &mut panes,
        &mut els0,
    );
    let id0 = panes.surfaces[&header_id].id;
    let count0 = panes.surfaces[&header_id].backdrop.history.count();

    for s in [0.9_f64, 0.6, 0.3] {
        let (found, mut elements) = make_frame(s);
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, 2.0 * s),
            found,
            ([0.0; 4], optics),
            (None, None),
            &mut panes,
            &mut elements,
        );
        assert_eq!(panes.surfaces[&header_id].id, id0, "scale {s}: realloc");
        assert_eq!(
            panes.surfaces[&header_id].backdrop.history.count(),
            count0,
            "scale {s}: shrinking blur must reuse 1x baked backdrop with zero re-blurs"
        );
    }

    // Requesting a blur strictly larger than the baked 1x blur must re-blur.
    let (found_bigger, mut els_bigger) = make_frame(0.9);
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 3.5),
        found_bigger,
        ([0.0; 4], optics),
        (None, None),
        &mut panes,
        &mut els_bigger,
    );
    assert!(
        panes.surfaces[&header_id].backdrop.history.count() > count0
            || panes.surfaces[&header_id].id != id0,
        "zooming blur larger than baked backdrop must trigger fresh blur"
    );
}

fn test_wallpaper_output(width: i32, height: i32, scale: f64) -> Output {
    use crate::outputs::{Mode, PhysicalProperties, Subpixel};

    let output = Output::new(
        "TEST-WP".to_owned(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: String::new(),
            model: String::new(),
            serial_number: String::new(),
        },
    );
    let mode = Mode {
        size: (width, height).into(),
        refresh: 60_000,
    };
    output.add_mode(mode);
    output.set_preferred(mode);
    output.change_current_state(Some(mode), Some(Transform::Normal), Some(scale), None);
    output
}

fn gradient_wallpaper() -> crate::settings::Wallpaper {
    crate::settings::Wallpaper {
        primary: [0.90, 0.12, 0.12, 1.0],
        secondary: [0.12, 0.25, 0.90, 1.0],
        shading: crate::settings::Shading::Horizontal,
        ..crate::settings::Wallpaper::default()
    }
}

#[test]
fn desktop_behind_window_over_wallpaper_reuses_pyramid_and_matches_dynamic_backdrop() {
    let mut renderer = renderer::open_test_software();
    let output = test_wallpaper_output(800, 500, 1.0);
    let whole = Rectangle::from_size((800, 500).into());
    let bounds = Rectangle::from_size((800, 500).into());
    let uploaded = wallpaper::Uploaded::default();
    let wp = gradient_wallpaper();
    let wp_els = wallpaper::elements(&mut renderer, &uploaded, &output, &wp, None, bounds, None)
        .expect("paint wallpaper");
    let sb_rect = Rectangle::new((260, 120).into(), (280, 260).into());
    let mark_id = Id::new();
    let make_scene = || {
        let mut elements = vec![OutputElement::new(
            mark_id,
            Rectangle::new(sb_rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        )];
        elements.extend(wp_els.clone());
        elements
    };

    let mut fast_panes = Panes::default();
    let mut fast_els = make_scene();
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        vec![behind_window_found(0, 1, sb_rect, 1.0)],
        ([0.0; 4], GlassOptics::default()),
        (None, Some(&output)),
        &mut fast_panes,
        &mut fast_els,
    );
    assert!(
        fast_panes.surfaces.is_empty(),
        "desktop behind_window over pure wallpaper must allocate zero per-window Backdrops"
    );
    assert!(
        wallpaper::has_pyramid(&output),
        "wallpaper fast path must populate cached wallpaper pyramid"
    );

    let mut dyn_panes = Panes::default();
    let mut dyn_els = make_scene();
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        vec![behind_window_found(0, 1, sb_rect, 1.0)],
        ([0.0; 4], GlassOptics::default()),
        (None, None),
        &mut dyn_panes,
        &mut dyn_els,
    );
    assert_eq!(dyn_panes.surfaces.len(), 1);

    let sample = Rectangle::new((320, 180).into(), (160, 140).into());
    let fast_px = render_region_rgba(&mut renderer, "wp-fast", whole, sample, fast_els);
    let dyn_px = render_region_rgba(&mut renderer, "wp-dyn", whole, sample, dyn_els);
    let max_diff = fast_px
        .iter()
        .zip(&dyn_px)
        .map(|(&a, &b)| a.abs_diff(b))
        .max()
        .unwrap_or(0);
    assert!(
        max_diff <= 2,
        "wallpaper pyramid fast path must match dynamic Backdrop (max_diff={max_diff})"
    );
}

#[test]
fn moving_lower_window_under_wallpaper_pane_falls_back_to_live_backdrop_and_returns() {
    let mut renderer = renderer::open_test_software();
    let output = test_wallpaper_output(800, 500, 1.0);
    let whole = Rectangle::from_size((800, 500).into());
    let bounds = Rectangle::from_size((800, 500).into());
    let uploaded = wallpaper::Uploaded::default();
    let wp = gradient_wallpaper();
    let wp_els = wallpaper::elements(&mut renderer, &uploaded, &output, &wp, None, bounds, None)
        .expect("paint wallpaper");
    let sb_rect = Rectangle::new((260, 120).into(), (180, 240).into());
    let mark_id = Id::new();
    let lower_id = Id::new();
    let mut panes = Panes::default();

    // Over pure wallpaper: fast path active, zero per-window backdrops.
    let mut elements = vec![OutputElement::new(
        mark_id,
        Rectangle::new(sb_rect.loc, (0, 0).into()),
        Draw::Solid([0.0; 4]),
    )];
    elements.extend(wp_els.clone());
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        vec![behind_window_found(0, 1, sb_rect, 1.0)],
        ([0.0; 4], GlassOptics::default()),
        (None, Some(&output)),
        &mut panes,
        &mut elements,
    );
    assert!(panes.surfaces.is_empty());

    // Move a bright green lower window under the pane: must fall back to dynamic Backdrop.
    let mut elements = vec![
        OutputElement::new(
            mark_id,
            Rectangle::new(sb_rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(
            lower_id,
            Rectangle::new((200, 80).into(), (300, 320).into()),
            Draw::Solid([0.05, 0.95, 0.10, 1.0]),
        ),
    ];
    elements.extend(wp_els.clone());
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        vec![behind_window_found(0, 1, sb_rect, 1.0)],
        ([0.0; 4], GlassOptics::default()),
        (None, Some(&output)),
        &mut panes,
        &mut elements,
    );
    assert_eq!(panes.surfaces.len(), 1);
    let sample = Rectangle::new((340, 230).into(), (4, 4).into());
    let green_px = render_region_rgba(&mut renderer, "wp-green", whole, sample, elements);
    assert!(
        green_px[1] > green_px[0] + 60,
        "pane over lower green window must sample green window live: {green_px:?}"
    );

    // Move lower window off to the side: must return to cached wallpaper pyramid.
    let mut elements = vec![
        OutputElement::new(
            mark_id,
            Rectangle::new(sb_rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(
            lower_id,
            Rectangle::new((0, 0).into(), (80, 80).into()),
            Draw::Solid([0.05, 0.95, 0.10, 1.0]),
        ),
    ];
    elements.extend(wp_els);
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        vec![behind_window_found(0, 1, sb_rect, 1.0)],
        ([0.0; 4], GlassOptics::default()),
        (None, Some(&output)),
        &mut panes,
        &mut elements,
    );
    assert!(
        panes.surfaces.is_empty(),
        "returning to pure wallpaper must release per-window backdrop from active surfaces"
    );
}

fn overview_card_element(
    renderer: &mut Renderer,
    output: &Output,
    whole: Rectangle<i32, Physical>,
) -> OutputElement {
    let uploaded = wallpaper::Uploaded::default();
    let wp = gradient_wallpaper();
    let backing = wallpaper::backing(
        renderer,
        &uploaded,
        true,
        output,
        &wp,
        None,
        Rectangle::from_size(whole.size.to_f64().to_logical(1.0).to_i32_round()),
        1,
    )
    .expect("overview backing")
    .expect("backing present");
    let card_rect = Rectangle::new((100, 62).into(), (600, 375).into());
    let mut card_el = OutputElement::new(
        backing.cards[0],
        card_rect,
        Draw::Texture(crate::render::whole(&backing.texture)),
    );
    card_el = meridian_renderer::rounded::rounded_surface(
        card_el,
        card_rect.to_f64(),
        meridian_renderer::rounded::Radii::all(16.0),
        true,
        false,
        None,
    );
    card_el.opaque = vec![
        Rectangle::new((124, 64).into(), (552, 371).into()),
        Rectangle::new((102, 86).into(), (596, 327).into()),
    ];
    card_el
}

#[test]
fn overview_scaled_workspace_card_wallpaper_reuses_pyramid_with_exact_uvs() {
    let mut renderer = renderer::open_test_software();
    let output = test_wallpaper_output(800, 500, 1.0);
    let whole = Rectangle::from_size((800, 500).into());
    let card_el = overview_card_element(&mut renderer, &output, whole);

    let left_sb = Rectangle::new((180, 160).into(), (120, 160).into());
    let right_sb = Rectangle::new((500, 160).into(), (120, 160).into());
    let (left_id, right_id) = (Id::new(), Id::new());
    let make_scene = || {
        vec![
            OutputElement::new(
                left_id,
                Rectangle::new(left_sb.loc, (0, 0).into()),
                Draw::Solid([0.0; 4]),
            ),
            OutputElement::new(
                right_id,
                Rectangle::new(right_sb.loc, (0, 0).into()),
                Draw::Solid([0.0; 4]),
            ),
            card_el.clone(),
        ]
    };
    let found = || {
        vec![
            behind_window_found(0, 2, left_sb, 1.0),
            behind_window_found(1, 2, right_sb, 1.0),
        ]
    };

    let mut fast_panes = Panes::default();
    let mut fast_els = make_scene();
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        found(),
        ([0.0; 4], GlassOptics::default()),
        (None, Some(&output)),
        &mut fast_panes,
        &mut fast_els,
    );
    assert!(
        fast_panes.surfaces.is_empty(),
        "Overview cards over pure scaled workspace wallpaper must allocate zero per-card Backdrops"
    );

    let mut dyn_panes = Panes::default();
    let mut dyn_els = make_scene();
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        found(),
        ([0.0; 4], GlassOptics::default()),
        (None, None),
        &mut dyn_panes,
        &mut dyn_els,
    );
    assert_eq!(dyn_panes.surfaces.len(), 1);

    let left_sample = Rectangle::new((220, 220).into(), (40, 40).into());
    let right_sample = Rectangle::new((540, 220).into(), (40, 40).into());
    let left_fast = render_region_rgba(
        &mut renderer,
        "ov-wp-l-fast",
        whole,
        left_sample,
        fast_els.clone(),
    );
    let left_dyn = render_region_rgba(
        &mut renderer,
        "ov-wp-l-dyn",
        whole,
        left_sample,
        dyn_els.clone(),
    );
    let right_fast =
        render_region_rgba(&mut renderer, "ov-wp-r-fast", whole, right_sample, fast_els);
    let right_dyn = render_region_rgba(&mut renderer, "ov-wp-r-dyn", whole, right_sample, dyn_els);
    let max_diff = left_fast
        .iter()
        .zip(&left_dyn)
        .chain(right_fast.iter().zip(&right_dyn))
        .map(|(&a, &b)| a.abs_diff(b))
        .max()
        .unwrap_or(0);
    assert!(
        max_diff <= 4,
        "scaled Overview wallpaper pyramid must match dynamic Backdrop UVs and blur (max_diff={max_diff})"
    );
    assert!(
        left_fast[0] > left_fast[2] + 30 && right_fast[2] > right_fast[0] + 30,
        "left card must show reddish side and right card bluish side: left={:?} right={:?}",
        &left_fast[0..4],
        &right_fast[0..4]
    );
}

#[test]
fn wallpaper_fade_and_gaussian_clear_glass_fall_back_to_dynamic_backdrop() {
    let mut renderer = renderer::open_test_software();
    let output = test_wallpaper_output(800, 500, 1.0);
    let whole = Rectangle::from_size((800, 500).into());
    let bounds = Rectangle::from_size((800, 500).into());
    let uploaded = wallpaper::Uploaded::default();
    let first = gradient_wallpaper();
    let _ = wallpaper::elements(
        &mut renderer,
        &uploaded,
        &output,
        &first,
        None,
        bounds,
        None,
    )
    .expect("first paint");
    let second = crate::settings::Wallpaper {
        primary: [0.10, 0.70, 0.20, 1.0],
        ..crate::settings::Wallpaper::default()
    };
    let fading_els = wallpaper::elements(
        &mut renderer,
        &uploaded,
        &output,
        &second,
        None,
        bounds,
        Some(0.5),
    )
    .expect("fading paint");
    let sb_rect = Rectangle::new((260, 120).into(), (180, 240).into());
    let mark_id = Id::new();

    // Active wallpaper crossfade must fall back to dynamic Backdrop.
    let mut fade_panes = Panes::default();
    let mut elements = vec![OutputElement::new(
        mark_id,
        Rectangle::new(sb_rect.loc, (0, 0).into()),
        Draw::Solid([0.0; 4]),
    )];
    elements.extend(fading_els);
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        vec![behind_window_found(0, 1, sb_rect, 1.0)],
        ([0.0; 4], GlassOptics::default()),
        (None, Some(&output)),
        &mut fade_panes,
        &mut elements,
    );
    assert_eq!(fade_panes.surfaces.len(), 1);

    // Settled wallpaper at clarity = 1.0 (halvings == 0 full-res Gaussian)
    // must also use dynamic Backdrop so ultra-clear blur stays pixel-exact.
    let settled_els = wallpaper::elements(
        &mut renderer,
        &uploaded,
        &output,
        &second,
        None,
        bounds,
        None,
    )
    .expect("settled paint");
    let mut clear_panes = Panes::default();
    let mut elements = vec![OutputElement::new(
        mark_id,
        Rectangle::new(sb_rect.loc, (0, 0).into()),
        Draw::Solid([0.0; 4]),
    )];
    elements.extend(settled_els);
    let clear_optics = GlassOptics {
        shell: Optics {
            clarity: 1.0,
            ..Optics::default()
        },
        app: Optics {
            clarity: 1.0,
            ..Optics::default()
        },
    };
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        vec![behind_window_found(0, 1, sb_rect, 1.0)],
        ([0.0; 4], clear_optics),
        (None, Some(&output)),
        &mut clear_panes,
        &mut elements,
    );
    assert_eq!(clear_panes.surfaces.len(), 1);
}
