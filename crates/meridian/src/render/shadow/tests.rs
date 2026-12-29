use super::*;
use crate::{backend::gpu::Gpu, renderer::programs::MAX_REACH};

const FOCUSED: Cast = Cast::Window {
    active: true,
    radius: CORNER_RADIUS,
};
const UNFOCUSED: Cast = Cast::Window {
    active: false,
    radius: CORNER_RADIUS,
};
const CARD: Cast = Cast::Card { radius: 28 };

fn baked(cast: Cast, scale: i32) -> (Baked, i32, Vec<u8>) {
    let mut gpu = Gpu::any().expect("a GPU");
    let texture = Shadows::default()
        .texture(&mut gpu.renderer, cast, scale)
        .expect("the shadow bakes");
    let baked = Baked::measure(&cast.look());
    let side = baked.size * scale;
    let image = renderer::read(
        &mut gpu.renderer,
        &texture,
        Rectangle::from_size((side, side).into()),
    )
    .expect("the shadow reads back");
    let alpha = image
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .map(|pixel| pixel[3])
        .collect();
    (baked, side, alpha)
}

fn at((_, side, alpha): &(Baked, i32, Vec<u8>), x: i32, y: i32) -> u8 {
    alpha[(y * side + x) as usize]
}

#[test]
fn the_shadow_is_clear_under_the_frame_and_fades_outwards() {
    for scale in 1..=MAX_BAKED_SCALE {
        let shadow = baked(FOCUSED, scale);
        let (side, margin) = (shadow.1, shadow.0.margin * scale);
        let middle = side / 2;
        assert_eq!(at(&shadow, middle, middle), 0);
        let below = side - margin;
        let darkness: Vec<u8> = (0..margin)
            .map(|down| at(&shadow, middle, below + down))
            .collect();
        assert!(darkness[0] > 0, "{darkness:?}");
        assert!(
            darkness.windows(2).all(|pair| pair[0] >= pair[1]),
            "at {scale}: {darkness:?}"
        );
        assert!(*darkness.last().unwrap() <= 1, "at {scale}: {darkness:?}");
    }
}

#[test]
fn a_focused_window_casts_the_deeper_shadow() {
    let just_below =
        |shadow: &(Baked, i32, Vec<u8>)| at(shadow, shadow.1 / 2, shadow.1 - shadow.0.margin + 2);
    assert!(just_below(&baked(FOCUSED, 1)) > just_below(&baked(UNFOCUSED, 1)));
}

#[test]
fn narrow_frame_keeps_edge_slice_ids_stable() {
    let mut gpu = Gpu::any().expect("a GPU");
    let shadows = Shadows::default();
    let ids: SliceIds = std::array::from_fn(|_| Id::new());
    let wide = shadows.elements(
        &mut gpu.renderer,
        &ids,
        FOCUSED,
        Rectangle::new((40.0, 40.0).into(), (300.0, 220.0).into()),
        1.0,
        (Point::default(), Scale::from(1.0)),
        1.0,
    );
    let narrow = shadows.elements(
        &mut gpu.renderer,
        &ids,
        FOCUSED,
        Rectangle::new((40.0, 40.0).into(), (20.0, 220.0).into()),
        1.0,
        (Point::default(), Scale::from(1.0)),
        1.0,
    );
    assert_eq!(wide.len(), 8);
    assert_eq!(narrow.len(), 6);
    assert!(!narrow.iter().any(|el| el.id == ids[4] || el.id == ids[5]));
    assert!(narrow.iter().any(|el| el.id == ids[6]));
    assert!(narrow.iter().any(|el| el.id == ids[7]));
}

