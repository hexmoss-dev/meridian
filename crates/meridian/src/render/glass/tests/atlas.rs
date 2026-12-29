use super::super::*;
use super::{intra_window_found, render_region_rgba};

struct WindowSpec {
    marker_id: Id,
    stripe_id: Id,
    floor_id: Id,
    win_rect: Rectangle<i32, Physical>,
    pill_rect: Rectangle<i32, Physical>,
    base_color: [f32; 4],
    stripe_color: [f32; 4],
    frost: u32,
}

fn build_multi_window_scene(specs: &[WindowSpec], scale: f64) -> (Vec<Found>, Vec<OutputElement>) {
    let mut elements = Vec::new();
    let mut found = Vec::new();
    for spec in specs {
        let marker_index = elements.len();
        elements.push(OutputElement::new(
            spec.marker_id,
            Rectangle::new(spec.pill_rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ));
        let stripe_rect = Rectangle::new(
            (spec.pill_rect.loc.x + 24, spec.pill_rect.loc.y).into(),
            (32, spec.pill_rect.size.h).into(),
        );
        elements.push(OutputElement::new(
            spec.stripe_id,
            stripe_rect,
            Draw::Solid(spec.stripe_color),
        ));
        elements.push(OutputElement::new(
            spec.floor_id,
            spec.win_rect,
            Draw::Solid(spec.base_color),
        ));
        let behind_end = elements.len();
        let mut item = intra_window_found(
            marker_index,
            behind_end,
            spec.pill_rect,
            spec.win_rect,
            scale,
        );
        item.glass.frost = spec.frost;
        found.push(item);
    }
    (found, elements)
}

fn contrasting_windows(count: usize, frost: u32) -> Vec<WindowSpec> {
    let palettes: [([f32; 4], [f32; 4]); 4] = [
        ([0.95, 0.05, 0.05, 1.0], [1.0, 0.9, 0.9, 1.0]),
        ([0.05, 0.92, 0.08, 1.0], [0.05, 0.45, 0.08, 1.0]),
        ([0.06, 0.12, 0.96, 1.0], [0.25, 0.55, 1.0, 1.0]),
        ([0.95, 0.88, 0.05, 1.0], [0.15, 0.12, 0.05, 1.0]),
    ];
    (0..count)
        .map(|idx| {
            let col = i32::try_from(idx % 2).expect("col fits i32");
            let row = i32::try_from(idx / 2).expect("row fits i32");
            let win_rect =
                Rectangle::new((40 + col * 520, 40 + row * 340).into(), (480, 300).into());
            let pill_rect = Rectangle::new(
                (win_rect.loc.x + 48, win_rect.loc.y + 48).into(),
                (220, 72).into(),
            );
            let (base_color, stripe_color) = palettes[idx % palettes.len()];
            WindowSpec {
                marker_id: Id::new(),
                stripe_id: Id::new(),
                floor_id: Id::new(),
                win_rect,
                pill_rect,
                base_color,
                stripe_color,
                frost,
            }
        })
        .collect()
}

#[test]
fn fewer_than_three_dirty_clusters_bypass_blur_atlas() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((1200, 800).into());
    let specs = contrasting_windows(2, 3);
    let (found, mut elements) = build_multi_window_scene(&specs, 2.0);
    let mut panes = Panes::default();

    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 2.0),
        found,
        ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
        (None, None),
        &mut panes,
        &mut elements,
    );

    assert!(
        panes.atlases.is_empty() && panes.atlas_surfaces.is_empty(),
        "K < 3 dirty clusters must bypass the shared blur atlas"
    );
    assert_eq!(panes.surfaces.len(), 2);
}

