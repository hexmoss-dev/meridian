use std::{fs::File, rc::Rc, sync::Arc};

use super::*;
use crate::{
    gpu::programs::rounded_rect,
    scene::{Id, Tracker, tests::rect},
};
use meridian_vulkan::{Device, Priority, Region, Renderer};

#[test]
fn the_projection_undoes_the_output_transform_as_geometry_does() {
    let shown = Size::<i32, Physical>::new(4, 3);
    for transform in Transform::ALL {
        let buffer = transform.transform_size(shown);
        let projection = projection(shown, transform);
        for (x, y) in [(0, 0), (4, 0), (0, 3), (4, 3), (1, 2)] {
            let clip = projection * glam::Vec3::new(x as f32, y as f32, 1.0);
            let there = transform
                .invert()
                .transform_point_in(Point::new(x, y), &shown);
            let expected = glam::Vec2::new(
                2.0 * there.x as f32 / buffer.w as f32 - 1.0,
                2.0 * there.y as f32 / buffer.h as f32 - 1.0,
            );
            assert!(
                clip.truncate().abs_diff_eq(expected, 1e-6),
                "{transform:?} at {x}, {y}: {clip} for {expected}"
            );
        }
    }
}

const ABGR: u32 = u32::from_le_bytes(*b"AB24");
const SIZE: (i32, i32) = (64, 48);
const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

struct Gpu {
    device: Arc<Device>,
    renderer: Renderer,
    target: Texture,
    _lock: std::sync::MutexGuard<'static, ()>,
}

impl Drop for Gpu {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            assert_eq!(self.device.validation_errors(), 0, "Vulkan was used right");
        }
    }
}

fn gpu() -> Gpu {
    let lock = crate::gpu::testing::lock();
    let node = crate::gpu::testing::test_node().map(|path| {
        let file = File::open(path).expect("the node opens");
        rustix::fs::fstat(&file).expect("the node stats").st_rdev
    });
    let device = Device::open(node, Priority::Normal, true).expect("Vulkan opens the render node");
    let mut renderer = Renderer::new(&device).expect("a renderer");
    renderer
        .register(&rounded_rect::SHADER)
        .expect("the shader is taken");
    let target = renderer
        .create_texture(ABGR, (SIZE.0 as u32, SIZE.1 as u32), "test")
        .expect("a target");
    Gpu {
        device,
        renderer,
        target,
        _lock: lock,
    }
}

impl Gpu {
    fn frame(&mut self, tracker: &mut Tracker<Texture>, elements: &[Element<Texture>], age: usize) {
        let size = Size::from(SIZE);
        let drawn = tracker.frame(elements.to_vec(), size, age, BLACK);
        let mut frame = self
            .renderer
            .frame(&self.target, (SIZE.0 as u32, SIZE.1 as u32))
            .expect("a frame");
        draw(&mut frame, &drawn, size, Transform::Normal, BLACK).expect("drawn");
        frame.finish().expect("finished");
    }

    fn pixels(&mut self) -> Vec<u8> {
        self.renderer
            .read(
                &self.target,
                Region {
                    x: 0,
                    y: 0,
                    width: SIZE.0 as u32,
                    height: SIZE.1 as u32,
                },
            )
            .expect("read back")
            .rgba()
            .expect("the copy ends")
    }
}

fn at(pixels: &[u8], x: i32, y: i32) -> [u8; 4] {
    let at = ((y * SIZE.0 + x) * 4) as usize;
    pixels[at..at + 4].try_into().expect("four bytes")
}

fn solid(id: Id, geometry: Rectangle<i32, Physical>, color: [f32; 4]) -> Element<Texture> {
    Element::new(id, geometry, Draw::Solid(color))
}

#[test]
fn solids_blend_premultiplied_over_an_opaque_one() {
    let mut gpu = gpu();
    let mut tracker = Tracker::default();
    let mut under = solid(Id::new(), rect(0, 0, 64, 48), [0.0, 0.0, 1.0, 1.0]);
    under.opaque = vec![under.geometry];
    let mut over = solid(Id::new(), rect(0, 0, 32, 48), [1.0, 0.0, 0.0, 1.0]);
    over.alpha = 0.5;
    gpu.frame(&mut tracker, &[over, under], 0);
    let pixels = gpu.pixels();
    let [r, g, b, _] = at(&pixels, 10, 10);
    assert!(
        r.abs_diff(128) <= 1 && g == 0 && b.abs_diff(128) <= 1,
        "{r} {g} {b}"
    );
    assert_eq!(at(&pixels, 50, 10), [0, 0, 255, 255]);
}

#[test]
fn a_texture_lands_where_its_geometry_says_scaled_to_it() {
    let mut gpu = gpu();
    let mut tracker = Tracker::default();
    // Two by two pixels: red, green / blue, white.
    let data = [
        255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
    ];
    let image = gpu
        .renderer
        .import_memory(&data, ABGR, (2, 2), 8, false)
        .expect("the texture is taken");
    let element = Element::new(
        Id::new(),
        rect(16, 8, 32, 32),
        Draw::Texture(Sampled {
            image,
            src: Rectangle::from_size(Size::from((2.0, 2.0))),
            transform: Transform::Normal,
            content: None,
        }),
    );
    gpu.renderer.upscale = meridian_vulkan::Filter::Nearest;
    gpu.frame(&mut tracker, &[element], 0);
    let pixels = gpu.pixels();
    assert_eq!(at(&pixels, 20, 12), [255, 0, 0, 255]);
    assert_eq!(at(&pixels, 44, 12), [0, 255, 0, 255]);
    assert_eq!(at(&pixels, 20, 36), [0, 0, 255, 255]);
    assert_eq!(at(&pixels, 44, 36), [255, 255, 255, 255]);
    assert_eq!(at(&pixels, 2, 2), [0, 0, 0, 255], "cleared around it");
}

#[test]
fn a_later_frame_draws_only_what_changed_and_keeps_the_rest() {
    let mut gpu = gpu();
    let mut tracker = Tracker::default();
    let (still, moving) = (Id::new(), Id::new());
    let left = solid(still, rect(0, 0, 16, 16), [0.0, 1.0, 0.0, 1.0]);
    gpu.frame(
        &mut tracker,
        &[
            left.clone(),
            solid(moving, rect(32, 0, 8, 8), [1.0, 1.0, 1.0, 1.0]),
        ],
        0,
    );
    // Painted behind the tracker's back: kept unless damage reaches it.
    let mut frame = gpu
        .renderer
        .frame(&gpu.target, (SIZE.0 as u32, SIZE.1 as u32))
        .expect("a frame");
    frame.solid(
        affine(projection(Size::from(SIZE), Transform::Normal)),
        &[[0.0, 40.0, 4.0, 4.0]],
        [1.0, 0.0, 1.0, 1.0],
        false,
    );
    frame.finish().expect("finished");
    gpu.frame(
        &mut tracker,
        &[left, solid(moving, rect(40, 0, 8, 8), [1.0, 1.0, 1.0, 1.0])],
        1,
    );
    let pixels = gpu.pixels();
    assert_eq!(at(&pixels, 1, 41), [255, 0, 255, 255], "outside the damage");
    assert_eq!(at(&pixels, 33, 1), [0, 0, 0, 255], "where it was, cleared");
    assert_eq!(at(&pixels, 41, 1), [255, 255, 255, 255], "where it is");
    assert_eq!(at(&pixels, 1, 1), [0, 255, 0, 255]);
}

