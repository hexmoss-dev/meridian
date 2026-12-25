use super::super::*;
use super::{
    behind_window_found, docked_band_found, glass_marker, intra_window_found, pill_drop_shadow,
    render_region_rgba,
};

fn layer_glass_found(
    index: usize,
    rect: Rectangle<i32, Physical>,
    surface: Rectangle<i32, Physical>,
    frost: u32,
    opacity: f32,
    scale: f64,
) -> Found {
    Found {
        index,
        behind: index + 1,
        behind_end: None,
        behind_window: false,
        glass: Glass {
            shapes: Vec::new(),
            contrast: Contrast::Dark,
            frost,
            bends: true,
        },
        placed: vec![Placed {
            rect: rect.to_f64(),
            radii: [18.0; 4],
            opacity,
            fade: 0.0,
            scale,
            at_edge: [false; 4],
        }],
        room: None,
        within: Some(surface),
        clip: None,
        app: false,
        content_stamp: None,
        stretched: false,
        resizing: false,
        min_backdrop: None,
    }
}

#[test]
fn floating_dock_islands_and_stacked_banners_coalesce_on_layer_surfaces() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((2880, 1800).into());
    let scale = 2.0_f64;

    let mut count_backdrops = |surface: Rectangle<i32, Physical>,
                               rects: &[Rectangle<i32, Physical>],
                               frost: u32,
                               fill_color: [f32; 4]| {
        let mut elements = Vec::new();
        let mut found = Vec::new();
        for &rect in rects.iter().rev() {
            let mut fill = OutputElement::new(Id::new(), rect, Draw::Solid(fill_color));
            fill.clip = Some(surface);
            elements.push(fill);
            let mut shadow = pill_drop_shadow(rect);
            shadow.clip = Some(surface);
            elements.push(shadow);
            let marker_index = elements.len();
            let mut marker = glass_marker(rect);
            marker.clip = Some(surface);
            elements.push(marker);
            found.push(layer_glass_found(
                marker_index,
                rect,
                surface,
                frost,
                1.0,
                scale,
            ));
        }
        elements.push(OutputElement::new(
            Id::new(),
            whole,
            Draw::Solid([0.1, 0.25, 0.45, 1.0]),
        ));
        let mut panes = Panes::default();
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, scale),
            found,
            ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
            (None, None),
            &mut panes,
            &mut elements,
        );
        panes.surfaces.len()
    };

    // Floating-island dock: 3 adjacent Tier::Bar (frost=3) islands on one layer surface.
    let dock_backdrops = count_backdrops(
        Rectangle::new((600, 1620).into(), (1680, 160).into()),
        &[
            Rectangle::new((760, 1650).into(), (520, 108).into()),
            Rectangle::new((1304, 1650).into(), (320, 108).into()),
            Rectangle::new((1648, 1650).into(), (240, 108).into()),
        ],
        3,
        [0.05, 0.05, 0.08, 0.12],
    );
    assert_eq!(
        dock_backdrops, 1,
        "floating dock islands on one layer surface must share 1 Backdrop"
    );

    // Stacked notification banners: 3 Tier::Card (frost=4) cards with 16 px (8 logical px) gaps.
    let banner_backdrops = count_backdrops(
        Rectangle::new((2100, 64).into(), (760, 680).into()),
        &[
            Rectangle::new((2120, 80).into(), (720, 160).into()),
            Rectangle::new((2120, 256).into(), (720, 160).into()),
            Rectangle::new((2120, 432).into(), (720, 160).into()),
        ],
        4,
        [0.08, 0.08, 0.12, 0.14],
    );
    assert_eq!(
        banner_backdrops, 1,
        "stacked notification banners on one layer surface must share 1 Backdrop"
    );
}

