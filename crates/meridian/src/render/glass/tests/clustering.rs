use super::super::*;
use super::{
    behind_window_found, docked_band_found, glass_marker, intra_window_found, pill_drop_shadow,
    render_region_rgba,
};

fn sibling_buttons_frame(
    button_rects: &[Rectangle<i32, Physical>; 4],
    glass_ids: &[Id; 4],
    glyph_ids: &[Id; 4],
    (card_id, floor_id): (Id, Id),
    win_rect: Rectangle<i32, Physical>,
    scale: f64,
    count: usize,
) -> (Vec<Found>, Vec<OutputElement>) {
    let mut elements = Vec::new();
    let mut found = Vec::new();
    let behind_end = count * 2 + 1;
    for slot in (4 - count..4).rev() {
        let rect = button_rects[slot];
        let glyph_rect = Rectangle::new((rect.loc.x + 16, rect.loc.y + 16).into(), (24, 24).into());
        elements.push(OutputElement::new(
            glyph_ids[slot],
            glyph_rect,
            Draw::Solid([0.1, 0.1, 0.1, 1.0]),
        ));
        let marker_index = elements.len();
        elements.push(OutputElement::new(
            glass_ids[slot],
            Rectangle::new(rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ));
        found.push(intra_window_found(
            marker_index,
            behind_end,
            rect,
            win_rect,
            scale,
        ));
    }
    elements.push(OutputElement::new(
        card_id,
        Rectangle::new((120, 100).into(), (1160, 400).into()),
        Draw::Solid([0.2, 0.5, 0.8, 1.0]),
    ));
    elements.push(OutputElement::new(
        floor_id,
        win_rect,
        Draw::Solid([0.95, 0.96, 0.96, 1.0]),
    ));
    (found, elements)
}

#[test]
fn sibling_intra_window_glass_panes_coalesce_into_one_shared_backdrop() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((1600, 900).into());
    let win_rect = Rectangle::new((100, 100).into(), (1200, 700).into());
    let scale = 1.75_f64;
    let optics = GlassOptics::default();
    let button_rects = [
        Rectangle::new((970, 116).into(), (56, 56).into()),
        Rectangle::new((1040, 116).into(), (56, 56).into()),
        Rectangle::new((1110, 116).into(), (56, 56).into()),
        Rectangle::new((1180, 116).into(), (56, 56).into()),
    ];
    let glass_ids = [Id::new(), Id::new(), Id::new(), Id::new()];
    let glyph_ids = [Id::new(), Id::new(), Id::new(), Id::new()];
    let bg_ids = (Id::new(), Id::new());

    let mut panes = Panes::default();
    let (found, mut elements) = sibling_buttons_frame(
        &button_rects,
        &glass_ids,
        &glyph_ids,
        bg_ids,
        win_rect,
        scale,
        4,
    );
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, scale),
        found,
        ([0.0, 0.0, 0.0, 1.0], optics),
        (None, None),
        &mut panes,
        &mut elements,
    );
    assert_eq!(
        panes.surfaces.len(),
        1,
        "4 adjacent floating window buttons must share 1 Backdrop"
    );

    let mut frame1_pane_ids = Vec::new();
    for slot in 0..4 {
        let glyph_pos = elements
            .iter()
            .position(|el| el.id == glyph_ids[slot])
            .expect("glyph present");
        let marker_pos = elements
            .iter()
            .position(|el| el.id == glass_ids[slot])
            .expect("marker present");
        assert!(glyph_pos < marker_pos);
        let spliced = &elements[marker_pos + 1];
        assert!(matches!(spliced.draw, Draw::Effect { .. }));
        assert_eq!(spliced.geometry, button_rects[slot]);
        frame1_pane_ids.push(spliced.id);
    }

    let (found, mut elements) = sibling_buttons_frame(
        &button_rects,
        &glass_ids,
        &glyph_ids,
        bg_ids,
        win_rect,
        scale,
        3,
    );
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, scale),
        found,
        ([0.0, 0.0, 0.0, 1.0], optics),
        (None, None),
        &mut panes,
        &mut elements,
    );
    assert_eq!(panes.surfaces.len(), 1);
    for slot in 1..4 {
        let marker_pos = elements
            .iter()
            .position(|el| el.id == glass_ids[slot])
            .expect("marker present");
        assert_eq!(
            elements[marker_pos + 1].id,
            frame1_pane_ids[slot],
            "pane OutputElement Id must stay stable when a sibling disappears"
        );
    }
}