#[test]
fn a_changed_texel_damages_exactly_where_it_is_drawn_in_every_transform() {
    let mut gpu = gpu();
    // Four by two, black but for the texel at (3, 0).
    let mut data = vec![0u8; 4 * 2 * 4];
    for pixel in data.as_chunks_mut::<4>().0 {
        pixel[3] = 255;
    }
    data[12..16].copy_from_slice(&[255, 255, 255, 255]);
    let image = gpu
        .renderer
        .import_memory(&data, ABGR, (4, 2), 16, false)
        .expect("the texture is taken");
    let changed = Rectangle::<i32, Buffer>::new((3, 0).into(), (1, 1).into());
    for transform in [
        Transform::Normal,
        Transform::_90,
        Transform::_180,
        Transform::_270,
        Transform::Flipped,
        Transform::Flipped90,
        Transform::Flipped180,
        Transform::Flipped270,
    ] {
        let sampled = Sampled {
            image: image.clone(),
            src: Rectangle::from_size(Size::from((4.0, 2.0))),
            transform,
            content: None,
        };
        let turned = transform.transform_size(Size::<i32, Physical>::from((4, 2)));
        let geometry = Rectangle::new((10, 10).into(), turned);
        let damage = crate::scene::buffer_to_output(&sampled, geometry, changed, 0)
            .expect("the texel lands on the geometry");
        let element = Element::new(Id::new(), geometry, Draw::Texture(sampled));
        let mut tracker = Tracker::default();
        gpu.frame(&mut tracker, &[element], 0);
        let pixels = gpu.pixels();
        let white: Vec<(i32, i32)> = (0..SIZE.1)
            .flat_map(|y| (0..SIZE.0).map(move |x| (x, y)))
            .filter(|&(x, y)| at(&pixels, x, y) == [255, 255, 255, 255])
            .collect();
        assert_eq!(white.len(), 1, "{transform:?}: {white:?}");
        let (x, y) = white[0];
        assert_eq!(damage, rect(x, y, 1, 1), "{transform:?}");
    }
}

#[test]
fn an_effect_draws_its_shape_across_its_space() {
    let mut gpu = gpu();
    let mut tracker = Tracker::default();
    let params = rounded_rect::Params {
        color: [1.0, 1.0, 1.0, 1.0],
        bottom: [1.0, 1.0, 1.0, 1.0],
        shape_size: [32.0, 32.0],
        radii: [16.0; 4],
        ..rounded_rect::Params::default()
    };
    let mut block = vec![0; <rounded_rect::Params as meridian_vulkan::Params>::SIZE];
    params.write(&mut block);
    let element = Element::new(
        Id::new(),
        rect(16, 8, 32, 32),
        Draw::Effect {
            shader: &rounded_rect::SHADER,
            params: Rc::from(block),
            input: Input::Space {
                src: Rectangle::from_size(Size::from((32.0, 32.0))),
                size: Size::from((32, 32)),
            },
        },
    );
    gpu.frame(&mut tracker, &[element], 0);
    let pixels = gpu.pixels();
    assert_eq!(at(&pixels, 32, 24), [255, 255, 255, 255], "the middle");
    assert_eq!(at(&pixels, 17, 9), [0, 0, 0, 255], "a rounded corner");
}

#[test]
fn opaque_rounded_rect_fast_path_matches_shader() {
    let rect_params = |bottom, hollow| {
        let params = rounded_rect::Params {
            color: [0.2, 0.4, 0.6, 1.0],
            bottom,
            hollow,
            ..rounded_rect::Params::default()
        };
        let mut block = vec![0; <rounded_rect::Params as meridian_vulkan::Params>::SIZE];
        params.write(&mut block);
        block
    };
    assert_eq!(
        solid_rounded_rect(
            &rounded_rect::SHADER,
            &rect_params([0.2, 0.4, 0.6, 1.0], 0.0),
        ),
        Some([0.2, 0.4, 0.6, 1.0])
    );
    assert_eq!(
        solid_rounded_rect(
            &rounded_rect::SHADER,
            &rect_params([0.8, 0.4, 0.6, 1.0], 0.0),
        ),
        None
    );
    assert_eq!(
        solid_rounded_rect(
            &rounded_rect::SHADER,
            &rect_params([0.2, 0.4, 0.6, 1.0], 1.0),
        ),
        None
    );

    let mut gpu = gpu();
    let mut tracker = Tracker::default();
    let shape = Rectangle::new((4.0, 4.0).into(), (40.0, 32.0).into());
    let with_opaque = crate::rounded::RoundedRect::new(
        Id::new(),
        shape,
        [0.25, 0.5, 0.75, 1.0],
        crate::rounded::Radii::all(8.0),
        1.0,
    )
    .element(crate::geometry::Scale::from(1.0));
    assert_ne!(with_opaque.opaque, []);
    let mut without_opaque = with_opaque.clone();
    without_opaque.opaque.clear();

    gpu.frame(&mut tracker, &[with_opaque], 0);
    let fast = gpu.pixels();
    let mut tracker_ref = Tracker::default();
    gpu.frame(&mut tracker_ref, &[without_opaque], 0);
    let full = gpu.pixels();
    assert_eq!(fast.len(), full.len());
    let width = SIZE.0.cast_unsigned() as usize;
    for (index, (&a, &b)) in fast.iter().zip(&full).enumerate() {
        let x = (index / 4) % width;
        let y = (index / 4) / width;
        // Straight boundary pixels sit at edge_distance = -0.5 where pow(x^3, 1/3)
        // in coverage.glsl can lose 1 ULP on half-integer colors (127 vs 128).
        assert!(
            a.abs_diff(b) <= 1,
            "pixel ({x}, {y}) channel {}: fast={a} full={b}",
            index % 4
        );
        if (5..43).contains(&x) && (5..35).contains(&y) {
            assert_eq!(a, b, "interior pixel ({x}, {y}) channel {}", index % 4);
        }
    }
}