#[test]
fn window_shadow_edge_slices_meet_rounded_frame_edges_flush() {
    let mut gpu = Gpu::any().expect("a GPU");
    let shadows = Shadows::default();
    let ids: SliceIds = std::array::from_fn(|_| Id::new());
    for (scale, frame) in [
        (
            1.0,
            Rectangle::new((100.2, 100.2).into(), (300.0, 220.0).into()),
        ),
        (
            1.0,
            Rectangle::new((100.6, 100.6).into(), (300.0, 220.0).into()),
        ),
        (
            1.25,
            Rectangle::new((101.0, 101.0).into(), (301.0, 221.0).into()),
        ),
        (
            1.5,
            Rectangle::new((101.0, 101.0).into(), (801.0, 501.0).into()),
        ),
    ] {
        let output_scale = Scale::from(scale);
        let snapped = super::super::edges(frame.to_physical(output_scale));
        let elements = shadows.elements(
            &mut gpu.renderer,
            &ids,
            FOCUSED,
            frame,
            1.0,
            (Point::default(), output_scale),
            1.0,
        );
        let by_id = |id: Id| {
            elements
                .iter()
                .find(|el| el.id == id)
                .expect("edge slice present")
                .geometry
        };
        // Top, bottom, left, right straight-edge slices meet snapped frame edges
        // flush without stretching into the frame.
        assert_eq!(by_id(ids[4]).loc.y + by_id(ids[4]).size.h, snapped.loc.y);
        assert_eq!(by_id(ids[5]).loc.y, snapped.loc.y + snapped.size.h);
        assert_eq!(by_id(ids[6]).loc.x + by_id(ids[6]).size.w, snapped.loc.x);
        assert_eq!(by_id(ids[7]).loc.x, snapped.loc.x + snapped.size.w);
    }
}

#[test]
fn a_card_casts_its_shadow_down_and_none_on_itself() {
    let shadow = baked(CARD, 1);
    let (side, margin) = (shadow.1, shadow.0.margin);
    let middle = side / 2;
    assert_eq!(at(&shadow, middle, middle), 0);
    // Just inside its edges, where a window's reaches in under them.
    assert_eq!(at(&shadow, middle, margin + 1), 0);
    assert_eq!(at(&shadow, margin + 1, middle), 0);
    let above = at(&shadow, middle, margin - 6);
    let below = at(&shadow, middle, side - margin + 5);
    assert!(below > above + 10, "below {below}, above {above}");
}

#[test]
fn a_cards_shadow_below_it_is_its_shape_blurred_by_a_gaussian() {
    for scale in 1..=MAX_BAKED_SCALE {
        let shadow = baked(CARD, scale);
        let (side, margin) = (shadow.1, shadow.0.margin * scale);
        let look = CARD.look();
        let layer = &look.layers[0];
        let deviation = layer.deviation * f64::from(scale);
        let reach = (3.0 * deviation).ceil() + 0.5;
        let below = |z: f64| 0.5 * erfc(-z / (deviation * std::f64::consts::SQRT_2));
        // Its middle column is farther in from the sides than the blur
        // reaches, and so is its top from the rows under it.
        let across = below(reach) - below(-reach);
        let bottom = f64::from(side - margin) + look.drop * f64::from(scale);
        for y in side - margin..side {
            let centre = f64::from(y) + 0.5;
            let down = below((bottom - centre).max(-reach)) - below(-reach);
            let expected = (255.0 * layer.alpha * across * down).round() as i32;
            let seen = i32::from(at(&shadow, side / 2, y));
            assert!(
                (seen - expected).abs() <= 1,
                "at {scale}, row {y}: {seen}, expected {expected}"
            );
        }
    }
}

#[test]
fn the_blur_reaches_as_far_as_the_widest_look_at_the_largest_scale_needs() {
    for cast in [FOCUSED, UNFOCUSED, CARD] {
        for layer in &cast.look().layers {
            let most = (3.0 * layer.deviation * f64::from(MAX_BAKED_SCALE)).ceil() as i32;
            assert!(most <= MAX_REACH, "{most}");
        }
    }
}

#[test]
fn a_shadow_is_baked_at_the_next_whole_scale_up() {
    assert_eq!(baked_scale(1.0), 1);
    assert_eq!(baked_scale(1.25), 2);
    assert_eq!(baked_scale(2.0), 2);
    assert_eq!(baked_scale(5.0), MAX_BAKED_SCALE);
}

