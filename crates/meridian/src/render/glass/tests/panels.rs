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
        skip_below: 0,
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
        surface_alpha: 1.0,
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
        shell: Optics { clarity: 0.0 },
        app: Optics { clarity: 1.0 },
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
fn ink_free_scratchpad_and_snap_preview_use_clear_contrast_while_cards_match_scheme() {
    use crate::{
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
    shell.workspaces.call_scratchpad_up(output.name(), None);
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
        .find(|panel| panel.id == shell.scratchpad.pane)
        .expect("scratchpad backdrop panel");
    let snap = drawn
        .iter()
        .find(|panel| panel.id == snap_id)
        .expect("snap preview panel");
    let perf = drawn
        .iter()
        .find(|panel| panel.id == perf_id)
        .expect("performance card panel");

    assert_eq!(scratchpad.glass.contrast, Contrast::Clear);
    assert_eq!(snap.glass.contrast, Contrast::Clear);
    assert_eq!(perf.glass.contrast, Contrast::Light);
}

fn frosted_test_output(name: &str, size: (i32, i32)) -> crate::outputs::Output {
    use crate::{
        geometry::Transform,
        outputs::{Mode, Output, PhysicalProperties, Subpixel},
    };

    let output = Output::new(
        name.to_owned(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: String::new(),
            model: String::new(),
            serial_number: String::new(),
        },
    );
    let mode = Mode {
        size: size.into(),
        refresh: 60_000,
    };
    output.add_mode(mode);
    output.set_preferred(mode);
    output.change_current_state(
        Some(mode),
        Some(Transform::Normal),
        Some(1.0),
        Some((0, 0).into()),
    );
    output
}

fn zoomed_frosted_element(
    encoded: &Texture,
    whole: Rectangle<i32, Physical>,
    scale: f64,
) -> OutputElement {
    use crate::geometry::{Size, Transform};

    let (fw, fh) = encoded.size();
    let src_w = f64::from(fw) / scale;
    let src_h = f64::from(fh) / scale;
    let mut element = OutputElement::new(
        Id::new(),
        whole,
        Draw::Texture(Sampled {
            image: encoded.clone(),
            src: Rectangle::new(
                ((f64::from(fw) - src_w) * 0.5, (f64::from(fh) - src_h) * 0.5).into(),
                Size::from((src_w, src_h)),
            ),
            transform: Transform::Normal,
            content: None,
        }),
    );
    element.opaque = vec![whole];
    element
}

fn dock_glass_found(dock_rect: Rectangle<i32, Physical>) -> Found {
    Found {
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
            rect: dock_rect.to_f64(),
            radii: [18.0; 4],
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
        surface_alpha: 1.0,
        stretched: false,
        resizing: false,
        min_backdrop: None,
    }
}

#[test]
fn dock_over_zoomed_frosted_overview_wallpaper_reuses_frosted_backdrop_without_blur() {
    use crate::{scene::Input, settings::Wallpaper};

    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((800, 500).into());
    let output = frosted_test_output("FROSTED-DOCK", (800, 500));
    let uploaded = wallpaper::Uploaded::default();
    let wp = Wallpaper {
        primary: [0.6, 0.7, 0.8, 1.0],
        ..Wallpaper::default()
    };
    let bounds = Rectangle::from_size((800, 500).into());
    let _ = wallpaper::elements(&mut renderer, &uploaded, &output, &wp, None, bounds, None)
        .expect("paint wallpaper");

    let dark_scrim = crate::overview::backdrop_color(true);
    assert!(
        wallpaper::warm_frosted(&mut renderer, &output, Some(dark_scrim)).expect("warm dark frost")
    );
    let dark_frosted = wallpaper::painted_info(&renderer, &output)
        .expect("dark painted info")
        .frosted
        .expect("dark frosted present");
    let sample_box = Rectangle::new((100, 100).into(), (4, 4).into());
    let dark_px = render_region_rgba(
        &mut renderer,
        "dark-frosted-scrim",
        whole,
        sample_box,
        vec![OutputElement::new(
            Id::new(),
            whole,
            Draw::Texture(crate::render::whole(&dark_frosted.encoded)),
        )],
    );

    let dock_rect = Rectangle::new((200, 420).into(), (400, 60).into());
    let mut elements = vec![
        OutputElement::new(Id::new(), dock_rect, Draw::Solid([0.0; 4])),
        zoomed_frosted_element(&dark_frosted.encoded, whole, 1.03),
    ];
    let mut panes = Panes::default();
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        vec![dock_glass_found(dock_rect)],
        ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
        (None, Some(&output)),
        &mut panes,
        &mut elements,
    );
    assert!(
        panes.surfaces.is_empty() && panes.atlas_surfaces.is_empty(),
        "dock over opaque zoomed frosted wallpaper must allocate zero per-pane blur passes"
    );
    assert!(elements.iter().any(|el| {
        matches!(
            &el.draw,
            Draw::Effect {
                input: Input::Texture(sampled),
                ..
            } if sampled.image.same(&dark_frosted.linear)
        )
    }));

    let light_scrim = crate::overview::backdrop_color(false);
    assert!(
        wallpaper::warm_frosted(&mut renderer, &output, Some(light_scrim))
            .expect("warm light frost")
    );
    let light_frosted = wallpaper::painted_info(&renderer, &output)
        .expect("light painted info")
        .frosted
        .expect("light frosted present");
    let light_px = render_region_rgba(
        &mut renderer,
        "light-frosted-scrim",
        whole,
        sample_box,
        vec![OutputElement::new(
            Id::new(),
            whole,
            Draw::Texture(crate::render::whole(&light_frosted.encoded)),
        )],
    );
    assert!(
        light_px[0] > dark_px[0] + 40,
        "light scrim must bake brighter than dark scrim: light={light_px:?} dark={dark_px:?}"
    );
}