#[test]
fn distant_floating_bar_islands_and_separate_layer_surfaces_stay_isolated() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((2880, 1800).into());
    let bar_surface = Rectangle::new((0, 0).into(), (2880, 80).into());
    let other_surface = Rectangle::new((0, 0).into(), (2880, 120).into());
    let scale = 2.0_f64;

    let rects = [
        (
            Rectangle::new((16, 12).into(), (180, 56).into()),
            bar_surface,
        ),
        (
            Rectangle::new((212, 12).into(), (160, 56).into()),
            bar_surface,
        ),
        (
            Rectangle::new((2620, 12).into(), (240, 56).into()),
            bar_surface,
        ),
        (
            Rectangle::new((388, 12).into(), (160, 56).into()),
            other_surface,
        ),
    ];
    let mut elements = Vec::new();
    let mut found = Vec::new();
    for &(rect, surface) in rects.iter().rev() {
        let marker_index = elements.len();
        let mut marker = glass_marker(rect);
        marker.clip = Some(surface);
        elements.push(marker);
        found.push(layer_glass_found(
            marker_index,
            rect,
            surface,
            3,
            1.0,
            scale,
        ));
    }
    elements.push(OutputElement::new(
        Id::new(),
        whole,
        Draw::Solid([0.1, 0.25, 0.45, 1.0]),
    ));
    let mut panes = Panes::default();
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, scale),
        found,
        ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
        (None, None),
        &mut panes,
        &mut elements,
    );
    assert_eq!(
        panes.surfaces.len(),
        3,
        "adjacent bar islands coalesce (1), distant right island stays separate (2), distinct surface clip stays separate (3)"
    );
}

#[test]
fn multi_member_fading_layer_cluster_skips_behind_culling_while_single_member_keeps_it() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((1600, 900).into());
    let surface = Rectangle::new((100, 100).into(), (700, 200).into());
    let left = Rectangle::new((120, 120).into(), (260, 140).into());
    let right = Rectangle::new((400, 120).into(), (260, 140).into());

    let mut single_els = vec![
        {
            let mut m = glass_marker(left);
            m.clip = Some(surface);
            m
        },
        OutputElement::new(Id::new(), whole, Draw::Solid([0.2, 0.3, 0.4, 1.0])),
    ];
    let mut single_panes = Panes::default();
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        vec![layer_glass_found(0, left, surface, 3, 0.5, 1.0)],
        ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
        (None, None),
        &mut single_panes,
        &mut single_els,
    );
    assert!(
        single_els
            .iter()
            .any(|el| matches!(el.draw, Draw::Texture(_)) && !el.opaque.is_empty()),
        "single fading layer pane should keep opaque sharp_behind culling"
    );

    let mut multi_els = vec![
        {
            let mut m = glass_marker(right);
            m.clip = Some(surface);
            m
        },
        {
            let mut m = glass_marker(left);
            m.clip = Some(surface);
            m
        },
        OutputElement::new(Id::new(), whole, Draw::Solid([0.2, 0.3, 0.4, 1.0])),
    ];
    let mut multi_panes = Panes::default();
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        vec![
            layer_glass_found(0, right, surface, 3, 0.5, 1.0),
            layer_glass_found(1, left, surface, 3, 0.5, 1.0),
        ],
        ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
        (None, None),
        &mut multi_panes,
        &mut multi_els,
    );
    assert_eq!(multi_panes.surfaces.len(), 1);
    assert!(
        multi_els
            .iter()
            .all(|el| !matches!(el.draw, Draw::Texture(_))),
        "multi-member fading behind_end=None cluster must not emit opaque sharp_behind over sibling shadows"
    );
}

#[test]
fn shell_and_app_optics_apply_independently_and_never_coalesce() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((1600, 900).into());
    let surface = Rectangle::new((100, 100).into(), (600, 200).into());
    let shell_rect = Rectangle::new((120, 120).into(), (200, 120).into());
    let app_rect = Rectangle::new((340, 120).into(), (200, 120).into());
    let shell_id = Id::new();
    let app_id = Id::new();
    let optics = GlassOptics {
        shell: Optics {
            clarity: 0.0,
            refraction: 0.2,
            bend: Bend::Inward,
        },
        app: Optics {
            clarity: 1.0,
            refraction: 0.9,
            bend: Bend::Inward,
        },
    };
    let mut elements = vec![
        {
            let mut m = OutputElement::new(
                app_id,
                Rectangle::new(app_rect.loc, (0, 0).into()),
                Draw::Solid([0.0; 4]),
            );
            m.clip = Some(surface);
            m
        },
        {
            let mut m = OutputElement::new(
                shell_id,
                Rectangle::new(shell_rect.loc, (0, 0).into()),
                Draw::Solid([0.0; 4]),
            );
            m.clip = Some(surface);
            m
        },
        OutputElement::new(Id::new(), whole, Draw::Solid([0.2, 0.3, 0.5, 1.0])),
    ];
    let mut app_found = layer_glass_found(0, app_rect, surface, 3, 1.0, 1.0);
    app_found.app = true;
    let shell_found = layer_glass_found(1, shell_rect, surface, 3, 1.0, 1.0);
    let mut panes = Panes::default();
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        vec![app_found, shell_found],
        ([0.0, 0.0, 0.0, 1.0], optics),
        (None, None),
        &mut panes,
        &mut elements,
    );
    assert_eq!(
        panes.surfaces.len(),
        2,
        "shell and app panes must never coalesce into one backdrop"
    );
    let shell_blur = (
        panes.surfaces[&shell_id].backdrop.halvings,
        panes.surfaces[&shell_id].backdrop.spread,
    );
    let app_blur = (
        panes.surfaces[&app_id].backdrop.halvings,
        panes.surfaces[&app_id].backdrop.spread,
    );
    assert_eq!(shell_blur, thinned(3, 0.0, 1.0));
    assert_eq!(app_blur, thinned(3, 1.0, 1.0));
    assert_ne!(shell_blur, app_blur);
}