#[test]
fn opaque_rounded_texture_fast_path_matches_shader() {
    let rounded_params = |fade| {
        let params = rounded_texture::Params {
            fade,
            ..rounded_texture::Params::default()
        };
        let mut block = vec![0; <rounded_texture::Params as meridian_vulkan::Params>::SIZE];
        params.write(&mut block);
        block
    };
    assert!(plain_rounded_texture(
        &rounded_texture::SHADER,
        &rounded_params([0.0; 4]),
    ));
    assert!(!plain_rounded_texture(
        &rounded_texture::SHADER,
        &rounded_params([4.0, 0.0, 0.0, 0.0]),
    ));
    assert!(!plain_rounded_texture(
        &crate::gpu::programs::rounded_texture_converted::SHADER,
        &rounded_params([0.0; 4]),
    ));

    let mut gpu = gpu();
    gpu.renderer
        .register(&rounded_texture::SHADER)
        .expect("rounded_texture registered");
    let mut tex_data = vec![0u8; 40 * 32 * 4];
    for (i, px) in tex_data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        px.copy_from_slice(&[(i % 251) as u8, ((i * 7) % 251) as u8, 200, 255]);
    }
    let image = gpu
        .renderer
        .import_memory(&tex_data, ABGR, (40, 32), 40 * 4, false)
        .expect("texture imported");
    let dst = rect(4, 4, 40, 32);
    let mut tex_fast = Element::new(
        Id::new(),
        dst,
        Draw::Texture(Sampled {
            image,
            src: Rectangle::from_size(Size::from((40.0, 32.0))),
            transform: Transform::Normal,
            content: None,
        }),
    );
    tex_fast.opaque = vec![dst];
    let tex_fast = crate::rounded::rounded_surface(
        tex_fast,
        dst.to_f64(),
        crate::rounded::Radii::all(8.0),
        true,
        false,
        None,
    );
    assert_ne!(tex_fast.opaque, []);
    let mut tex_full = tex_fast.clone();
    tex_full.opaque.clear();
    let mut t1 = Tracker::default();
    let mut t2 = Tracker::default();
    gpu.frame(&mut t1, &[tex_fast], 0);
    let fast_tex = gpu.pixels();
    gpu.frame(&mut t2, &[tex_full], 0);
    let full_tex = gpu.pixels();
    assert_eq!(fast_tex.len(), full_tex.len());
    for (index, (&a, &b)) in fast_tex.iter().zip(&full_tex).enumerate() {
        assert!(
            a.abs_diff(b) <= 1,
            "rounded_texture mismatch at byte {index}: fast={a} full={b}"
        );
    }
}

#[test]
fn translucent_rounded_texture_split_matches_shader() {
    let mut gpu = gpu();
    gpu.renderer
        .register(&rounded_texture::SHADER)
        .expect("rounded_texture registered");
    let mut tex_data = vec![0u8; 40 * 32 * 4];
    for (i, px) in tex_data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        px.copy_from_slice(&[((i * 3) % 128) as u8, ((i * 5) % 128) as u8, 100, 160]);
    }
    let image = gpu
        .renderer
        .import_memory(&tex_data, ABGR, (40, 32), 40 * 4, false)
        .expect("texture imported");
    let dst = rect(4, 4, 40, 32);
    let shape = Rectangle::new((4.25, 4.0).into(), (39.5, 32.0).into());
    let sampled = Sampled {
        image,
        src: Rectangle::from_size(Size::from((40.0, 32.0))),
        transform: Transform::Normal,
        content: None,
    };
    let draw = crate::rounded::faded(
        sampled.clone(),
        dst,
        Some((shape, Radii::all(6.0))),
        [0.0, 0.0, 4.0, 0.0],
        None,
    );
    let Draw::Effect {
        shader,
        params,
        input: Input::Texture(_),
    } = &draw
    else {
        panic!("expected rounded_texture effect for corner+fade element");
    };
    let uncut = rounded_texture_uncut(shader, params, &sampled, dst)
        .expect("translucent rounded_texture must expose an uncut interior");
    assert_ne!(uncut, []);

    let bg = Element::new(
        Id::new(),
        rect(0, 0, SIZE.0, SIZE.1),
        Draw::Solid([0.1, 0.2, 0.3, 1.0]),
    );
    let mut elem = Element::new(Id::new(), dst, draw.clone());
    elem.alpha = 0.85;
    let mut t1 = Tracker::default();
    gpu.frame(&mut t1, &[elem.clone(), bg], 0);
    let split_pixels = gpu.pixels();

    let mut frame = gpu
        .renderer
        .frame(
            &gpu.target,
            (SIZE.0.cast_unsigned(), SIZE.1.cast_unsigned()),
        )
        .expect("ref frame");
    let proj = projection(Size::from(SIZE), Transform::Normal);
    let bg_quad = instances(&[rect(0, 0, SIZE.0, SIZE.1)], Size::from(SIZE), (0, 0));
    frame.solid(affine(proj), &bg_quad, [0.1, 0.2, 0.3, 1.0], false);
    let matrix = proj * Mat3::from_translation(Vec2::new(dst.loc.x as f32, dst.loc.y as f32));
    let mut full_quad = Vec::new();
    fill_local_quads(&mut full_quad, &[dst], dst);
    let std_params = standard(matrix, sampling_matrix(&sampled, dst.size), elem.alpha);
    frame
        .effect_block(
            shader,
            params,
            Some(&sampled.image),
            std_params,
            &full_quad,
            true,
        )
        .expect("ref effect");
    frame.finish().expect("ref finish");
    let ref_pixels = gpu.pixels();
    assert_eq!(split_pixels.len(), ref_pixels.len());
    for (index, (&a, &b)) in split_pixels.iter().zip(&ref_pixels).enumerate() {
        assert!(
            a.abs_diff(b) <= 1,
            "translucent rounded_texture mismatch at byte {index}: split={a} ref={b}"
        );
    }
}

#[test]
fn translucent_rounded_rect_split_matches_shader() {
    let mut gpu = gpu();
    let bg = Element::new(
        Id::new(),
        rect(0, 0, SIZE.0, SIZE.1),
        Draw::Solid([0.1, 0.2, 0.3, 1.0]),
    );
    let rect_elem = crate::rounded::RoundedRect::new(
        Id::new(),
        Rectangle::new((6.0, 6.0).into(), (36.0, 28.0).into()),
        [0.2, 0.3, 0.4, 0.6],
        Radii::all(6.0),
        0.8,
    )
    .element(crate::geometry::Scale::from(1.0));
    assert_eq!(rect_elem.opaque, []);
    let mut t2 = Tracker::default();
    gpu.frame(&mut t2, &[rect_elem.clone(), bg], 0);
    let split_rect = gpu.pixels();
    let Draw::Effect {
        shader: rect_shader,
        params: rect_params,
        input: Input::Space { src, size: space },
    } = &rect_elem.draw
    else {
        panic!("expected rounded_rect effect");
    };
    let proj = projection(Size::from(SIZE), Transform::Normal);
    let bg_quad = instances(&[rect(0, 0, SIZE.0, SIZE.1)], Size::from(SIZE), (0, 0));
    let mut frame = gpu
        .renderer
        .frame(
            &gpu.target,
            (SIZE.0.cast_unsigned(), SIZE.1.cast_unsigned()),
        )
        .expect("rect ref frame");
    frame.solid(affine(proj), &bg_quad, [0.1, 0.2, 0.3, 1.0], false);
    let rdst = rect_elem.geometry;
    let rmat = proj * Mat3::from_translation(Vec2::new(rdst.loc.x as f32, rdst.loc.y as f32));
    let rstd = standard(
        rmat,
        texture_matrix(*src, rdst, *space, Transform::Normal),
        rect_elem.alpha,
    );
    let mut rquads = Vec::new();
    fill_local_quads(&mut rquads, &[rdst], rdst);
    frame
        .effect_block(rect_shader, rect_params, None, rstd, &rquads, true)
        .expect("rect ref effect");
    frame.finish().expect("rect ref finish");
    let ref_rect = gpu.pixels();
    assert_eq!(split_rect.len(), ref_rect.len());
    for (index, (&a, &b)) in split_rect.iter().zip(&ref_rect).enumerate() {
        assert!(
            a.abs_diff(b) <= 1,
            "translucent rounded_rect mismatch at byte {index}: split={a} ref={b}"
        );
    }
}

