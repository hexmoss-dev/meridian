use super::*;

/// A picture that is only a number and a size, for what does not touch
/// the GPU.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture(pub u32, pub (i32, i32));

impl Image for Picture {
    fn same(&self, other: &Self) -> bool {
        self == other
    }

    fn size(&self) -> Size<i32, Buffer> {
        Size::from(self.1)
    }

    fn y_inverted(&self) -> bool {
        false
    }
}

pub fn rect(x: i32, y: i32, w: i32, h: i32) -> Rectangle<i32, Physical> {
    Rectangle::new(Point::from((x, y)), Size::from((w, h)))
}

pub fn texture(image: Picture, content: Option<Content>) -> Draw<Picture> {
    let (w, h) = image.1;
    Draw::Texture(Sampled {
        src: Rectangle::from_size(Size::from((f64::from(w), f64::from(h)))),
        image,
        transform: Transform::Normal,
        content,
    })
}

#[test]
fn a_history_says_what_changed_since_a_count_while_it_keeps_it() {
    let history = History::default();
    assert_eq!(history.count(), 0);
    let buffer = |x| Rectangle::<i32, Buffer>::new(Point::from((x, 0)), Size::from((1, 1)));
    for x in 0..20 {
        history.changed(vec![buffer(x)]);
    }
    assert_eq!(history.count(), 20);
    assert_eq!(history.since(20), Some(Vec::new()));
    assert_eq!(history.since(18), Some(vec![buffer(18), buffer(19)]));
    assert_eq!(history.since(4), Some((4..20).map(buffer).collect()));
    assert_eq!(history.since(3), None);
}

#[test]
fn a_change_of_a_texture_drawn_larger_lands_scaled_and_a_texel_wider() {
    let draw = texture(Picture(1, (100, 50)), None);
    let Draw::Texture(sampled) = draw else {
        unreachable!()
    };
    let changed = Rectangle::<i32, Buffer>::new(Point::from((10, 10)), Size::from((10, 10)));
    assert_eq!(
        buffer_to_output(&sampled, rect(0, 0, 200, 100), changed, 0),
        Some(rect(18, 18, 24, 24))
    );
    assert_eq!(
        buffer_to_output(&sampled, rect(5, 5, 100, 50), changed, 0),
        Some(rect(15, 15, 10, 10))
    );
}

#[derive(Debug, Clone, PartialEq)]
struct InvertedPicture((i32, i32));

impl Image for InvertedPicture {
    fn same(&self, other: &Self) -> bool {
        self == other
    }

    fn size(&self) -> Size<i32, Buffer> {
        Size::from(self.0)
    }

    fn y_inverted(&self) -> bool {
        true
    }
}

#[test]
fn y_inverted_buffer_damage_maps_to_top_left_output() {
    let history = Rc::new(History::default());
    let sampled = Sampled {
        image: InvertedPicture((100, 50)),
        src: Rectangle::from_size(Size::from((100.0, 50.0))),
        transform: Transform::Normal,
        content: Some(Content::of(&history)),
    };
    let top_rows = Rectangle::<i32, Buffer>::new(Point::from((0, 0)), Size::from((100, 10)));
    assert_eq!(
        buffer_to_output(&sampled, rect(5, 5, 100, 50), top_rows, 0),
        Some(rect(5, 5, 100, 10))
    );

    let id = Id::new();
    let make = |content| {
        Element::new(
            id,
            rect(5, 5, 100, 50),
            Draw::Texture(Sampled {
                content: Some(content),
                ..sampled.clone()
            }),
        )
    };
    let mut tracker = Tracker::default();
    let output = Size::from((200, 100));
    let _ = tracker.frame(vec![make(Content::of(&history))], output, 0, [0.0; 4]);
    history.changed(vec![top_rows]);
    let drawn = tracker.frame(vec![make(Content::of(&history))], output, 1, [0.0; 4]);
    assert_eq!(drawn.damage, vec![rect(5, 5, 100, 10)]);
}

#[test]
fn only_whole_pixels_are_opaque_and_none_a_texel_stretched_mixes_in() {
    let exact = Rectangle::new(Point::from((10.4, 20.6)), Size::from((50.2, 30.0)));
    assert_eq!(opaque_within(exact, (0.0, 0.0)), Some(rect(11, 21, 49, 29)));
    assert_eq!(texel_margin((0.5, 1.0)), (0.0, 0.0));
    assert_eq!(
        opaque_within(exact, texel_margin((3.0, 1.0))),
        Some(rect(12, 21, 47, 29))
    );
    assert_eq!(opaque_within(exact, (30.0, 0.0)), None);
}