#[test]
fn three_or_more_dirty_clusters_share_blur_atlas_and_match_standalone_without_bleed() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((1200, 800).into());
    let optics = GlassOptics::default();

    for (scale, frost) in [(2.0_f64, 4_u32), (2.0, 3), (1.0, 3)] {
        let specs = contrasting_windows(4, frost);
        let (found_batched, mut els_batched) = build_multi_window_scene(&specs, scale);
        let mut batched_panes = Panes::default();
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, scale),
            found_batched,
            ([0.0, 0.0, 0.0, 1.0], optics),
            (None, None),
            &mut batched_panes,
            &mut els_batched,
        );
        assert_eq!(
            batched_panes.atlases.len(),
            1,
            "4 compatible dirty clusters at scale={scale} frost={frost} must share 1 BlurAtlas"
        );
        assert_eq!(batched_panes.atlas_surfaces.len(), 4);
        assert!(
            batched_panes.surfaces.is_empty(),
            "batched clusters must not allocate standalone per-cluster Backdrops"
        );

        let batched_gen = batched_panes.atlases[0].atlas.generation();
        let batched_hist = batched_panes.atlases[0].atlas.history().count();

        // Render each window independently (K = 1 standalone) and verify pixel parity.
        for (idx, spec) in specs.iter().enumerate() {
            let (found_alone, mut els_alone) =
                build_multi_window_scene(std::slice::from_ref(spec), scale);
            let mut alone_panes = Panes::default();
            glaze_all(
                &mut renderer,
                (&Target::SDR, whole, scale),
                found_alone,
                ([0.0, 0.0, 0.0, 1.0], optics),
                (None, None),
                &mut alone_panes,
                &mut els_alone,
            );
            assert!(alone_panes.atlases.is_empty());

            let batched_px = render_region_rgba(
                &mut renderer,
                "atlas-win",
                whole,
                spec.pill_rect,
                els_batched.clone(),
            );
            let alone_px =
                render_region_rgba(&mut renderer, "alone-win", whole, spec.pill_rect, els_alone);
            let max_diff = batched_px
                .iter()
                .zip(&alone_px)
                .map(|(&a, &b)| a.abs_diff(b))
                .max()
                .unwrap_or(0);
            assert!(
                max_diff <= 2,
                "scale={scale} frost={frost} window {idx} atlas output diverged from standalone by {max_diff}/255"
            );
        }

        // Static frame immediately after must reuse cached atlas slots with zero re-blur.
        let (found_idle, mut els_idle) = build_multi_window_scene(&specs, scale);
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, scale),
            found_idle,
            ([0.0, 0.0, 0.0, 1.0], optics),
            (None, None),
            &mut batched_panes,
            &mut els_idle,
        );
        assert_eq!(
            batched_panes.atlases[0].atlas.generation(),
            batched_gen,
            "unchanged frame must reuse cached BlurAtlas without re-blurring"
        );
        assert_eq!(
            batched_panes.atlases[0].atlas.history().count(),
            batched_hist
        );
    }
}

#[test]
fn mixed_blur_buckets_batch_three_or_more_and_fallback_for_smaller_buckets() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((1800, 900).into());
    let mut specs = contrasting_windows(3, 3);
    for extra in 0..2 {
        let win_rect = Rectangle::new((1120, 40 + extra * 340).into(), (480, 300).into());
        let pill_rect = Rectangle::new(
            (win_rect.loc.x + 48, win_rect.loc.y + 48).into(),
            (220, 72).into(),
        );
        specs.push(WindowSpec {
            marker_id: Id::new(),
            stripe_id: Id::new(),
            floor_id: Id::new(),
            win_rect,
            pill_rect,
            base_color: [0.3, 0.2, 0.7, 1.0],
            stripe_color: [0.9, 0.4, 0.2, 1.0],
            frost: 4,
        });
    }
    let (found, mut elements) = build_multi_window_scene(&specs, 2.0);
    let mut panes = Panes::default();
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 2.0),
        found,
        ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
        (None, None),
        &mut panes,
        &mut elements,
    );

    assert_eq!(panes.atlases.len(), 1);
    assert_eq!(
        panes.atlas_surfaces.len(),
        3,
        "bucket with 3 dirty frost=3 clusters must use BlurAtlas"
    );
    assert_eq!(
        panes.surfaces.len(),
        2,
        "bucket with 2 dirty frost=4 clusters must fall back cleanly to standalone Backdrops"
    );
}

