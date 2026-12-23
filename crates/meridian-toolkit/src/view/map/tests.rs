use std::{cell::Cell, rc::Rc};

use crate::{
    WidgetInput,
    tree::Node,
    view::{View, empty, memo},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct InnerMsg(u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OuterMsg {
    First(InnerMsg),
    Second(InnerMsg),
    Row(usize, InnerMsg),
}

struct MemoInput {
    id: u32,
    builds: Rc<Cell<usize>>,
}

impl PartialEq for MemoInput {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

fn build_inner(input: &MemoInput) -> View<InnerMsg> {
    input.builds.set(input.builds.get() + 1);
    empty().on_press(InnerMsg(input.id))
}

#[test]
fn mapped_memo_caches_zst_and_invalidates_capturing_or_changed_mapper() {
    let press_msg = |node: &Node<OuterMsg>| node.children[0].handlers.get().and_then(|h| h.press);
    let builds = Rc::new(Cell::new(0_usize));
    let input = || MemoInput {
        id: 1,
        builds: Rc::clone(&builds),
    };
    let mut gone = Vec::new();

    let mut node = Node::new(memo(input(), build_inner).mapped_fn(OuterMsg::First));
    assert_eq!(builds.get(), 1);
    assert_eq!(press_msg(&node), Some(OuterMsg::First(InnerMsg(1))));

    // Same ZST mapper hits the memo cache.
    node.update(
        memo(input(), build_inner).mapped_fn(OuterMsg::First),
        &mut gone,
    );
    assert_eq!(builds.get(), 1);
    assert_eq!(press_msg(&node), Some(OuterMsg::First(InnerMsg(1))));

    // Switching to a different ZST mapper invalidates the cache.
    node.update(
        memo(input(), build_inner).mapped_fn(OuterMsg::Second),
        &mut gone,
    );
    assert_eq!(builds.get(), 2);
    assert_eq!(press_msg(&node), Some(OuterMsg::Second(InnerMsg(1))));

    // Capturing closures invalidate on every update so captured state stays current.
    let row = 7_usize;
    node.update(
        memo(input(), build_inner).mapped_fn(move |msg| OuterMsg::Row(row, msg)),
        &mut gone,
    );
    assert_eq!(builds.get(), 3);
    assert_eq!(press_msg(&node), Some(OuterMsg::Row(7, InnerMsg(1))));

    let row = 8_usize;
    node.update(
        memo(input(), build_inner).mapped_fn(move |msg| OuterMsg::Row(row, msg)),
        &mut gone,
    );
    assert_eq!(builds.get(), 4);
    assert_eq!(press_msg(&node), Some(OuterMsg::Row(8, InnerMsg(1))));
}