#[test]
fn integer_rounded_texture_uncut_keeps_straight_edges_and_rounded_rect_guards_space() {
    let mut gpu = gpu();
    let image = gpu
        .renderer
        .create_texture(ABGR, (40, 32), "tex")
        .expect("tex");
    let dst = rect(4, 4, 40, 32);
    let sampled = Sampled {
        image,
        src: Rectangle::from_size(Size::from((40.0, 32.0))),
        transform: Transform::Normal,
        content: None,
    };
    let draw = crate::rounded::faded(
        sampled.clone(),
        dst,
        Some((dst.to_f64(), Radii::all(6.0))),
        [0.0; 4],
        None,
    );
    let Draw::Effect { shader, params, .. } = &draw else {
        panic!("expected rounded_texture effect");
    };
    let uncut = rounded_texture_uncut(shader, params, &sampled, dst).expect("uncut");
    // Straight edges between corners reach the full integer dst boundaries (x=4..44, y=4..36).
    assert_eq!(uncut.iter().map(|r| r.loc.x).min(), Some(4));
    assert_eq!(uncut.iter().map(|r| r.loc.x + r.size.w).max(), Some(44));
    assert_eq!(uncut.iter().map(|r| r.loc.y).min(), Some(4));
    assert_eq!(uncut.iter().map(|r| r.loc.y + r.size.h).max(), Some(36));

    // Mismatched shape_size or sub-rect Input::Space must refuse the solid split.
    let params = rounded_rect::Params {
        color: [0.2, 0.3, 0.4, 0.6],
        bottom: [0.2, 0.3, 0.4, 0.6],
        shape_size: [20.0, 20.0],
        radii: [4.0; 4],
        ..rounded_rect::Params::default()
    };
    let mut block = vec![0; <rounded_rect::Params as meridian_vulkan::Params>::SIZE];
    params.write(&mut block);
    let unit = Size::from((1, 1));
    let whole = Rectangle::from_size(Size::from((1.0, 1.0)));
    assert!(rounded_rect_uncut(&rounded_rect::SHADER, &block, whole, unit, dst).is_none());
    let matching = rect(0, 0, 20, 20);
    let cropped = Rectangle::new((0.25, 0.0).into(), (0.75, 1.0).into());
    assert!(rounded_rect_uncut(&rounded_rect::SHADER, &block, cropped, unit, matching).is_none());
    assert!(rounded_rect_uncut(&rounded_rect::SHADER, &block, whole, unit, matching).is_some());
}

#[test]
fn record_into_matches_draw_into_when_flushed() {
    let mut gpu = gpu();
    let size = Size::from((32, 24));
    let drawn_target = gpu
        .renderer
        .create_texture(ABGR, (32, 24), "draw-into")
        .expect("target");
    let recorded_target = gpu
        .renderer
        .create_texture(ABGR, (32, 24), "record-into")
        .expect("target");
    let elements = vec![Element::new(
        Id::new(),
        rect(4, 4, 20, 12),
        Draw::Solid([0.8, 0.2, 0.4, 1.0]),
    )];
    let clear = [0.1, 0.2, 0.3, 1.0];
    draw_into(
        &mut gpu.renderer,
        &drawn_target,
        elements.clone(),
        size,
        Transform::Normal,
        clear,
    )
    .expect("draw_into");
    record_into(
        &mut gpu.renderer,
        &recorded_target,
        elements,
        size,
        Transform::Normal,
        clear,
    )
    .expect("record_into");
    gpu.renderer.flush().expect("flush");
    let region = Region {
        x: 0,
        y: 0,
        width: 32,
        height: 24,
    };
    let expected = gpu
        .renderer
        .read(&drawn_target, region)
        .expect("read drawn")
        .rgba()
        .expect("drawn copy ends");
    let actual = gpu
        .renderer
        .read(&recorded_target, region)
        .expect("read recorded")
        .rgba()
        .expect("recorded copy ends");
    assert_eq!(actual, expected);
}

#[test]
fn scale_rect_maps_coordinates_and_tracks_exact_boundaries() {
    let from = Size::from((2880, 1800));
    let to = Size::from((128, 80));

    assert_eq!(
        scale_rect(rect(0, 0, 2880, 1800), from, to),
        Some((rect(0, 0, 128, 80), true))
    );
    assert_eq!(
        scale_rect(rect(1440, 900, 1440, 900), from, to),
        Some((rect(64, 40, 64, 40), true))
    );
    assert_eq!(
        scale_rect(rect(100, 100, 1300, 850), from, to),
        Some((rect(4, 4, 59, 39), false))
    );
    assert_eq!(scale_rect(rect(2880, 0, 10, 10), from, to), None);
    assert_eq!(
        scale_rect(rect(10, 20, 30, 40), to, to),
        Some((rect(10, 20, 30, 40), true))
    );
}

#[test]
fn view_camera_maps_viewport_corners_for_every_transform() {
    let shown = Size::<i32, Physical>::new(200, 100);
    let view = View::normalized((50.0, 25.0).into(), 2.0, shown).expect("2x view");
    assert_eq!(View::normalized((0.0, 0.0).into(), 1.0, shown), None);

    for transform in Transform::ALL {
        let zoomed = projection(shown, transform) * view.camera_matrix();
        let plain = projection(shown, transform);
        // Viewport corners in source space map to full output corners in clip space.
        for ((src_x, src_y), (dst_x, dst_y)) in [
            ((50.0, 25.0), (0.0, 0.0)),
            ((150.0, 25.0), (200.0, 0.0)),
            ((50.0, 75.0), (0.0, 100.0)),
            ((150.0, 75.0), (200.0, 100.0)),
        ] {
            let got = zoomed * Vec3::new(src_x, src_y, 1.0);
            let expected = plain * Vec3::new(dst_x, dst_y, 1.0);
            assert!(
                (got - expected).length() < 1e-4,
                "transform {transform:?}: got {got:?} expected {expected:?}"
            );
        }
    }
}