#[test]
fn magnified_dock_over_wallpaper_pyramid_invalidates_baked_pane_on_clarity_change() {
    use crate::settings::{Shading, Wallpaper};

    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((800, 500).into());
    let output = frosted_test_output("PYRAMID-MAG-DOCK", (800, 500));
    let uploaded = wallpaper::Uploaded::default();
    let wp = Wallpaper {
        primary: [0.95, 0.95, 0.95, 1.0],
        secondary: [0.05, 0.05, 0.10, 1.0],
        shading: Shading::Vertical,
        ..Wallpaper::default()
    };
    let bounds = Rectangle::from_size((800, 500).into());
    let _ = wallpaper::elements(&mut renderer, &uploaded, &output, &wp, None, bounds, None)
        .expect("paint wallpaper");
    let info = wallpaper::painted_info(&renderer, &output).expect("painted info");
    let dock_id = Id::new();
    let dock_rect = Rectangle::new((200, 420).into(), (400, 60).into());
    let loupe = crate::scene::View::normalized((200.0, 250.0).into(), 2.0, whole.size);
    let mut panes = Panes::default();

    let mut render_frame = |clarity: f64| {
        let mut sharp_el = zoomed_frosted_element(&info.texture, whole, 1.0);
        sharp_el.id = info.desktop;
        let mut elements = vec![
            OutputElement::new(dock_id, dock_rect, Draw::Solid([0.0; 4])),
            sharp_el,
        ];
        let mut found = dock_glass_found(dock_rect);
        found.glass.frost = 4;
        found.glass.contrast = Contrast::Clear;
        let optics = GlassOptics {
            shell: Optics { clarity },
            app: Optics::default(),
        };
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, 1.0),
            vec![found],
            ([0.0, 0.0, 0.0, 1.0], optics),
            (loupe, Some(&output)),
            &mut panes,
            &mut elements,
        );
        let baked = panes.slots[&dock_id].baked[0]
            .as_ref()
            .expect("magnified dock pane baked");
        baked.history.count()
    };

    let count_low = render_frame(0.0);
    assert_eq!(wallpaper::upsampled_cache_len(&output), 1);
    let count_mid = render_frame(0.35);
    assert_eq!(
        wallpaper::upsampled_cache_len(&output),
        1,
        "clarity change within the same pyramid tier must reuse the upsampled texture in place"
    );
    assert!(
        count_mid > count_low,
        "magnified baked dock pane must re-bake when wallpaper pyramid updates in place: low={count_low} mid={count_mid}"
    );
}