fn overview_window_scene(
    [header_id, sidebar_id, tile_id, floor_id, wall_a, wall_b]: [Id; 6],
    s: f64,
) -> (Rectangle<i32, Physical>, Vec<Found>, Vec<OutputElement>) {
    let win_w = (1960.0 * s).round() as i32;
    let win_h = (1295.0 * s).round() as i32;
    let win_x = 455 + ((1.0 - s) * 260.0).round() as i32;
    let win_y = 88 + ((1.0 - s) * 180.0).round() as i32;
    let win_rect = Rectangle::new((win_x, win_y).into(), (win_w, win_h).into());
    let sb_w = (490.0 * s).round() as i32;
    let sb_rect = Rectangle::new(win_rect.loc, (sb_w, win_h).into());
    let band_rect = Rectangle::new(
        (win_x + sb_w, win_y).into(),
        (win_w - sb_w, (88.0 * s).round() as i32).into(),
    );
    let mut hdr_mark = OutputElement::new(
        header_id,
        Rectangle::new(band_rect.loc, (0, 0).into()),
        Draw::Solid([0.0; 4]),
    );
    hdr_mark.clip = Some(win_rect);
    let mut sb_mark = OutputElement::new(
        sidebar_id,
        Rectangle::new(sb_rect.loc, (0, 0).into()),
        Draw::Solid([0.0; 4]),
    );
    sb_mark.clip = Some(sb_rect);
    let elements = vec![
        hdr_mark,
        OutputElement::new(
            tile_id,
            Rectangle::new(
                (band_rect.loc.x + 12, band_rect.loc.y + 8).into(),
                (80, 60).into(),
            ),
            Draw::Solid([0.9, 0.25, 0.15, 1.0]),
        ),
        sb_mark,
        OutputElement::new(floor_id, win_rect, Draw::Solid([0.14, 0.16, 0.19, 1.0])),
        OutputElement::new(
            wall_a,
            Rectangle::new((0, 0).into(), (1440, 1800).into()),
            Draw::Solid([0.15, 0.45, 0.90, 1.0]),
        ),
        OutputElement::new(
            wall_b,
            Rectangle::new((1440, 0).into(), (1440, 1800).into()),
            Draw::Solid([0.20, 0.55, 0.85, 1.0]),
        ),
    ];
    let found = vec![
        docked_band_found(0, 4, band_rect, win_rect, 1.75),
        behind_window_found(2, 4, sb_rect, 1.75),
    ];
    (sb_rect, found, elements)
}