#[test]
fn overlapping_upper_glass_popover_does_not_coalesce_with_toolbar() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((1600, 900).into());
    let win_rect = Rectangle::new((100, 100).into(), (1200, 700).into());
    let scale = 1.0_f64;
    let optics = GlassOptics::default();

    let pop_rect = Rectangle::new((560, 110).into(), (200, 160).into());
    let left_rect = Rectangle::new((500, 116).into(), (80, 44).into());
    let right_rect = Rectangle::new((592, 116).into(), (80, 44).into());
    let (pop_id, left_id, right_id, card_id, floor_id) =
        (Id::new(), Id::new(), Id::new(), Id::new(), Id::new());

    let mut elements = vec![
        OutputElement::new(
            pop_id,
            Rectangle::new(pop_rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(
            right_id,
            Rectangle::new(right_rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(
            left_id,
            Rectangle::new(left_rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(card_id, win_rect, Draw::Solid([0.2, 0.4, 0.7, 1.0])),
        OutputElement::new(floor_id, win_rect, Draw::Solid([0.9, 0.9, 0.9, 1.0])),
    ];
    let found = vec![
        intra_window_found(0, 4, pop_rect, win_rect, scale),
        intra_window_found(1, 4, right_rect, win_rect, scale),
        intra_window_found(2, 4, left_rect, win_rect, scale),
    ];

    let mut panes = Panes::default();
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, scale),
        found,
        ([0.0, 0.0, 0.0, 1.0], optics),
        (None, None),
        &mut panes,
        &mut elements,
    );
    assert_eq!(
        panes.surfaces.len(),
        2,
        "overlapping popover must get its own Backdrop while toolbar siblings coalesce"
    );
    assert!(panes.surfaces.contains_key(&pop_id));
}

#[test]
fn intervening_opaque_element_overlapping_needed_area_blocks_coalescing() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((1600, 900).into());
    let win_rect = Rectangle::new((100, 100).into(), (1200, 700).into());
    let scale = 1.0_f64;
    let optics = GlassOptics::default();

    let top_rect = Rectangle::new((200, 120).into(), (80, 44).into());
    let bot_rect = Rectangle::new((300, 120).into(), (80, 44).into());
    let blocker_rect = Rectangle::new((220, 120).into(), (120, 44).into());
    let (top_id, blocker_id, bot_id, card_id, floor_id) =
        (Id::new(), Id::new(), Id::new(), Id::new(), Id::new());

    let mut elements = vec![
        OutputElement::new(
            top_id,
            Rectangle::new(top_rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(blocker_id, blocker_rect, Draw::Solid([1.0, 0.0, 0.0, 1.0])),
        OutputElement::new(
            bot_id,
            Rectangle::new(bot_rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(card_id, win_rect, Draw::Solid([0.1, 0.2, 0.8, 1.0])),
        OutputElement::new(floor_id, win_rect, Draw::Solid([0.9, 0.9, 0.9, 1.0])),
    ];
    let found = vec![
        intra_window_found(0, 4, top_rect, win_rect, scale),
        intra_window_found(2, 4, bot_rect, win_rect, scale),
    ];

    let mut panes = Panes::default();
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, scale),
        found,
        ([0.0, 0.0, 0.0, 1.0], optics),
        (None, None),
        &mut panes,
        &mut elements,
    );
    assert_eq!(
        panes.surfaces.len(),
        2,
        "opaque element between panes overlapping upper needed area must block coalescing"
    );
}

#[test]
fn distant_intra_window_glass_panes_keep_separate_backdrops() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((1600, 900).into());
    let win_rect = Rectangle::new((100, 100).into(), (1200, 700).into());
    let scale = 1.0_f64;
    let optics = GlassOptics::default();

    let top_rect = Rectangle::new((120, 116).into(), (120, 44).into());
    let bottom_rect = Rectangle::new((1060, 730).into(), (180, 40).into());
    let (top_id, bottom_id, card_id, floor_id) = (Id::new(), Id::new(), Id::new(), Id::new());

    let mut elements = vec![
        OutputElement::new(
            bottom_id,
            Rectangle::new(bottom_rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(
            top_id,
            Rectangle::new(top_rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(card_id, win_rect, Draw::Solid([0.2, 0.4, 0.6, 1.0])),
        OutputElement::new(floor_id, win_rect, Draw::Solid([0.9, 0.9, 0.9, 1.0])),
    ];
    let found = vec![
        intra_window_found(0, 3, bottom_rect, win_rect, scale),
        intra_window_found(1, 3, top_rect, win_rect, scale),
    ];

    let mut panes = Panes::default();
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, scale),
        found,
        ([0.0, 0.0, 0.0, 1.0], optics),
        (None, None),
        &mut panes,
        &mut elements,
    );
    assert_eq!(
        panes.surfaces.len(),
        2,
        "distant panes must stay in separate backdrops to avoid blurring empty interior"
    );
}

#[test]
fn intervening_non_cluster_glass_pane_blocks_coalescing() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((1600, 900).into());
    let win_rect = Rectangle::new((100, 100).into(), (1200, 700).into());
    let scale = 1.0_f64;
    let optics = GlassOptics::default();

    let top_rect = Rectangle::new((200, 120).into(), (80, 44).into());
    let mid_rect = Rectangle::new((230, 120).into(), (90, 44).into());
    let bot_rect = Rectangle::new((300, 120).into(), (80, 44).into());
    let (top_id, mid_id, bot_id, card_id, floor_id) =
        (Id::new(), Id::new(), Id::new(), Id::new(), Id::new());

    let mut mid = intra_window_found(1, 4, mid_rect, win_rect, scale);
    mid.glass.frost = 0;

    let mut elements = vec![
        OutputElement::new(
            top_id,
            Rectangle::new(top_rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(
            mid_id,
            Rectangle::new(mid_rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(
            bot_id,
            Rectangle::new(bot_rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(card_id, win_rect, Draw::Solid([0.1, 0.2, 0.8, 1.0])),
        OutputElement::new(floor_id, win_rect, Draw::Solid([0.9, 0.9, 0.9, 1.0])),
    ];
    let found = vec![
        intra_window_found(0, 4, top_rect, win_rect, scale),
        mid,
        intra_window_found(2, 4, bot_rect, win_rect, scale),
    ];

    let mut panes = Panes::default();
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, scale),
        found,
        ([0.0, 0.0, 0.0, 1.0], optics),
        (None, None),
        &mut panes,
        &mut elements,
    );
    assert_eq!(
        panes.surfaces.len(),
        3,
        "non-cluster glass pane between siblings overlapping upper needed area must prevent coalescing"
    );
}

#[test]
fn fading_top_veil_coalesces_with_floating_toolbar_pills_unless_blocked() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((1600, 900).into());
    let win_rect = Rectangle::new((100, 100).into(), (1200, 700).into());
    let scale = 1.0_f64;
    let optics = GlassOptics::default();

    let veil_rect = Rectangle::new((100, 100).into(), (1200, 56).into());
    let left_pill = Rectangle::new((120, 110).into(), (80, 36).into());
    let right_pill = Rectangle::new((1080, 110).into(), (100, 36).into());
    let make_veil = |index: usize, behind_end: usize| {
        let mut found = intra_window_found(index, behind_end, veil_rect, win_rect, scale);
        found.glass.contrast = Contrast::None;
        found.placed[0].fade = 56.0;
        found.placed[0].at_edge = [true; 4];
        found
    };

    // Clean stack: floating pills over fading top-edge blur veil coalesce into one backdrop.
    let (r_id, l_id, v_id, card_id, floor_id) =
        (Id::new(), Id::new(), Id::new(), Id::new(), Id::new());
    let mut elements = vec![
        OutputElement::new(
            r_id,
            Rectangle::new(right_pill.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(
            l_id,
            Rectangle::new(left_pill.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(
            v_id,
            Rectangle::new(veil_rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(card_id, win_rect, Draw::Solid([0.1, 0.2, 0.8, 1.0])),
        OutputElement::new(floor_id, win_rect, Draw::Solid([0.9, 0.9, 0.9, 1.0])),
    ];
    let mut panes = Panes::default();
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, scale),
        vec![
            intra_window_found(0, 4, right_pill, win_rect, scale),
            intra_window_found(1, 4, left_pill, win_rect, scale),
            make_veil(2, 4),
        ],
        ([0.0, 0.0, 0.0, 1.0], optics),
        (None, None),
        &mut panes,
        &mut elements,
    );
    assert_eq!(
        panes.surfaces.len(),
        1,
        "fading top blur veil and floating toolbar pills must share one backdrop"
    );

    // An unrelated opaque element between the pills and the veil must block coalescing.
    let (r2, blocker_id, v2, c2, f2) = (Id::new(), Id::new(), Id::new(), Id::new(), Id::new());
    let mut blocked = vec![
        OutputElement::new(
            r2,
            Rectangle::new(right_pill.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(
            blocker_id,
            Rectangle::new((1060, 108).into(), (140, 40).into()),
            Draw::Solid([1.0, 0.0, 0.0, 1.0]),
        ),
        OutputElement::new(
            v2,
            Rectangle::new(veil_rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(c2, win_rect, Draw::Solid([0.1, 0.2, 0.8, 1.0])),
        OutputElement::new(f2, win_rect, Draw::Solid([0.9, 0.9, 0.9, 1.0])),
    ];
    let mut blocked_panes = Panes::default();
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, scale),
        vec![
            intra_window_found(0, 4, right_pill, win_rect, scale),
            make_veil(2, 4),
        ],
        ([0.0, 0.0, 0.0, 1.0], optics),
        (None, None),
        &mut blocked_panes,
        &mut blocked,
    );
    assert_eq!(
        blocked_panes.surfaces.len(),
        2,
        "opaque element between toolbar pill and fading veil must block coalescing"
    );
}

#[test]
fn docked_header_band_and_shadowed_toolbar_pills_coalesce_into_one_backdrop() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((1600, 900).into());
    let win_rect = Rectangle::new((100, 100).into(), (1200, 700).into());
    let band_rect = Rectangle::new((100, 100).into(), (1200, 56).into());
    let hairline_rect = Rectangle::new((100, 155).into(), (1200, 1).into());
    let left_pill = Rectangle::new((120, 110).into(), (80, 36).into());
    let right_pill = Rectangle::new((1080, 110).into(), (100, 36).into());
    let mut elements = vec![
        pill_drop_shadow(right_pill),
        glass_marker(right_pill),
        pill_drop_shadow(left_pill),
        glass_marker(left_pill),
        OutputElement::new(Id::new(), hairline_rect, Draw::Solid([0.1, 0.1, 0.1, 0.12])),
        OutputElement::new(Id::new(), band_rect, Draw::Solid([0.07, 0.08, 0.09, 0.62])),
        glass_marker(band_rect),
        OutputElement::new(Id::new(), win_rect, Draw::Solid([0.1, 0.2, 0.8, 1.0])),
        OutputElement::new(Id::new(), win_rect, Draw::Solid([0.9, 0.9, 0.9, 1.0])),
    ];
    let mut panes = Panes::default();
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        vec![
            intra_window_found(1, 8, right_pill, win_rect, 1.0),
            intra_window_found(3, 8, left_pill, win_rect, 1.0),
            docked_band_found(6, 8, band_rect, win_rect, 1.0),
        ],
        ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
        (None, None),
        &mut panes,
        &mut elements,
    );
    assert_eq!(
        panes.surfaces.len(),
        1,
        "docked header band, its translucent tint/hairline, and shadowed toolbar pills must share one backdrop"
    );
}

#[test]
fn rounded_window_pictured_header_band_coalesces_with_toolbar_pills() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((1600, 900).into());
    let win_rect = Rectangle::new((100, 100).into(), (1200, 700).into());
    let band_rect = Rectangle::new((100, 100).into(), (1200, 98).into());
    let left_pill = Rectangle::new((120, 118).into(), (80, 62).into());
    let right_pill = Rectangle::new((1080, 118).into(), (100, 62).into());
    let corner_rect = Rectangle::new((1243, 100).into(), (57, 57).into());
    let top_strip = Rectangle::new((100, 100).into(), (1143, 57).into());
    let bottom_strip = Rectangle::new((100, 157).into(), (1200, 41).into());
    let hairline = Rectangle::new((100, 196).into(), (1200, 2).into());
    let tex = renderer::texture(&mut renderer, "corner", (57, 57)).expect("corner tex");
    let sampled = Sampled {
        image: tex,
        src: Rectangle::from_size((57.0, 57.0).into()),
        transform: Transform::Normal,
        content: None,
    };
    let corner_el = OutputElement::new(
        Id::new(),
        corner_rect,
        Draw::effect(
            &rounded_texture::SHADER,
            &rounded_texture::Params {
                to_shape: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                shape_size: [1200.0, 700.0],
                radii: [42.0; 4],
                fade: [0.0; 4],
            },
            crate::scene::Input::Texture(sampled),
        ),
    );
    let mut elements = vec![
        glass_marker(right_pill),
        glass_marker(left_pill),
        OutputElement::new(Id::new(), hairline, Draw::Solid([0.1, 0.1, 0.1, 0.12])),
        OutputElement::new(
            Id::new(),
            bottom_strip,
            Draw::Solid([0.07, 0.08, 0.09, 0.62]),
        ),
        OutputElement::new(Id::new(), top_strip, Draw::Solid([0.07, 0.08, 0.09, 0.62])),
        corner_el,
        glass_marker(band_rect),
        OutputElement::new(Id::new(), win_rect, Draw::Solid([0.1, 0.2, 0.8, 1.0])),
        OutputElement::new(Id::new(), win_rect, Draw::Solid([0.9, 0.9, 0.9, 1.0])),
    ];
    let mut panes = Panes::default();
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        vec![
            intra_window_found(0, 8, right_pill, win_rect, 1.0),
            intra_window_found(1, 8, left_pill, win_rect, 1.0),
            docked_band_found(6, 8, band_rect, win_rect, 1.0),
        ],
        ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
        (None, None),
        &mut panes,
        &mut elements,
    );
    assert_eq!(
        panes.surfaces.len(),
        1,
        "cut_to corner picture and translucent band strips must coalesce with toolbar pills into one backdrop"
    );
}

#[test]
fn mid_band_translucent_widget_blocks_header_band_coalescing() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((1600, 900).into());
    let win_rect = Rectangle::new((100, 100).into(), (1200, 700).into());
    let band_rect = Rectangle::new((100, 100).into(), (1200, 56).into());
    let right_pill = Rectangle::new((1080, 110).into(), (100, 36).into());
    let mut blocked = vec![
        glass_marker(right_pill),
        OutputElement::new(
            Id::new(),
            Rectangle::new((1070, 108).into(), (120, 40).into()),
            Draw::Solid([0.5, 0.0, 0.0, 0.5]),
        ),
        glass_marker(band_rect),
        OutputElement::new(Id::new(), win_rect, Draw::Solid([0.1, 0.2, 0.8, 1.0])),
        OutputElement::new(Id::new(), win_rect, Draw::Solid([0.9, 0.9, 0.9, 1.0])),
    ];
    let mut blocked_panes = Panes::default();
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        vec![
            intra_window_found(0, 4, right_pill, win_rect, 1.0),
            docked_band_found(2, 4, band_rect, win_rect, 1.0),
        ],
        ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
        (None, None),
        &mut blocked_panes,
        &mut blocked,
    );
    assert_eq!(
        blocked_panes.surfaces.len(),
        2,
        "unrelated translucent widget overlapping pill must block coalescing with header band"
    );
}

fn gradient_band_element(
    area: Rectangle<i32, Physical>,
    top: [f32; 4],
    bottom: [f32; 4],
) -> OutputElement {
    let params = rounded_rect::Params {
        color: top,
        bottom,
        direction: [0.0, 1.0],
        shape_size: [area.size.w as f32, area.size.h as f32],
        radii: [0.0; 4],
        hollow: 0.0,
        inset: [0.0; 4],
        inner_radii: [0.0; 4],
    };
    let mut el = OutputElement::new(
        Id::new(),
        area,
        Draw::effect(
            &rounded_rect::SHADER,
            &params,
            crate::scene::Input::Space {
                src: Rectangle::from_size((1.0, 1.0).into()),
                size: Size::from((1, 1)),
            },
        ),
    );
    if top[3] >= 1.0 && bottom[3] >= 1.0 {
        el.opaque = vec![area];
    }
    el
}

struct SidebarSearchIds {
    pill: Id,
    fade: Id,
    sb_glass: Id,
    sb_fill: Id,
    row: Id,
    floor: Id,
    wall: Id,
}

fn sidebar_search_frame(
    ids: &SidebarSearchIds,
    corner_el: &OutputElement,
    row_y: i32,
) -> (Vec<Found>, Vec<OutputElement>) {
    let whole = Rectangle::from_size((1600, 900).into());
    let win_rect = Rectangle::new((100, 100).into(), (1200, 700).into());
    let sidebar_rect = Rectangle::new((100, 100).into(), (300, 700).into());
    let fade_rect = Rectangle::new((100, 100).into(), (300, 44).into());
    let pill_rect = Rectangle::new((108, 108).into(), (284, 34).into());
    let top_strip = Rectangle::new((136, 100).into(), (264, 36).into());
    let bottom_strip = Rectangle::new((100, 136).into(), (300, 8).into());

    let marker = |id, loc| {
        let mut el = OutputElement::new(
            id,
            Rectangle::new(loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        );
        el.clip = Some(sidebar_rect);
        el
    };
    let mut pill_found = intra_window_found(0, 8, pill_rect, sidebar_rect, 1.0);
    pill_found.within = Some(sidebar_rect);
    let mut fade_found = intra_window_found(4, 8, fade_rect, sidebar_rect, 1.0);
    fade_found.glass.contrast = Contrast::None;
    fade_found.placed[0].fade = 44.0;
    fade_found.placed[0].at_edge = [true; 4];
    fade_found.within = Some(sidebar_rect);
    let sb_found = Found {
        index: 7,
        behind: 9,
        skip_below: 0,
        behind_end: None,
        behind_window: true,
        glass: Glass {
            shapes: Vec::new(),
            contrast: Contrast::None,
            frost: 4,
            bends: true,
        },
        placed: vec![Placed {
            rect: sidebar_rect.to_f64(),
            radii: [0.0; 4],
            opacity: 1.0,
            fade: 0.0,
            scale: 1.0,
            at_edge: [true; 4],
        }],
        room: None,
        within: Some(sidebar_rect),
        clip: None,
        app: true,
        content_stamp: None,
        stretched: false,
        resizing: false,
        surface_alpha: 1.0,
        min_backdrop: None,
    };
    let elements = vec![
        marker(ids.pill, pill_rect.loc),
        gradient_band_element(
            bottom_strip,
            [0.15, 0.16, 0.18, 0.2],
            [0.15, 0.16, 0.18, 0.0],
        ),
        gradient_band_element(top_strip, [0.15, 0.16, 0.18, 0.94], [0.15, 0.16, 0.18, 0.2]),
        corner_el.clone(),
        marker(ids.fade, fade_rect.loc),
        OutputElement::new(
            ids.row,
            Rectangle::new((108, row_y).into(), (284, 36).into()),
            Draw::Solid([0.85, 0.85, 0.9, 1.0]),
        ),
        OutputElement::new(
            ids.sb_fill,
            sidebar_rect,
            Draw::Solid([0.16, 0.17, 0.19, 0.82]),
        ),
        marker(ids.sb_glass, sidebar_rect.loc),
        OutputElement::new(ids.floor, win_rect, Draw::Solid([0.12, 0.13, 0.15, 1.0])),
        OutputElement::new(ids.wall, whole, Draw::Solid([0.2, 0.4, 0.7, 1.0])),
    ];
    (vec![pill_found, fade_found, sb_found], elements)
}

#[test]
fn sidebar_search_pill_and_gradient_top_fade_coalesce_without_invalidating_behind_window() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((1600, 900).into());
    let corner_tex = renderer::texture(&mut renderer, "sb-corner", (36, 36)).expect("corner");
    let corner_el = OutputElement::new(
        Id::new(),
        Rectangle::new((100, 100).into(), (36, 36).into()),
        Draw::effect(
            &rounded_texture::SHADER,
            &rounded_texture::Params {
                to_shape: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                shape_size: [1200.0, 700.0],
                radii: [24.0; 4],
                fade: [0.0; 4],
            },
            crate::scene::Input::Texture(Sampled {
                image: corner_tex,
                src: Rectangle::from_size((36.0, 36.0).into()),
                transform: Transform::Normal,
                content: None,
            }),
        ),
    );
    let ids = SidebarSearchIds {
        pill: Id::new(),
        fade: Id::new(),
        sb_glass: Id::new(),
        sb_fill: Id::new(),
        row: Id::new(),
        floor: Id::new(),
        wall: Id::new(),
    };

    let mut panes = Panes::default();
    let (found1, mut elements1) = sidebar_search_frame(&ids, &corner_el, 118);
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        found1,
        ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
        (None, None),
        &mut panes,
        &mut elements1,
    );
    assert_eq!(
        panes.surfaces.len(),
        2,
        "search pill + gradient top fade must share 1 intra-window backdrop alongside 1 behind_window sidebar backdrop"
    );
    let sb_history_1 = panes.surfaces[&ids.sb_glass].backdrop.history.count();
    let search_anchor = *panes
        .surfaces
        .keys()
        .find(|&&id| id != ids.sb_glass)
        .expect("coalesced search backdrop");
    assert!(panes.surfaces[&search_anchor].backdrop.area.size.h < 350);
    let search_history_1 = panes.surfaces[&search_anchor].backdrop.history.count();

    let (found2, mut elements2) = sidebar_search_frame(&ids, &corner_el, 110);
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        found2,
        ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
        (None, None),
        &mut panes,
        &mut elements2,
    );
    assert_eq!(panes.surfaces.len(), 2);
    assert_eq!(
        panes.surfaces[&ids.sb_glass].backdrop.history.count(),
        sb_history_1,
        "scrolling sidebar rows must not re-blur the behind_window sidebar backdrop"
    );
    assert!(
        panes.surfaces[&search_anchor].backdrop.history.count() > search_history_1,
        "scrolling sidebar rows under search pill must update the shared search backdrop"
    );
}

#[test]
fn opaque_rounded_rect_between_pill_and_fade_blocks_coalescing() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((1600, 900).into());
    let win_rect = Rectangle::new((100, 100).into(), (1200, 700).into());
    let fade_rect = Rectangle::new((100, 100).into(), (300, 44).into());
    let blocker_rect = Rectangle::new((100, 100).into(), (300, 36).into());
    let pill_rect = Rectangle::new((108, 108).into(), (284, 34).into());
    let mut blocked_elements = vec![
        glass_marker(pill_rect),
        gradient_band_element(
            blocker_rect,
            [0.15, 0.16, 0.18, 1.0],
            [0.15, 0.16, 0.18, 1.0],
        ),
        glass_marker(fade_rect),
        OutputElement::new(Id::new(), win_rect, Draw::Solid([0.1, 0.2, 0.8, 1.0])),
        OutputElement::new(Id::new(), win_rect, Draw::Solid([0.9, 0.9, 0.9, 1.0])),
    ];
    let mut fade_only = intra_window_found(2, 4, fade_rect, win_rect, 1.0);
    fade_only.glass.contrast = Contrast::None;
    fade_only.placed[0].fade = 44.0;
    fade_only.placed[0].at_edge = [true; 4];
    let mut blocked_panes = Panes::default();
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        vec![
            intra_window_found(0, 4, pill_rect, win_rect, 1.0),
            fade_only,
        ],
        ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
        (None, None),
        &mut blocked_panes,
        &mut blocked_elements,
    );
    assert_eq!(
        blocked_panes.surfaces.len(),
        2,
        "opaque rounded_rect between pill and fade must block coalescing"
    );
}

#[test]
fn clipped_tab_strip_and_filter_pills_coalesce_with_docked_header_band() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((2880, 1800).into());
    let win_rect = Rectangle::new((455, 88).into(), (1960, 1295).into());
    let band_rect = Rectangle::new((945, 88).into(), (1470, 88).into());
    let toolbar_pill = Rectangle::new((1100, 102).into(), (420, 60).into());
    let tab_clip = Rectangle::new((965, 176).into(), (1386, 87).into());
    let first_tab = Rectangle::new((980, 183).into(), (360, 60).into());
    let second_tab = Rectangle::new((1350, 183).into(), (360, 60).into());
    let filter_pill = Rectangle::new((1200, 256).into(), (240, 56).into());

    let first_tab_id = Id::new();
    let second_tab_id = Id::new();
    let mut toolbar_marker = glass_marker(toolbar_pill);
    toolbar_marker.clip = Some(Rectangle::new((1080, 96).into(), (460, 72).into()));
    let mut first_tab_marker = OutputElement::new(
        first_tab_id,
        Rectangle::new(first_tab.loc, (0, 0).into()),
        Draw::Solid([0.0; 4]),
    );
    first_tab_marker.clip = Some(tab_clip);
    let mut second_tab_marker = OutputElement::new(
        second_tab_id,
        Rectangle::new(second_tab.loc, (0, 0).into()),
        Draw::Solid([0.0; 4]),
    );
    second_tab_marker.clip = Some(tab_clip);

    let mut elements = vec![
        pill_drop_shadow(toolbar_pill),
        toolbar_marker,
        OutputElement::new(Id::new(), band_rect, Draw::Solid([0.1, 0.1, 0.12, 0.62])),
        glass_marker(band_rect),
        pill_drop_shadow(first_tab),
        first_tab_marker,
        pill_drop_shadow(second_tab),
        second_tab_marker,
        pill_drop_shadow(filter_pill),
        glass_marker(filter_pill),
        OutputElement::new(
            Id::new(),
            Rectangle::new((1016, 200).into(), (168, 168).into()),
            Draw::Solid([0.2, 0.5, 0.9, 1.0]),
        ),
        OutputElement::new(Id::new(), win_rect, Draw::Solid([0.14, 0.15, 0.17, 1.0])),
    ];
    let mut panes = Panes::default();
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.75),
        vec![
            intra_window_found(1, 12, toolbar_pill, win_rect, 1.75),
            docked_band_found(3, 12, band_rect, win_rect, 1.75),
            intra_window_found(5, 12, first_tab, win_rect, 1.75),
            intra_window_found(7, 12, second_tab, win_rect, 1.75),
            intra_window_found(9, 12, filter_pill, win_rect, 1.75),
        ],
        ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
        (None, None),
        &mut panes,
        &mut elements,
    );
    assert_eq!(
        panes.surfaces.len(),
        1,
        "toolbar, docked header, horizontally clipped tabs, and filter pills must coalesce into one backdrop"
    );
    let first_tab_el = elements
        .iter()
        .find(|el| el.geometry.loc == first_tab.loc && el.geometry.size == first_tab.size)
        .expect("emitted first tab glass element");
    assert_eq!(
        first_tab_el.clip,
        Some(tab_clip),
        "coalesced clipped tab must preserve its individual scroll clip"
    );
}

