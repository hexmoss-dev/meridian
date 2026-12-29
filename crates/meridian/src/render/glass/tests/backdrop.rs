use super::super::*;
use super::{behind_window_found, docked_band_found, intra_window_found};

fn backdrops_taken(from: i32, to: i32) -> usize {
    let whole = Rectangle::from_size((2880, 1800).into());
    let mut area: Option<Rectangle<i32, Physical>> = None;
    let mut taken = 0;
    for width in (from..=to).step_by(2) {
        let needed = Rectangle::new(((2880 - width) / 2, 800).into(), (width, 160).into());
        if area.is_none_or(|area| !area.contains_rect(needed)) {
            area = Some(backdrop_area(needed, whole, (4, 1.0), area, false, None));
            taken += 1;
        }
    }
    taken
}

#[test]
fn glass_growing_all_the_while_takes_a_backdrop_every_few_frames() {
    assert!(
        backdrops_taken(1500, 2100) <= 4,
        "{}",
        backdrops_taken(1500, 2100)
    );
}

#[test]
fn a_backdrop_moved_holds_its_glass_within_the_output() {
    let whole = Rectangle::from_size((2880, 1800).into());
    let size = Size::from((400, 200));
    for needed in [
        Rectangle::new((1000, 900).into(), (300, 150).into()),
        Rectangle::new((2700, 1700).into(), (180, 100).into()),
        Rectangle::new((0, 0).into(), (400, 200).into()),
    ] {
        let area = moved_over(size, needed, whole, (4, 1.0)).expect("room for it");
        assert_eq!(area.size, size);
        assert!(area.contains_rect(needed), "{area:?} {needed:?}");
        assert!(whole.contains_rect(area), "{area:?}");
        assert_eq!((area.loc.x % 16, area.loc.y % 16), (0, 0));
    }
    let larger = Rectangle::new((0, 0).into(), (401, 200).into());
    assert_eq!(moved_over(size, larger, whole, (4, 1.0)), None);
}

#[test]
fn a_backdrop_holds_what_its_glass_needs_within_the_output() {
    let whole = Rectangle::from_size((2880, 1800).into());
    let needed = Rectangle::new((2700, 10).into(), (170, 100).into());
    for prev_area in [
        None,
        Some(Rectangle::new((2690, 10).into(), (120, 80).into())),
        Some(Rectangle::new((2680, 10).into(), (170, 100).into())),
    ] {
        let area = backdrop_area(needed, whole, (4, 1.0), prev_area, false, None);
        assert!(area.contains_rect(needed));
        assert!(whole.contains_rect(area));
    }
}

#[test]
fn fit_and_spare_never_reuse_backdrop_extending_outside_surface_clip() {
    let mut renderer = renderer::open_test_software();
    let mut panes = Panes::default();
    let key = Id::new();
    let tall = Rectangle::new((0, 100).into(), (400, 300).into());
    let short = Rectangle::new((0, 200).into(), (400, 200).into());

    panes
        .fit(
            &mut renderer,
            key,
            tall,
            tall,
            (4, 1.0),
            DrmFourcc::Abgr8888,
        )
        .expect("tall fit");
    panes
        .fit(
            &mut renderer,
            key,
            short,
            short,
            (4, 1.0),
            DrmFourcc::Abgr8888,
        )
        .expect("shrunk fit");
    let kept_area = panes.surfaces[&key].backdrop.area;
    assert!(
        short.contains_rect(kept_area),
        "kept backdrop {kept_area:?} extends outside surface clip {short:?}"
    );

    let spare = Backdrop::new(&mut renderer, tall, (4, 1.0)).expect("tall spare");
    panes.keep(spare, Instant::now());
    let second = Id::new();
    panes
        .fit(
            &mut renderer,
            second,
            short,
            short,
            (4, 1.0),
            DrmFourcc::Abgr8888,
        )
        .expect("spare fit");
    let second_area = panes.surfaces[&second].backdrop.area;
    assert!(
        short.contains_rect(second_area),
        "reused spare backdrop {second_area:?} extends outside surface clip {short:?}"
    );
}

#[test]
fn hdr_target_allocates_fp16_backdrop_and_recreates_on_target_switch() {
    use crate::{color::Description, scene::Draw};

    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((256, 256).into());
    let rect = Rectangle::new((32.0, 32.0).into(), (128.0, 128.0).into());
    let placed = Placed {
        rect,
        radii: [12.0; 4],
        opacity: 1.0,
        fade: 0.0,
        scale: 1.0,
        at_edge: [false; 4],
    };
    let key = Id::new();
    let bg = Id::new();
    let make_scene = || {
        (
            vec![Found {
                index: 0,
                behind: 1,
                skip_below: 0,
                behind_end: None,
                behind_window: false,
                glass: Glass {
                    shapes: Vec::new(),
                    contrast: Contrast::Dark,
                    frost: 2,
                    bends: false,
                },
                placed: vec![placed],
                room: None,
                within: None,
                clip: None,
                app: false,
                content_stamp: None,
                stretched: false,
                resizing: false,
                surface_alpha: 1.0,
                min_backdrop: None,
            }],
            vec![
                OutputElement::new(key, rect.to_i32_up(), Draw::Solid([0.0; 4])),
                OutputElement::new(bg, whole, Draw::Solid([0.2, 0.3, 0.4, 1.0])),
            ],
        )
    };

    let mut panes = Panes::default();
    let hdr = Target::of(Description::hdr(0.01, 1000.0, 203.0));
    let (found, mut elements) = make_scene();
    glaze_all(
        &mut renderer,
        (&hdr, whole, 1.0),
        found,
        ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
        (None, None),
        &mut panes,
        &mut elements,
    );
    assert_eq!(
        panes.surfaces[&key].backdrop.behind().0.format().fourcc,
        DrmFourcc::Abgr16161616f as u32,
        "HDR glass backdrop must use 16-bit floating point"
    );

    let (found, mut elements) = make_scene();
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        found,
        ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
        (None, None),
        &mut panes,
        &mut elements,
    );
    assert_eq!(
        panes.surfaces[&key].backdrop.behind().0.format().fourcc,
        DrmFourcc::Abgr8888 as u32,
        "switching back to SDR must recreate 8-bit glass backdrop"
    );

    let (found, mut elements) = make_scene();
    glaze_all(
        &mut renderer,
        (&hdr, whole, 1.0),
        found,
        ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
        (None, None),
        &mut panes,
        &mut elements,
    );
    assert_eq!(
        panes.surfaces[&key].backdrop.behind().0.format().fourcc,
        DrmFourcc::Abgr16161616f as u32,
        "switching back to HDR must not reuse SDR spare or backdrop"
    );
}

