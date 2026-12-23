use super::*;

#[test]
fn read_only_kept_ignores_mutations_without_starting_writer() {
    let kept = Kept::new(true);
    kept.set_mode(Orientation::Landscape, Mode::Floating);
    kept.set_extra_keys(true);
    kept.keep_word("secret");
    assert!(kept.writer.borrow().is_none());
}
