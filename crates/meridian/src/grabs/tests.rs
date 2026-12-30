use super::*;

fn grabbed() -> Rectangle<i32, Logical> {
    Rectangle::new((100, 100).into(), (300, 200).into())
}

#[test]
fn the_right_edge_follows_the_pointer() {
    let edges = Edges::from(ResizeEdge::BottomRight);
    let size = edges.resized(grabbed().size, (60, 40).into());
    assert_eq!(size, (360, 240).into());
    assert_eq!(edges.anchored(grabbed(), size), grabbed().loc);
}

#[test]
fn dragging_the_top_left_keeps_the_bottom_right() {
    let edges = Edges::from(ResizeEdge::TopLeft);
    let size = edges.resized(grabbed().size, (-80, -40).into());
    assert_eq!(size, (380, 240).into());
    assert_eq!(edges.anchored(grabbed(), size), (20, 60).into());
}

#[test]
fn dragged_past_the_other_edge_a_frame_stays_a_pixel_wide() {
    let edges = Edges::from(ResizeEdge::Right);
    assert_eq!(
        edges.resized(grabbed().size, (-500, 0).into()),
        (1, 200).into()
    );
}

#[test]
fn the_nearest_corner_is_that_of_the_quarter() {
    let edges = Edges::nearest(grabbed(), (120.0, 280.0).into());
    assert!(edges.left && edges.bottom && !edges.right && !edges.top);
}

#[test]
fn moves_top_identifies_top_and_centered_bottom_edges() {
    assert!(Edges::from(ResizeEdge::Top).moves_top());
    assert!(Edges::from(ResizeEdge::TopLeft).moves_top());
    assert!(Edges::from(ResizeEdge::TopRight).moves_top());
    assert!(!Edges::from(ResizeEdge::Bottom).moves_top());
    assert!(!Edges::from(ResizeEdge::Left).moves_top());
    assert!(!Edges::from(ResizeEdge::Right).moves_top());

    let centered_bottom = Edges {
        centred: true,
        ..Edges::from(ResizeEdge::Bottom)
    };
    let centered_right = Edges {
        centred: true,
        ..Edges::from(ResizeEdge::Right)
    };
    assert!(centered_bottom.moves_top());
    assert!(!centered_right.moves_top());
}

#[test]
fn outer_top_limit_respects_output_directly_above() {
    let top_out = Rectangle::new((0, 0).into(), (800, 600).into());
    let bot_out = Rectangle::new((0, 600).into(), (1600, 600).into());
    let top_usable = Rectangle::new((0, 32).into(), (800, 568).into());
    let bot_usable = Rectangle::new((0, 632).into(), (1600, 568).into());
    let open = |point: Point<f64, Logical>| {
        top_out.to_f64().contains(point) || bot_out.to_f64().contains(point)
    };

    assert_eq!(outer_top_limit(300.0, top_out, top_usable, open), Some(32));
    assert_eq!(outer_top_limit(300.0, bot_out, bot_usable, open), None);
    assert_eq!(
        outer_top_limit(1100.0, bot_out, bot_usable, open),
        Some(632)
    );
}