fn stretched_sidebar_pair_scene(
    ids: [Id; 8],
    scale: f64,
    stretched: bool,
    left_top_color: [f32; 4],
) -> (Vec<Found>, Vec<OutputElement>) {
    let [
        left_sb,
        left_floor,
        right_sb,
        right_floor,
        upper_left,
        lower_left,
        upper_right,
        lower_right,
    ] = ids;
    let left_win = Rectangle::new(
        (0, 40).into(),
        (
            (720.0 * scale).round() as i32,
            (560.0 * scale).round() as i32,
        )
            .into(),
    );
    let left_sidebar = Rectangle::new(
        left_win.loc,
        ((220.0 * scale).round() as i32, left_win.size.h).into(),
    );
    let right_win = Rectangle::new(
        (
            (160.0 + (1.0 - scale) * 520.0).round() as i32,
            (60.0 + (1.0 - scale) * 90.0).round() as i32,
        )
            .into(),
        (
            (720.0 * scale).round() as i32,
            (560.0 * scale).round() as i32,
        )
            .into(),
    );
    let right_sidebar = Rectangle::new(
        right_win.loc,
        ((220.0 * scale).round() as i32, right_win.size.h).into(),
    );
    let elements = vec![
        OutputElement::new(
            left_sb,
            Rectangle::new(left_sidebar.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(left_floor, left_win, Draw::Solid([0.14, 0.16, 0.19, 1.0])),
        OutputElement::new(
            right_sb,
            Rectangle::new(right_sidebar.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(right_floor, right_win, Draw::Solid([0.14, 0.16, 0.19, 1.0])),
        OutputElement::new(
            upper_left,
            Rectangle::new((0, 0).into(), (800, 300).into()),
            Draw::Solid(left_top_color),
        ),
        OutputElement::new(
            lower_left,
            Rectangle::new((0, 300).into(), (800, 600).into()),
            Draw::Solid([0.22, 0.25, 0.65, 1.0]),
        ),
        OutputElement::new(
            upper_right,
            Rectangle::new((800, 0).into(), (800, 300).into()),
            Draw::Solid([0.75, 0.45, 0.15, 1.0]),
        ),
        OutputElement::new(
            lower_right,
            Rectangle::new((800, 300).into(), (800, 600).into()),
            Draw::Solid([0.15, 0.35, 0.85, 1.0]),
        ),
    ];
    let mut left_found = behind_window_found(0, 2, left_sidebar, scale);
    left_found.within = Some(left_win);
    left_found.stretched = stretched;
    let mut right_found = behind_window_found(2, 4, right_sidebar, scale);
    right_found.within = Some(right_win);
    right_found.stretched = stretched;
    (vec![left_found, right_found], elements)
}

#[test]
fn stretched_behind_window_app_sidebars_keep_separate_anchors_and_blur_live() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((1600, 900).into());
    let optics = GlassOptics::default();
    let ids: [Id; 8] = std::array::from_fn(|_| Id::new());
    let [left_sb, _, right_sb, ..] = ids;
    let mut panes = Panes::default();

    let run = |renderer: &mut Renderer,
               panes: &mut Panes,
               scale: f64,
               stretched: bool,
               left_color: [f32; 4]| {
        let (found, mut elements) = stretched_sidebar_pair_scene(ids, scale, stretched, left_color);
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

    // Warm desktop 1.0x frame before entering Overview.
    run(
        &mut renderer,
        &mut panes,
        1.0,
        false,
        [0.85, 0.2, 0.15, 1.0],
    );
    assert!(
        panes.surfaces.contains_key(&left_sb) && panes.surfaces.contains_key(&right_sb),
        "overlapping behind_window windows start with separate backdrops"
    );
    assert!(!panes.surfaces[&left_sb].backdrop.is_solid());
    assert!(!panes.surfaces[&right_sb].backdrop.is_solid());
    let left_id = panes.surfaces[&left_sb].id;
    let mut prev_right_count = panes.surfaces[&right_sb].backdrop.history.count();

    for (scale, color) in [
        (0.90_f64, [0.75, 0.25, 0.20, 1.0]),
        (0.72, [0.55, 0.35, 0.35, 1.0]),
        (0.48, [0.25, 0.45, 0.70, 1.0]),
        (0.72, [0.65, 0.30, 0.25, 1.0]),
    ] {
        run(&mut renderer, &mut panes, scale, true, color);
        assert!(
            panes.surfaces.contains_key(&left_sb) && panes.surfaces.contains_key(&right_sb),
            "scale {scale}: stretched overview behind_window cards must not coalesce"
        );
        assert_eq!(panes.surfaces[&left_sb].id, left_id);
        assert!(
            panes.surfaces[&left_sb].display_area.is_none()
                && panes.surfaces[&right_sb].display_area.is_none(),
            "scale {scale}: behind_window sidebars must never freeze via display_area remap"
        );
        let right_count = panes.surfaces[&right_sb].backdrop.history.count();
        assert!(
            right_count > prev_right_count,
            "scale {scale}: moving stretched behind_window sidebar must re-blur live"
        );
        prev_right_count = right_count;
    }

    let before_rest = panes.surfaces[&left_sb].backdrop.history.count();
    run(&mut renderer, &mut panes, 1.0, false, [0.1, 0.8, 0.2, 1.0]);
    let glazed_left = panes
        .surfaces
        .get(&left_sb)
        .expect("left_sb remains anchored when overlapping right_win at rest");
    assert_eq!(glazed_left.id, left_id);
    assert!(
        glazed_left.backdrop.history.count() > before_rest,
        "settling at 1.0x must keep blurring live behind-window content"
    );
    assert!(
        glazed_left.display_area.is_none(),
        "settling at 1.0x must keep display_area clear"
    );
}

#[test]
fn stretched_behind_window_sidebar_tracks_live_backdrop_across_overview_enter_and_exit() {
    use crate::settings::{Shading, Wallpaper};

    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((1200, 800).into());
    let output = frosted_test_output("OV-SIDEBAR-LIVE", (1200, 800));
    let uploaded = wallpaper::Uploaded::default();
    let wp = Wallpaper {
        primary: [0.88, 0.22, 0.16, 1.0],
        secondary: [0.14, 0.42, 0.86, 1.0],
        shading: Shading::Vertical,
        ..Wallpaper::default()
    };
    let bounds = Rectangle::from_size((1200, 800).into());
    let _ = wallpaper::elements(&mut renderer, &uploaded, &output, &wp, None, bounds, None)
        .expect("paint wallpaper");
    let dark_scrim = crate::overview::backdrop_color(true);
    assert!(wallpaper::warm_frosted(&mut renderer, &output, Some(dark_scrim)).expect("warm frost"));
    let info = wallpaper::painted_info(&renderer, &output).expect("painted info");
    let frosted = info.frosted.expect("frosted wallpaper");

    let sb_id = Id::new();
    let body_id = Id::new();
    let dim_id = Id::new();
    let mut panes = Panes::default();

    let mut render_sidebar = |win: Rectangle<i32, Physical>,
                              scale: f64,
                              stretched: bool,
                              blur_alpha: f32,
                              wp_scale: f64|
     -> [u8; 4] {
        let sidebar = Rectangle::new(win.loc, ((220.0 * scale).round() as i32, win.size.h).into());
        let mut elements = vec![
            OutputElement::new(
                sb_id,
                Rectangle::new(sidebar.loc, (0, 0).into()),
                Draw::Solid([0.0; 4]),
            ),
            OutputElement::new(body_id, win, Draw::Solid([0.14, 0.16, 0.19, 1.0])),
        ];
        if blur_alpha > 0.0 {
            let mut dim = zoomed_frosted_element(&frosted.encoded, whole, wp_scale);
            dim.id = dim_id;
            dim.alpha = blur_alpha;
            if blur_alpha < 1.0 {
                dim.opaque.clear();
            }
            elements.push(dim);
        }
        if blur_alpha < 1.0 {
            let mut sharp = zoomed_frosted_element(&info.texture, whole, wp_scale);
            sharp.id = info.desktop;
            elements.push(sharp);
        }
        let mut found = behind_window_found(0, 2, sidebar, scale);
        found.within = Some(win);
        found.stretched = stretched;
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, 1.0),
            vec![found],
            ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
            (None, Some(&output)),
            &mut panes,
            &mut elements,
        );
        let sample = Rectangle::new(
            (sidebar.loc.x + sidebar.size.w / 2, sidebar.loc.y + 40).into(),
            (4, 4).into(),
        );
        let rgba = render_region_rgba(&mut renderer, "ov-sidebar-frame", whole, sample, elements);
        [rgba[0], rgba[1], rgba[2], rgba[3]]
    };

    // Desktop rest over red top half -> WallpaperMatch::Pyramid.
    let rest_win = Rectangle::new((40, 40).into(), (720, 560).into());
    let rest_px = render_sidebar(rest_win, 1.0, false, 0.0, 1.0);
    assert!(
        rest_px[0] > rest_px[2] + 60,
        "desktop rest sidebar should sample red top wallpaper: {rest_px:?}"
    );

    // Overview enter frame 1 (early, near top red) then frame 2 (moved down to blue bottom half + heavy frost).
    let enter_1 = Rectangle::new((80, 50).into(), (660, 512).into());
    let _ = render_sidebar(enter_1, 0.92, true, 0.10, 1.005);
    let enter_2 = Rectangle::new((380, 420).into(), (360, 280).into());
    let enter_2_px = render_sidebar(enter_2, 0.50, true, 0.85, 1.025);
    assert!(
        enter_2_px[2] > enter_2_px[0],
        "overview enter mid-flight sidebar over blue lower wallpaper must update live, not stay frozen on red frame 1: {enter_2_px:?}"
    );

    // Overview settled -> WallpaperMatch::Frosted.
    let settled_win = Rectangle::new((420, 440).into(), (340, 260).into());
    let settled_px = render_sidebar(settled_win, 0.48, true, 1.0, 1.03);
    assert!(
        settled_px[2] > settled_px[0],
        "settled overview sidebar over blue lower frosted wallpaper: {settled_px:?}"
    );

    // Overview exit frame 1 (near bottom blue, dark frosted) -> frame 2 (back near top red, mostly unfrosted).
    let exit_1 = Rectangle::new((400, 420).into(), (360, 280).into());
    let _ = render_sidebar(exit_1, 0.50, true, 0.92, 1.028);
    let exit_2 = Rectangle::new((60, 45).into(), (640, 500).into());
    let exit_2_px = render_sidebar(exit_2, 0.89, true, 0.12, 1.004);
    assert!(
        exit_2_px[0] > exit_2_px[2] + 40,
        "overview exit mid-flight sidebar back over red top wallpaper must update live, not stretch dark blue exit frame 1: {exit_2_px:?}"
    );
}

#[test]
fn stretched_behind_window_sidebar_tracks_live_backdrop_across_minimize_and_restore() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((1200, 800).into());
    let sb_id = Id::new();
    let body_id = Id::new();
    let top_bg = Id::new();
    let bottom_left_bg = Id::new();
    let bottom_right_bg = Id::new();
    let mut panes = Panes::default();

    let mut run_frame = |win: Rectangle<i32, Physical>, scale: f64, stretched: bool| -> [u8; 4] {
        let sidebar = Rectangle::new(win.loc, ((220.0 * scale).round() as i32, win.size.h).into());
        let mut elements = vec![
            OutputElement::new(
                sb_id,
                Rectangle::new(sidebar.loc, (0, 0).into()),
                Draw::Solid([0.0; 4]),
            ),
            OutputElement::new(body_id, win, Draw::Solid([0.14, 0.16, 0.19, 1.0])),
            OutputElement::new(
                top_bg,
                Rectangle::new((0, 0).into(), (1200, 400).into()),
                Draw::Solid([0.85, 0.15, 0.15, 1.0]),
            ),
            OutputElement::new(
                bottom_left_bg,
                Rectangle::new((0, 400).into(), (480, 400).into()),
                Draw::Solid([0.10, 0.30, 0.88, 1.0]),
            ),
            OutputElement::new(
                bottom_right_bg,
                Rectangle::new((480, 400).into(), (720, 400).into()),
                Draw::Solid([0.12, 0.72, 0.85, 1.0]),
            ),
        ];
        let mut found = behind_window_found(0, 2, sidebar, scale);
        found.within = Some(win);
        found.stretched = stretched;
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, 1.0),
            vec![found],
            ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
            (None, None),
            &mut panes,
            &mut elements,
        );
        let sample = Rectangle::new(
            (sidebar.loc.x + sidebar.size.w / 2, sidebar.loc.y + 40).into(),
            (4, 4).into(),
        );
        let rgba = render_region_rgba(
            &mut renderer,
            "min-restore-sidebar",
            whole,
            sample,
            elements,
        );
        [rgba[0], rgba[1], rgba[2], rgba[3]]
    };

    // Resting 1.0x entirely inside red top half (hits solid-backdrop fast path).
    let rest_px = run_frame(
        Rectangle::new((80, 40).into(), (600, 300).into()),
        1.0,
        false,
    );
    assert!(
        rest_px[0] > 180 && rest_px[2] < 60,
        "rest over red: {rest_px:?}"
    );

    // Minimize motion: shrinks and moves across the non-uniform blue/cyan split below.
    let min_px = run_frame(
        Rectangle::new((420, 520).into(), (300, 150).into()),
        0.5,
        true,
    );
    assert!(
        min_px[2] > 170 && min_px[0] < 80,
        "minimizing sidebar over blue/cyan split must not freeze resting red solid backdrop: {min_px:?}"
    );

    // Restore motion: grows back straddling the red top half and blue bottom half.
    let restore_px = run_frame(
        Rectangle::new((120, 260).into(), (510, 255).into()),
        0.85,
        true,
    );
    assert!(
        restore_px[0] > 160 && restore_px[2] < 90,
        "restoring sidebar top over red half must update live rather than stretching minimized blue snapshot: {restore_px:?}"
    );
}

