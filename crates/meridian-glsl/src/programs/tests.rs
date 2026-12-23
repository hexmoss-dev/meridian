use super::*;

#[test]
fn pieces_are_spliced_where_marked_and_in_each_other() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    fs::write(
        first.path().join("main.frag"),
        "a\n  //_OUTER_\n//_NONE_\nb\n",
    )
    .unwrap();
    fs::write(second.path().join("outer.glsl"), "outer\n//_INNER_\n").unwrap();
    fs::write(second.path().join("inner.glsl"), "inner\n").unwrap();
    fs::write(first.path().join("inner.glsl"), "inner first\n").unwrap();
    let sources = Sources {
        dirs: &[first.path(), second.path()],
        values: &[],
    };
    assert_eq!(
        sources.spliced("main.frag").unwrap(),
        "a\n  outer\ninner first\n\n\n//_NONE_\nb\n"
    );
}
