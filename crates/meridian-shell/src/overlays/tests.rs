use std::{cell::Cell, rc::Rc};

use super::Overlays;

#[test]
fn opening_one_closes_the_other() {
    let overlays = Overlays::default();
    let closed = Rc::new(Cell::new(0));
    let counted = Rc::clone(&closed);
    overlays.opening("apps", move || counted.set(counted.get() + 1));
    overlays.opening("apps", || {});
    assert_eq!(closed.get(), 0, "the same one again");
    let counted = Rc::clone(&closed);
    overlays.opening("clipboard", move || counted.set(counted.get() + 1));
    overlays.opening("emoji", || {});
    assert_eq!(closed.get(), 1);
    overlays.closed("emoji");
    overlays.opening("apps", || {});
    assert_eq!(closed.get(), 1, "none open to close");
}