#[test]
fn inward_bend_and_attached_edges_keep_backdrop_tight_without_initial_slack() {
    use crate::scene::Draw;

    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((2880, 1800).into());
    let win_rect = Rectangle::new((565, 287).into(), (1750, 1225).into());
    let page_rect = Rectangle::new((965, 287).into(), (1350, 1225).into());
    let optics = GlassOptics::default();
    let scale = 1.75_f64;
    let bg_id = Id::new();

    let mut measure_area = |rect: Rectangle<i32, Physical>,
                            radii: [f64; 4],
                            at_edge: [bool; 4],
                            within: Rectangle<i32, Physical>| {
        let id = Id::new();
        let mut panes = Panes::default();
        let mut elements = vec![
            OutputElement::new(id, rect, Draw::Solid([0.0; 4])),
            OutputElement::new(bg_id, whole, Draw::Solid([0.1, 0.2, 0.3, 1.0])),
        ];
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, scale),
            vec![Found {
                index: 0,
                behind: 1,
                skip_below: 0,
                behind_end: None,
                behind_window: false,
                glass: Glass {
                    shapes: Vec::new(),
                    contrast: Contrast::Dark,
                    frost: 3,
                    bends: true,
                },
                placed: vec![Placed {
                    rect: rect.to_f64(),
                    radii,
                    opacity: 1.0,
                    fade: 0.0,
                    scale,
                    at_edge,
                }],
                room: None,
                within: Some(within),
                clip: None,
                app: true,
                content_stamp: None,
                stretched: false,
                resizing: false,
                surface_alpha: 1.0,
                min_backdrop: None,
            }],
            ([0.0, 0.0, 0.0, 1.0], optics),
            (None, None),
            &mut panes,
            &mut elements,
        );
        panes.surfaces[&id].backdrop.area
    };

    let pill_area = measure_area(
        Rectangle::new((1500, 305).into(), (260, 77).into()),
        [38.5; 4],
        [false; 4],
        win_rect,
    );
    assert!(
        pill_area.size.w <= 400 && pill_area.size.h <= 176,
        "floating inward-bent pill backdrop should omit inward bend_reach and initial SLACK: got {:?}",
        pill_area.size
    );

    let header_area = measure_area(
        Rectangle::new((965, 287).into(), (1350, 105).into()),
        [0.0; 4],
        [true, true, false, true],
        page_rect,
    );
    assert!(
        header_area.size.w <= 1350 && header_area.size.h <= 176,
        "docked header backdrop should stay tight on bottom and omit initial SLACK: got {:?}",
        header_area.size
    );
}

#[test]
fn static_behind_window_sidebar_skips_reblur_when_adjacent_page_scrolls() {
    use crate::scene::Draw;

    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((1280, 720).into());
    let win_rect = Rectangle::new((100, 60).into(), (1000, 600).into());
    let sidebar_rect = Rectangle::new((108, 68).into(), (240, 584).into());
    let pill_rect = Rectangle::new((600, 76).into(), (180, 44).into());
    let optics = GlassOptics::default();

    let sidebar_id = Id::new();
    let pill_id = Id::new();
    let card_id = Id::new();
    let floor_id = Id::new();
    let wallpaper_id = Id::new();
    let mut panes = Panes::default();

    let run_frame = |renderer: &mut Renderer, panes: &mut Panes, card_y: i32| {
        let mut elements = vec![
            OutputElement::new(sidebar_id, sidebar_rect, Draw::Solid([0.0; 4])),
            OutputElement::new(pill_id, pill_rect, Draw::Solid([0.0; 4])),
            OutputElement::new(
                card_id,
                Rectangle::new((420, card_y).into(), (600, 200).into()),
                Draw::Solid([0.8, 0.4, 0.2, 1.0]),
            ),
            OutputElement::new(floor_id, win_rect, Draw::Solid([0.12, 0.12, 0.14, 1.0])),
            OutputElement::new(wallpaper_id, whole, Draw::Solid([0.05, 0.34, 0.38, 1.0])),
        ];
        let mut sidebar = behind_window_found(0, 4, sidebar_rect, 1.0);
        sidebar.glass.contrast = Contrast::Dark;
        sidebar.glass.frost = 3;
        sidebar.placed[0].radii = [12.0; 4];
        sidebar.within = Some(win_rect);
        let mut pill = behind_window_found(1, 2, pill_rect, 1.0);
        pill.behind_end = Some(3);
        pill.behind_window = false;
        pill.glass.contrast = Contrast::Dark;
        pill.glass.frost = 3;
        pill.placed[0].radii = [22.0; 4];
        pill.within = Some(win_rect);
        let found = vec![sidebar, pill];
        glaze_all(
            renderer,
            (&Target::SDR, whole, 1.0),
            found,
            ([0.0, 0.0, 0.0, 1.0], optics),
            (None, None),
            panes,
            &mut elements,
        );
    };

    run_frame(&mut renderer, &mut panes, 80);
    let sidebar_gen_1 = panes.surfaces[&sidebar_id].backdrop.history.count();
    let pill_gen_1 = panes.surfaces[&pill_id].backdrop.history.count();

    run_frame(&mut renderer, &mut panes, 100);
    let sidebar_gen_2 = panes.surfaces[&sidebar_id].backdrop.history.count();
    let pill_gen_2 = panes.surfaces[&pill_id].backdrop.history.count();

    assert_eq!(
        sidebar_gen_1, sidebar_gen_2,
        "static behind_window floating sidebar must not re-blur when adjacent page scrolls"
    );
    assert!(
        pill_gen_2 > pill_gen_1,
        "floating toolbar pill over scrolling card must re-blur"
    );
}

#[test]
fn inward_bevel_samples_edge_spill_on_unattached_edges_only() {
    let shape = Placed {
        rect: Rectangle::new((200.0, 200.0).into(), (400.0, 100.0).into()),
        radii: [0.0; 4],
        opacity: 1.0,
        fade: 0.0,
        scale: 1.75,
        at_edge: [true, false, false, true],
    };
    let inward = outward_sample(&shape, 0.5);
    assert_eq!(inward, [0, 9, 9, 0]);
    assert!(inward[2] < shape.bend_reach(0.5));
}

#[test]
fn sliding_glass_backdrop_keeps_kawase_grid_alignment_and_avoids_per_frame_moves() {
    let mut renderer = renderer::open_test_software();
    let mut panes = Panes::default();
    let key = Id::new();
    let whole = Rectangle::from_size((2880, 1800).into());
    let blur = (3_u32, 1.0_f32);
    let unit = 1_i32 << blur.0;

    let mut last_area = None;
    let mut last_id = None;
    let mut updates = 0_usize;
    let mut reallocs = 0_usize;
    for step in 0..40 {
        let needed = Rectangle::new((1650 + step * 2, 1650).into(), (260, 150).into());
        panes
            .fit(&mut renderer, key, needed, whole, blur, DrmFourcc::Abgr8888)
            .expect("fit sliding glass");
        let glazed = &panes.surfaces[&key];
        let area = glazed.backdrop.area;
        assert!(
            area.contains_rect(needed),
            "step {step}: {area:?} vs {needed:?}"
        );
        assert!(whole.contains_rect(area), "step {step}: {area:?}");
        assert_eq!(
            (area.loc.x % unit, area.loc.y % unit),
            (0, 0),
            "step {step}: backdrop origin {:?} broke 1<<{} Kawase phase lock",
            area.loc,
            blur.0
        );
        if last_area.replace(area) != Some(area) {
            updates += 1;
        }
        if last_id.replace(glazed.id) != Some(glazed.id) {
            reallocs += 1;
        }
    }
    assert_eq!(
        reallocs, 2,
        "expected one initial backdrop plus one slack upgrade, got {reallocs} allocations"
    );
    assert!(
        updates <= 3,
        "sliding glass backdrop moved or reallocated {updates} times across 80 px of travel"
    );
}

#[test]
fn moved_over_stays_phase_locked_across_long_horizontal_travel() {
    let whole = Rectangle::from_size((2880, 1800).into());
    let size = Size::from((400, 200));
    let unit = 1_i32 << 3;
    for x in (100..=2400).step_by(3) {
        let needed = Rectangle::new((x, 1650).into(), (260, 150).into());
        let area = moved_over(size, needed, whole, (3, 1.0)).expect("aligned move");
        assert!(area.contains_rect(needed));
        assert!(whole.contains_rect(area));
        assert_eq!((area.loc.x % unit, area.loc.y % unit), (0, 0));
    }
}

