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

#[test]
fn cyclic_and_excessively_deep_splices_are_rejected() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a.glsl"), "//_B_\n").unwrap();
    fs::write(dir.path().join("b.glsl"), "//_A_\n").unwrap();
    let sources = Sources {
        dirs: &[dir.path()],
        values: &[],
    };
    assert!(
        matches!(
            sources.spliced("a.glsl"),
            Err(ShaderError::NotCarried { .. })
        ),
        "cyclic splice must fail with ShaderError instead of overflowing the stack"
    );

    let chain = tempfile::tempdir().unwrap();
    for depth in 0..=MAX_SPLICE_DEPTH {
        let cur = (b'a' + depth as u8) as char;
        let next = (b'A' + (depth + 1) as u8) as char;
        let name = format!("step_{cur}.glsl");
        fs::write(chain.path().join(name), format!("//_STEP_{next}_\n")).unwrap();
    }
    let last = (b'a' + (MAX_SPLICE_DEPTH + 1) as u8) as char;
    fs::write(chain.path().join(format!("step_{last}.glsl")), "done\n").unwrap();
    let chain_sources = Sources {
        dirs: &[chain.path()],
        values: &[],
    };
    assert!(
        matches!(
            chain_sources.spliced("step_a.glsl"),
            Err(ShaderError::NotCarried { .. })
        ),
        "deeply nested splice past MAX_SPLICE_DEPTH must fail cleanly"
    );
}