#[test]
fn rotated_textured_quads_anti_alias_straight_edges() {
    let mut gpu = gpu();
    gpu.renderer
        .register(&rounded_texture::SHADER)
        .expect("rounded_texture registered");
    let tex_size = Size::from((24, 24));
    let white = gpu
        .renderer
        .create_texture(ABGR, (24, 24), "white-square")
        .expect("texture");
    draw_into(
        &mut gpu.renderer,
        &white,
        vec![solid(Id::new(), rect(0, 0, 24, 24), [1.0; 4])],
        tex_size,
        Transform::Normal,
        [1.0; 4],
    )
    .expect("fill white");

    let quad = rect(20, 12, 24, 24);
    let rot = Rotation::new(4.0_f32.to_radians(), Point::from((32.0, 24.0)));

    for rounded in [false, true] {
        let mut el = Element::new(
            Id::new(),
            quad,
            Draw::Texture(Sampled {
                image: white.clone(),
                src: Rectangle::from_size((24.0, 24.0).into()),
                transform: Transform::Normal,
                content: None,
            }),
        );
        if rounded {
            el = crate::rounded::rounded_surface(
                el,
                quad.to_f64(),
                crate::rounded::Radii::all(4.0),
                false,
                false,
                None,
            );
        }
        el.set_rotation(rot);
        let mut tracker = Tracker::default();
        gpu.frame(&mut tracker, &[el], 0);
        let pixels = gpu.pixels();
        let pixels = pixels.as_slice();
        // Along the straight middle band of the tilted left/right edges, AA
        // produces intermediate gray pixels between pure black (0) and white (255).
        let mid_y = 20..28;
        let aa_pixels = mid_y
            .flat_map(|y| (16..48).map(move |x| at(pixels, x, y)[0]))
            .filter(|&r| r > 8 && r < 247)
            .count();
        assert!(
            aa_pixels >= 6,
            "rotated texture (rounded={rounded}) straight edges must be anti-aliased, got only {aa_pixels} AA pixels"
        );
    }
}

#[test]
fn rotated_hollow_rounded_rect_skips_interior_hole_and_preserves_rim() {
    let mut gpu = gpu();
    gpu.renderer
        .register(&crate::gpu::programs::rounded_rect::SHADER)
        .expect("rounded_rect registered");

    let box_logical =
        Rectangle::<f64, crate::geometry::Logical>::new((8.0, 4.0).into(), (48.0, 40.0).into());
    let rot = Rotation::new(3.0_f32.to_radians(), Point::from((32.0, 24.0)));
    let mut rim = crate::rounded::RoundedRect::new(
        Id::new(),
        box_logical,
        [1.0, 0.0, 0.0, 1.0],
        crate::rounded::Radii::all(6.0),
        1.0,
    )
    .hollowed([3.0; 4])
    .element(crate::geometry::Scale::from(1.0));
    assert!(rim.hole.is_some(), "hollow rounded rect must carry a hole");
    rim.set_rotation(rot);
    assert!(
        rim.hole.is_some(),
        "rotated hollow rounded rect keeps pre-rotation hole"
    );

    let bg = solid(Id::new(), rect(0, 0, 64, 48), [0.0, 1.0, 0.0, 1.0]);
    let mut tracker = Tracker::default();
    gpu.frame(&mut tracker, &[rim, bg], 0);
    let pixels = gpu.pixels();
    let pixels = pixels.as_slice();

    // Center inside the hole must remain untouched green.
    for y in 16..32 {
        for x in 20..44 {
            let p = at(pixels, x, y);
            assert_eq!(p, [0, 255, 0, 255], "hole pixel ({x},{y}) touched: {p:?}");
        }
    }
    // All four rotated sides must contain red rim pixels.
    let has_red = |xs: std::ops::Range<i32>, ys: std::ops::Range<i32>| {
        ys.flat_map(|y| xs.clone().map(move |x| at(pixels, x, y)))
            .any(|p| p[0] > 180)
    };
    assert!(has_red(20..44, 2..10), "top rotated rim missing");
    assert!(has_red(20..44, 38..46), "bottom rotated rim missing");
    assert!(has_red(6..14, 16..32), "left rotated rim missing");
    assert!(has_red(50..58, 16..32), "right rotated rim missing");
}

#[test]
fn rotated_rounded_texture_and_solid_interior_fast_path_match_unsplit_with_zero_seams() {
    let mut gpu = gpu();
    gpu.renderer
        .register(&rounded_texture::SHADER)
        .expect("rounded_texture registered");
    gpu.renderer
        .register(&crate::gpu::programs::rounded_rect::SHADER)
        .expect("rounded_rect registered");

    let quad = rect(8, 6, 48, 36);
    let rot = Rotation::new(2.5_f32.to_radians(), Point::from((32.0, 24.0)));
    let bg = solid(Id::new(), rect(0, 0, 64, 48), [0.0, 0.0, 1.0, 1.0]);

    // 1) Translucent rounded_rect (50% red over blue -> [128, 0, 128, 255]) tests seam parity:
    // any overlap or gap at ROTATED_EDGE_INSET would double-blend or expose pure blue.
    let quad_logical =
        Rectangle::<f64, crate::geometry::Logical>::new((8.0, 6.0).into(), (48.0, 36.0).into());
    let mut rect_el = crate::rounded::RoundedRect::new(
        Id::new(),
        quad_logical,
        [0.5, 0.0, 0.0, 0.5],
        crate::rounded::Radii::all(6.0),
        1.0,
    )
    .element(crate::geometry::Scale::from(1.0));
    rect_el.set_rotation(rot);
    let mut tracker = Tracker::default();
    gpu.frame(&mut tracker, &[rect_el, bg.clone()], 0);
    let pixels = gpu.pixels();
    let pixels = pixels.as_slice();
    for y in 16..32 {
        for x in 18..46 {
            let p = at(pixels, x, y);
            assert!(
                p[0].abs_diff(128) <= 3 && p[1] == 0 && p[2].abs_diff(128) <= 3,
                "translucent rotated rounded_rect seam defect at ({x},{y}): {p:?}"
            );
        }
    }

    // 2) Opaque rounded_texture over blue: interior fast path blends clean with zero seam cracks.
    let tex = gpu
        .renderer
        .create_texture(ABGR, (48, 36), "red-box")
        .expect("texture");
    draw_into(
        &mut gpu.renderer,
        &tex,
        vec![solid(Id::new(), rect(0, 0, 48, 36), [1.0, 0.0, 0.0, 1.0])],
        Size::from((48, 36)),
        Transform::Normal,
        [1.0, 0.0, 0.0, 1.0],
    )
    .expect("fill red");
    let mut tex_el = crate::rounded::rounded_surface(
        Element::new(
            Id::new(),
            quad,
            Draw::Texture(Sampled {
                image: tex,
                src: Rectangle::from_size((48.0, 36.0).into()),
                transform: Transform::Normal,
                content: None,
            }),
        ),
        quad.to_f64(),
        crate::rounded::Radii::all(6.0),
        false,
        false,
        None,
    );
    tex_el.opaque = vec![rect(14, 12, 36, 24)];
    tex_el.set_rotation(rot);
    let mut tracker = Tracker::default();
    gpu.frame(&mut tracker, &[tex_el, bg], 0);
    let pixels = gpu.pixels();
    let pixels = pixels.as_slice();
    for y in 14..34 {
        for x in 16..48 {
            let p = at(pixels, x, y);
            assert_eq!(
                p,
                [255, 0, 0, 255],
                "rotated rounded_texture interior/strip seam defect at ({x},{y}): {p:?}"
            );
        }
    }
}