#[test]
fn half_gaussian_backdrop_aligns_to_even_pixels_across_motion() {
    let whole = Rectangle::from_size((2880, 1800).into());
    let blur = (0_u32, 6.2_f32);
    for step in 0..10 {
        let needed = Rectangle::new(
            (101 + step, 203 + step).into(),
            (251 + step, 117 + step).into(),
        );
        let area = backdrop_area(needed, whole, blur, None, false, None);
        assert!(area.contains_rect(needed));
        assert_eq!((area.loc.x % 2, area.loc.y % 2), (0, 0));
        assert_eq!((area.size.w % 2, area.size.h % 2), (0, 0));
        let moved = moved_over(
            Size::from((400, 200)),
            Rectangle::new((301 + step, 405 + step).into(), (251, 117).into()),
            whole,
            blur,
        )
        .expect("even-aligned move");
        assert_eq!((moved.loc.x % 2, moved.loc.y % 2), (0, 0));
    }
}

#[test]
fn shrinking_intra_window_overview_reuses_backdrop_without_reallocating() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((2880, 1800).into());
    let optics = GlassOptics::default();
    let pane_id = Id::new();
    let tile_id = Id::new();
    let floor_id = Id::new();
    let mut panes = Panes::default();
    let mut first_glazed_id = None;

    for step in 0..12 {
        let win_w = 1470 - step * 10;
        let win_h = 900 - step * 6;
        let win_rect = Rectangle::new(
            (400 + step * 5, 100 + step * 3).into(),
            (win_w, win_h).into(),
        );
        let band_rect = Rectangle::new(win_rect.loc, (win_w, 88 - step).into());
        let mut marker = OutputElement::new(
            pane_id,
            Rectangle::new(band_rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        );
        marker.clip = Some(win_rect);
        let mut elements = vec![
            marker,
            OutputElement::new(
                tile_id,
                Rectangle::new(
                    (win_rect.loc.x + 20, win_rect.loc.y + 10).into(),
                    (120, 120).into(),
                ),
                Draw::Solid([0.9, 0.2, 0.1, 1.0]),
            ),
            OutputElement::new(floor_id, win_rect, Draw::Solid([0.15, 0.16, 0.18, 1.0])),
        ];
        let found = vec![docked_band_found(0, 3, band_rect, win_rect, 1.75)];
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, 1.75),
            found,
            ([0.0, 0.0, 0.0, 1.0], optics),
            (None, None),
            &mut panes,
            &mut elements,
        );
        let glazed = &panes.surfaces[&pane_id];
        assert!(!glazed.backdrop.is_solid());
        if let Some(expected) = first_glazed_id {
            assert_eq!(
                glazed.id, expected,
                "step {step}: shrinking intra-window backdrop must reuse existing GPU allocation"
            );
        } else {
            first_glazed_id = Some(glazed.id);
        }
    }
}

#[test]
fn rigid_window_motion_shifts_intra_window_backdrop_without_reblurring() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((1600, 900).into());
    let optics = GlassOptics::default();
    let pane_id = Id::new();
    let card_id = Id::new();
    let floor_id = Id::new();
    let mut panes = Panes::default();

    let mut run = |dx: i32, dy: i32| {
        let win_rect = Rectangle::new((200 + dx, 80 + dy).into(), (900, 600).into());
        let pill_rect = Rectangle::new((240 + dx, 100 + dy).into(), (220, 48).into());
        let mut elements = vec![
            OutputElement::new(
                pane_id,
                Rectangle::new(pill_rect.loc, (0, 0).into()),
                Draw::Solid([0.0; 4]),
            ),
            OutputElement::new(
                card_id,
                Rectangle::new((260 + dx, 110 + dy).into(), (80, 40).into()),
                Draw::Solid([0.85, 0.3, 0.2, 1.0]),
            ),
            OutputElement::new(floor_id, win_rect, Draw::Solid([0.12, 0.13, 0.15, 1.0])),
        ];
        let found = vec![intra_window_found(0, 3, pill_rect, win_rect, 1.0)];
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, 1.0),
            found,
            ([0.0, 0.0, 0.0, 1.0], optics),
            (None, None),
            &mut panes,
            &mut elements,
        );
        (
            panes.surfaces[&pane_id].id,
            panes.surfaces[&pane_id].backdrop.history.count(),
            panes.surfaces[&pane_id].backdrop.area,
        )
    };

    let (id0, count0, area0) = run(0, 0);
    // Rigid drag and workspace swipe past the right edge of the output.
    for (dx, dy) in [(25, 13), (120, 40), (700, 0), (1100, 0)] {
        let (id, count, area) = run(dx, dy);
        assert_eq!(
            id, id0,
            "rigid move ({dx},{dy}) must not reallocate backdrop"
        );
        assert_eq!(
            count, count0,
            "rigid move ({dx},{dy}) must not re-draw or re-blur intra-window backdrop"
        );
        assert_eq!(area.loc, area0.loc + Point::from((dx, dy)));
    }
}

#[test]
fn spare_pool_bounds_idle_backdrops_and_clear_backdrops_keeps_gauges() {
    let mut renderer = renderer::open_test_software();
    let blur = thinned(4, 0.5, 1.75);
    let now = Instant::now();
    let mut panes = Panes::default();
    for i in 0..15 {
        let area = Rectangle::new((i * 100, 0).into(), (600, 1000).into());
        let backdrop = Backdrop::new(&mut renderer, area, blur).unwrap();
        panes.keep(backdrop, now + Duration::from_millis(i as u64));
    }
    assert!(
        panes.spare.len() <= MAX_SPARE_BACKDROPS,
        "spare pool must cap at {MAX_SPARE_BACKDROPS} backdrops, got {}",
        panes.spare.len()
    );
    let total_px: i64 = panes.spare.iter().map(|(b, _)| pixels(b.area)).sum();
    assert!(
        total_px <= MAX_SPARE_PIXELS,
        "spare pool must cap at {MAX_SPARE_PIXELS} pixels, got {total_px}"
    );
    let gauge_key = Id::new();
    let gauge = Gauge::new(
        &mut renderer,
        Rectangle::from_size((64, 32).into()),
        Measure::Light,
    )
    .unwrap();
    panes.gauges.insert(gauge_key, gauge);
    panes.clear_backdrops();
    assert!(panes.surfaces.is_empty());
    assert!(panes.spare.is_empty());
    assert!(
        panes.gauges.contains_key(&gauge_key),
        "clear_backdrops must preserve luminance gauges"
    );
}

#[test]
fn fractional_scale_rigid_drag_with_subpixel_jitter_skips_intra_window_reblur() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((2880, 1800).into());
    let optics = GlassOptics::default();
    let pane_id = Id::new();
    let card_id = Id::new();
    let floor_id = Id::new();
    let mut panes = Panes::default();

    let mut run = |dx: i32, dy: i32, jitter: i32, stamp: u64| {
        let win_rect = Rectangle::new((455 + dx, 88 + dy).into(), (1960, 1295).into());
        let pill_rect = Rectangle::new(
            (1100 + dx + jitter, 102 + dy + jitter).into(),
            (420, 60).into(),
        );
        let mut elements = vec![
            OutputElement::new(
                pane_id,
                Rectangle::new(pill_rect.loc, (0, 0).into()),
                Draw::Solid([0.0; 4]),
            ),
            OutputElement::new(
                card_id,
                Rectangle::new(
                    (1120 + dx + jitter, 110 + dy + jitter).into(),
                    (120, 50).into(),
                ),
                Draw::Solid([0.85, 0.3, 0.2, 1.0]),
            ),
            OutputElement::new(floor_id, win_rect, Draw::Solid([0.12, 0.13, 0.15, 1.0])),
        ];
        let mut item = intra_window_found(0, 3, pill_rect, win_rect, 1.75);
        item.content_stamp = Some(stamp);
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, 1.75),
            vec![item],
            ([0.0, 0.0, 0.0, 1.0], optics),
            (None, None),
            &mut panes,
            &mut elements,
        );
        (
            panes.surfaces[&pane_id].id,
            panes.surfaces[&pane_id].backdrop.history.count(),
        )
    };

    let (id0, count0) = run(0, 0, 0, 42);
    for (step, (dx, dy, jitter)) in [(14, 7, 1), (29, 15, -1), (43, 22, 1), (60, 30, 0)]
        .into_iter()
        .enumerate()
    {
        let (id, count) = run(dx, dy, jitter, 42);
        assert_eq!(
            id, id0,
            "step {step}: jittered rigid drag must not reallocate"
        );
        assert_eq!(
            count, count0,
            "step {step}: 1.75x subpixel rounding jitter must not re-blur intra-window backdrop"
        );
    }
    // Mutating content_stamp forces a fresh update when content actually changes.
    let (_, changed_count) = run(60, 30, 1, 43);
    assert!(
        changed_count > count0,
        "changed content_stamp must re-blur updated content"
    );
}

