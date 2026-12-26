use super::*;
use crate::{
    keys::Placed,
    layout::{Control, Key},
};

fn word_field() -> Field {
    Field {
        active: true,
        words: true,
        ..Field::default()
    }
}

#[test]
fn glide_fence_rejects_canceled_locked_secret_and_other_page_commits() {
    let mut fence = GlideFence::default();
    let generation = fence.start();
    let field = word_field();

    assert!(fence.accepts(generation, Shown::Keys, Page::Letters, &field, false));
    assert!(
        !fence.accepts(generation, Shown::Keys, Page::Letters, &field, true),
        "glided word must not commit while locked or on login screen"
    );
    assert!(
        !fence.accepts(
            generation,
            Shown::Keys,
            Page::Letters,
            &Field {
                secret: true,
                ..field.clone()
            },
            false,
        ),
        "glided word must not commit into a secret field"
    );
    assert!(
        !fence.accepts(
            generation,
            Shown::Keys,
            Page::Letters,
            &Field {
                words: false,
                ..field.clone()
            },
            false,
        ),
        "glided word must not commit into a non-word field"
    );
    assert!(
        !fence.accepts(generation, Shown::Keys, Page::Numbers, &field, false),
        "glided word must not commit after switching off Letters page"
    );
    assert!(
        !fence.accepts(generation, Shown::Emoji, Page::Letters, &field, false),
        "glided word must not commit while showing Emoji/Clipboard"
    );

    fence.cancel();
    assert!(
        !fence.accepts(generation, Shown::Keys, Page::Letters, &field, false),
        "canceled in-flight glide generation must be rejected"
    );
}

#[test]
fn valid_fallback_letter_rejects_non_letter_and_out_of_bounds_indices() {
    let grid = Grid {
        keys: vec![
            Placed {
                key: Key::new(Action::Enter, 4),
                column: 0,
                span: 4,
                row: 0,
            },
            Placed {
                key: Key::new(
                    Action::Text {
                        plain: "a".to_owned(),
                        shifted: "A".to_owned(),
                    },
                    4,
                ),
                column: 4,
                span: 4,
                row: 0,
            },
            Placed {
                key: Key::new(Action::Control(Control::Delete), 4),
                column: 8,
                span: 4,
                row: 0,
            },
        ],
        columns: 12,
        rows: 1,
        size: (300.0, 50.0),
    };
    assert_eq!(valid_fallback_letter(&grid, Some(0)), None);
    assert_eq!(valid_fallback_letter(&grid, Some(1)), Some(1));
    assert_eq!(valid_fallback_letter(&grid, Some(2)), None);
    assert_eq!(valid_fallback_letter(&grid, Some(99)), None);
    assert_eq!(valid_fallback_letter(&grid, None), None);
}
