use std::collections::VecDeque;

use super::*;

#[test]
fn destroying_active_x11_drag_source_emits_drag_gone() {
    let mut dnd = Dnd {
        drop: 1,
        shown: false,
        offering: None,
        taking: Some(Taking {
            source: 42,
            version: VERSION,
            time: None,
            rather: None,
            dropped: false,
            wayland: Ending::Going,
            reads: VecDeque::new(),
        }),
        status: Some(DragAction::Copy),
    };

    let event = dnd.window_destroyed(42);
    assert!(
        matches!(event, Some(WmEvent::DragGone)),
        "destroying the active XDND source window must emit DragGone, got {event:?}"
    );
    assert!(dnd.taking.is_none());
    assert!(dnd.status.is_none());
}