#[test]
fn shift_intra_window_backdrop_updates_when_valid_area_does_not_cover_needed() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((800, 400).into());
    let pill_id = Id::new();
    let left_id = Id::new();
    let right_id = Id::new();
    let mut panes = Panes::default();
    let optics = GlassOptics::default();

    let make = |win_x: i32, pill_w: i32, color: [f32; 4], stamp: u64| {
        let win = Rectangle::new((win_x, 0).into(), (600, 400).into());
        let pill = Rectangle::new((win_x + 80, 40).into(), (pill_w, 40).into());
        let mut mark = OutputElement::new(
            pill_id,
            Rectangle::new(pill.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        );
        mark.clip = Some(win);
        let elements = vec![
            mark,
            OutputElement::new(
                left_id,
                Rectangle::new(win.loc, (180, 400).into()),
                Draw::Solid(color),
            ),
            OutputElement::new(
                right_id,
                Rectangle::new((win.loc.x + 180, win.loc.y).into(), (420, 400).into()),
                Draw::Solid([0.1, 0.2, 0.9, 1.0]),
            ),
        ];
        let mut found = intra_window_found(0, 3, pill, win, 1.0);
        found.content_stamp = Some(stamp);
        (vec![found], elements)
    };

    // Frame 0: wide pill allocates a wide backdrop.area.
    let (found0, mut els0) = make(60, 320, [0.9, 0.1, 0.1, 1.0], 1);
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        found0,
        ([0.0; 4], optics),
        (None, None),
        &mut panes,
        &mut els0,
    );
    // Frame 1: pill narrows while content updates; reuse_existing keeps the
    // wide backdrop.area while Backdrop::update populates only valid_area.
    let (found1, mut els1) = make(60, 120, [0.2, 0.8, 0.2, 1.0], 2);
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        found1,
        ([0.0; 4], optics),
        (None, None),
        &mut panes,
        &mut els1,
    );
    let id1 = panes.surfaces[&pill_id].id;
    let count1 = panes.surfaces[&pill_id].backdrop.history.count();
    let area1 = panes.surfaces[&pill_id].backdrop.area;
    let valid1 = panes.surfaces[&pill_id].backdrop.valid_area();
    assert!(
        valid1.size.w < area1.size.w,
        "oversized backdrop should have narrower valid_area than area ({valid1:?} vs {area1:?})"
    );
    // Frame 2: window shifts rigidly while pill expands back inside
    // backdrop.area but past valid_area with unchanged content_stamp.
    let (found2, mut els2) = make(100, 300, [0.2, 0.8, 0.2, 1.0], 2);
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        found2,
        ([0.0; 4], optics),
        (None, None),
        &mut panes,
        &mut els2,
    );
    assert_eq!(panes.surfaces[&pill_id].id, id1);
    assert!(
        panes.surfaces[&pill_id].backdrop.history.count() > count1,
        "rigid shift expanding past valid_area must re-update backdrop"
    );
}

#[test]
fn title_pill_min_backdrop_reuses_single_backdrop_across_hover_switches() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((1920, 1080).into());
    let pill_id = Id::new();
    let mut panes = Panes::default();
    let optics = GlassOptics::default();
    let min_backdrop = Some(title_pill_min_backdrop(32, Scale::from(1.0), optics.shell));

    let mut run_hover = |loc: (i32, i32), width: i32| -> Id {
        let rect = Rectangle::new(loc.into(), (width, 32).into());
        let mut elements = vec![
            OutputElement::new(pill_id, rect, Draw::Solid([0.0; 4])),
            OutputElement::new(
                Id::new(),
                Rectangle::new((0, 0).into(), (960, 1080).into()),
                Draw::Solid([0.2, 0.3, 0.5, 1.0]),
            ),
            OutputElement::new(
                Id::new(),
                Rectangle::new((960, 0).into(), (960, 1080).into()),
                Draw::Solid([0.5, 0.2, 0.4, 1.0]),
            ),
        ];
        let found = vec![Found {
            index: 0,
            behind: 1,
            skip_below: 0,
            behind_end: None,
            behind_window: false,
            glass: Glass {
                shapes: Vec::new(),
                contrast: Contrast::Dark,
                frost: 3,
                bends: true,
            },
            placed: vec![Placed {
                rect: rect.to_f64(),
                radii: [16.0; 4],
                opacity: 1.0,
                fade: 0.0,
                scale: 1.0,
                at_edge: [false; 4],
            }],
            room: None,
            min_backdrop,
            within: None,
            clip: None,
            app: false,
            content_stamp: None,
            stretched: false,
            resizing: false,
            surface_alpha: 1.0,
        }];
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, 1.0),
            found,
            ([0.0, 0.0, 0.0, 1.0], optics),
            (None, None),
            &mut panes,
            &mut elements,
        );
        panes.surfaces[&pill_id].id
    };

    let first = run_hover((240, 320), 110);
    let second = run_hover((1100, 680), 340);
    let third = run_hover((620, 420), 180);
    assert_eq!(
        first, second,
        "growing width across rows must reuse backdrop"
    );
    assert_eq!(
        second, third,
        "shrinking width across rows must reuse backdrop"
    );
}

#[test]
fn occluded_lower_window_glass_skips_backdrop_allocation_and_releases_when_covered() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((1440, 900).into());
    let win = Rectangle::new((120, 100).into(), (800, 600).into());
    let pill = Rectangle::new((160, 120).into(), (300, 40).into());
    let lower_pill_id = Id::new();
    let upper_opaque_id = Id::new();
    let mut panes = Panes::default();
    let optics = GlassOptics::default();

    // Frame 1: lower window is fully covered by an upper opaque window.
    let mut upper_opaque =
        OutputElement::new(upper_opaque_id, win, Draw::Solid([0.2, 0.2, 0.2, 1.0]));
    upper_opaque.opaque = vec![win];
    let mut lower_mark = OutputElement::new(
        lower_pill_id,
        Rectangle::new(pill.loc, (0, 0).into()),
        Draw::Solid([0.0; 4]),
    );
    lower_mark.clip = Some(win);
    let lower_bg = OutputElement::new(Id::new(), win, Draw::Solid([0.8, 0.2, 0.2, 1.0]));
    let mut covered_els = vec![upper_opaque.clone(), lower_mark.clone(), lower_bg.clone()];
    let covered_found = vec![intra_window_found(1, 3, pill, win, 1.0)];
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        covered_found,
        ([0.0; 4], optics),
        (None, None),
        &mut panes,
        &mut covered_els,
    );
    assert!(
        panes.surfaces.is_empty(),
        "covered lower window must allocate zero glass backdrops"
    );
    assert!(
        panes.slots.is_empty(),
        "covered lower window must allocate zero pane slots"
    );

    // Frame 2: uncover the lower window so it allocates its backdrop.
    let mut uncovered_els = vec![lower_mark.clone(), lower_bg.clone()];
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        vec![intra_window_found(0, 2, pill, win, 1.0)],
        ([0.0; 4], optics),
        (None, None),
        &mut panes,
        &mut uncovered_els,
    );
    assert!(
        panes.surfaces.contains_key(&lower_pill_id),
        "uncovered window must allocate its glass backdrop"
    );

    // Frame 3: cover it again; its backdrop must be evicted from active surfaces.
    let mut re_covered_els = vec![upper_opaque, lower_mark, lower_bg];
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        vec![intra_window_found(1, 3, pill, win, 1.0)],
        ([0.0; 4], optics),
        (None, None),
        &mut panes,
        &mut re_covered_els,
    );
    assert!(
        !panes.surfaces.contains_key(&lower_pill_id),
        "covering an active glass window must drop its active backdrop"
    );
}

