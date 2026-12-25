use super::*;

fn editing_with_moving(layout: Vec<(String, Size)>) -> Editing {
    Editing {
        on: true,
        moving: Some(Moving {
            id: "wifi".to_owned(),
            from: Placed::default(),
            by: (40.0, 0.0),
            at: (40.0, 0.0),
            layout,
            turning: None,
            gliding: false,
        }),
        ..Editing::default()
    }
}

#[test]
fn refused_drag_discards_in_progress_layout_without_persisting() {
    let moved_layout = vec![
        ("bluetooth".to_owned(), Size::Small),
        ("wifi".to_owned(), Size::Small),
    ];

    let mut refused = editing_with_moving(moved_layout.clone());
    assert_eq!(
        refused.finish_drag(DragPhase::Refused),
        None,
        "a refused control-center tile drag must discard its uncommitted layout"
    );
    assert!(refused.moving.is_none());

    let mut ended = editing_with_moving(moved_layout.clone());
    assert_eq!(ended.finish_drag(DragPhase::Ended), Some(moved_layout));
    assert!(ended.moving.is_none());
}