fn shaped_for_target(mut el: OutputElement, target: &Target) -> OutputElement {
    if let Draw::Texture(sampled) = el.draw {
        el.draw = crate::render::rounded::shaped(sampled, el.geometry, None, target.sdr);
    }
    el
}

fn build_overview_backdrop_elements(
    (frosted, sharp): (&Texture, &Texture),
    (dim_id, sharp_id, desktop_id): (Id, Id, Id),
    whole: Rectangle<i32, Physical>,
    (blur_alpha, wp_scale): (f32, f64),
    target: &Target,
) -> Vec<OutputElement> {
    let mut elements = Vec::new();
    let mut covered = false;
    if blur_alpha > 0.0 {
        let alpha = if blur_alpha >= 0.995 { 1.0 } else { blur_alpha };
        let mut el = zoomed_frosted_element(frosted, whole, wp_scale);
        el.id = dim_id;
        el.alpha = alpha;
        if alpha < 1.0 {
            el.opaque.clear();
        } else {
            covered = true;
        }
        elements.push(shaped_for_target(el, target));
    }
    if wp_scale > 1.0 + 1e-6 && !covered {
        let mut sharp_el = zoomed_frosted_element(sharp, whole, wp_scale);
        sharp_el.id = sharp_id;
        elements.push(shaped_for_target(sharp_el, target));
    }
    let mut desktop = zoomed_frosted_element(sharp, whole, 1.0);
    desktop.id = desktop_id;
    elements.push(shaped_for_target(desktop, target));
    elements
}

