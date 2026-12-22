mod culling;
mod tracking;

use super::*;
use crate::scene::{
    Draw,
    tests::{Picture, rect},
};

const SIZE: (i32, i32) = (100, 100);

const CLEAR: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

fn solid(id: Id, geometry: Rect, color: f32) -> Element<Picture> {
    Element::new(id, geometry, Draw::Solid([color, 0.0, 0.0, 1.0]))
}

fn opaque(mut element: Element<Picture>) -> Element<Picture> {
    element.opaque = vec![element.geometry];
    element
}

fn frame(tracker: &mut Tracker<Picture>, elements: &[Element<Picture>]) -> Vec<Rect> {
    tracker
        .frame(elements.to_vec(), Size::from(SIZE), 1, CLEAR)
        .damage
}

fn whole() -> Vec<Rect> {
    vec![rect(0, 0, 100, 100)]
}
