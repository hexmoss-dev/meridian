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