#[test]
fn blur_atlas_releases_after_idle_ttl_and_immediately_on_clear_backdrops() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((1200, 800).into());
    let specs = contrasting_windows(3, 4);
    let (found, mut elements) = build_multi_window_scene(&specs, 2.0);
    let mut panes = Panes::default();

    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 2.0),
        found,
        ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
        (None, None),
        &mut panes,
        &mut elements,
    );
    assert_eq!(panes.atlases.len(), 1);
    assert!(panes.atlases[0].in_use);
    assert!(
        panes.spare_until().is_none(),
        "in-use atlas must not schedule idle eviction"
    );

    // Close all windows: atlas becomes unused and schedules SPARE_FOR eviction.
    let mut empty_elements = Vec::new();
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 2.0),
        Vec::new(),
        ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
        (None, None),
        &mut panes,
        &mut empty_elements,
    );
    assert!(panes.atlas_surfaces.is_empty());
    assert_eq!(panes.atlases.len(), 1);
    assert!(!panes.atlases[0].in_use);
    let expire_at = panes
        .spare_until()
        .expect("unused atlas must expose SPARE_FOR deadline");

    panes.let_go_of_spare(
        expire_at
            .checked_sub(Duration::from_secs(1))
            .expect("deadline after 1s"),
    );
    assert_eq!(
        panes.atlases.len(),
        1,
        "unused atlas stays cached before SPARE_FOR elapses"
    );

    panes.let_go_of_spare(expire_at + Duration::from_secs(1));
    assert!(
        panes.atlases.is_empty(),
        "unused atlas must be freed once SPARE_FOR elapses"
    );
    assert!(panes.spare_until().is_none());

    // Re-populate and verify clear_backdrops (glass.enabled = false) drops immediately.
    let (found2, mut elements2) = build_multi_window_scene(&specs, 2.0);
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 2.0),
        found2,
        ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
        (None, None),
        &mut panes,
        &mut elements2,
    );
    assert_eq!(panes.atlases.len(), 1);
    assert_eq!(panes.atlas_surfaces.len(), 3);
    panes.clear_backdrops();
    assert!(panes.atlases.is_empty());
    assert!(panes.atlas_surfaces.is_empty());
}

#[test]
fn single_dirty_cluster_after_atlas_frame_falls_back_without_clobbering_static_slots() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((1200, 800).into());
    let mut specs = contrasting_windows(4, 4);
    let mut panes = Panes::default();

    let (found1, mut els1) = build_multi_window_scene(&specs, 2.0);
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 2.0),
        found1,
        ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
        (None, None),
        &mut panes,
        &mut els1,
    );
    assert_eq!(panes.atlases.len(), 1);
    assert_eq!(panes.atlas_surfaces.len(), 4);
    let gen1 = panes.atlases[0].atlas.generation();

    // Mutate only window 0's stripe color: 3 windows remain static in the atlas,
    // while window 0 falls back cleanly to a standalone Backdrop.
    specs[0].stripe_color = [0.1, 0.9, 0.9, 1.0];
    let (found2, mut els2) = build_multi_window_scene(&specs, 2.0);
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 2.0),
        found2,
        ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
        (None, None),
        &mut panes,
        &mut els2,
    );
    assert_eq!(
        panes.atlases[0].atlas.generation(),
        gen1,
        "single dirty cluster must not overwrite or re-blur the shared atlas"
    );
    assert_eq!(panes.atlas_surfaces.len(), 3);
    assert_eq!(panes.surfaces.len(), 1);
    assert!(panes.surfaces.contains_key(&specs[0].marker_id));
}

#[test]
fn dependent_upper_glass_runs_in_later_wave_after_lower_atlas_batch_splices() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((1200, 800).into());
    let specs = contrasting_windows(3, 3);
    let (mut found, mut elements) = build_multi_window_scene(&specs, 2.0);
    // Insert a desktop-level glass card overlapping window 0's pill at the top
    // of `elements` (index 0) so it depends on window 0's spliced glass.
    let overlay_rect = Rectangle::new(
        (specs[0].pill_rect.loc.x + 20, specs[0].pill_rect.loc.y + 10).into(),
        (160, 52).into(),
    );
    let overlay_id = Id::new();
    elements.insert(
        0,
        OutputElement::new(
            overlay_id,
            Rectangle::new(overlay_rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
    );
    for item in &mut found {
        item.index += 1;
        item.behind += 1;
        if let Some(end) = &mut item.behind_end {
            *end += 1;
        }
    }
    found.push(Found {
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
            rect: overlay_rect.to_f64(),
            radii: [16.0; 4],
            opacity: 1.0,
            fade: 0.0,
            scale: 2.0,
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
    });
    let mut panes = Panes::default();
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 2.0),
        found,
        ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
        (None, None),
        &mut panes,
        &mut elements,
    );
    assert_eq!(
        panes.atlases.len(),
        1,
        "3 independent lower windows must still batch into Wave 1 BlurAtlas"
    );
    assert_eq!(panes.atlas_surfaces.len(), 3);
    assert!(
        panes.surfaces.contains_key(&overlay_id),
        "dependent upper glass must defer to Wave 2 and glaze over Wave 1's spliced glass"
    );
}

