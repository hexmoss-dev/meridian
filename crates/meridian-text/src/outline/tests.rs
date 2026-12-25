use crate::{Font, Set, Typesetter, outline_segments};

#[test]
fn outline_segments_extracts_finite_non_horizontal_edges_for_text() {
    let mut typesetter = Typesetter::default();
    let set = typesetter.set_styled("A1", &Font::HEADING.pixel_size(24.0), None, &[]);
    let lines = outline_segments(&set);
    assert!(!lines.is_empty(), "expected outline edges for shaped text");
    for edge in &lines {
        assert!(edge.iter().all(|coord| coord.is_finite()), "edge: {edge:?}");
        assert!(
            (edge[1] - edge[3]).abs() > f32::EPSILON,
            "horizontal edge omitted: {edge:?}"
        );
    }
}

#[test]
fn outline_segments_returns_empty_for_empty_set() {
    assert_eq!(outline_segments(&Set::default()), Vec::<[f32; 4]>::new());
}