fn assert_overview_backdrop_slots_clean(
    renderer: &mut Renderer,
    (frosted, sharp): (&Texture, &Texture),
    ids: (Id, Id, Id),
    whole: Rectangle<i32, Physical>,
    (target_name, target, is_hdr, dark): (&str, &Target, bool, bool),
    clear: [f32; 4],
) {
    use crate::scene::Tracker;

    let mut tracker = Tracker::default();
    let slots: Vec<Texture> = (0..3)
        .map(|_| {
            if is_hdr {
                renderer::texture_of(renderer, "hdr slot", DrmFourcc::Abgr16161616f, (640, 400))
                    .expect("hdr slot tex")
            } else {
                renderer::texture(renderer, "slot", (640, 400)).expect("slot tex")
            }
        })
        .collect();
    let mut fresh = [true; 3];
    let steps: &[(f32, f64)] = &[
        (0.0, 1.0),
        (0.05, 1.003),
        (0.35, 1.012),
        (0.75, 1.022),
        (0.996, 1.029),
        (1.0, 1.03),
        (0.85, 1.026),
        (0.40, 1.014),
        (0.08, 1.004),
        (0.0, 1.0),
    ];
    let region = meridian_vulkan::Region {
        x: 320,
        y: 200,
        width: 1,
        height: 1,
    };
    for (frame_idx, &(blur_alpha, wp_scale)) in steps.iter().enumerate() {
        let elements = build_overview_backdrop_elements(
            (frosted, sharp),
            ids,
            whole,
            (blur_alpha, wp_scale),
            target,
        );
        let slot = frame_idx % 3;
        let drawn = tracker.slot_frame_view(elements, whole.size, slot, fresh[slot], clear, None);
        fresh[slot] = false;
        if !drawn.is_empty() {
            let mut frame = renderer
                .frame(&slots[slot], slots[slot].size())
                .expect("slot frame");
            scene::draw(&mut frame, &drawn, whole.size, Transform::Normal, clear)
                .expect("draw slot");
            frame.finish().expect("finish slot");
        }
        if is_hdr {
            let px = renderer
                .read_halves(&slots[slot], region)
                .expect("read hdr slot")
                .halves()
                .expect("halves")[0];
            assert!(
                px[2] > px[0] * 1.4 && px[1] > px[0],
                "{target_name} dark={dark} step {frame_idx} (blur={blur_alpha}): unexpected fill flash pixel {px:?}"
            );
        } else {
            let px = renderer
                .read(&slots[slot], region)
                .and_then(|rb| rb.rgba())
                .expect("read slot pixel");
            assert!(
                px[2] > px[0] + 40 && px[1] > px[0] + 20,
                "{target_name} dark={dark} step {frame_idx} (blur={blur_alpha}): unexpected fill flash pixel {px:?}"
            );
        }
    }
}