#[test]
fn underutilized_blur_atlas_retires_after_grace_when_windows_close() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((1200, 800).into());
    let specs = contrasting_windows(4, 4);
    let mut panes = Panes::default();

    let (found4, mut els4) = build_multi_window_scene(&specs, 2.0);
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 2.0),
        found4,
        ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
        (None, None),
        &mut panes,
        &mut els4,
    );
    assert_eq!(panes.atlases.len(), 1);
    assert_eq!(panes.atlas_surfaces.len(), 4);
    assert!(panes.spare_until().is_none());
    let gen1 = panes.atlases[0].atlas.generation();

    // Closing 2 of 4 windows leaves 2 surviving slots (< MIN_ATLAS_REGIONS):
    // reuse cleanly on the close frame, then retire once SHRINK_AFTER elapses.
    let (found2, mut els2) = build_multi_window_scene(&specs[..2], 2.0);
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 2.0),
        found2,
        ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
        (None, None),
        &mut panes,
        &mut els2,
    );
    assert_eq!(panes.atlases.len(), 1);
    assert_eq!(panes.atlas_surfaces.len(), 2);
    assert_eq!(
        panes.atlases[0].atlas.generation(),
        gen1,
        "surviving windows must reuse existing atlas slots without re-blur on close frame"
    );
    let retire_at = panes
        .spare_until()
        .expect("under-utilized atlas must schedule retirement after grace");

    assert!(
        !panes.let_go_of_spare(
            retire_at
                .checked_sub(Duration::from_secs(1))
                .expect("deadline after 1s"),
        ),
        "under-utilized atlas stays live during SHRINK_AFTER grace"
    );
    assert_eq!(panes.atlases.len(), 1);
    assert_eq!(panes.atlas_surfaces.len(), 2);

    assert!(
        panes.let_go_of_spare(retire_at + Duration::from_secs(1)),
        "retiring an active under-utilized atlas must request a replacement frame"
    );
    assert!(
        panes.atlases.is_empty(),
        "under-utilized atlas must retire once SHRINK_AFTER elapses"
    );
    assert!(panes.atlas_surfaces.is_empty());
    assert!(panes.spare_until().is_none());

    // Subsequent frame renders the 2 surviving windows onto tight standalone backdrops.
    let (found2_after, mut els2_after) = build_multi_window_scene(&specs[..2], 2.0);
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 2.0),
        found2_after,
        ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
        (None, None),
        &mut panes,
        &mut els2_after,
    );
    assert!(panes.atlases.is_empty());
    assert!(panes.atlas_surfaces.is_empty());
    assert_eq!(panes.surfaces.len(), 2);
}

