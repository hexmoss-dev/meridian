use super::send_image;
use crate::control::Image;

#[test]
fn zero_dimension_or_mismatched_image_is_not_sent() {
    let invalid = [
        Image {
            width: 16,
            height: 0,
            pixels: Vec::new(),
        },
        Image {
            width: 0,
            height: 16,
            pixels: Vec::new(),
        },
        Image {
            width: 2,
            height: 2,
            pixels: vec![0; 4],
        },
    ];
    for image in &invalid {
        let mut sent = false;
        send_image(image, |_, _, _, _| sent = true);
        assert!(
            !sent,
            "invalid image {:?}x{} was sent",
            image.width, image.height
        );
    }
    let valid = Image {
        width: 1,
        height: 1,
        pixels: vec![1, 2, 3, 4],
    };
    let mut received = None;
    send_image(&valid, |_, width, height, stride| {
        received = Some((width, height, stride));
    });
    assert_eq!(received, Some((1, 1, 4)));
}

#[test]
fn resolve_popup_rect_avoids_double_scaling_and_falls_back_when_window_geometry_is_empty() {
    use crate::{
        geometry::{Point, Rectangle, Size},
        render::resolve_popup_rect,
    };

    let origin = Point::from((100, 100));
    let offset = Point::from((20, 30));

    // window_geometry() already carries logical coordinates from geometry_of();
    // client_scale = 2.0 must not scale it a second time.
    let logical_geom = Rectangle::new((4, 6).into(), (120, 80).into());
    assert_eq!(
        resolve_popup_rect(origin, offset, logical_geom, None, None, 2.0),
        Some(Rectangle::new((124, 136).into(), (120, 80).into()))
    );

    // Omitted set_window_geometry falls back to surface view bounds.
    let empty = Rectangle::default();
    assert_eq!(
        resolve_popup_rect(
            origin,
            offset,
            empty,
            Some((Point::from((2, 4)), Size::from((100, 60)))),
            None,
            2.0,
        ),
        Some(Rectangle::new((122, 134).into(), (100, 60).into()))
    );

    // When both window_geometry and view are absent, committed configured geometry
    // converts from client coordinates once.
    assert_eq!(
        resolve_popup_rect(
            origin,
            offset,
            empty,
            None,
            Some(Rectangle::new((0, 0).into(), (200, 140).into())),
            2.0,
        ),
        Some(Rectangle::new((120, 130).into(), (100, 70).into()))
    );

    assert_eq!(
        resolve_popup_rect(origin, offset, empty, None, None, 2.0),
        None
    );
}
