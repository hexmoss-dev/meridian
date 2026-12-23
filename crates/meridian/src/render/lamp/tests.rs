use super::*;
use crate::{
    animation::Pose,
    color::Description,
    outputs::{Mode, PhysicalProperties, Subpixel},
    render::snapshot::{BackdropPane, LampBackdrop},
    renderer, scene,
    settings::{Shading, Wallpaper},
};

fn test_output(name: &str, mode_size: (i32, i32), transform: Transform, scale: f64) -> Output {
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
        size: mode_size.into(),
        refresh: 60_000,
    };
    output.add_mode(mode);
    output.set_preferred(mode);
    output.change_current_state(Some(mode), Some(transform), Some(scale), None);
    output
}

fn sidebar_snapshot(
    renderer: &mut Renderer,
    frame_logical: Rectangle<i32, Logical>,
    scale: f64,
    with_backdrop: bool,
) -> Snapshot {
    let phys_size: Size<i32, Physical> = frame_logical
        .size
        .to_f64()
        .to_physical(scale)
        .to_i32_round();
    let half_w = phys_size.w / 2;
    let texture =
        renderer::texture(renderer, "lamp-test-snapshot", (phys_size.w, phys_size.h)).unwrap();
    let sidebar_rect = Rectangle::new((0, 0).into(), (half_w, phys_size.h).into());
    let page_rect = Rectangle::new(
        (half_w, 0).into(),
        (phys_size.w - half_w, phys_size.h).into(),
    );
    // Translucent dark sidebar fill (premultiplied 25% alpha) beside opaque bright green page.
    let sidebar_fill = [0.12 * 0.25, 0.14 * 0.25, 0.18 * 0.25, 0.25];
    let elements = vec![
        Element::new(Id::new(), sidebar_rect, Draw::Solid(sidebar_fill)),
        Element::new(Id::new(), page_rect, Draw::Solid([0.10, 0.85, 0.20, 1.0])),
    ];
    scene::draw_into(
        renderer,
        &texture,
        elements,
        phys_size,
        Transform::Normal,
        [0.0; 4],
    )
    .unwrap();
    let backdrop = if with_backdrop {
        let half_logical = f64::from(frame_logical.size.w) / 2.0;
        let h_logical = f64::from(frame_logical.size.h);
        LampBackdrop {
            panes: vec![BackdropPane {
                rect: Rectangle::new((0.0, 0.0).into(), (half_logical, h_logical).into()),
                radii: [0.0; 4],
                opacity: 1.0,
                contrast: Contrast::None,
                frost: 4,
            }],
            clip: Some((
                Rectangle::new(
                    (0.0, 0.0).into(),
                    (f64::from(frame_logical.size.w), h_logical).into(),
                ),
                [0.0; 4],
            )),
        }
    } else {
        LampBackdrop::default()
    };
    Snapshot::for_test(
        texture,
        Pose::at(frame_logical, false),
        Rectangle::from_size(frame_logical.size),
        backdrop,
    )
}

fn warped_point(
    lamp: &Lamp,
    place: Place,
    along: f64,
    now: Instant,
    local: (f64, f64),
) -> (i32, i32) {
    let layout = lamp.layout(place, along, now);
    let down = (local.1 * place.scale.y / layout.frame.size.h.max(1.0)).clamp(0.0, 1.0);
    let row = layout.bend.row_at(down);
    let sides = layout.bend.sides_at(row);
    let squeeze = ((sides[1] - sides[0]) / layout.frame.size.w.max(1.0)).max(1e-3);
    let ox = sides[0] + local.0 * place.scale.x * squeeze;
    (ox.round() as i32, row.round() as i32)
}

fn render_and_pixel(
    renderer: &mut Renderer,
    size: Size<i32, Physical>,
    elements: Vec<OutputElement>,
    clear: [f32; 4],
    at: (i32, i32),
) -> [u8; 3] {
    let target = renderer::texture(renderer, "lamp-test-out", (size.w, size.h)).unwrap();
    scene::draw_into(renderer, &target, elements, size, Transform::Normal, clear).unwrap();
    let image = renderer::read(renderer, &target, Rectangle::from_size(size)).unwrap();
    image.pixel(at.0, at.1)
}