#[test]
fn slices_cover_everything_around_the_frame_once() {
    let baked = Baked::measure(&ACTIVE);
    let (width, height) = (300, 200);
    let slices: Vec<Slice> = baked.slices(width, height).into_iter().flatten().collect();
    assert_eq!(slices.len(), 8);
    let margin = baked.margin;
    for y in -margin..height + margin {
        for x in -margin..width + margin {
            let inside = (0..width).contains(&x) && (0..height).contains(&y);
            let covering = slices
                .iter()
                .filter(|slice| slice.dest.contains((x, y)))
                .count();
            assert!(covering <= 1, "({x}, {y}) is covered {covering} times");
            assert!(inside || covering == 1, "({x}, {y}) is not covered");
        }
    }
    for slice in &slices {
        assert!(slice.source.loc.x >= 0 && slice.source.loc.y >= 0);
        assert!(slice.source.loc.x + slice.source.size.w <= baked.size);
        assert!(slice.source.loc.y + slice.source.size.h <= baked.size);
    }
}

#[test]
fn a_frame_narrower_than_two_corners_has_no_edges_across() {
    let baked = Baked::measure(&ACTIVE);
    let slices: Vec<Slice> = baked.slices(20, 200).into_iter().flatten().collect();
    assert_eq!(slices.len(), 6);
}

#[test]
fn a_wide_continuous_corner_is_not_shrunk_by_the_baked_frame() {
    let mut gpu = Gpu::any().expect("a GPU");
    let look = Look {
        layers: [
            Layer {
                spread: 0.0,
                deviation: 1.0,
                alpha: 1.0,
            },
            Layer {
                spread: 0.0,
                deviation: 1.0,
                alpha: 0.0,
            },
        ],
        radius: 40,
        drop: 0.0,
        tucked: 0.0,
    };
    let baked = Baked::measure(&look);
    let texture = baked.bake(&mut gpu.renderer, &look, 1).expect("baked");
    let image = renderer::read(
        &mut gpu.renderer,
        &texture,
        Rectangle::from_size((baked.size, baked.size).into()),
    )
    .expect("read back");
    let alpha = |x: i32, y: i32| image.pixels[((y * baked.size + x) * 4 + 3) as usize];
    // Twenty pixels in from the left, a continuous corner of 40 (span 56)
    // is still more than five pixels below the top edge: a pixel two rows
    // down from the top is well outside its three-sigma blur.
    assert!(
        alpha(baked.margin + 20, baked.margin + 2) <= 4,
        "at (margin + 20, margin + 2): {}",
        alpha(baked.margin + 20, baked.margin + 2)
    );
}