#[test]
fn overview_shrink_and_exit_reuse_intra_window_and_behind_window_backdrops_without_realloc() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((2880, 1800).into());
    let optics = GlassOptics::default();
    let ids = [
        Id::new(),
        Id::new(),
        Id::new(),
        Id::new(),
        Id::new(),
        Id::new(),
    ];
    let [header_id, sidebar_id, ..] = ids;
    let mut panes = Panes::default();
    let mut first_header = None;
    let mut first_sidebar = None;

    // Enter 6-window Overview down to 0.3x (~1/11 area) and exit back to 1.0x.
    let scales: [f64; 8] = [1.0, 0.7, 0.45, 0.3, 0.3, 0.5, 0.75, 1.0];
    for (step, &s) in scales.iter().enumerate() {
        let (sb_rect, found, mut elements) = overview_window_scene(ids, s);
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, 1.75),
            found,
            ([0.0, 0.0, 0.0, 1.0], optics),
            (None, None),
            &mut panes,
            &mut elements,
        );
        let hdr = &panes.surfaces[&header_id];
        let sb = &panes.surfaces[&sidebar_id];
        if let Some(id) = first_header {
            assert_eq!(
                hdr.id, id,
                "step {step} (scale {s}): intra-window header must not reallocate during 6-win Overview"
            );
        } else {
            first_header = Some(hdr.id);
        }
        if let Some(id) = first_sidebar {
            assert_eq!(
                sb.id, id,
                "step {step} (scale {s}): behind_window sidebar must not reallocate during 6-win Overview"
            );
        } else {
            first_sidebar = Some(sb.id);
        }
        if step == 3 {
            // At 0.3x oversized behind_window must not bleed black clear color into its edge.
            let edge = Rectangle::new((sb_rect.loc.x + 2, sb_rect.loc.y + 2).into(), (4, 4).into());
            let rgba = render_region_rgba(&mut renderer, "oversize-sb", whole, edge, elements);
            assert!(
                rgba[2] > 180,
                "oversized behind_window sidebar bled black clear color near edge: {rgba:?}"
            );
        }
    }
}

#[test]
fn overview_highlight_ahead_of_floor_does_not_shift_behind_window_sidebar_glass() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((800, 600).into());
    let win_rect: Rectangle<i32, Physical> = Rectangle::new((120, 90).into(), (400, 300).into());
    let sb_rect: Rectangle<i32, Physical> = Rectangle::new(win_rect.loc, (140, 300).into());
    let optics = GlassOptics::default();
    let (sidebar_id, floor_id, wall_id) = (Id::new(), Id::new(), Id::new());
    let highlight_els: Vec<OutputElement> = crate::render::overview_highlight_shapes(
        (Id::new(), Id::new()),
        Rectangle::new((120.0, 90.0).into(), (400.0, 300.0).into()),
        Point::default(),
        12.0,
        (true, 1.0, true),
    )
    .into_iter()
    .map(|shape| shape.element(Scale::from(1.0)))
    .collect();
    assert!(highlight_els.iter().all(|el| el.hole.is_some()));

    let render_sidebar =
        |renderer: &mut Renderer, ahead: &[OutputElement], behind_floor: &[OutputElement]| {
            let mut sb_mark = OutputElement::new(
                sidebar_id,
                Rectangle::new(sb_rect.loc, (0, 0).into()),
                Draw::Solid([0.0; 4]),
            );
            sb_mark.clip = Some(sb_rect);
            let mut elements = ahead.to_vec();
            let sb_index = elements.len();
            elements.push(sb_mark);
            elements.push(OutputElement::new(
                floor_id,
                win_rect,
                Draw::Solid([0.14, 0.16, 0.19, 1.0]),
            ));
            let behind_start = elements.len();
            elements.extend_from_slice(behind_floor);
            elements.push(OutputElement::new(
                wall_id,
                whole,
                Draw::Solid([0.12, 0.30, 0.72, 1.0]),
            ));
            let mut panes = Panes::default();
            glaze_all(
                renderer,
                (&Target::SDR, whole, 1.0),
                vec![behind_window_found(sb_index, behind_start, sb_rect, 1.0)],
                ([0.0, 0.0, 0.0, 1.0], optics),
                (None, None),
                &mut panes,
                &mut elements,
            );
            let edge = Rectangle::new(
                (sb_rect.loc.x + 2, sb_rect.loc.y + 40).into(),
                (4, 4).into(),
            );
            render_region_rgba(renderer, "sb-order", whole, edge, elements)
        };

    let baseline = render_sidebar(&mut renderer, &[], &[]);
    let with_highlight_ahead = render_sidebar(&mut renderer, &highlight_els, &[]);
    let with_highlight_behind = render_sidebar(&mut renderer, &[], &highlight_els);
    assert_eq!(
        with_highlight_ahead, baseline,
        "hollow overview_highlight ahead of window floor must not shift behind_window sidebar glass"
    );
    assert_ne!(
        with_highlight_behind, baseline,
        "overview_highlight placed behind floor would bleed into behind_window sidebar blur reach"
    );
}