#[test]
fn overview_frosted_backdrop_never_exposes_fill_color_across_sdr_hdr_and_slots() {
    use crate::{
        color::Description,
        settings::{Placement, Wallpaper},
    };

    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((640, 400).into());
    let output = frosted_test_output("OV-FILL-CHECK", (640, 400));
    let uploaded = wallpaper::Uploaded::default();
    let blue_pixels = [0x18, 0x62, 0xc8, 0xff].repeat(640 * 400);
    let picture = std::sync::Arc::new(crate::wallpaper::Picture::new(640, 400, blue_pixels));
    let wp = Wallpaper {
        primary: [1.0, 0.0, 1.0, 1.0],
        placement: Placement::Zoomed,
        ..Wallpaper::default()
    };
    let bounds = Rectangle::from_size((640, 400).into());
    let _ = wallpaper::elements(
        &mut renderer,
        &uploaded,
        &output,
        &wp,
        Some(&picture),
        bounds,
        None,
    )
    .expect("paint picture wallpaper");

    let hdr = Target::of(Description::hdr(0.013, 1000.0, 203.0));
    for (target_name, target, is_hdr) in [("sdr", Target::SDR, false), ("hdr", hdr, true)] {
        for dark in [true, false] {
            let scrim = crate::overview::backdrop_color(dark);
            let clear = target.color(wp.primary);
            let backing = wallpaper::backing(
                &mut renderer,
                &uploaded,
                Some(scrim),
                &output,
                &wp,
                Some(&picture),
                bounds,
                1,
            )
            .expect("backing")
            .expect("backing present");
            let (_, frosted) = backing.frosted.expect("frosted texture");
            let desktop_id = wallpaper::painted_info(&renderer, &output)
                .expect("info")
                .desktop;
            assert_overview_backdrop_slots_clean(
                &mut renderer,
                (&frosted, &backing.texture),
                (Id::new(), backing.cards[0], desktop_id),
                whole,
                (target_name, &target, is_hdr, dark),
                clear,
            );
        }
    }
}