#[test]
fn rotated_interior_opaque_recognizes_inscribed_opaque_and_rejects_partial_coverage() {
    let quad = rect(100, 80, 400, 300);
    let interior = rect(102, 82, 396, 296);
    let rot = Rotation::new(2.5_f32.to_radians(), Point::from((300.0, 230.0)));
    let full_inscribed = rot.inscribe(quad).expect("full inscribed");
    assert!(
        super::rotated::rotated_interior_opaque(&[full_inscribed], interior, rot),
        "opaque quad covering interior before rotation must enable opaque interior draw"
    );

    let half = rect(100, 80, 200, 300);
    let half_inscribed = rot.inscribe(half).expect("half inscribed");
    assert!(
        !super::rotated::rotated_interior_opaque(&[half_inscribed], interior, rot),
        "partially opaque quad must keep blending enabled"
    );
    assert!(!super::rotated::rotated_interior_opaque(&[], interior, rot));
}

#[test]
fn rotated_split_matches_across_fragmented_occlusion_rects() {
    let mut gpu = gpu();
    gpu.renderer
        .register(&rounded_texture::SHADER)
        .expect("rounded_texture registered");
    let quad = rect(6, 4, 52, 40);
    let rot = Rotation::new(2.5_f32.to_radians(), Point::from((32.0, 24.0)));
    let bg = solid(Id::new(), rect(0, 0, 64, 48), [0.0, 0.0, 1.0, 1.0]);
    let tex = gpu
        .renderer
        .create_texture(ABGR, (52, 40), "red-split")
        .expect("texture");
    draw_into(
        &mut gpu.renderer,
        &tex,
        vec![solid(Id::new(), rect(0, 0, 52, 40), [1.0, 0.0, 0.0, 1.0])],
        Size::from((52, 40)),
        Transform::Normal,
        [1.0, 0.0, 0.0, 1.0],
    )
    .expect("fill red");
    let mut lower = crate::rounded::rounded_surface(
        Element::new(
            Id::new(),
            quad,
            Draw::Texture(Sampled {
                image: tex,
                src: Rectangle::from_size((52.0, 40.0).into()),
                transform: Transform::Normal,
                content: None,
            }),
        ),
        quad.to_f64(),
        crate::rounded::Radii::all(6.0),
        false,
        false,
        None,
    );
    lower.opaque = vec![rect(12, 10, 40, 28)];
    lower.set_rotation(rot);
    // Punch an opaque box right out of the middle so `lower` fragments into 4 scissor rects.
    let mut hole_maker = solid(Id::new(), rect(24, 16, 16, 16), [0.0, 1.0, 0.0, 1.0]);
    hole_maker.opaque = vec![rect(24, 16, 16, 16)];
    let mut tracker = Tracker::default();
    gpu.frame(&mut tracker, &[hole_maker, lower, bg], 0);
    let pixels = gpu.pixels();
    let pixels = pixels.as_slice();
    assert_eq!(at(pixels, 32, 24), [0, 255, 0, 255]);
    assert_eq!(at(pixels, 16, 24), [255, 0, 0, 255]);
    assert_eq!(at(pixels, 48, 24), [255, 0, 0, 255]);
    assert_eq!(at(pixels, 32, 12), [255, 0, 0, 255]);
    assert_eq!(at(pixels, 32, 36), [255, 0, 0, 255]);
}

#[test]
fn rounded_rotated_opaque_abgr_surface_uses_unblended_interior() {
    let mut gpu = gpu();
    let tex = gpu
        .renderer
        .create_texture(ABGR, (400, 300), "rounded-opaque-abgr")
        .expect("texture");
    let dst = rect(100, 80, 400, 300);
    let rot = Rotation::new(2.5_f32.to_radians(), Point::from((300.0, 230.0)));
    for (shape, simple_corners) in [
        (dst.to_f64(), false),
        (dst.to_f64(), true),
        (
            Rectangle::new((100.3, 80.4).into(), (399.2, 299.1).into()),
            false,
        ),
    ] {
        let mut el = Element::new(
            Id::new(),
            dst,
            Draw::Texture(Sampled {
                image: tex.clone(),
                src: Rectangle::from_size((400.0, 300.0).into()),
                transform: Transform::Normal,
                content: None,
            }),
        );
        el.opaque = vec![dst];
        el = crate::rounded::rounded_surface(
            el,
            shape,
            Radii::all(12.0),
            false,
            simple_corners,
            None,
        );
        el.set_rotation(rot);
        assert_eq!(
            super::rotated::split_texture_blend_interior(&el, rot),
            Some(false),
            "opaque rounded ABGR surface (shape={shape:?}, simple={simple_corners}) must draw interior unblended"
        );
    }
}

#[test]
fn coalesce_rotated_rects_merges_slivers_within_damage_without_excess_overdraw() {
    let full = [rect(0, 0, 2560, 1600)];

    // 1) Compact cluster of 6 occlusion slivers collapses to 1 rect.
    let slivers = [
        rect(100, 100, 300, 40),
        rect(100, 140, 80, 60),
        rect(320, 140, 80, 60),
        rect(100, 200, 60, 80),
        rect(340, 200, 60, 80),
        rect(100, 280, 300, 40),
    ];
    assert_eq!(
        super::rotated::coalesce_rotated_rects(&slivers, &full, None, true),
        vec![rect(100, 100, 300, 220)]
    );

    // 2) Opposite-edge clusters around a >1.5 Mpx covered center stay as 2 groups.
    let split_edges = [
        rect(0, 0, 600, 40),
        rect(620, 0, 600, 40),
        rect(1240, 0, 600, 40),
        rect(2200, 400, 200, 300),
        rect(2200, 720, 200, 300),
        rect(2200, 1040, 200, 300),
    ];
    let merged_edges = super::rotated::coalesce_rotated_rects(&split_edges, &full, None, true);
    assert_eq!(
        merged_edges.len(),
        2,
        "opposite edge clusters must not merge across huge covered middle: {merged_edges:?}"
    );

    // 3) Disjoint partial-damage rects never merge across the undamaged gap.
    let partial_damage = [rect(100, 100, 120, 200), rect(260, 100, 120, 200)];
    let partial_slivers = [
        rect(100, 100, 120, 60),
        rect(100, 180, 120, 60),
        rect(260, 100, 120, 60),
        rect(260, 180, 120, 60),
    ];
    let mut partial =
        super::rotated::coalesce_rotated_rects(&partial_slivers, &partial_damage, None, true);
    partial.sort_by_key(|r| r.loc.x);
    assert_eq!(
        partial,
        vec![rect(100, 100, 120, 140), rect(260, 100, 120, 140)]
    );

    // 4) Screen clip constrains merged output; magnified view (use_damage=false) skips coalescing.
    let clip = Some(rect(120, 100, 240, 220));
    assert_eq!(
        super::rotated::coalesce_rotated_rects(&slivers, &full, clip, true),
        vec![rect(120, 100, 240, 220)]
    );
    assert_eq!(
        super::rotated::coalesce_rotated_rects(&slivers, &full, None, false).len(),
        slivers.len()
    );
}