#[test]
fn overview_scaled_intra_window_backdrop_skips_reblur_and_maps_scaled_uvs() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((2880, 1800).into());
    let optics = GlassOptics::default();
    let header_id = Id::new();
    let tile_id = Id::new();
    let floor_id = Id::new();
    let mut panes = Panes::default();

    let make_frame = |s: f64, stamp: u64, red: f32| {
        let win_w = (1960.0 * s).round() as i32;
        let win_h = (1295.0 * s).round() as i32;
        let win_x = 455 + ((1.0 - s) * 260.0).round() as i32;
        let win_y = 88 + ((1.0 - s) * 180.0).round() as i32;
        let win_rect = Rectangle::new((win_x, win_y).into(), (win_w, win_h).into());
        let sb_w = (490.0 * s).round() as i32;
        let band_rect = Rectangle::new(
            (win_x + sb_w, win_y).into(),
            (win_w - sb_w, (88.0 * s).round() as i32).into(),
        );
        let mut hdr_mark = OutputElement::new(
            header_id,
            Rectangle::new(band_rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        );
        hdr_mark.clip = Some(win_rect);
        let tile_rect = Rectangle::new(
            (
                band_rect.loc.x + (16.0 * s).round() as i32,
                band_rect.loc.y + (8.0 * s).round() as i32,
            )
                .into(),
            ((400.0 * s).round() as i32, (80.0 * s).round() as i32).into(),
        );
        let elements = vec![
            hdr_mark,
            OutputElement::new(tile_id, tile_rect, Draw::Solid([red, 0.12, 0.12, 1.0])),
            OutputElement::new(floor_id, win_rect, Draw::Solid([0.14, 0.16, 0.19, 1.0])),
        ];
        let mut item = docked_band_found(0, 3, band_rect, win_rect, 1.75 * s);
        item.content_stamp = Some(stamp);
        item.stretched = (s - 1.0).abs() > 1e-6;
        (band_rect, vec![item], elements)
    };

    let (_, found0, mut els0) = make_frame(1.0, 42, 0.9);
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.75),
        found0,
        ([0.0, 0.0, 0.0, 1.0], optics),
        (None, None),
        &mut panes,
        &mut els0,
    );
    let id0 = panes.surfaces[&header_id].id;
    let count0 = panes.surfaces[&header_id].backdrop.history.count();

    for (step, &s) in [0.82_f64, 0.60, 0.42, 0.60, 0.82, 1.0].iter().enumerate() {
        let (band_rect, found, mut elements) = make_frame(s, 42, 0.9);
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, 1.75),
            found,
            ([0.0, 0.0, 0.0, 1.0], optics),
            (None, None),
            &mut panes,
            &mut elements,
        );
        assert_eq!(panes.surfaces[&header_id].id, id0, "step {step} realloc");
        assert_eq!(
            panes.surfaces[&header_id].backdrop.history.count(),
            count0,
            "step {step} (scale {s}): static intra-window header must skip re-blur during Overview zoom"
        );
        if step == 2 {
            let sample = Rectangle::new(
                (band_rect.loc.x + 60, band_rect.loc.y + 12).into(),
                (4, 4).into(),
            );
            let rgba = render_region_rgba(&mut renderer, "scaled-hdr", whole, sample, elements);
            assert!(
                rgba[0] > rgba[2] + 40,
                "scaled reused backdrop must still align red content under header, got {rgba:?}"
            );
        }
    }

    // Changing content_stamp while scaled forces a fresh blur update.
    let (_, found_changed, mut els_changed) = make_frame(0.42, 43, 0.15);
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.75),
        found_changed,
        ([0.0, 0.0, 0.0, 1.0], optics),
        (None, None),
        &mut panes,
        &mut els_changed,
    );
    assert!(
        panes.surfaces[&header_id].backdrop.history.count() > count0,
        "changed content_stamp while scaled must re-blur"
    );
}