fn shown(bend: &Bend, at: (f64, f64)) -> bool {
    let down = bend.down_at(at.1);
    let (top, bottom) = (bend.row_at(0.0), bend.row_at(1.0));
    let row = at.1.clamp(top, bottom);
    let sides = bend.sides_at(row);
    let next = bend.sides_at(row + 1.0);
    let lean = [next[0] - sides[0], next[1] - sides[1]];
    let squeeze = ((sides[1] - sides[0]) / bend.frame_size[0]).max(1e-3);
    let mut x = (at.0 - sides[0]) / squeeze;
    if at.0 < sides[0] {
        x /= (1.0 + lean[0] * lean[0]).sqrt();
    } else if at.0 > sides[1] {
        x = bend.frame_size[0] + (at.0 - sides[1]) / (1.0 + lean[1] * lean[1]).sqrt() / squeeze;
    }
    let y = if at.1 < top {
        (at.1 - top) / squeeze
    } else if at.1 > bottom {
        bend.frame_size[1] + (at.1 - bottom) / squeeze
    } else {
        down * bend.frame_size[1]
    };
    // Edges blend over about a pixel either way.
    let inside = |at: f64, origin: f64, size: f64| {
        let from = (at - origin) * squeeze;
        from > -1.0 && from < size * squeeze + 1.0
    };
    inside(x, bend.picture_origin[0], bend.picture_size[0])
        && inside(y, bend.picture_origin[1], bend.picture_size[1])
}

#[test]
fn every_pixel_the_bent_window_shows_is_in_a_band() {
    let bounds = Rectangle::<i32, Physical>::new((0, 0).into(), (900, 800).into());
    for along in [0.05, 0.2, 0.35, 0.5, 0.65, 0.8, 0.95] {
        let bend = Bend {
            frame_origin: [150.0, 60.0],
            frame_size: [500.0, 360.0],
            icon_origin: [620.0, 740.0],
            icon_size: [40.0, 40.0],
            picture_origin: [-30.0, -20.0],
            picture_size: [560.0, 420.0],
            funnel: smoothstep(0.0, 0.4, along),
            pour: smoothstep(0.2, 1.0, along),
        };
        let strips = strips(&bend, bounds);
        let mut drawn = 0;
        for y in 0..bounds.size.h {
            for x in 0..bounds.size.w {
                let at = (f64::from(x) + 0.5, f64::from(y) + 0.5);
                if !shown(&bend, at) {
                    continue;
                }
                drawn += 1;
                let banded = strips.iter().flatten().any(|strip| {
                    (strip.loc.x..strip.loc.x + strip.size.w).contains(&x)
                        && (strip.loc.y..strip.loc.y + strip.size.h).contains(&y)
                });
                assert!(banded, "{along}: ({x}, {y}) is shown in no band");
            }
        }
        assert!(drawn > 0, "{along}: nothing shown");
        let banded: i32 = strips
            .iter()
            .flatten()
            .map(|strip| strip.size.w * strip.size.h)
            .sum();
        let whole = bounds.size.w * bounds.size.h;
        assert!(banded * 2 < whole, "{along}: {banded} of {whole} banded");
    }
}

#[test]
fn opaque_and_glass_disabled_windows_stay_on_single_texture_lamp_shader() {
    let mut renderer = renderer::open_test_software();
    let output = test_output("TEST-SINGLE", (800, 500), Transform::Normal, 1.0);
    let place = Place::of(&output);
    let now = Instant::now();
    let frame = Rectangle::new((200, 40).into(), (400, 240).into());
    let icon = Rectangle::new((100.0, 440.0).into(), (40.0, 40.0).into());

    // Opaque window (zero behind_window panes) stays on single-texture lamp.
    let opaque_lamp = Lamp::new(sidebar_snapshot(&mut renderer, frame, 1.0, false), icon);
    assert!(!opaque_lamp.has_backdrop());
    let sdr_bands = opaque_lamp.elements(place, 0.35, now, None);
    assert!(!sdr_bands.is_empty());
    for band in &sdr_bands {
        assert_eq!(band.kind(), lamp::SHADER.name);
        assert!(matches!(
            band.draw,
            Draw::Effect {
                input: Input::Texture(_),
                ..
            }
        ));
    }
    let hdr = Target::of(Description::hdr(0.013, 427.0, 203.0));
    let hdr_bands = opaque_lamp.elements(place, 0.35, now, hdr.sdr);
    assert!(
        hdr_bands
            .iter()
            .all(|b| b.kind() == lamp_converted::SHADER.name)
    );

    // When glass is disabled, even a sidebar lamp stays on single-texture lamp with zero backdrop allocations.
    let mut glass_lamp = Lamp::new(sidebar_snapshot(&mut renderer, frame, 1.0, true), icon);
    assert!(glass_lamp.has_backdrop());
    let mut elements = glass_lamp.elements(place, 0.35, now, None);
    let count = elements.len();
    elements.push(Element::new(
        Id::new(),
        Rectangle::from_size((800, 500).into()),
        Draw::Solid([0.9, 0.1, 0.1, 1.0]),
    ));
    glass_lamp.resolve_live_backdrop(
        &mut renderer,
        &output,
        &Target::SDR,
        place,
        (0.35, now),
        (Optics::default(), [0.0, 0.0, 0.0, 1.0], false),
        0..count,
        &mut elements,
    );
    assert!(glass_lamp.backdrops.is_empty());
    assert!(
        elements[..count]
            .iter()
            .all(|b| b.kind() == lamp::SHADER.name)
    );
}