#[test]
fn oversized_blur_atlas_repacks_smaller_when_three_or_more_windows_survive() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((2400, 1600).into());
    let specs: Vec<WindowSpec> = (0_i32..8)
        .map(|idx| {
            let col = idx % 4;
            let row = idx / 4;
            let win_rect =
                Rectangle::new((40 + col * 560, 40 + row * 400).into(), (520, 360).into());
            let pill_rect = Rectangle::new(
                (win_rect.loc.x + 48, win_rect.loc.y + 48).into(),
                (360, 180).into(),
            );
            WindowSpec {
                marker_id: Id::new(),
                stripe_id: Id::new(),
                floor_id: Id::new(),
                win_rect,
                pill_rect,
                base_color: [0.2, 0.3, 0.6, 1.0],
                stripe_color: [0.9, 0.5, 0.2, 1.0],
                frost: 4,
            }
        })
        .collect();
    let mut panes = Panes::default();

    let (found8, mut els8) = build_multi_window_scene(&specs, 1.0);
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        found8,
        ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
        (None, None),
        &mut panes,
        &mut els8,
    );
    assert_eq!(panes.atlases.len(), 1);
    let large_size = panes.atlases[0].atlas.size();
    let large_px = i64::from(large_size.w) * i64::from(large_size.h);

    // Close 5 of 8 windows, leaving 3 surviving slots that pack much smaller.
    let (found3, mut els3) = build_multi_window_scene(&specs[..3], 1.0);
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        found3,
        ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
        (None, None),
        &mut panes,
        &mut els3,
    );
    let retire_at = panes
        .spare_until()
        .expect("oversized 8-window atlas serving 3 windows must schedule retirement");
    panes.let_go_of_spare(retire_at + Duration::from_secs(1));
    assert!(panes.atlases.is_empty());

    let (found3_repacked, mut els3_repacked) = build_multi_window_scene(&specs[..3], 1.0);
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        found3_repacked,
        ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
        (None, None),
        &mut panes,
        &mut els3_repacked,
    );
    assert_eq!(panes.atlases.len(), 1);
    let small_size = panes.atlases[0].atlas.size();
    let small_px = i64::from(small_size.w) * i64::from(small_size.h);
    assert!(
        small_px < large_px,
        "repacked 3-window atlas ({small_size:?}) must be smaller than 8-window atlas ({large_size:?})"
    );
    assert!(
        panes.spare_until().is_none(),
        "tightly repacked atlas must not schedule further retirement"
    );
}

#[test]
fn rotated_intra_window_glass_batches_in_blur_atlas_and_splits_rim_inside() {
    use crate::{
        renderer::programs::{glass as glass_prog, glass_inside},
        scene::Rotation,
    };

    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((1200, 800).into());
    let specs = contrasting_windows(3, 4);
    let mut panes = Panes::default();

    let run_tilted = |renderer: &mut Renderer, panes: &mut Panes, angle_deg: f32| {
        let (mut found, mut elements) = build_multi_window_scene(&specs, 2.0);
        for (item, spec) in found.iter_mut().zip(&specs) {
            item.content_stamp = Some(0xABCD_1234);
            let center = Point::from((
                f64::from(spec.win_rect.loc.x) + f64::from(spec.win_rect.size.w) * 0.5,
                f64::from(spec.win_rect.loc.y) + f64::from(spec.win_rect.size.h) * 0.5,
            ));
            let rot = Rotation::new(angle_deg.to_radians(), center);
            for el in &mut elements[item.index..item.behind_end.expect("intra")] {
                el.set_rotation(rot);
            }
        }
        glaze_all(
            renderer,
            (&Target::SDR, whole, 2.0),
            found,
            ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
            (None, None),
            panes,
            &mut elements,
        );
        elements
    };

    let els1 = run_tilted(&mut renderer, &mut panes, 2.5);
    assert_eq!(
        panes.atlases.len(),
        1,
        "3 rotated intra-window panes must batch into 1 shared BlurAtlas"
    );
    assert_eq!(panes.atlas_surfaces.len(), 3);
    let rim_count = els1
        .iter()
        .filter(|el| {
            el.rotation.is_some()
                && el.hole.is_some()
                && matches!(
                    &el.draw,
                    Draw::Effect { shader, .. } if shader.name == glass_prog::SHADER.name
                )
        })
        .count();
    let inside_count = els1
        .iter()
        .filter(|el| {
            el.rotation.is_some()
                && !el.opaque.is_empty()
                && matches!(
                    &el.draw,
                    Draw::Effect { shader, .. } if shader.name == glass_inside::SHADER.name
                )
        })
        .count();
    assert_eq!(
        rim_count, 3,
        "each rotated glass pane must emit a hollowed glass rim"
    );
    assert_eq!(
        inside_count, 3,
        "each rotated glass pane must emit an interior glass_inside with inscribed opaque"
    );

    let gen1 = panes.atlases[0].atlas.generation();
    let _ = run_tilted(&mut renderer, &mut panes, 1.8);
    assert_eq!(
        panes.atlases[0].atlas.generation(),
        gen1,
        "tilting to a new angle with identical content_stamp must reuse atlas slots without re-blur"
    );
}