#[test]
fn occluded_window_expanding_out_of_overview_skips_midflight_reallocs_and_refreshes_at_rest() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((2880, 1800).into());
    let optics = GlassOptics::default();
    let header_id = Id::new();
    let tile_id = Id::new();
    let floor_id = Id::new();
    let mut panes = Panes::default();

    let make_frame = |s: f64, stretched: bool| {
        let win_w = (1960.0 * s).round() as i32;
        let win_h = (1295.0 * s).round() as i32;
        let win_x = 455 + ((1.0 - s) * 260.0).round() as i32;
        let win_y = 88 + ((1.0 - s) * 180.0).round() as i32;
        let win_rect = Rectangle::new((win_x, win_y).into(), (win_w, win_h).into());
        let sb_w = (490.0 * s).round() as i32;
        let band_rect = Rectangle::new(
            (win_x + sb_w, win_y).into(),
            (win_w - sb_w, (88.0 * s).round() as i32).into(),
        );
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
                    (100, 40).into(),
                ),
                Draw::Solid([0.2, 0.7, 0.3, 1.0]),
            ),
            OutputElement::new(floor_id, win_rect, Draw::Solid([0.14, 0.16, 0.19, 1.0])),
        ];
        let mut item = docked_band_found(0, 3, band_rect, win_rect, 1.75 * s);
        item.content_stamp = Some(99);
        item.stretched = stretched;
        (vec![item], elements)
    };

    let (found0, mut els0) = make_frame(0.42, true);
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.75),
        found0,
        ([0.0, 0.0, 0.0, 1.0], optics),
        (None, None),
        &mut panes,
        &mut els0,
    );
    let small_id = panes.surfaces[&header_id].id;
    let small_count = panes.surfaces[&header_id].backdrop.history.count();
    let small_width = panes.surfaces[&header_id].backdrop.area.size.w;

    for s in [0.60_f64, 0.80, 0.94] {
        let (found, mut elements) = make_frame(s, true);
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, 1.75),
            found,
            ([0.0, 0.0, 0.0, 1.0], optics),
            (None, None),
            &mut panes,
            &mut elements,
        );
        assert_eq!(
            panes.surfaces[&header_id].id, small_id,
            "scale {s}: expanding stretched window must not reallocate mid-flight"
        );
        assert_eq!(
            panes.surfaces[&header_id].backdrop.history.count(),
            small_count,
            "scale {s}: expanding stretched window must not re-blur mid-flight"
        );
    }

    let (found_rest, mut els_rest) = make_frame(1.0, false);
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.75),
        found_rest,
        ([0.0, 0.0, 0.0, 1.0], optics),
        (None, None),
        &mut panes,
        &mut els_rest,
    );
    assert!(
        panes.surfaces[&header_id].backdrop.area.size.w > small_width,
        "settling at native 1.0x must refresh from small Overview backdrop"
    );
}

#[test]
fn intra_window_pane_over_behind_window_glass_still_reblurs_on_overview_zoom() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((1600, 900).into());
    let optics = GlassOptics::default();
    let pill_id = Id::new();
    let sb_id = Id::new();
    let floor_id = Id::new();
    let wall_a = Id::new();
    let wall_b = Id::new();
    let mut panes = Panes::default();

    let make_frame = |s: f64, dx: i32| {
        let win_w = (900.0 * s).round() as i32;
        let win_h = (600.0 * s).round() as i32;
        let win_rect = Rectangle::new((100 + dx, 80).into(), (win_w, win_h).into());
        let sb_rect = Rectangle::new(win_rect.loc, ((300.0 * s).round() as i32, win_h).into());
        let pill_rect = Rectangle::new(
            (win_rect.loc.x + 12, win_rect.loc.y + 12).into(),
            ((200.0 * s).round() as i32, (48.0 * s).round() as i32).into(),
        );
        let mut pill_mark = OutputElement::new(
            pill_id,
            Rectangle::new(pill_rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        );
        pill_mark.clip = Some(win_rect);
        let mut sb_mark = OutputElement::new(
            sb_id,
            Rectangle::new(sb_rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        );
        sb_mark.clip = Some(sb_rect);
        let elements = vec![
            pill_mark,
            sb_mark,
            OutputElement::new(floor_id, win_rect, Draw::Solid([0.14, 0.16, 0.19, 1.0])),
            OutputElement::new(
                wall_a,
                Rectangle::new((0, 0).into(), (800, 900).into()),
                Draw::Solid([0.9, 0.1, 0.1, 1.0]),
            ),
            OutputElement::new(
                wall_b,
                Rectangle::new((800, 0).into(), (800, 900).into()),
                Draw::Solid([0.1, 0.2, 0.9, 1.0]),
            ),
        ];
        let mut pill = intra_window_found(0, 2, pill_rect, win_rect, 1.0 * s);
        pill.content_stamp = Some(77);
        pill.stretched = (s - 1.0).abs() > 1e-6;
        let sb = behind_window_found(1, 3, sb_rect, 1.0 * s);
        (vec![pill, sb], elements)
    };

    let (found0, mut els0) = make_frame(1.0, 0);
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        found0,
        ([0.0, 0.0, 0.0, 1.0], optics),
        (None, None),
        &mut panes,
        &mut els0,
    );
    let count0 = panes.surfaces[&pill_id].backdrop.history.count();

    let (found1, mut els1) = make_frame(0.6, 650);
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        found1,
        ([0.0, 0.0, 0.0, 1.0], optics),
        (None, None),
        &mut panes,
        &mut els1,
    );
    assert!(
        panes.surfaces[&pill_id].backdrop.history.count() > count0,
        "intra-window pane overlapping behind_window glass must re-blur as wallpaper behind it changes"
    );
}