#[test]
fn ten_non_overlapping_behind_window_panes_coalesce_into_one_pyramid() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((2880, 1800).into());
    let mut panes = Panes::default();
    let mut elements = Vec::new();
    let mut found = Vec::new();
    for idx in 0..10i32 {
        let x = 80 + (idx % 5) * 540;
        let y = 160 + (idx / 5) * 700;
        let win_rect = Rectangle::new((x, y).into(), (480, 600).into());
        let sb_rect = Rectangle::new((x, y).into(), (140, 600).into());
        let sb_index = elements.len();
        let mut mark = OutputElement::new(
            Id::new(),
            Rectangle::new(sb_rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        );
        mark.clip = Some(win_rect);
        elements.push(mark);
        elements.push(OutputElement::new(
            Id::new(),
            Rectangle::new((x + 140, y).into(), (340, 600).into()),
            Draw::Solid([0.15, 0.17, 0.20, 1.0]),
        ));
        let floor_idx = elements.len();
        elements.push(OutputElement::new(
            Id::new(),
            Rectangle::new(win_rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ));
        found.push(behind_window_found(sb_index, floor_idx + 1, sb_rect, 1.75));
    }
    elements.push(OutputElement::new(
        Id::new(),
        Rectangle::new((0, 0).into(), (1440, 1800).into()),
        Draw::Solid([0.9, 0.1, 0.1, 1.0]),
    ));
    elements.push(OutputElement::new(
        Id::new(),
        Rectangle::new((1440, 0).into(), (1440, 1800).into()),
        Draw::Solid([0.1, 0.2, 0.9, 1.0]),
    ));
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.75),
        found,
        ([0.0; 4], GlassOptics::default()),
        (None, None),
        &mut panes,
        &mut elements,
    );
    assert_eq!(
        panes.surfaces.len(),
        1,
        "10 non-overlapping behind_window cards over same backdrop must coalesce into 1 shared pyramid"
    );
    assert_eq!(panes.slots.len(), 10, "all 10 cards must emit live glass");
}