#[test]
fn rotated_element_expands_bounds_clears_occlusion_and_tracks_angle_changes() {
    let id = Id::new();
    let base = rect(100, 100, 200, 100);
    let mut element = Element::new(id, base, Draw::<Picture>::Solid([1.0, 0.0, 0.0, 1.0]));
    element.opaque = vec![base];
    element.hole = Some(rect(120, 120, 160, 60));
    assert_eq!(element.area(), Some(base));

    let pivot = Point::from((200.0, 150.0));
    let small_tilt = Rotation::new(2.5_f32.to_radians(), pivot);
    let mut tilted = element.clone();
    tilted.set_rotation(small_tilt);
    assert_eq!(tilted.opaque.len(), 0);
    assert_eq!(tilted.hole, Some(rect(120, 120, 160, 60)));
    assert!(!element.same_as(&tilted));
    let bounds = tilted.area().expect("rotated bounds");
    assert!(bounds.contains_rect(base));
    assert!(bounds.size.w > base.size.w && bounds.size.h > base.size.h);

    let moved = tilted.clone().moved(Point::from((10, -20)));
    assert_eq!(
        moved.rotation,
        Some(Rotation::new(
            small_tilt.radians,
            Point::from((210.0, 130.0))
        ))
    );

    let mut tracker = Tracker::default();
    let output = Size::from((500, 400));
    let _ = tracker.frame(vec![tilted.clone()], output, 0, [0.0; 4]);
    let same = tracker.changed_frame(vec![tilted.clone()], output, 1, [0.0; 4]);
    assert!(same.is_empty(), "unchanged rotation must emit no damage");
    let mut returned = Element::new(id, base, Draw::Solid([1.0, 0.0, 0.0, 1.0]));
    returned.opaque = vec![base];
    let back = tracker.changed_frame(vec![returned], output, 1, [0.0; 4]);
    assert!(
        !back.is_empty(),
        "returning from rotated to 0-deg must damage previous rotated bounds"
    );

    // Pre-rotation 1-px expanded rounded-rect quad corners must stay inside Rotation::bounds.
    for angle_deg in [2.5_f32, 45.0_f32] {
        let rot = Rotation::new(angle_deg.to_radians(), pivot);
        let bounds = rot.bounds(base);
        let (sin, cos) = f64::from(rot.radians).sin_cos();
        let expanded = [
            (f64::from(base.loc.x) - 1.0, f64::from(base.loc.y) - 1.0),
            (
                f64::from(base.loc.x + base.size.w) + 1.0,
                f64::from(base.loc.y) - 1.0,
            ),
            (
                f64::from(base.loc.x + base.size.w) + 1.0,
                f64::from(base.loc.y + base.size.h) + 1.0,
            ),
            (
                f64::from(base.loc.x) - 1.0,
                f64::from(base.loc.y + base.size.h) + 1.0,
            ),
        ];
        for (x, y) in expanded {
            let (dx, dy) = (x - pivot.x, y - pivot.y);
            let rx = pivot.x + dx * cos - dy * sin;
            let ry = pivot.y + dx * sin + dy * cos;
            assert!(
                rx >= f64::from(bounds.loc.x) + 0.5
                    && rx <= f64::from(bounds.loc.x + bounds.size.w) - 0.5
                    && ry >= f64::from(bounds.loc.y) + 0.5
                    && ry <= f64::from(bounds.loc.y + bounds.size.h) - 0.5,
                "angle {angle_deg} expanded corner ({rx}, {ry}) clipped by {bounds:?}"
            );
        }
    }

    // Post-rotation clip_to applies in screen space (intersections stay axis-aligned)
    // while pre-rotation clipped() stays on Element::clip.
    let local_crop = Rectangle::new((110, 100).into(), (180, 100).into());
    let mut clipped_rot =
        Element::new(id, base, Draw::<Picture>::Solid([1.0, 0.0, 0.0, 1.0])).clipped(local_crop);
    clipped_rot.set_rotation(Rotation::new(15.0_f32.to_radians(), pivot));
    let full_rotated = clipped_rot.area().expect("full rotated bounds");
    let workspace_edge = Rectangle::new((0, 0).into(), (200, 400).into());
    clipped_rot.clip_to(workspace_edge);
    assert_eq!(clipped_rot.clip, Some(local_crop));
    assert_eq!(
        clipped_rot.rotation.expect("rotated").clip,
        Some(workspace_edge)
    );
    let cut_area = clipped_rot.area().expect("post-rotation clipped area");
    assert_eq!(
        cut_area,
        full_rotated.intersection(workspace_edge).expect("overlap")
    );
    assert_eq!(cut_area.loc.x + cut_area.size.w, 200);
    let shifted = clipped_rot.moved(Point::from((12, 8)));
    assert_eq!(
        shifted.rotation.expect("shifted rotated").clip,
        Some(Rectangle::new((12, 8).into(), (200, 400).into()))
    );
}