#[test]
fn coalesce_rotated_rects_keeps_output_rects_pairwise_disjoint() {
    let full = [rect(0, 0, 2560, 1600)];
    let slivers = [
        rect(0, 0, 100, 100),
        rect(100, 100, 100, 100),
        rect(150, 0, 2000, 50),
    ];
    let merged = super::rotated::coalesce_rotated_rects(&slivers, &full, None, true);
    for i in 0..merged.len() {
        for j in (i + 1)..merged.len() {
            assert!(
                !merged[i].overlaps(merged[j]),
                "coalesced scissors must stay pairwise disjoint to avoid double blending: {merged:?}"
            );
        }
    }
    assert!(
        Rectangle::subtract_rects_many(slivers, merged).is_empty(),
        "coalesced scissors must cover all input slivers"
    );
}

#[test]
fn rotated_coalesced_draws_preserve_undamaged_gap_under_partial_damage() {
    let mut gpu = gpu();
    gpu.renderer
        .register(&rounded_texture::SHADER)
        .expect("rounded_texture registered");
    let quad = rect(4, 4, 56, 40);
    let rot = Rotation::new(2.5_f32.to_radians(), Point::from((32.0, 24.0)));
    let tex = gpu
        .renderer
        .create_texture(ABGR, (56, 40), "red-partial")
        .expect("texture");
    draw_into(
        &mut gpu.renderer,
        &tex,
        vec![solid(Id::new(), rect(0, 0, 56, 40), [1.0, 0.0, 0.0, 1.0])],
        Size::from((56, 40)),
        Transform::Normal,
        [1.0, 0.0, 0.0, 1.0],
    )
    .expect("fill red");
    let mut card = Element::new(
        Id::new(),
        quad,
        Draw::Texture(Sampled {
            image: tex,
            src: Rectangle::from_size((56.0, 40.0).into()),
            transform: Transform::Normal,
            content: None,
        }),
    );
    card.opaque = vec![quad];
    card =
        crate::rounded::rounded_surface(card, quad.to_f64(), Radii::all(6.0), false, false, None);
    card.set_rotation(rot);
    let bg = solid(Id::new(), rect(0, 0, SIZE.0, SIZE.1), [0.0, 0.0, 1.0, 1.0]);
    let left_id = Id::new();
    let right_id = Id::new();
    let mut left_box = solid(left_id, rect(8, 12, 8, 24), [0.0, 1.0, 0.0, 1.0]);
    left_box.opaque = vec![left_box.geometry];
    let mut right_box = solid(right_id, rect(48, 12, 8, 24), [0.0, 1.0, 0.0, 1.0]);
    right_box.opaque = vec![right_box.geometry];

    let mut tracker = Tracker::default();
    gpu.frame(
        &mut tracker,
        &[
            left_box.clone(),
            right_box.clone(),
            card.clone(),
            bg.clone(),
        ],
        0,
    );
    // Paint a sentinel magenta pixel in the undamaged middle of `card`.
    let mut paint = gpu
        .renderer
        .frame(&gpu.target, (SIZE.0 as u32, SIZE.1 as u32))
        .expect("sentinel frame");
    paint.solid(
        affine(projection(Size::from(SIZE), Transform::Normal)),
        &[[30.0, 22.0, 4.0, 4.0]],
        [1.0, 0.0, 1.0, 1.0],
        false,
    );
    paint.finish().expect("sentinel finish");

    // Move only the two outer boxes slightly so `drawn.damage` has 2 disjoint
    // strips on left and right, leaving the middle sentinel undamaged.
    let mut left_moved = solid(left_id, rect(10, 12, 8, 24), [0.0, 1.0, 0.0, 1.0]);
    left_moved.opaque = vec![left_moved.geometry];
    let mut right_moved = solid(right_id, rect(46, 12, 8, 24), [0.0, 1.0, 0.0, 1.0]);
    right_moved.opaque = vec![right_moved.geometry];
    gpu.frame(&mut tracker, &[left_moved, right_moved, card, bg], 1);

    let pixels = gpu.pixels();
    assert_eq!(
        at(&pixels, 32, 24),
        [255, 0, 255, 255],
        "coalescing must never draw across an undamaged gap"
    );
    assert_eq!(
        at(&pixels, 9, 24),
        [255, 0, 0, 255],
        "exposed left strip redrawn"
    );
    assert_eq!(
        at(&pixels, 55, 24),
        [255, 0, 0, 255],
        "exposed right strip redrawn"
    );
    assert_eq!(at(&pixels, 14, 24), [0, 255, 0, 255], "moved left box");
    assert_eq!(at(&pixels, 50, 24), [0, 255, 0, 255], "moved right box");
}

fn pattern_texture(
    renderer: &mut Renderer,
    (width, height): (u32, u32),
    mut pixel_at: impl FnMut(u32, u32) -> [u8; 4],
) -> Texture {
    let mut data = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            data.extend_from_slice(&pixel_at(x, y));
        }
    }
    renderer
        .import_memory(&data, ABGR, (width, height), (width * 4) as usize, false)
        .expect("import pattern texture")
}

fn read_texture(renderer: &mut Renderer, texture: &Texture) -> Vec<u8> {
    let (width, height) = texture.size();
    renderer
        .read(
            texture,
            Region {
                x: 0,
                y: 0,
                width,
                height,
            },
        )
        .expect("read back texture")
        .rgba()
        .expect("copy ends")
}

fn texture_element(image: Texture, dst: Size<i32, Physical>) -> Element<Texture> {
    let (w, h) = image.size();
    Element::new(
        Id::new(),
        Rectangle::from_size(dst),
        Draw::Texture(Sampled {
            image,
            src: Rectangle::from_size((f64::from(w), f64::from(h)).into()),
            transform: Transform::Normal,
            content: None,
        }),
    )
}

#[test]
fn large_downscale_averages_high_frequency_patterns_for_draw_and_record_into() {
    let mut gpu = gpu();
    let src_size = Size::from((1024, 512));
    // Shifted 2-px vertical stripes (mean 127.5): single-pass 16x sampling
    // lands exclusively inside the black stripes (0) instead of averaging.
    let stripes = pattern_texture(&mut gpu.renderer, (1024, 512), |x, _| {
        if x.div_ceil(2).is_multiple_of(2) {
            [0, 0, 0, 255]
        } else {
            [255, 255, 255, 255]
        }
    });
    let drawn_target = gpu
        .renderer
        .create_texture(ABGR, (64, 32), "downscale-draw")
        .expect("draw target");
    let recorded_target = gpu
        .renderer
        .create_texture(ABGR, (64, 32), "downscale-record")
        .expect("record target");

    let elements = vec![texture_element(stripes, src_size)];
    draw_into(
        &mut gpu.renderer,
        &drawn_target,
        elements.clone(),
        src_size,
        Transform::Normal,
        BLACK,
    )
    .expect("draw_into downscale");
    record_into(
        &mut gpu.renderer,
        &recorded_target,
        elements,
        src_size,
        Transform::Normal,
        BLACK,
    )
    .expect("record_into downscale");
    gpu.renderer.flush().expect("flush record_into");

    let drawn_pixels = read_texture(&mut gpu.renderer, &drawn_target);
    let recorded_pixels = read_texture(&mut gpu.renderer, &recorded_target);
    assert_eq!(recorded_pixels, drawn_pixels);

    for y in 2..30 {
        for x in 2..62 {
            let at = ((y * 64 + x) * 4) as usize;
            let px = &drawn_pixels[at..at + 4];
            assert!(
                px[0].abs_diff(128) <= 6
                    && px[1].abs_diff(128) <= 6
                    && px[2].abs_diff(128) <= 6
                    && px[3] == 255,
                "16x downscale aliased at ({x},{y}): got {px:?}, expected ~128"
            );
        }
    }
}