#[test]
fn overlapping_behind_window_card_separates_and_samples_lower_window_live() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((2880, 1800).into());
    let mut panes = Panes::default();
    let upper_sb = Rectangle::new((120, 180).into(), (140, 400).into());
    let lower_win = Rectangle::new((100, 160).into(), (480, 600).into());
    let lower_sb = Rectangle::new((420, 160).into(), (140, 600).into());
    let mut elements = vec![
        OutputElement::new(
            Id::new(),
            Rectangle::new(upper_sb.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(
            Id::new(),
            Rectangle::new(upper_sb.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(
            Id::new(),
            Rectangle::new((100, 160).into(), (320, 600).into()),
            Draw::Solid([0.05, 0.95, 0.10, 1.0]),
        ),
        OutputElement::new(
            Id::new(),
            Rectangle::new(lower_sb.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(
            Id::new(),
            Rectangle::new(lower_win.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(Id::new(), whole, Draw::Solid([0.9, 0.1, 0.1, 1.0])),
    ];
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        vec![
            behind_window_found(0, 2, upper_sb, 1.0),
            behind_window_found(3, 5, lower_sb, 1.0),
        ],
        ([0.0; 4], GlassOptics::default()),
        (None, None),
        &mut panes,
        &mut elements,
    );
    assert_eq!(
        panes.surfaces.len(),
        2,
        "upper card overlapping lower window must keep its own backdrop separate from wallpaper"
    );
    let sample = Rectangle::new((180, 320).into(), (4, 4).into());
    let rgba = render_region_rgba(&mut renderer, "ov-overlap", whole, sample, elements);
    assert!(
        rgba[1] > rgba[0] + 60,
        "overlapping upper behind_window sidebar must sample lower green window live: {rgba:?}"
    );
}

fn frosted_shell_frame_found(
    index: usize,
    behind: usize,
    rect: Rectangle<i32, Physical>,
    frost: u32,
    scale: f64,
) -> Found {
    Found {
        index,
        behind,
        skip_below: 0,
        behind_end: None,
        behind_window: true,
        glass: Glass {
            shapes: Vec::new(),
            contrast: Contrast::None,
            frost,
            bends: false,
        },
        placed: vec![Placed {
            rect: rect.to_f64(),
            radii: [36.0; 4],
            opacity: 1.0,
            fade: 0.0,
            scale,
            at_edge: [true; 4],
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

fn mounted_crystal_tile_found(
    index: usize,
    behind: usize,
    rect: Rectangle<i32, Physical>,
    contrast: Contrast,
    frost: u32,
    scale: f64,
) -> Found {
    Found {
        index,
        behind,
        skip_below: 0,
        behind_end: None,
        behind_window: true,
        glass: Glass {
            shapes: Vec::new(),
            contrast,
            frost,
            bends: true,
        },
        placed: vec![Placed {
            rect: rect.to_f64(),
            radii: [20.0; 4],
            opacity: 1.0,
            fade: 0.0,
            scale,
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
fn behind_window_frosted_frame_and_crystal_tiles_coalesce_into_one_pyramid() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((2880, 1800).into());
    let card_rect = Rectangle::new((1800, 100).into(), (760, 920).into());
    let left_tile = Rectangle::new((1832, 160).into(), (340, 104).into());
    let right_tile = Rectangle::new((2188, 160).into(), (340, 104).into());
    let slider_rect = Rectangle::new((1832, 284).into(), (696, 104).into());
    let scale = 2.0_f64;

    let left_tile_id = Id::new();
    let right_tile_id = Id::new();
    let slider_id = Id::new();
    let card_id = Id::new();
    let floor_id = Id::new();

    let mut elements = vec![
        OutputElement::new(
            left_tile_id,
            Rectangle::new(left_tile.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        pill_drop_shadow(left_tile),
        OutputElement::new(
            right_tile_id,
            Rectangle::new(right_tile.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        pill_drop_shadow(right_tile),
        OutputElement::new(
            slider_id,
            Rectangle::new(slider_rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(Id::new(), card_rect, Draw::Solid([0.94, 0.95, 0.96, 0.77])),
        OutputElement::new(
            card_id,
            Rectangle::new(card_rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(
            floor_id,
            Rectangle::new(card_rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(
            Id::new(),
            Rectangle::new((0, 0).into(), (2880, 900).into()),
            Draw::Solid([0.12, 0.38, 0.78, 1.0]),
        ),
        OutputElement::new(
            Id::new(),
            Rectangle::new((0, 900).into(), (2880, 900).into()),
            Draw::Solid([0.85, 0.45, 0.20, 1.0]),
        ),
    ];

    let behind = 8;
    let found = vec![
        mounted_crystal_tile_found(0, behind, left_tile, Contrast::Light, 3, scale),
        mounted_crystal_tile_found(2, behind, right_tile, Contrast::Dark, 3, scale),
        mounted_crystal_tile_found(4, behind, slider_rect, Contrast::Clear, 3, scale),
        frosted_shell_frame_found(6, behind, card_rect, 3, scale),
    ];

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
        1,
        "behind_window frosted frame (bends=false) and foreground crystal tiles (bends=true) must share 1 blur pyramid"
    );
    assert_eq!(
        panes.slots.len(),
        4,
        "frame and all 3 tiles must emit live glass"
    );

    let left_tile_pos = elements
        .iter()
        .position(|el| el.id == left_tile_id)
        .expect("left tile marker");
    let card_pos = elements
        .iter()
        .position(|el| el.id == card_id)
        .expect("card marker");
    assert!(
        elements[left_tile_pos + 1].reach > 0,
        "foreground crystal tile must retain Snell bevel refraction reach"
    );
    assert_eq!(
        elements[card_pos + 1].reach,
        0,
        "frosted outer frame must keep zero bevel refraction reach"
    );
}

#[test]
fn behind_window_frosted_frame_with_mismatched_frost_stays_separate() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((1600, 900).into());
    let card_rect = Rectangle::new((900, 60).into(), (500, 600).into());
    let tile_rect = Rectangle::new((920, 100).into(), (220, 72).into());

    let mut elements = vec![
        glass_marker(tile_rect),
        OutputElement::new(Id::new(), card_rect, Draw::Solid([0.94, 0.95, 0.96, 0.77])),
        glass_marker(card_rect),
        OutputElement::new(
            Id::new(),
            Rectangle::new(card_rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(Id::new(), whole, Draw::Solid([0.2, 0.4, 0.8, 1.0])),
    ];
    let found = vec![
        mounted_crystal_tile_found(0, 4, tile_rect, Contrast::Light, 2, 1.0),
        frosted_shell_frame_found(2, 4, card_rect, 3, 1.0),
    ];

    let mut panes = Panes::default();
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        found,
        ([0.0; 4], GlassOptics::default()),
        (None, None),
        &mut panes,
        &mut elements,
    );
    assert_eq!(
        panes.surfaces.len(),
        2,
        "mismatched frost values must not share one blur pyramid"
    );
}

#[test]
fn overlapping_behind_window_frosted_frames_stay_separate() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((1600, 900).into());
    let upper_menu = Rectangle::new((960, 120).into(), (240, 260).into());
    let lower_card = Rectangle::new((900, 60).into(), (500, 600).into());

    let mut elements = vec![
        glass_marker(upper_menu),
        OutputElement::new(
            Id::new(),
            Rectangle::new(upper_menu.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(Id::new(), lower_card, Draw::Solid([0.94, 0.95, 0.96, 0.77])),
        glass_marker(lower_card),
        OutputElement::new(
            Id::new(),
            Rectangle::new(lower_card.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(Id::new(), whole, Draw::Solid([0.1, 0.5, 0.3, 1.0])),
    ];
    let found = vec![
        frosted_shell_frame_found(0, 2, upper_menu, 3, 1.0),
        frosted_shell_frame_found(3, 5, lower_card, 3, 1.0),
    ];

    let mut panes = Panes::default();
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, 1.0),
        found,
        ([0.0; 4], GlassOptics::default()),
        (None, None),
        &mut panes,
        &mut elements,
    );
    assert_eq!(
        panes.surfaces.len(),
        2,
        "overlapping frosted frames on separate surfaces must not coalesce"
    );
}

#[test]
fn disjoint_behind_window_shell_frames_and_tiles_stay_separate() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((2880, 1800).into());
    let scale = 1.75_f64;

    // Top-right notification banner with 1 crystal action button, plus centered
    // power menu with 4 crystal buttons (7 behind_window app=false panes total).
    let banner_rect = Rectangle::new((2100, 100).into(), (660, 180).into());
    let banner_btn = Rectangle::new((2540, 148).into(), (180, 64).into());
    let power_rect = Rectangle::new((960, 720).into(), (960, 320).into());
    let power_btns = [
        Rectangle::new((1000, 820).into(), (190, 160).into()),
        Rectangle::new((1220, 820).into(), (190, 160).into()),
        Rectangle::new((1440, 820).into(), (190, 160).into()),
        Rectangle::new((1660, 820).into(), (190, 160).into()),
    ];

    let mut elements = vec![
        glass_marker(banner_btn),
        OutputElement::new(
            Id::new(),
            banner_rect,
            Draw::Solid([0.16, 0.17, 0.19, 0.79]),
        ),
        glass_marker(banner_rect),
        OutputElement::new(
            Id::new(),
            Rectangle::new(banner_rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        glass_marker(power_btns[0]),
        glass_marker(power_btns[1]),
        glass_marker(power_btns[2]),
        glass_marker(power_btns[3]),
        OutputElement::new(Id::new(), power_rect, Draw::Solid([0.16, 0.17, 0.19, 0.79])),
        glass_marker(power_rect),
        OutputElement::new(
            Id::new(),
            Rectangle::new(power_rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        OutputElement::new(Id::new(), whole, Draw::Solid([0.18, 0.28, 0.45, 1.0])),
    ];
    let behind_all = 11;
    let found = vec![
        mounted_crystal_tile_found(0, behind_all, banner_btn, Contrast::Dark, 3, scale),
        frosted_shell_frame_found(2, behind_all, banner_rect, 3, scale),
        mounted_crystal_tile_found(4, behind_all, power_btns[0], Contrast::Dark, 3, scale),
        mounted_crystal_tile_found(5, behind_all, power_btns[1], Contrast::Dark, 3, scale),
        mounted_crystal_tile_found(6, behind_all, power_btns[2], Contrast::Dark, 3, scale),
        mounted_crystal_tile_found(7, behind_all, power_btns[3], Contrast::Dark, 3, scale),
        frosted_shell_frame_found(9, behind_all, power_rect, 3, scale),
    ];

    let mut panes = Panes::default();
    glaze_all(
        &mut renderer,
        (&Target::SDR, whole, scale),
        found,
        ([0.0; 4], GlassOptics::default()),
        (None, None),
        &mut panes,
        &mut elements,
    );
    assert_eq!(
        panes.surfaces.len(),
        2,
        "disjoint top-right banner and centered power menu must keep 2 compact backdrops while merging each frame's own crystal tiles"
    );
    assert_eq!(panes.slots.len(), 7, "all 7 shell panes must emit glass");
    for glazed in panes.surfaces.values() {
        assert!(
            glazed.backdrop.area.size.w < 1400 && glazed.backdrop.area.size.h < 700,
            "disjoint shell frames must not merge into an oversized bounding box: {:?}",
            glazed.backdrop.area
        );
    }
}

#[test]
fn animating_behind_window_frame_and_tiles_with_room_coalesce_and_skip_reblur() {
    let mut renderer = renderer::open_test_software();
    let whole = Rectangle::from_size((2880, 1800).into());
    let resting_card = Rectangle::new((1800, 100).into(), (760, 920).into());
    let (left_tile_id, right_tile_id, card_id, floor_id, wall_id) =
        (Id::new(), Id::new(), Id::new(), Id::new(), Id::new());
    let scale = 2.0_f64;
    let mut panes = Panes::default();

    let run_scale = |renderer: &mut Renderer, panes: &mut Panes, factor: f64| {
        let scaled_rect = |r: Rectangle<i32, Physical>| {
            let cx = f64::from(resting_card.loc.x) + f64::from(resting_card.size.w) * 0.5;
            let cy = f64::from(resting_card.loc.y) + f64::from(resting_card.size.h) * 0.5;
            let x = cx + (f64::from(r.loc.x) - cx) * factor;
            let y = cy + (f64::from(r.loc.y) - cy) * factor;
            Rectangle::new(
                (x.round() as i32, y.round() as i32).into(),
                (
                    (f64::from(r.size.w) * factor).round() as i32,
                    (f64::from(r.size.h) * factor).round() as i32,
                )
                    .into(),
            )
        };
        let card = scaled_rect(resting_card);
        let left_tile = scaled_rect(Rectangle::new((1832, 160).into(), (340, 104).into()));
        let right_tile = scaled_rect(Rectangle::new((2188, 160).into(), (340, 104).into()));
        let mut elements = vec![
            OutputElement::new(
                left_tile_id,
                Rectangle::new(left_tile.loc, (0, 0).into()),
                Draw::Solid([0.0; 4]),
            ),
            OutputElement::new(
                right_tile_id,
                Rectangle::new(right_tile.loc, (0, 0).into()),
                Draw::Solid([0.0; 4]),
            ),
            OutputElement::new(
                card_id,
                Rectangle::new(card.loc, (0, 0).into()),
                Draw::Solid([0.0; 4]),
            ),
            OutputElement::new(
                floor_id,
                Rectangle::new(card.loc, (0, 0).into()),
                Draw::Solid([0.0; 4]),
            ),
            OutputElement::new(wall_id, whole, Draw::Solid([0.14, 0.22, 0.36, 1.0])),
        ];
        let room = (factor < 0.999).then_some(resting_card);
        let mut left_found = mounted_crystal_tile_found(0, 4, left_tile, Contrast::Dark, 3, scale);
        let mut right_found =
            mounted_crystal_tile_found(1, 4, right_tile, Contrast::Dark, 3, scale);
        let mut card_found = frosted_shell_frame_found(2, 4, card, 3, scale);
        left_found.room = room;
        right_found.room = room;
        card_found.room = room;
        glaze_all(
            renderer,
            (&Target::SDR, whole, scale),
            vec![left_found, right_found, card_found],
            ([0.0; 4], GlassOptics::default()),
            (None, None),
            panes,
            &mut elements,
        );
    };

    run_scale(&mut renderer, &mut panes, 0.92);
    assert_eq!(
        panes.surfaces.len(),
        1,
        "animating behind_window frame + crystal tiles with room must coalesce into 1 backdrop"
    );
    let anchor = *panes.surfaces.keys().next().expect("anchor");
    let rev0 = panes.surfaces[&anchor].backdrop.history.count();

    for factor in [0.95, 0.98, 1.0] {
        run_scale(&mut renderer, &mut panes, factor);
        assert_eq!(panes.surfaces.len(), 1);
        assert_eq!(
            panes.surfaces[&anchor].backdrop.history.count(),
            rev0,
            "scaling animating card to {factor} inside resting room must not re-blur static wallpaper"
        );
    }
}
