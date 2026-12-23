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