#[test]
fn rotation_inscribe_stays_strictly_inside_rotated_quad_and_enables_tracker_occlusion() {
    let base = rect(100, 80, 400, 300);
    for (angle_deg, pivot) in [
        (2.5_f32, Point::from((300.0, 230.0))),
        (-2.5_f32, Point::from((260.0, 190.0))),
        (12.0_f32, Point::from((300.0, 230.0))),
        (25.0_f32, Point::from((300.0, 230.0))),
    ] {
        let rot = Rotation::new(angle_deg.to_radians(), pivot);
        let inscribed = rot.inscribe(base).expect("inscribed box");
        let (sin, cos) = f64::from(-rot.radians).sin_cos();
        let corners = [
            (inscribed.loc.x, inscribed.loc.y),
            (inscribed.loc.x + inscribed.size.w, inscribed.loc.y),
            (
                inscribed.loc.x + inscribed.size.w,
                inscribed.loc.y + inscribed.size.h,
            ),
            (inscribed.loc.x, inscribed.loc.y + inscribed.size.h),
        ];
        for (x, y) in corners {
            let (dx, dy) = (f64::from(x) - pivot.x, f64::from(y) - pivot.y);
            let lx = pivot.x + dx * cos - dy * sin;
            let ly = pivot.y + dx * sin + dy * cos;
            assert!(
                lx >= f64::from(base.loc.x) + 1.0
                    && lx <= f64::from(base.loc.x + base.size.w) - 1.0
                    && ly >= f64::from(base.loc.y) + 1.0
                    && ly <= f64::from(base.loc.y + base.size.h) - 1.0,
                "angle {angle_deg}: inscribed corner ({x},{y}) unrotated ({lx:.2},{ly:.2}) escaped {base:?}"
            );
        }
    }

    // 45-deg rotations and tiny rects yield no inscribed opaque region.
    assert!(
        Rotation::new(45.0_f32.to_radians(), Point::from((300.0, 230.0)))
            .inscribe(base)
            .is_none()
    );
    let tiny = rect(10, 10, 4, 4);
    assert!(
        Rotation::new(15.0_f32.to_radians(), Point::from((12.0, 12.0)))
            .inscribe(tiny)
            .is_none()
    );

    // Non-hollow rotated opaque element keeps inscribed occlusion and culls a covered lower element.
    let rot = Rotation::new(2.5_f32.to_radians(), Point::from((300.0, 230.0)));
    let mut upper = Element::new(Id::new(), base, Draw::<Picture>::Solid([1.0; 4]));
    upper.opaque = vec![base];
    upper.set_rotation(rot);
    assert_eq!(upper.opaque.len(), 1);
    let inscribed = upper.opaque[0];

    let inner_covered = Rectangle::new(
        (inscribed.loc.x + 10, inscribed.loc.y + 10).into(),
        (inscribed.size.w - 20, inscribed.size.h - 20).into(),
    );
    let lower_id = Id::new();
    let lower = Element::new(
        lower_id,
        inner_covered,
        Draw::<Picture>::Solid([0.0, 1.0, 0.0, 1.0]),
    );
    let mut tracker = Tracker::default();
    let drawn = tracker.frame(
        vec![upper.clone(), lower],
        Size::from((800, 600)),
        0,
        [0.0; 4],
    );
    assert!(
        drawn.draws.iter().all(|(el, _)| el.id != lower_id),
        "lower element strictly inside rotated upper inscribed opaque rect must be culled"
    );

    // Screen-space clip_to intersects inscribed opaque with the screen clip.
    let screen_clip = rect(0, 0, 250, 600);
    upper.clip_to(screen_clip);
    assert_eq!(
        upper.opaque,
        vec![inscribed.intersection(screen_clip).expect("cut")]
    );
}