#[test]
fn card_shadow_edge_slices_never_overlap_fractional_card_rim() {
    let mut gpu = Gpu::any().expect("a GPU");
    let shadows = Shadows::default();
    let ids: SliceIds = std::array::from_fn(|_| Id::new());
    let frame = Rectangle::new((123.7, 456.6).into(), (180.0, 34.0).into());
    let cast = Cast::Card { radius: 17 };
    for scale in [1.0, 1.75, 2.0] {
        let output_scale = Scale::from(scale);
        let card_dst = frame.to_physical_precise_round(output_scale);
        let elements = shadows.elements(
            &mut gpu.renderer,
            &ids,
            cast,
            frame,
            1.0,
            (Point::default(), output_scale),
            1.0,
        );
        // Edge slices (slices 4..8 when present, specifically the top/bottom straight strips)
        // must sit flush outside the card without overlapping any pixel of card_dst.
        let middle_x = card_dst.loc.x + card_dst.size.w / 2;
        let middle_y = card_dst.loc.y + card_dst.size.h / 2;
        for element in &elements {
            let g = element.geometry;
            let spans_center_x = g.loc.x <= middle_x && g.loc.x + g.size.w > middle_x;
            let spans_center_y = g.loc.y <= middle_y && g.loc.y + g.size.h > middle_y;
            if spans_center_x && !spans_center_y {
                assert!(
                    g.intersection(card_dst).is_none(),
                    "scale={scale}: horizontal shadow strip {g:?} overlaps card {card_dst:?}"
                );
            }
        }
        // Render the shadow in front of a white card at the exact physical coords
        // and verify the middle bottom rim row of the card stays pure white.
        let target_size =
            crate::geometry::Size::from((card_dst.size.w + 160, card_dst.size.h + 160));
        let offset = Point::from((80 - card_dst.loc.x, 80 - card_dst.loc.y));
        let mut scene_els: Vec<OutputElement> =
            elements.into_iter().map(|el| el.moved(offset)).collect();
        let card_local = Rectangle::new(card_dst.loc + offset, card_dst.size);
        scene_els.push(Element::new(
            Id::new(),
            card_local,
            Draw::Solid([1.0, 1.0, 1.0, 1.0]),
        ));
        let tex = renderer::texture(
            &mut gpu.renderer,
            "card shadow test",
            (target_size.w, target_size.h),
        )
        .expect("target");
        scene::draw_into(
            &mut gpu.renderer,
            &tex,
            scene_els,
            target_size,
            Transform::Normal,
            [1.0, 1.0, 1.0, 1.0],
        )
        .expect("draw");
        let bottom_rim = gpu
            .renderer
            .read(
                &tex,
                meridian_vulkan::Region {
                    x: (card_local.loc.x + card_local.size.w / 2).cast_unsigned(),
                    y: (card_local.loc.y + card_local.size.h - 1).cast_unsigned(),
                    width: 1,
                    height: 1,
                },
            )
            .and_then(|rb| rb.rgba())
            .expect("read bottom rim");
        assert_eq!(
            bottom_rim,
            [255, 255, 255, 255],
            "scale={scale}: card shadow darkened bottom rim row of card: {bottom_rim:?}"
        );
    }
}

#[test]
fn shadow_cache_evicts_least_recently_used_entry_at_cap() {
    let mut gpu = crate::backend::gpu::Gpu::vulkan(None).expect("software Vulkan GPU");
    let shadows = Shadows::default();
    for radius in 0..i32::try_from(MAX_SHADOW_TEXTURES).expect("cap fits i32") {
        assert!(
            shadows
                .texture(&mut gpu.renderer, Cast::Card { radius }, 1)
                .is_some()
        );
    }
    assert_eq!(shadows.textures.borrow().entries.len(), MAX_SHADOW_TEXTURES);

    // Touch radius 0 so radius 1 becomes the least recently used entry.
    assert!(
        shadows
            .texture(&mut gpu.renderer, Cast::Card { radius: 0 }, 1)
            .is_some()
    );
    let overflow = i32::try_from(MAX_SHADOW_TEXTURES).expect("cap fits i32");
    assert!(
        shadows
            .texture(&mut gpu.renderer, Cast::Card { radius: overflow }, 1)
            .is_some()
    );
    {
        let cache = shadows.textures.borrow();
        assert_eq!(cache.entries.len(), MAX_SHADOW_TEXTURES);
        assert!(
            cache
                .entries
                .contains_key(&(Cast::Card { radius: 0 }, 1, false))
        );
        assert!(
            !cache
                .entries
                .contains_key(&(Cast::Card { radius: 1 }, 1, false)),
            "least recently used shadow entry must be evicted"
        );
        assert!(
            cache
                .entries
                .contains_key(&(Cast::Card { radius: overflow }, 1, false))
        );
    }
    for radius in (overflow + 1)..(overflow + 20) {
        assert!(
            shadows
                .texture(&mut gpu.renderer, Cast::Card { radius }, 1)
                .is_some()
        );
        assert!(shadows.textures.borrow().entries.len() <= MAX_SHADOW_TEXTURES);
    }
}