#[test]
fn non_power_of_two_downscale_averages_one_px_checkerboard_and_preserves_small_fast_path() {
    let mut gpu = gpu();
    let src_size = Size::from((1440, 900));
    let checker = pattern_texture(&mut gpu.renderer, (1440, 900), |x, y| {
        if (x + y).is_multiple_of(2) {
            [0, 0, 0, 255]
        } else {
            [255, 255, 255, 255]
        }
    });
    let target = gpu
        .renderer
        .create_texture(ABGR, (108, 68), "downscale-npot")
        .expect("npot target");
    draw_into(
        &mut gpu.renderer,
        &target,
        vec![texture_element(checker, src_size)],
        src_size,
        Transform::Normal,
        BLACK,
    )
    .expect("draw_into npot");

    let pixels = read_texture(&mut gpu.renderer, &target);
    for y in 2..66 {
        for x in 2..106 {
            let at = ((y * 108 + x) * 4) as usize;
            let px = &pixels[at..at + 4];
            assert!(
                px[0].abs_diff(128) <= 6
                    && px[1].abs_diff(128) <= 6
                    && px[2].abs_diff(128) <= 6
                    && px[3] == 255,
                "1440x900->108x68 checkerboard aliased at ({x},{y}): got {px:?}, expected ~128"
            );
        }
    }

    // Small <= 2x draw still works cleanly on the direct path.
    let small_src = Size::from((128, 64));
    let half_stripes = pattern_texture(&mut gpu.renderer, (128, 64), |x, _| {
        if x.is_multiple_of(2) {
            [0, 0, 0, 255]
        } else {
            [255, 255, 255, 255]
        }
    });
    let small_target = gpu
        .renderer
        .create_texture(ABGR, (64, 32), "downscale-2x")
        .expect("2x target");
    draw_into(
        &mut gpu.renderer,
        &small_target,
        vec![texture_element(half_stripes, small_src)],
        small_src,
        Transform::Normal,
        BLACK,
    )
    .expect("draw_into 2x");
    let small_pixels = read_texture(&mut gpu.renderer, &small_target);
    let mid = ((16 * 64 + 32) * 4) as usize;
    assert!(
        small_pixels[mid].abs_diff(128) <= 2 && small_pixels[mid + 3] == 255,
        "2x draw failed: got {:?}",
        &small_pixels[mid..mid + 4]
    );
}

#[test]
fn rotated_large_downscale_preserves_orientation_and_averages_stripes() {
    let mut gpu = gpu();
    let src_size = Size::from((1024, 512));
    // Left half red-striped (mean R~128, G=0), right half green-striped (mean R=0, G~128).
    let texture = pattern_texture(&mut gpu.renderer, (1024, 512), |x, _| {
        let on = !x.div_ceil(2).is_multiple_of(2);
        let value = if on { 255 } else { 0 };
        if x < 512 {
            [value, 0, 0, 255]
        } else {
            [0, value, 0, 255]
        }
    });

    for transform in [Transform::_90, Transform::_270] {
        let target = gpu
            .renderer
            .create_texture(ABGR, (32, 64), "downscale-rotated")
            .expect("rotated target");
        draw_into(
            &mut gpu.renderer,
            &target,
            vec![texture_element(texture.clone(), src_size)],
            src_size,
            transform,
            BLACK,
        )
        .expect("rotated draw_into");
        let pixels = read_texture(&mut gpu.renderer, &target);
        let sample = |x: i32, y: i32| {
            let at = ((y * 32 + x) * 4) as usize;
            &pixels[at..at + 4]
        };
        let to_target = |shown_x: f64, shown_y: f64| {
            let p = transform
                .invert()
                .transform_point_in(Point::from((shown_x, shown_y)), &src_size.to_f64());
            let buf = transform.invert().transform_size(src_size).to_f64();
            (
                (p.x / buf.w * 32.0).floor() as i32,
                (p.y / buf.h * 64.0).floor() as i32,
            )
        };
        let (rx, ry) = to_target(256.0, 256.0);
        let (gx, gy) = to_target(768.0, 256.0);
        let (red_px, green_px) = (sample(rx, ry), sample(gx, gy));
        assert!(
            red_px[0].abs_diff(128) <= 6 && red_px[1] <= 4 && red_px[3] == 255,
            "{transform:?} red half aliased or misoriented at ({rx},{ry}): {red_px:?}"
        );
        assert!(
            green_px[1].abs_diff(128) <= 6 && green_px[0] <= 4 && green_px[3] == 255,
            "{transform:?} green half aliased or misoriented at ({gx},{gy}): {green_px:?}"
        );
    }
}

#[test]
fn large_downscale_uses_linear_filtering_and_restores_renderer_downscale_setting() {
    let mut gpu = gpu();
    let src_size = Size::from((1024, 512));
    let stripes = pattern_texture(&mut gpu.renderer, (1024, 512), |x, _| {
        if x.div_ceil(2).is_multiple_of(2) {
            [0, 0, 0, 255]
        } else {
            [255, 255, 255, 255]
        }
    });
    let target = gpu
        .renderer
        .create_texture(ABGR, (64, 32), "downscale-nearest-restore")
        .expect("target");
    gpu.renderer.downscale = meridian_vulkan::Filter::Nearest;
    draw_into(
        &mut gpu.renderer,
        &target,
        vec![texture_element(stripes, src_size)],
        src_size,
        Transform::Normal,
        BLACK,
    )
    .expect("draw_into");
    assert_eq!(
        gpu.renderer.downscale,
        meridian_vulkan::Filter::Nearest,
        "downscale setting must be restored after progressive halving"
    );
    let pixels = read_texture(&mut gpu.renderer, &target);
    let mid = ((16 * 64 + 32) * 4) as usize;
    assert!(
        pixels[mid].abs_diff(128) <= 6 && pixels[mid + 3] == 255,
        "progressive halving must average even when renderer.downscale is Nearest, got {:?}",
        &pixels[mid..mid + 4]
    );
}

#[test]
fn fill_local_quads_clips_offsets_and_reuses_scratch_capacity() {
    let dst = rect(100, 50, 40, 30);
    let rects = [
        rect(90, 40, 25, 20),
        rect(130, 70, 30, 20),
        rect(200, 200, 5, 5),
    ];
    let mut quads = Vec::with_capacity(8);
    let cap = quads.capacity();
    fill_local_quads(&mut quads, &rects, dst);
    assert_eq!(
        quads,
        vec![[0.0, 0.0, 15.0, 10.0], [30.0, 20.0, 10.0, 10.0]]
    );
    assert_eq!(quads.capacity(), cap);

    fill_local_quads(&mut quads, &[rect(105, 55, 10, 10)], dst);
    assert_eq!(quads, vec![[5.0, 5.0, 10.0, 10.0]]);
    assert_eq!(quads.capacity(), cap);
}