#[test]
fn match_glass_tint_rejects_mismatched_fill_rotation() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((640, 400).into());
    let pane_rect = Rectangle::new((120, 80).into(), (240, 120).into());
    let fill_id = Id::new();
    let pane_id = Id::new();
    let bg_id = Id::new();
    let mut fill = OutputElement::new(fill_id, pane_rect, Draw::Solid([0.1, 0.2, 0.3, 0.4]));
    fill.set_rotation(crate::scene::Rotation::new(
        0.15,
        Point::from((240.0, 140.0)),
    ));
    let mut elements = vec![
        fill,
        OutputElement::new(pane_id, pane_rect, Draw::Solid([0.0; 4])),
        OutputElement::new(bg_id, whole, Draw::Solid([0.2, 0.5, 0.8, 1.0])),
    ];
    let mut found = dock_glass_found(pane_rect);
    found.index = 1;
    found.behind = 2;
    found.placed[0].radii = [0.0; 4];

    let mut panes = Panes::default();
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        vec![found],
        ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
        (None, None),
        &mut panes,
        &mut elements,
    );
    let kept_fill = elements
        .iter()
        .find(|el| el.id == fill_id)
        .expect("fill element present");
    assert!(
        kept_fill.alpha > 0.0 && kept_fill.geometry.size == pane_rect.size,
        "fill with different rotation than glass pane must not be absorbed as surface_tint"
    );
}