fn solid_wallpaper(primary: [f32; 4]) -> Wallpaper {
    Wallpaper {
        primary,
        shading: Shading::Solid,
        ..Wallpaper::default()
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "test helper bundling renderer, output, wallpaper, lamp, and target coordinates"
)]
fn sample_wallpaper_lamp(
    renderer: &mut Renderer,
    uploaded: &wallpaper::Uploaded,
    output: &Output,
    bounds: Rectangle<i32, Logical>,
    size: Size<i32, Physical>,
    lamp: &mut Lamp,
    wp: &Wallpaper,
    now: Instant,
    points: [(i32, i32); 2],
) -> (Vec<OutputElement>, usize, [u8; 3], [u8; 3]) {
    let place = Place::of(output);
    let optics = Optics {
        clarity: 0.25,
        ..Optics::default()
    };
    let mut elements = lamp.elements(place, 0.35, now, None);
    let count = elements.len();
    elements
        .extend(wallpaper::elements(renderer, uploaded, output, wp, None, bounds, None).unwrap());
    lamp.resolve_live_backdrop(
        renderer,
        output,
        &Target::SDR,
        place,
        (0.35, now),
        (optics, wp.primary, true),
        0..count,
        &mut elements,
    );
    let first = render_and_pixel(renderer, size, elements.clone(), wp.primary, points[0]);
    let second = render_and_pixel(renderer, size, elements.clone(), wp.primary, points[1]);
    (elements, count, first, second)
}

#[test]
fn lamp_backdrop_samples_live_wallpaper_changes_mid_animation_leaving_opaque_page_intact() {
    let mut renderer = renderer::open_test_software();
    let output = test_output("TEST-LAMP-WP", (800, 500), Transform::Normal, 1.0);
    let place = Place::of(&output);
    let now = Instant::now();
    let frame = Rectangle::new((200, 40).into(), (400, 240).into());
    let icon = Rectangle::new((100.0, 440.0).into(), (40.0, 40.0).into());
    let uploaded = wallpaper::Uploaded::default();
    let bounds = Rectangle::from_size((800, 500).into());
    let size: Size<i32, Physical> = (800, 500).into();

    let mut lamp = Lamp::new(sidebar_snapshot(&mut renderer, frame, 1.0, true), icon);
    let sidebar_px = warped_point(&lamp, place, 0.35, now, (100.0, 80.0));
    let page_px = warped_point(&lamp, place, 0.35, now, (300.0, 80.0));

    let red_wp = solid_wallpaper([0.95, 0.05, 0.05, 1.0]);
    let (els_red, count_red, sidebar_red, page_red) = sample_wallpaper_lamp(
        &mut renderer,
        &uploaded,
        &output,
        bounds,
        size,
        &mut lamp,
        &red_wp,
        now,
        [sidebar_px, page_px],
    );
    assert!(
        els_red[..count_red]
            .iter()
            .all(|el| el.kind() == lamp_backdrop::SHADER.name),
        "sidebar lamp bands must upgrade to dual-texture lamp_backdrop"
    );
    assert!(
        lamp.backdrops.is_empty(),
        "pure SDR wallpaper behind warping sidebar must use wallpaper pyramid without dynamic Backdrop allocation"
    );
    assert!(
        sidebar_red[0] > sidebar_red[2] + 80,
        "warped sidebar over red wallpaper must sample live red backdrop: {sidebar_red:?}"
    );
    assert!(
        page_red[1] > 180 && page_red[0] < 60 && page_red[2] < 80,
        "warped opaque green page must stay green: {page_red:?}"
    );

    let blue_wp = solid_wallpaper([0.05, 0.15, 0.95, 1.0]);
    let (_, _, sidebar_blue, page_blue) = sample_wallpaper_lamp(
        &mut renderer,
        &uploaded,
        &output,
        bounds,
        size,
        &mut lamp,
        &blue_wp,
        now,
        [sidebar_px, page_px],
    );
    assert!(lamp.backdrops.is_empty());
    assert!(
        sidebar_blue[2] > sidebar_blue[0] + 80,
        "warped sidebar after mid-animation wallpaper switch must reflect live blue wallpaper: {sidebar_blue:?}"
    );
    assert!(
        page_red
            .iter()
            .zip(page_blue)
            .all(|(a, b)| a.abs_diff(b) <= 1),
        "opaque page pixels must remain unchanged across backdrop switch: before={page_red:?} after={page_blue:?}"
    );
}

