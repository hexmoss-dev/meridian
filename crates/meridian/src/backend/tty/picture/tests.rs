use crate::geometry::Rectangle;

use super::*;
use crate::scene::{Draw, Element, Id};

fn solid(id: Id, x: i32, color: f32) -> OutputElement {
    Element::new(
        id,
        Rectangle::new((x, 0).into(), (10, 10).into()),
        Draw::Solid([color, 0.0, 0.0, 1.0]),
    )
}

#[test]
fn the_log_names_what_changed_between_two_frames() {
    let (game, bar, gone, cursor) = (Id::new(), Id::new(), Id::new(), Id::new());
    let before = Picture {
        pointer: vec![solid(cursor, 0, 1.0)],
        rest: vec![solid(game, 0, 1.0), solid(bar, 0, 1.0), solid(gone, 0, 1.0)],
    };
    assert_eq!(before.changes(&before), "none");
    assert!(before.same_as(&before));
    let after = Picture {
        pointer: vec![solid(cursor, 5, 1.0)],
        rest: vec![
            solid(game, 0, 0.5),
            solid(bar, 0, 1.0),
            solid(Id::new(), 0, 1.0),
        ],
    };
    assert_eq!(
        after.changes(&before),
        "solid:look:10x10+0+0,solid:new:10x10+0+0,solid:gone:10x10+0+0,solid:moved:10x10+5+0"
    );
}

#[test]
fn the_log_counts_elements_that_changed_alike_and_places_the_largest() {
    let (small, large) = (Id::new(), Id::new());
    let at = |id, size| {
        Element::new(
            id,
            Rectangle::new((0, 0).into(), (size, size).into()),
            Draw::Solid([1.0, 0.0, 0.0, 1.0]),
        )
    };
    let before = Picture::default();
    let after = Picture {
        pointer: Vec::new(),
        rest: vec![at(small, 4), at(large, 30)],
    };
    assert_eq!(after.changes(&before), "solid:new*2:30x30+0+0");
}

#[test]
fn elements_drawn_under_one_id_are_each_told_against_their_own() {
    let canvas = Id::new();
    let before = Picture {
        pointer: Vec::new(),
        rest: vec![solid(canvas, 0, 1.0), solid(canvas, 20, 0.5)],
    };
    assert_eq!(before.changes(&before), "none");
    let after = Picture {
        pointer: Vec::new(),
        rest: vec![solid(canvas, 0, 1.0), solid(canvas, 30, 0.5)],
    };
    assert_eq!(after.changes(&before), "solid:moved:10x10+30+0");
}

#[test]
fn a_pointer_that_alone_moved_is_told_apart() {
    let (window, cursor) = (Id::new(), Id::new());
    let before = Picture {
        pointer: vec![solid(cursor, 0, 1.0)],
        rest: vec![solid(window, 0, 1.0)],
    };
    let moved = Picture {
        pointer: vec![solid(cursor, 3, 1.0)],
        rest: vec![solid(window, 0, 1.0)],
    };
    assert!(moved.pointer_only(&before));
    let both = Picture {
        pointer: vec![solid(cursor, 3, 1.0)],
        rest: vec![solid(window, 1, 1.0)],
    };
    assert!(!both.pointer_only(&before));
    assert!(!before.pointer_only(&before));
}

#[test]
fn matches_painted_and_fill_from_reuse_capacity_without_allocating_on_unchanged() {
    let (cursor, window) = (Id::new(), Id::new());
    let painted = Painted {
        elements: vec![solid(cursor, 0, 1.0), solid(window, 10, 0.5)],
        cursor: 0..1,
        wallpaper: 2,
    };
    let mut picture = Picture::default();
    assert!(!picture.matches_painted(&painted));
    picture.fill_from(&painted);
    assert!(picture.matches_painted(&painted));

    let moved_cursor = Painted {
        elements: vec![solid(cursor, 4, 1.0), solid(window, 10, 0.5)],
        cursor: 0..1,
        wallpaper: 2,
    };
    assert!(!picture.matches_painted(&moved_cursor));

    let pointer_cap = picture.pointer.capacity();
    let rest_cap = picture.rest.capacity();
    picture.clear();
    assert!(picture.pointer.is_empty() && picture.rest.is_empty());
    assert_eq!(picture.pointer.capacity(), pointer_cap);
    assert_eq!(picture.rest.capacity(), rest_cap);
    picture.fill_from(&moved_cursor);
    assert!(picture.matches_painted(&moved_cursor));
    assert_eq!(picture.pointer.capacity(), pointer_cap);
    assert_eq!(picture.rest.capacity(), rest_cap);
}
