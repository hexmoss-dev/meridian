use super::*;

#[derive(Debug, Default, PartialEq)]
struct Counted(Vec<u32>);

impl Cacheable for Counted {
    fn commit(&mut self) -> Self {
        Self(std::mem::take(&mut self.0))
    }

    fn merge_into(self, into: &mut Self) {
        into.0.extend(self.0);
    }
}

#[test]
fn commits_apply_in_order_up_to_the_one_asked() {
    let mut state = CachedState::<Counted>::default();
    for (id, value) in [(1, 10), (2, 20), (3, 30)] {
        state.pending().0.push(value);
        state.commit(id);
    }
    state.apply(2);
    assert_eq!(state.current().0, [10, 20]);
    state.apply(3);
    assert_eq!(state.current().0, [10, 20, 30]);
    assert_eq!(state.pending().0, [] as [u32; 0]);
}