#[test]
fn upper_behind_window_sidebar_keeps_lower_glass_visible_under_unoccluded_blur_reach() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((1440, 900).into());
    let sidebar = Rectangle::new((100, 100).into(), (260, 600).into());
    let cover_strip = Rectangle::new((360, 100).into(), (540, 600).into());
    let lower_glass_rect = Rectangle::new((120, 140).into(), (200, 44).into());
    let upper_sb_id = Id::new();
    let lower_glass_id = Id::new();
    let mut panes = Panes::default();
    let optics = GlassOptics::default();

    // Upper window has a translucent behind_window sidebar over the left
    // side and an opaque content pane on the right; lower window's glass
    // sits behind the upper translucent sidebar (not behind the opaque pane).
    let mut upper_opaque =
        OutputElement::new(Id::new(), cover_strip, Draw::Solid([0.1, 0.1, 0.1, 1.0]));
    upper_opaque.opaque = vec![cover_strip];
    let mut elements = vec![
        OutputElement::new(
            upper_sb_id,
            Rectangle::new(sidebar.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        upper_opaque,
        OutputElement::new(
            lower_glass_id,
            Rectangle::new(lower_glass_rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(Id::new(), whole, Draw::Solid([0.2, 0.4, 0.7, 1.0])),
    ];
    let found = vec![
        behind_window_found(0, 2, sidebar, 1.0),
        behind_window_found(2, 3, lower_glass_rect, 1.0),
    ];
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        found,
        ([0.0; 4], optics),
        (None, None),
        &mut panes,
        &mut elements,
    );
    assert!(panes.surfaces.contains_key(&upper_sb_id));
    assert!(
        panes.surfaces.contains_key(&lower_glass_id),
        "lower glass visible behind a translucent upper sidebar must not be culled"
    );
}

#[test]
fn backdrop_truncated_after_glaze_keeps_outside_transparent_and_sidebar_blurred() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((360, 240).into());
    let sb_rect = Rectangle::new((40, 40).into(), (140, 160).into());
    let page_rect = Rectangle::new((180, 40).into(), (140, 160).into());
    let sb_id = Id::new();
    let mut elements = vec![
        OutputElement::new(Id::new(), page_rect, Draw::Solid([0.12, 0.14, 0.18, 1.0])),
        OutputElement::new(
            sb_id,
            Rectangle::new(sb_rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(
            Id::new(),
            Rectangle::new((40, 40).into(), (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(
            Id::new(),
            Rectangle::new((0, 0).into(), (110, 240).into()),
            Draw::Solid([0.90, 0.08, 0.08, 1.0]),
        ),
        OutputElement::new(
            Id::new(),
            Rectangle::new((110, 0).into(), (250, 240).into()),
            Draw::Solid([0.08, 0.15, 0.90, 1.0]),
        ),
    ];
    let mut panes = Panes::default();
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        vec![behind_window_found(1, 3, sb_rect, 1.0)],
        ([0.0; 4], GlassOptics::default()),
        (None, None),
        &mut panes,
        &mut elements,
    );
    elements.truncate(elements.len().saturating_sub(2));
    let texture = renderer::texture(&mut renderer, "snap-glaze", (360, 240)).expect("tex");
    scene::draw_into(
        &mut renderer,
        &texture,
        elements,
        whole.size,
        Transform::Normal,
        [0.0; 4],
    )
    .expect("drawn");
    let img = renderer::read(&mut renderer, &texture, whole).expect("read");
    let rgba = |x: i32, y: i32| {
        let at = ((y * 360 + x) * 4) as usize;
        [
            img.pixels[at],
            img.pixels[at + 1],
            img.pixels[at + 2],
            img.pixels[at + 3],
        ]
    };
    assert_eq!(rgba(8, 8)[3], 0, "outside frame must stay alpha == 0");
    let seam = rgba(110, 120);
    assert_eq!(seam[3], 255, "sidebar must stay opaque: {seam:?}");
    assert!(
        seam[0] > 70 && seam[2] > 70,
        "sidebar must keep blurred red/blue desktop backdrop: {seam:?}"
    );
}

#[test]
fn clarity_slider_drag_updates_pyramid_lod_in_place_without_reallocating_backdrop() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((800, 500).into());
    let pane_rect = Rectangle::new((120, 80).into(), (240, 200).into());
    let mark_id = Id::new();
    let red_id = Id::new();
    let blue_id = Id::new();
    let mut panes = Panes::default();

    let run = |renderer: &mut Renderer, panes: &mut Panes, clarity: f64| {
        let mut elements = vec![
            OutputElement::new(
                mark_id,
                Rectangle::new(pane_rect.loc, (0, 0).into()),
                Draw::Solid([0.0; 4]),
            ),
            OutputElement::new(
                red_id,
                Rectangle::new((0, 0).into(), (240, 500).into()),
                Draw::Solid([0.9, 0.1, 0.1, 1.0]),
            ),
            OutputElement::new(
                blue_id,
                Rectangle::new((240, 0).into(), (560, 500).into()),
                Draw::Solid([0.1, 0.2, 0.9, 1.0]),
            ),
        ];
        let optics = GlassOptics {
            shell: Optics { clarity },
            app: Optics { clarity },
        };
        glaze_all(
            renderer,
            (&Target::SDR, whole, 1.0),
            vec![behind_window_found(0, 1, pane_rect, 1.0)],
            ([0.0; 4], optics),
            (None, None),
            panes,
            &mut elements,
        );
    };

    run(&mut renderer, &mut panes, 0.0);
    let initial_id = panes.surfaces[&mark_id].id;
    let initial_behind_count = panes.surfaces[&mark_id].backdrop.behind().1.count();
    for clarity in [0.15_f64, 0.30, 0.50, 0.65] {
        run(&mut renderer, &mut panes, clarity);
        assert_eq!(
            panes.surfaces[&mark_id].id, initial_id,
            "clarity={clarity} must update LOD in place without reallocating backdrop"
        );
        assert_eq!(
            panes.surfaces[&mark_id].backdrop.behind().1.count(),
            initial_behind_count,
            "clarity={clarity} must not redraw behind texture"
        );
    }
}

#[test]
fn place_skips_zero_alpha_elements_and_scales_opacity_by_element_alpha() {
    let glass = Glass {
        shapes: vec![Shape {
            rect: Rectangle::new((0, 0).into(), (120, 28).into()),
            radii: [14; 4],
            opacity: 1.0,
        }],
        contrast: Contrast::Dark,
        frost: 3,
        bends: true,
    };
    let mut hidden = OutputElement::new(
        Id::new(),
        Rectangle::new((100, 100).into(), (120, 28).into()),
        Draw::Solid([0.0; 4]),
    );
    hidden.alpha = 0.0;
    assert!(
        place(
            0,
            &hidden,
            glass.clone(),
            (0, 0).into(),
            (120.0, 28.0).into()
        )
        .is_none()
    );

    let mut half = hidden;
    half.alpha = 0.5;
    let found = place(0, &half, glass, (0, 0).into(), (120.0, 28.0).into())
        .expect("half-faded panel must emit live glass");
    assert!((found.placed[0].opacity - 0.5).abs() < 1e-6);
}

#[test]
fn spare_for_reuses_oversized_shrinking_app_spare_and_buckets_stretched_growth() {
    let mut renderer = renderer::open_test_software();
    let output = Rectangle::from_size((2880, 1800).into());
    let blur = thinned(4, 0.5, 1.75);
    let now = Instant::now();
    let mut panes = Panes::default();

    // Evicted 490x1295 spare must be reused by a shrinking 474x1252 window
    // even when its `whole` is tighter than the spare area.
    let spare_area = Rectangle::new((100, 100).into(), (490, 1295).into());
    let spare = Backdrop::new(&mut renderer, spare_area, blur).expect("spare");
    let spare_tex = spare.behind().0.clone();
    panes.keep(spare, now);
    let shrinking_key = Id::new();
    let shrunk = Rectangle::new((140, 120).into(), (474, 1252).into());
    panes
        .fit_in(
            &mut renderer,
            shrinking_key,
            FitContext {
                needed: shrunk,
                whole: shrunk,
                move_bounds: output,
                blur,
                fourcc: DrmFourcc::Abgr8888,
                allow_oversize: true,
                intra_window: false,
                stretched: true,
                resizing: false,
                last_within: None,
                min_backdrop: None,
                now,
            },
        )
        .expect("fit shrinking from spare");
    assert!(panes.spare.is_empty(), "oversized spare must be claimed");
    assert!(
        panes.surfaces[&shrinking_key]
            .backdrop
            .behind()
            .0
            .same(&spare_tex),
        "shrinking app pane must reuse spare texture without vkAllocateMemory"
    );

    // Growing stretched app backdrop allocates at 64 px buckets so
    // 304x160 -> 312x168 -> 320x192 stays on one allocation.
    let grow_key = Id::new();
    let mut first_id = None;
    for (w, h) in [(304, 160), (312, 168), (320, 192)] {
        let needed = Rectangle::new((200, 200).into(), (w, h).into());
        panes
            .fit_in(
                &mut renderer,
                grow_key,
                FitContext {
                    needed,
                    whole: needed,
                    move_bounds: output,
                    blur,
                    fourcc: DrmFourcc::Abgr8888,
                    allow_oversize: true,
                    intra_window: false,
                    stretched: true,
                    resizing: false,
                    last_within: None,
                    min_backdrop: None,
                    now,
                },
            )
            .expect("fit growing stretched");
        let id = panes.surfaces[&grow_key].id;
        if let Some(prev) = first_id {
            assert_eq!(id, prev, "stretched bucket must avoid realloc for {w}x{h}");
        } else {
            first_id = Some(id);
        }
    }
}

#[test]
fn gauge_behind_index_includes_intra_canvas_backdrops_and_falls_back_to_floor() {
    let area = Rectangle::from_size((200, 100).into());
    let text_id = Id::new();
    let glass_top = Id::new();
    let header_band_id = Id::new();
    let glass_bottom = Id::new();
    let scrim_id = Id::new();
    let wallpaper_id = Id::new();
    let floor_id = Id::new();
    let desktop_id = Id::new();
    let solid = |id| OutputElement::new(id, area, Draw::Solid([0.0; 4]));
    // Front-to-back order: foreground text, toolbar pill glass, app header fill
    // band, lower scrolled header glass, scrim + wallpaper, floor, desktop.
    let elements = vec![
        solid(text_id),
        solid(glass_top),
        solid(header_band_id),
        solid(glass_bottom),
        solid(scrim_id),
        solid(wallpaper_id),
        solid(floor_id),
        solid(desktop_id),
    ];
    let floor = 6;
    // Plateless canvas with no glass panes measures strictly behind the floor.
    assert_eq!(
        gauge_behind_index(&elements, floor, area, std::iter::empty()),
        floor + 1
    );
    // Without Adaptive panes, starts right below the lowest non-behind_window glass pane.
    assert_eq!(
        gauge_behind_index(
            &elements,
            floor,
            area,
            [
                (glass_top, Contrast::Dark, area),
                (glass_bottom, Contrast::None, area),
            ]
            .into_iter(),
        ),
        4
    );
    // When an Adaptive toolbar pill sits above a lower scrolled header pane,
    // prefer the Adaptive pane so the gauge includes the header fill band behind it.
    assert_eq!(
        gauge_behind_index(
            &elements,
            floor,
            area,
            [
                (glass_top, Contrast::Adaptive, area),
                (glass_bottom, Contrast::None, area),
            ]
            .into_iter(),
        ),
        2
    );
    // Glass ids absent from the scene above `floor` fall back to `floor + 1`.
    assert_eq!(
        gauge_behind_index(
            &elements,
            floor,
            area,
            [(Id::new(), Contrast::Adaptive, area)].into_iter(),
        ),
        floor + 1
    );
}

#[test]
fn gauge_behind_index_respects_overlap_intervening_scrims_and_multi_island_bars() {
    let window = Rectangle::from_size((1280, 800).into());
    let marker = |id, rect: Rectangle<i32, Physical>| {
        OutputElement::new(
            id,
            Rectangle::new(rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        )
    };

    let top_toolbar = Rectangle::new((100, 12).into(), (400, 44).into());
    let top_meta = Rectangle::new((200, 12).into(), (300, 44).into());
    let bottom_pill = Rectangle::new((420, 720).into(), (440, 48).into());
    let (meta_glass, bottom_glass, buried_glass) = (Id::new(), Id::new(), Id::new());
    let lb_elements = vec![
        OutputElement::new(Id::new(), top_meta, Draw::Solid([1.0; 4])),
        marker(meta_glass, top_meta),
        OutputElement::new(Id::new(), bottom_pill, Draw::Solid([1.0; 4])),
        marker(bottom_glass, bottom_pill),
        OutputElement::new(Id::new(), window, Draw::Solid([0.0, 0.0, 0.0, 0.82])),
        OutputElement::new(Id::new(), top_toolbar, Draw::Solid([0.1; 4])),
        marker(buried_glass, top_toolbar),
        OutputElement::new(Id::new(), window, Draw::Solid([0.96, 0.96, 0.97, 1.0])),
        OutputElement::new(Id::new(), window, Draw::Solid([0.0; 4])),
    ];
    let lb_panes = [
        (meta_glass, Contrast::Adaptive, top_meta),
        (bottom_glass, Contrast::Adaptive, bottom_pill),
        (buried_glass, Contrast::Adaptive, top_toolbar),
    ];
    assert_eq!(
        gauge_behind_index(&lb_elements, 8, bottom_pill, lb_panes.into_iter()),
        4
    );
    assert_eq!(
        gauge_behind_index(&lb_elements, 8, top_meta, lb_panes.into_iter()),
        2
    );

    let mut opaque_cover = OutputElement::new(Id::new(), window, Draw::Solid([0.0; 4]));
    opaque_cover.opaque = vec![window];
    let mut opaque_elements = lb_elements;
    opaque_elements[4] = opaque_cover;
    assert_eq!(
        gauge_behind_index(&opaque_elements, 8, top_meta, lb_panes.into_iter()),
        2
    );

    let strip = Rectangle::new((16, 8).into(), (1248, 36).into());
    let start_rect = Rectangle::new((16, 8).into(), (220, 36).into());
    let center_rect = Rectangle::new((520, 8).into(), (240, 36).into());
    let end_rect = Rectangle::new((1044, 8).into(), (220, 36).into());
    let (end_glass, center_glass, start_glass) = (Id::new(), Id::new(), Id::new());
    let bar_elements = vec![
        OutputElement::new(Id::new(), end_rect, Draw::Solid([0.95, 0.96, 0.98, 0.07])),
        marker(end_glass, end_rect),
        OutputElement::new(
            Id::new(),
            center_rect,
            Draw::Solid([0.95, 0.96, 0.98, 0.07]),
        ),
        marker(center_glass, center_rect),
        OutputElement::new(Id::new(), start_rect, Draw::Solid([0.95, 0.96, 0.98, 0.07])),
        marker(start_glass, start_rect),
        OutputElement::new(Id::new(), strip, Draw::Solid([0.0; 4])),
        OutputElement::new(Id::new(), window, Draw::Solid([0.1, 0.2, 0.3, 1.0])),
    ];
    let bar_panes = [
        (end_glass, Contrast::Adaptive, end_rect),
        (center_glass, Contrast::Adaptive, center_rect),
        (start_glass, Contrast::Adaptive, start_rect),
    ];
    assert_eq!(
        gauge_behind_index(&bar_elements, 6, strip, bar_panes.into_iter()),
        6
    );
}

fn assert_shell_bars_clear_maximized_window(
    scale: f64,
    whole_size: (i32, i32),
    (bar_rect, win_rect, dock_rect): (
        Rectangle<i32, Physical>,
        Rectangle<i32, Physical>,
        Rectangle<i32, Physical>,
    ),
    optics: Optics,
) {
    let whole = Rectangle::from_size(whole_size.into());
    let bar_frost = u32::from(
        meridian_style::Style::new(meridian_style::Choices::default())
            .glass(meridian_style::Tier::Bar)
            .frost,
    );
    let blur = thinned(bar_frost, optics.clarity, scale);
    let blur_reach = reach(blur.0, blur.1);
    let bar_placed = Placed {
        rect: bar_rect.to_f64(),
        radii: [f64::from(bar_rect.size.h) * 0.5; 4],
        opacity: 1.0,
        fade: 0.0,
        scale,
        at_edge: [false; 4],
    };
    let dock_placed = Placed {
        rect: dock_rect.to_f64(),
        radii: [f64::from(dock_rect.size.h) * 0.24; 4],
        opacity: 1.0,
        fade: 0.0,
        scale,
        at_edge: [false; 4],
    };
    let refraction = optics.refraction();
    let bar_needed = needed_area_clipped(&[bar_placed], None, None, blur_reach, refraction, whole)
        .expect("bar needed");
    let dock_needed =
        needed_area_clipped(&[dock_placed], None, None, blur_reach, refraction, whole)
            .expect("dock needed");
    assert!(
        !bar_needed.overlaps(win_rect),
        "scale={scale}: Top Bar needed {bar_needed:?} must clear maximized window {win_rect:?}"
    );
    assert!(
        !dock_needed.overlaps(win_rect),
        "scale={scale}: Dock needed {dock_needed:?} must clear maximized window {win_rect:?}"
    );
}

fn shell_bar_found(index: usize, rect: Rectangle<i32, Physical>, radius: f64) -> Found {
    Found {
        index,
        behind: 2,
        skip_below: 0,
        behind_end: None,
        behind_window: false,
        glass: Glass {
            shapes: Vec::new(),
            contrast: Contrast::Adaptive,
            frost: u32::from(
                meridian_style::Style::new(meridian_style::Choices::default())
                    .glass(meridian_style::Tier::Bar)
                    .frost,
            ),
            bends: true,
        },
        placed: vec![Placed {
            rect: rect.to_f64(),
            radii: [radius; 4],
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
        resizing: false,
        surface_alpha: 1.0,
        min_backdrop: None,
    }
}

#[test]
fn top_bar_and_dock_skip_reblur_during_maximized_window_scroll() {
    let mut renderer = renderer::open_test_software();
    let optics = GlassOptics::default();

    for (scale, whole_size, rects) in [
        (
            1.75_f64,
            (2880, 1800),
            (
                Rectangle::new((14, 7).into(), (2852, 74).into()),
                Rectangle::new((16, 96).into(), (2848, 1503).into()),
                Rectangle::new((513, 1615).into(), (1854, 172).into()),
            ),
        ),
        (
            1.0_f64,
            (1646, 1029),
            (
                Rectangle::new((8, 4).into(), (1630, 42).into()),
                Rectangle::new((9, 55).into(), (1628, 859).into()),
                Rectangle::new((293, 923).into(), (1060, 98).into()),
            ),
        ),
        (
            2.0_f64,
            (3292, 2058),
            (
                Rectangle::new((16, 8).into(), (3260, 84).into()),
                Rectangle::new((18, 110).into(), (3256, 1718).into()),
                Rectangle::new((586, 1846).into(), (2120, 196).into()),
            ),
        ),
    ] {
        assert_shell_bars_clear_maximized_window(scale, whole_size, rects, optics.shell);
    }

    let whole = Rectangle::from_size((2880, 1800).into());
    let bar_rect = Rectangle::new((14, 7).into(), (2852, 74).into());
    let win_rect = Rectangle::new((16, 96).into(), (2848, 1503).into());
    let dock_rect = Rectangle::new((513, 1615).into(), (1854, 172).into());
    let (bar_id, dock_id, row_id, win_id, wp_id) =
        (Id::new(), Id::new(), Id::new(), Id::new(), Id::new());
    let mut panes = Panes::default();
    let run_scroll_frame = |renderer: &mut Renderer, panes: &mut Panes, scroll_y: i32| {
        let mut elements = vec![
            OutputElement::new(bar_id, bar_rect, Draw::Solid([0.0; 4])),
            OutputElement::new(dock_id, dock_rect, Draw::Solid([0.0; 4])),
            OutputElement::new(
                row_id,
                Rectangle::new((40, 96 + scroll_y).into(), (2800, 1400).into()),
                Draw::Solid([0.2, 0.4, 0.7, 1.0]),
            ),
            OutputElement::new(win_id, win_rect, Draw::Solid([0.95, 0.95, 0.96, 1.0])),
            OutputElement::new(wp_id, whole, Draw::Solid([0.05, 0.34, 0.38, 1.0])),
        ];
        glaze_all(
            renderer,
            (&Target::SDR, whole, 1.75),
            vec![
                shell_bar_found(0, bar_rect, 37.0),
                shell_bar_found(1, dock_rect, 42.0),
            ],
            ([0.0, 0.0, 0.0, 1.0], optics),
            (None, None),
            panes,
            &mut elements,
        );
    };

    run_scroll_frame(&mut renderer, &mut panes, 0);
    let bar_gen0 = panes.surfaces[&bar_id].backdrop.history.count();
    let dock_gen0 = panes.surfaces[&dock_id].backdrop.history.count();

    for scroll_y in [20, 48, 80] {
        run_scroll_frame(&mut renderer, &mut panes, scroll_y);
    }
    assert_eq!(
        panes.surfaces[&bar_id].backdrop.history.count(),
        bar_gen0,
        "Top Bar must not re-blur when maximized window scrolls"
    );
    assert_eq!(
        panes.surfaces[&dock_id].backdrop.history.count(),
        dock_gen0,
        "Dock must not re-blur when maximized window scrolls"
    );
}

#[test]
fn panes_gauge_due_and_fence_watching_track_in_flight_and_dirty_gauges() {
    let mut renderer = renderer::open_test_software();
    let area = Rectangle::from_size((64, 32).into());
    let key = Id::new();
    let mut panes = Panes::default();
    let gauge = Gauge::new(&mut renderer, area, Measure::Light).expect("gauge");
    panes.gauges.insert(key, gauge);

    let t0 = Instant::now();
    let white = [OutputElement::new(
        Id::new(),
        area,
        Draw::Solid([1.0, 1.0, 1.0, 1.0]),
    )];
    let _ = panes
        .gauges
        .get_mut(&key)
        .expect("gauge")
        .measure(&mut renderer, &white, [0.0; 4], t0);
    assert_eq!(
        panes.gauge_due(),
        Some(t0),
        "unwatched in-flight gauge readback must report immediate due time"
    );

    let fences = panes.take_gauge_fences();
    let seq = panes.gauges[&key]
        .reading_seq()
        .expect("gauge must have in-flight reading seq");
    if fences.is_empty() {
        // Software Vulkan completes synchronously and exports no sync_file fd;
        // mark the active sequence watched so watched-due logic always runs.
        panes.watched_gauges.insert(key, seq);
    } else {
        assert!(
            panes.take_gauge_fences().is_empty(),
            "already-watched readback must not return duplicate sync files"
        );
    }
    assert_eq!(
        panes.gauge_due(),
        None,
        "watched clean gauge readback must not re-arm immediate due time"
    );
    let black = [OutputElement::new(
        Id::new(),
        area,
        Draw::Solid([0.0, 0.0, 0.0, 1.0]),
    )];
    let t1 = t0 + Duration::from_millis(10);
    let _ = panes
        .gauges
        .get_mut(&key)
        .expect("gauge")
        .measure(&mut renderer, &black, [0.0; 4], t1);
    let expected_next = t0 + Duration::from_millis(33);
    assert_eq!(
        panes.gauge_due(),
        Some(expected_next),
        "dirty watched gauge must schedule next measure at read_at + EVERY"
    );
    panes.retain_gauges(&[]);
    assert!(
        panes.watched_gauges.is_empty(),
        "retaining empty gauge set must prune watched entries"
    );

    // Aggregate across multiple Panes (multi-output): a due gauge on a second
    // screen must not be masked by an idle first screen.
    let idle = Panes::default();
    let mut second = Panes::default();
    let second_key = Id::new();
    let mut second_gauge = Gauge::new(&mut renderer, area, Measure::Light).expect("gauge");
    let _ = second_gauge.measure(&mut renderer, &white, [0.0; 4], t0);
    second.gauges.insert(second_key, second_gauge);
    let combined = [idle.gauge_due(), second.gauge_due()]
        .into_iter()
        .flatten()
        .min();
    assert_eq!(combined, Some(t0));
}

#[test]
fn uniform_solid_below_ignores_rotated_solid_elements() {
    use crate::scene::Rotation;

    let rect = Rectangle::new((100, 100).into(), (200, 200).into());
    let needed = Rectangle::new((120, 120).into(), (80, 80).into());
    let mut solid = OutputElement::new(Id::new(), rect, Draw::Solid([0.2, 0.3, 0.4, 1.0]));
    assert!(
        uniform_solid_below(std::slice::from_ref(&solid), needed, [0.0; 4]).is_some(),
        "axis-aligned opaque solid covering needed should resolve uniformly"
    );

    solid.set_rotation(Rotation::new(
        2.5_f32.to_radians(),
        Point::from((200.0, 200.0)),
    ));
    assert_eq!(
        uniform_solid_below(&[solid], needed, [0.0; 4]),
        None,
        "rotated solid must not be treated as filling its axis-aligned bounding box"
    );
}

#[test]
fn fading_intra_window_surface_alpha_reuses_cached_backdrop_without_reblur() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((1200, 800).into());
    let win_rect = Rectangle::new((100, 100).into(), (600, 420).into());
    let pill_rect = Rectangle::new((160, 140).into(), (240, 72).into());
    let (pill_id, stripe_id, bg_id) = (Id::new(), Id::new(), Id::new());
    let mut panes = Panes::default();

    let run_alpha = |renderer: &mut Renderer, panes: &mut Panes, alpha: f32| {
        let mut stripe = OutputElement::new(
            stripe_id,
            Rectangle::new((180, 140).into(), (48, 72).into()),
            Draw::Solid([0.9, 0.3, 0.1, 1.0]),
        );
        stripe.alpha = alpha;
        let mut bg = OutputElement::new(bg_id, win_rect, Draw::Solid([0.15, 0.25, 0.55, 1.0]));
        bg.alpha = alpha;
        let mut elements = vec![
            OutputElement::new(
                pill_id,
                Rectangle::new(pill_rect.loc, (0, 0).into()),
                Draw::Solid([0.0; 4]),
            ),
            stripe,
            bg,
        ];
        let mut found = intra_window_found(0, 3, pill_rect, win_rect, 1.0);
        found.content_stamp = Some(0xFACE_0001);
        found.surface_alpha = alpha;
        found.placed[0].opacity = alpha;
        glaze_all(
            renderer,
            (&Target::SDR, whole, 1.0),
            vec![found],
            ([0.0; 4], GlassOptics::default()),
            (None, None),
            panes,
            &mut elements,
        );
    };

    run_alpha(&mut renderer, &mut panes, 1.0);
    let rev_full = panes.surfaces[&pill_id].backdrop.history.count();
    for alpha in [0.85, 0.62, 0.40] {
        run_alpha(&mut renderer, &mut panes, alpha);
        assert_eq!(
            panes.surfaces[&pill_id].backdrop.history.count(),
            rev_full,
            "intra-window fade to alpha={alpha} must reuse cached backdrop with zero re-blurs"
        );
    }
}

#[test]
fn rotated_glass_behind_upper_rotated_opaque_window_is_culled() {
    use crate::scene::Rotation;

    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((1200, 800).into());
    let upper_rect = Rectangle::new((100, 100).into(), (600, 500).into());
    let lower_win = Rectangle::new((180, 180).into(), (420, 320).into());
    let lower_pill = Rectangle::new((260, 240).into(), (180, 64).into());
    let (upper_id, pill_id, stripe_id, floor_id) = (Id::new(), Id::new(), Id::new(), Id::new());

    let rot = Rotation::new(2.5_f32.to_radians(), Point::from((400.0, 350.0)));
    let mut upper = OutputElement::new(upper_id, upper_rect, Draw::Solid([0.1, 0.1, 0.1, 1.0]));
    upper.opaque = vec![upper_rect];
    upper.set_rotation(rot);
    assert!(
        !upper.opaque.is_empty(),
        "upper rotated opaque window must carry inscribed opaque box"
    );

    let mut marker = OutputElement::new(
        pill_id,
        Rectangle::new(lower_pill.loc, (0, 0).into()),
        Draw::Solid([0.0; 4]),
    );
    marker.set_rotation(rot);
    let mut stripe = OutputElement::new(
        stripe_id,
        Rectangle::new((280, 240).into(), (40, 64).into()),
        Draw::Solid([0.9, 0.2, 0.2, 1.0]),
    );
    stripe.set_rotation(rot);
    let mut floor = OutputElement::new(floor_id, lower_win, Draw::Solid([0.2, 0.3, 0.6, 1.0]));
    floor.set_rotation(rot);

    let mut elements = vec![upper, marker, stripe, floor];
    let mut panes = Panes::default();
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        vec![intra_window_found(1, 4, lower_pill, lower_win, 1.0)],
        ([0.0; 4], GlassOptics::default()),
        (None, None),
        &mut panes,
        &mut elements,
    );
    assert!(
        panes.surfaces.is_empty() && panes.atlases.is_empty(),
        "rotated glass completely covered by upper rotated window's inscribed opaque box must be culled"
    );
}