#[test]
fn lamp_backdrop_samples_live_changing_window_behind_warping_sidebar() {
    let mut renderer = renderer::open_test_software();
    let output = test_output("TEST-LAMP-WIN", (800, 500), Transform::Normal, 1.0);
    let place = Place::of(&output);
    let now = Instant::now();
    let frame = Rectangle::new((200, 40).into(), (400, 240).into());
    let icon = Rectangle::new((100.0, 440.0).into(), (40.0, 40.0).into());
    let size: Size<i32, Physical> = (800, 500).into();
    let optics = Optics {
        clarity: 0.25,
        ..Optics::default()
    };

    let mut lamp = Lamp::new(sidebar_snapshot(&mut renderer, frame, 1.0, true), icon);
    let sidebar_px = warped_point(&lamp, place, 0.35, now, (100.0, 80.0));
    let page_px = warped_point(&lamp, place, 0.35, now, (300.0, 80.0));
    let lower_id = Id::new();

    let mut elements = lamp.elements(place, 0.35, now, None);
    let range = 0..elements.len();
    elements.push(Element::new(
        lower_id,
        Rectangle::from_size(size),
        Draw::Solid([0.95, 0.05, 0.05, 1.0]),
    ));
    lamp.resolve_live_backdrop(
        &mut renderer,
        &output,
        &Target::SDR,
        place,
        (0.35, now),
        (optics, [0.0, 0.0, 0.0, 1.0], true),
        range,
        &mut elements,
    );
    assert_eq!(lamp.backdrops.len(), 1);
    let sidebar_red = render_and_pixel(&mut renderer, size, elements.clone(), [0.0; 4], sidebar_px);
    let page_red = render_and_pixel(&mut renderer, size, elements, [0.0; 4], page_px);
    assert!(sidebar_red[0] > sidebar_red[2] + 80, "{sidebar_red:?}");

    let mut elements = lamp.elements(place, 0.35, now, None);
    let range = 0..elements.len();
    elements.push(Element::new(
        lower_id,
        Rectangle::from_size(size),
        Draw::Solid([0.05, 0.15, 0.95, 1.0]),
    ));
    lamp.resolve_live_backdrop(
        &mut renderer,
        &output,
        &Target::SDR,
        place,
        (0.35, now),
        (optics, [0.0, 0.0, 0.0, 1.0], true),
        range,
        &mut elements,
    );
    assert_eq!(lamp.backdrops.len(), 1);
    let sidebar_blue =
        render_and_pixel(&mut renderer, size, elements.clone(), [0.0; 4], sidebar_px);
    let page_blue = render_and_pixel(&mut renderer, size, elements, [0.0; 4], page_px);
    assert!(
        sidebar_blue[2] > sidebar_blue[0] + 80,
        "warped sidebar must reflect live blue lower window: {sidebar_blue:?}"
    );
    assert!(
        page_red
            .iter()
            .zip(page_blue)
            .all(|(a, b)| a.abs_diff(b) <= 1),
        "opaque page must stay unchanged: before={page_red:?} after={page_blue:?}"
    );
}