fn split_sidebar_header_scene(
    ids: [Id; 6],
    whole: Rectangle<i32, Physical>,
    s: f64,
    stretched: bool,
    bg_color: [f32; 4],
) -> (Vec<Found>, Vec<OutputElement>) {
    let [sb_pill_id, hdr_pill_id, sb_id, page_id, floor_id, bg_id] = ids;
    let win = Rectangle::new(
        (120, 80).into(),
        ((900.0 * s).round() as i32, (600.0 * s).round() as i32).into(),
    );
    let sb_w = (260.0 * s).round() as i32;
    let sb_rect = Rectangle::new(win.loc, (sb_w, win.size.h).into());
    let pad_y = (12.0 * s).round() as i32;
    let sb_pill = Rectangle::new(
        (win.loc.x + (12.0 * s).round() as i32, win.loc.y + pad_y).into(),
        ((200.0 * s).round() as i32, (44.0 * s).round() as i32).into(),
    );
    let hdr_pill = Rectangle::new(
        (
            win.loc.x + sb_w + (48.0 * s).round() as i32,
            win.loc.y + pad_y,
        )
            .into(),
        ((360.0 * s).round() as i32, (44.0 * s).round() as i32).into(),
    );
    let page_rect = Rectangle::new(
        (win.loc.x + sb_w, win.loc.y).into(),
        (win.size.w - sb_w, win.size.h).into(),
    );
    let elements = vec![
        OutputElement::new(
            sb_pill_id,
            Rectangle::new(sb_pill.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(
            hdr_pill_id,
            Rectangle::new(hdr_pill.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(
            page_id,
            Rectangle::new(
                (hdr_pill.loc.x + 10, hdr_pill.loc.y + 6).into(),
                (80, 24).into(),
            ),
            Draw::Solid([0.2, 0.5, 0.8, 1.0]),
        ),
        OutputElement::new(Id::new(), page_rect, Draw::Solid([0.14, 0.16, 0.19, 1.0])),
        OutputElement::new(
            sb_id,
            Rectangle::new(sb_rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(
            floor_id,
            Rectangle::new(win.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(bg_id, whole, Draw::Solid(bg_color)),
    ];
    let mut sb_pill_found = intra_window_found(0, 5, sb_pill, win, s);
    sb_pill_found.content_stamp = Some(7);
    sb_pill_found.stretched = stretched;
    let mut hdr_pill_found = intra_window_found(1, 5, hdr_pill, win, s);
    hdr_pill_found.content_stamp = Some(7);
    hdr_pill_found.stretched = stretched;
    let mut sb_found = behind_window_found(4, 6, sb_rect, s);
    sb_found.within = Some(win);
    sb_found.stretched = stretched;
    (vec![sb_pill_found, hdr_pill_found, sb_found], elements)
}

#[test]
fn main_header_pill_reuses_across_overview_while_sidebar_pill_tracks_live_glass() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((1600, 900).into());
    let optics = GlassOptics::default();
    let ids = [
        Id::new(),
        Id::new(),
        Id::new(),
        Id::new(),
        Id::new(),
        Id::new(),
    ];
    let [sb_pill_id, hdr_pill_id, ..] = ids;
    let mut panes = Panes::default();
    let run = |renderer: &mut Renderer,
               panes: &mut Panes,
               s: f64,
               stretched: bool,
               bg_color: [f32; 4]| {
        let (found, mut elements) = split_sidebar_header_scene(ids, whole, s, stretched, bg_color);
        glaze_all(
            renderer,
            (&Target::SDR, whole, 1.0),
            found,
            ([0.0; 4], optics),
            (None, None),
            panes,
            &mut elements,
        );
    };

    run(&mut renderer, &mut panes, 1.0, false, [0.9, 0.1, 0.1, 1.0]);
    assert!(
        panes.surfaces.contains_key(&sb_pill_id) && panes.surfaces.contains_key(&hdr_pill_id),
        "sidebar pill and main header pill must stay in separate clusters"
    );
    let hdr_id = panes.surfaces[&hdr_pill_id].id;
    let hdr_count = panes.surfaces[&hdr_pill_id].backdrop.history.count();
    let sb_pill_count = panes.surfaces[&sb_pill_id].backdrop.history.count();

    run(&mut renderer, &mut panes, 1.0, false, [0.9, 0.1, 0.1, 1.0]);
    assert_eq!(
        panes.surfaces[&sb_pill_id].backdrop.history.count(),
        sb_pill_count,
        "unchanged behind_window sidebar must keep sidebar pill cached"
    );

    run(&mut renderer, &mut panes, 1.0, false, [0.1, 0.8, 0.2, 1.0]);
    assert!(
        panes.surfaces[&sb_pill_id].backdrop.history.count() > sb_pill_count,
        "live change behind sidebar must re-blur overlapping sidebar pill"
    );
    assert_eq!(
        panes.surfaces[&hdr_pill_id].backdrop.history.count(),
        hdr_count
    );

    for s in [0.72_f64, 0.54] {
        run(&mut renderer, &mut panes, s, true, [0.1, 0.8, 0.2, 1.0]);
        assert_eq!(panes.surfaces[&hdr_pill_id].id, hdr_id);
        assert_eq!(
            panes.surfaces[&hdr_pill_id].backdrop.history.count(),
            hdr_count,
            "scale {s}: main header pill must reuse backdrop despite sidebar behind_window"
        );
    }
}

#[test]
fn ink_free_scratchpad_and_snap_preview_use_adaptive_contrast_while_cards_keep_theme_contrast() {
    use crate::{
        glass::CardGlass,
        outputs::{Mode, Output, PhysicalProperties, Subpixel},
        performance::Session,
        settings::{Animations, Desktop, TileGaps},
        state::Shell,
        tiling::{Snap, Snapping, Tile},
        window::WindowId,
    };

    let output = Output::new(
        "PANELS-TEST-1".to_owned(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: String::new(),
            model: String::new(),
            serial_number: String::new(),
        },
    );
    output.change_current_state(
        Some(Mode {
            size: (1280, 720).into(),
            refresh: 60_000,
        }),
        Some(Transform::Normal),
        Some(1.0),
        Some((0, 0).into()),
    );

    let now = Instant::now();
    let mut shell = Shell::new(Desktop {
        glass: true,
        ..Desktop::default()
    });
    shell.workspaces.call_scratchpad_up(output.name());
    let snapping = Snapping::new(
        WindowId(1),
        output.clone(),
        Snap::Tile(Tile::LEFT),
        TileGaps::default(),
        Rectangle::new((100, 100).into(), (400, 300).into()),
        now,
        Animations::default(),
    );
    let snap_id = snapping.id;
    shell.snapping = Some(snapping);
    shell.performance.shown = true;
    shell
        .performance
        .write(&shell.typesetter, now, true, || Session {
            renderer: "test".to_owned(),
            up: Duration::ZERO,
            windows: 0,
            clients: 0,
        });
    let perf_id = shell
        .performance
        .panel
        .as_ref()
        .expect("performance panel")
        .ids
        .tint;

    let drawn = panels(&shell, &output, now);
    let scratchpad = drawn
        .iter()
        .find(|panel| *panel.id == shell.scratchpad.pane)
        .expect("scratchpad backdrop panel");
    let snap = drawn
        .iter()
        .find(|panel| *panel.id == snap_id)
        .expect("snap preview panel");
    let perf = drawn
        .iter()
        .find(|panel| *panel.id == perf_id)
        .expect("performance card panel");

    assert_eq!(scratchpad.glass.contrast, Contrast::Adaptive);
    assert_eq!(snap.glass.contrast, Contrast::Adaptive);
    assert_eq!(
        perf.glass.contrast,
        CardGlass::for_look(&shell.desktop.look).contrast
    );
    assert_ne!(perf.glass.contrast, Contrast::Adaptive);
}
