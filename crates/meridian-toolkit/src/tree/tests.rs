use meridian_style::{Choices, Style};

use super::Shown;
use crate::{
    draw::drawn,
    input::id_of,
    view::{Axis, View, entry, label, scroll},
};

fn contacts(failed: bool) -> View<()> {
    let banner = failed.then(|| crate::row![label("The contacts could not be read")]);
    crate::column![
        ..banner,
        crate::row![entry("Ann")],
        scroll(Axis::Down, crate::column![label("Ann"), label("Bob")]),
    ]
    .into()
}

fn offset(node: &super::Node<()>) -> Option<f32> {
    match &node.shown {
        Shown::Scroll(scrolled) => Some(scrolled.offset),
        _ => None,
    }
}

#[test]
fn a_banner_shown_over_a_field_and_a_list_leaves_them_their_focus_and_scroll_place() {
    let mut root = drawn(contacts(false), 200.0, 100.0);
    let field = id_of(&root.children[0].children[0]).expect("the field is drawn");
    let list = id_of(&root.children[1]).expect("the list is drawn");
    root.children[0].children[0].touched.focused = true;
    if let Shown::Scroll(scrolled) = &mut root.children[1].shown {
        scrolled.offset = 40.0;
    }
    root.update(
        contacts(true).styled_in(&Style::new(Choices::default())),
        &mut Vec::new(),
    );
    let [banner, search, scrolled] = &root.children[..] else {
        unreachable!("a banner, a field and a list");
    };
    assert_eq!(id_of(&search.children[0]), Some(field));
    assert!(
        search.children[0].touched.focused,
        "the field keeps the focus"
    );
    assert!(
        !banner.children[0].touched.focused,
        "the banner takes nothing of the field"
    );
    assert_eq!(id_of(scrolled), Some(list));
    assert_eq!(offset(scrolled), Some(40.0), "the list keeps its place");
}

#[test]
fn view_and_node_size_do_not_grow_with_message_size() {
    assert_eq!(
        std::mem::size_of::<View<[u8; 1024]>>(),
        std::mem::size_of::<View<()>>()
    );
    assert_eq!(
        std::mem::size_of::<super::Node<[u8; 1024]>>(),
        std::mem::size_of::<super::Node<()>>()
    );
}

#[test]
fn deep_tree_with_large_message_builds_and_updates_on_small_stack() {
    #[derive(Clone)]
    struct Big(#[expect(dead_code, reason = "inflates message size")] [u8; 1024]);

    fn nested(depth: usize, text: &str) -> View<Big> {
        use crate::WidgetInput;
        let mut view: View<Big> = label(text).on_press(Big([0; 1024])).into();
        for _ in 0..depth {
            view = crate::column![view].into();
        }
        view
    }

    let handle = std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(|| {
            let mut gone = Vec::new();
            let mut root = super::Node::new(nested(64, "before"));
            root.update(nested(64, "after"), &mut gone);
            assert!(
                gone.is_empty(),
                "updating identical shape should drop no nodes"
            );
            let mut depth = 0;
            let mut cursor = &root;
            while let Some(child) = cursor.children.first() {
                assert_eq!(cursor.children.len(), 1);
                cursor = child;
                depth += 1;
            }
            assert_eq!(depth, 64);
            match &cursor.shown {
                Shown::Label(text) => assert_eq!(text.label.text, "after"),
                _ => panic!("expected updated leaf label at depth 64"),
            }
        })
        .expect("spawn thread");
    handle.join().expect("deep tree did not overflow stack");
}

#[test]
fn holds_tracks_solid_and_per_axis_expands_with_blocking() {
    use crate::{WidgetInput, WidgetLayout, view::empty};

    let plain = super::Node::<()>::new(crate::column![label("a"), empty()].into());
    assert!(!plain.holds.solid);
    assert_eq!(plain.holds.expands, [false, false]);
    assert!(plain.sums_cover());

    let nested_solid =
        super::Node::<()>::new(crate::column![crate::row![empty().input_region()]].into());
    assert!(nested_solid.holds.solid);
    assert!(nested_solid.children[0].holds.solid);
    assert!(nested_solid.sums_cover());

    let blocked_both = super::Node::<()>::new(crate::column![empty().expand()].no_expand().into());
    assert_eq!(blocked_both.holds.expands, [false, false]);
    assert_eq!(blocked_both.children[0].holds.expands, [true, true]);
    assert!(blocked_both.sums_cover());

    let width_only = super::Node::<()>::new(crate::column![empty().expand()].expand_width().into());
    assert_eq!(width_only.holds.expands, [true, false]);
    assert!(width_only.sums_cover());

    let height_only =
        super::Node::<()>::new(crate::column![empty().expand()].expand_height().into());
    assert_eq!(height_only.holds.expands, [false, true]);
    assert!(height_only.sums_cover());

    let mut alt = super::Node::<()>::new(crate::view::with_alternate(
        empty().no_expand(),
        crate::view::When::Below(500.0),
        empty().expand_width(),
    ));
    assert_eq!(alt.holds.expands, [true, false]);
    assert!(alt.sums_cover());
    alt.swap_shape();
    assert_eq!(alt.holds.expands, [true, false]);
    assert!(alt.sums_cover());
}

#[test]
fn ask_focus_keyed_and_reveal_keyed_match_keyed_root_node() {
    use crate::{Widget, view::Key};

    let key = Key::of(("pane-files", 1_u64, 1_usize));
    let mut root = super::Node::<()>::new(label("root").key(("pane-files", 1_u64, 1_usize)).into());
    assert!(
        root.ask_focus_keyed(key, true),
        "keyed root node must be focusable via ask_focus_keyed"
    );
    assert!(root.focus_asked && root.focus_typing && root.holds.asks);

    assert!(
        root.reveal_keyed(key, true),
        "keyed root node must be revealable via reveal_keyed"
    );
    assert!(root.revealed_centered && root.holds.seeks);
    assert!(root.sums_cover());
}