#[test]
fn lamp_backdrop_works_on_hdr_converted_output() {
    let mut renderer = renderer::open_test_software();
    let now = Instant::now();
    let optics = Optics {
        clarity: 0.25,
        ..Optics::default()
    };
    let hdr = Target::of(Description::hdr(0.013, 427.0, 203.0));
    let output = test_output("TEST-LAMP-HDR", (800, 500), Transform::Normal, 1.0);
    let place = Place::of(&output);
    let size: Size<i32, Physical> = (800, 500).into();
    let frame = Rectangle::new((200, 40).into(), (400, 240).into());
    let icon = Rectangle::new((100.0, 440.0).into(), (40.0, 40.0).into());
    let mut lamp = Lamp::new(sidebar_snapshot(&mut renderer, frame, 1.0, true), icon);
    let sidebar_px = warped_point(&lamp, place, 0.35, now, (100.0, 80.0));
    let bg_id = Id::new();

    let mut els = lamp.elements(place, 0.35, now, hdr.sdr);
    let range = 0..els.len();
    els.push(Element::new(
        bg_id,
        Rectangle::from_size(size),
        Draw::Solid(hdr.color([0.95, 0.05, 0.05, 1.0])),
    ));
    lamp.resolve_live_backdrop(
        &mut renderer,
        &output,
        &hdr,
        place,
        (0.35, now),
        (optics, hdr.color([0.0, 0.0, 0.0, 1.0]), true),
        range.clone(),
        &mut els,
    );
    assert!(
        els[range]
            .iter()
            .all(|el| el.kind() == lamp_backdrop_converted::SHADER.name),
        "HDR output must use lamp_backdrop_converted"
    );
    let hdr_red = render_and_pixel(&mut renderer, size, els, [0.0; 4], sidebar_px);

    let mut els = lamp.elements(place, 0.35, now, hdr.sdr);
    let range = 0..els.len();
    els.push(Element::new(
        bg_id,
        Rectangle::from_size(size),
        Draw::Solid(hdr.color([0.05, 0.15, 0.95, 1.0])),
    ));
    lamp.resolve_live_backdrop(
        &mut renderer,
        &output,
        &hdr,
        place,
        (0.35, now),
        (optics, hdr.color([0.0, 0.0, 0.0, 1.0]), true),
        range,
        &mut els,
    );
    let hdr_blue = render_and_pixel(&mut renderer, size, els, [0.0; 4], sidebar_px);
    assert!(
        hdr_red[0] > hdr_red[2] + 40 && hdr_blue[2] > hdr_blue[0] + 40,
        "HDR lamp_backdrop_converted must track live red->blue change: red={hdr_red:?} blue={hdr_blue:?}"
    );
}

#[test]
fn lamp_backdrop_works_on_rotated_hidpi_output() {
    let mut renderer = renderer::open_test_software();
    let now = Instant::now();
    let output = test_output("TEST-LAMP-ROT", (500, 800), Transform::_270, 2.0);
    let place = Place::of(&output);
    let size: Size<i32, Physical> = (800, 500).into();
    let frame = Rectangle::new((100, 20).into(), (200, 120).into());
    let icon = Rectangle::new((50.0, 210.0).into(), (20.0, 20.0).into());
    let uploaded = wallpaper::Uploaded::default();
    let bounds = Rectangle::from_size((400, 250).into());
    let mut lamp = Lamp::new(sidebar_snapshot(&mut renderer, frame, 2.0, true), icon);
    let sidebar_px = warped_point(&lamp, place, 0.35, now, (50.0, 40.0));
    let page_px = warped_point(&lamp, place, 0.35, now, (150.0, 40.0));

    let red_wp = solid_wallpaper([0.95, 0.05, 0.05, 1.0]);
    let (_, _, rot_red, _) = sample_wallpaper_lamp(
        &mut renderer,
        &uploaded,
        &output,
        bounds,
        size,
        &mut lamp,
        &red_wp,
        now,
        [sidebar_px, page_px],
    );
    let blue_wp = solid_wallpaper([0.05, 0.15, 0.95, 1.0]);
    let (_, _, rot_blue, rot_page) = sample_wallpaper_lamp(
        &mut renderer,
        &uploaded,
        &output,
        bounds,
        size,
        &mut lamp,
        &blue_wp,
        now,
        [sidebar_px, page_px],
    );
    assert!(
        rot_red[0] > rot_red[2] + 80 && rot_blue[2] > rot_blue[0] + 80,
        "rotated 2.0x HiDPI lamp_backdrop must reflect live red->blue wallpaper: red={rot_red:?} blue={rot_blue:?}"
    );
    assert!(
        rot_page[1] > 180 && rot_page[0] < 60 && rot_page[2] < 80,
        "rotated 2.0x HiDPI opaque green page must stay intact: {rot_page:?}"
    );
}
