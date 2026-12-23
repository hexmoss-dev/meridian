use super::*;
use crate::compositor::test_surfaces::SurfaceTree;

fn set_current(surface: &WlSurface, content: Type) {
    with_states(surface, |states| {
        states.cached_state.get::<Content>().current().0 = content;
    });
}

#[test]
fn window_content_reads_root_and_subsurfaces_without_reentrant_lock() {
    let tree = SurfaceTree::new();
    let root = tree.surface();
    assert_eq!(window_content(&root), Type::None);

    set_current(&root, Type::Photo);
    assert_eq!(window_content(&root), Type::Photo);

    set_current(&root, Type::Video);
    assert_eq!(window_content(&root), Type::Video);

    let video_child = tree.subsurface(&root);
    set_current(&root, Type::None);
    set_current(&video_child, Type::Video);
    assert_eq!(window_content(&root), Type::Video);

    let game_child = tree.subsurface(&video_child);
    set_current(&game_child, Type::Game);
    assert_eq!(window_content(&root), Type::Game);

    set_current(&root, Type::Game);
    set_current(&game_child, Type::Video);
    assert_eq!(window_content(&root), Type::Game);
}
