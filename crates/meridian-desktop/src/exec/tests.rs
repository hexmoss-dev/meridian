use super::*;

fn words(exec: &str) -> Vec<String> {
    split(exec).unwrap()
}

fn read(exec: &str) -> Vec<Word> {
    super::words(exec).unwrap()
}

fn fields() -> Fields<'static> {
    Fields {
        icon: Some("editor"),
        name: "Editor",
        location: Path::new("/usr/share/applications/editor.desktop"),
    }
}

#[test]
fn a_command_line_is_split_as_quoted() {
    assert_eq!(
        words("editor --new-window %U"),
        ["editor", "--new-window", "%U"]
    );
    assert_eq!(
        words(r#""/opt/My App/run" "say \"hi\" \$HOME \\ \`x\`" a"#),
        ["/opt/My App/run", r#"say "hi" $HOME \ `x`"#, "a"]
    );
    assert_eq!(words("  spaced   out  "), ["spaced", "out"]);
    assert_eq!(words(r#"empty "" quoted"#), ["empty", "", "quoted"]);
    assert_eq!(
        words(r#"sh -c 'echo "$1" >> a\b' x"#),
        ["sh", "-c", r#"echo "$1" >> a\b"#, "x"]
    );
    assert_eq!(split(r#"open "quote"#), None);
    assert_eq!(split("open 'quote"), None);
}

#[test]
fn field_codes_are_filled_in() {
    let file = Target::Path(PathBuf::from("/home/someone/a b.txt"));
    let web = Target::Uri("https://example.org/x".to_owned());
    assert_eq!(
        commands(
            &read("editor %i --title=%c %U"),
            &[file.clone(), web.clone()],
            fields()
        ),
        [vec![
            "editor",
            "--icon",
            "editor",
            "--title=Editor",
            "file:///home/someone/a%20b.txt",
            "https://example.org/x"
        ]]
    );
    // Files only: an address that is no local file is left out.
    assert_eq!(
        commands(&read("editor %F"), &[file.clone(), web], fields()),
        [vec!["editor", "/home/someone/a b.txt"]]
    );
    // One target a command, when it takes one.
    let other = Target::Uri("file:///tmp/c%23.txt".to_owned());
    assert_eq!(
        commands(&read("editor --open=%f"), &[file, other], fields()),
        [
            vec!["editor", "--open=/home/someone/a b.txt"],
            vec!["editor", "--open=/tmp/c#.txt"]
        ]
    );
    assert_eq!(
        commands(&read("editor %f %k 100%% %d"), &[], fields()),
        [vec![
            "editor",
            "/usr/share/applications/editor.desktop",
            "100%"
        ]]
    );
}

#[test]
fn paths_and_addresses_turn_into_each_other() {
    let path = Path::new("/tmp/ä #1?.txt");
    let uri = uri_of_path(path);
    assert_eq!(uri, "file:///tmp/%C3%A4%20%231%3F.txt");
    assert_eq!(path_of_uri(&uri).as_deref(), Some(path));
    assert_eq!(
        path_of_uri("file://localhost/etc/hosts").as_deref(),
        Some(Path::new("/etc/hosts"))
    );
    assert_eq!(path_of_uri("https://example.org/"), None);
    assert_eq!(
        Target::of_argument("file:///tmp/a%20b"),
        Target::Path(PathBuf::from("/tmp/a b"))
    );
    assert_eq!(
        Target::of_argument("/tmp/a:b"),
        Target::Path(PathBuf::from("/tmp/a:b"))
    );
    assert_eq!(
        Target::of_argument("trash:///"),
        Target::Uri("trash:///".to_owned())
    );
    assert_eq!(
        Target::of_argument("a b/c:d"),
        Target::Path(std::env::current_dir().unwrap().join("a b/c:d"))
    );
    assert_eq!(
        Target::of_argument_in("sub/file.torrent", Some(Path::new("/tmp/downloads"))),
        Target::Path(PathBuf::from("/tmp/downloads/sub/file.torrent"))
    );
    assert_eq!(
        Target::of_argument_in("sub/file.torrent", None),
        Target::Path(PathBuf::from("sub/file.torrent"))
    );
    assert_eq!(
        Target::of_argument_in("magnet:?xt=urn:btih:abc", Some(Path::new("/tmp/downloads"))),
        Target::Uri("magnet:?xt=urn:btih:abc".to_owned())
    );
    assert_eq!(path_of_uri("file://server/share"), None);
}

#[test]
fn quoted_direct_arguments_do_not_get_shell_quotes() {
    let file = Target::Path(PathBuf::from("/tmp/a b.txt"));
    assert_eq!(
        commands(&read(r#"app "%f""#), std::slice::from_ref(&file), fields()),
        [vec!["app", "/tmp/a b.txt"]]
    );
    assert_eq!(
        commands(&read(r#"app --title="%c""#), &[], fields()),
        [vec!["app", "--title=Editor"]]
    );
    let tricky = Target::Path(PathBuf::from("/tmp/$(id)"));
    assert_eq!(
        commands(
            &read(r#"sh -c 'open "$1"' _ "%f""#),
            std::slice::from_ref(&tricky),
            fields()
        ),
        [vec!["sh", "-c", r#"open "$1""#, "_", "/tmp/$(id)"]]
    );
}

#[test]
fn shell_script_preserves_surrounding_quotes() {
    let single = Target::Path(PathBuf::from("/tmp/a'b$(id)"));
    assert_eq!(
        commands(
            &read(r#"sh -c "open '%f'""#),
            std::slice::from_ref(&single),
            fields()
        ),
        [vec!["sh", "-c", r"open '/tmp/a'\''b$(id)'"]]
    );
    let double = Target::Path(PathBuf::from(r#"/tmp/a"b$c`d`"#));
    assert_eq!(
        commands(
            &read(r#"sh -c 'open "%f"'"#),
            std::slice::from_ref(&double),
            fields()
        ),
        [vec!["sh", "-c", r#"open "/tmp/a\"b\$c\`d\`""#]]
    );
    let cmd = Target::Path(PathBuf::from("/tmp/$(id)"));
    assert_eq!(
        commands(
            &read(r#"/bin/bash -lc "cat '%f'""#),
            std::slice::from_ref(&cmd),
            fields()
        ),
        [vec!["/bin/bash", "-lc", "cat '/tmp/$(id)'"]]
    );
    assert_eq!(
        commands(
            &read(r#"env FOO=1 sh -c "cat '%f'""#),
            std::slice::from_ref(&cmd),
            fields()
        ),
        [vec!["env", "FOO=1", "sh", "-c", "cat '/tmp/$(id)'"]]
    );
}

#[test]
fn path_of_uri_handles_case_insensitive_scheme_and_rejects_nul() {
    assert_eq!(
        path_of_uri("FILE:///tmp/hello%20world.txt"),
        Some(PathBuf::from("/tmp/hello world.txt"))
    );
    assert_eq!(
        path_of_uri("File://LOCALHOST/tmp/file%25.txt"),
        Some(PathBuf::from("/tmp/file%.txt"))
    );
    assert_eq!(path_of_uri("file:///tmp/bad%00name"), None);
    assert_eq!(path_of_uri("file://other-host/tmp/a"), None);
}

#[test]
fn shell_quoting_covers_env_flags_shell_options_double_dash_and_fish() {
    let target = [Target::Path(PathBuf::from("/tmp/a; id"))];
    for exec in [
        "sh -c -- 'open %f'",
        "env --unset=FOO -v -C/tmp sh -c 'open %f'",
        "env -uFOO --chdir=/tmp --null sh -c 'open %f'",
        "bash --rcfile /dev/null -c 'open %f'",
        "bash --init-file /dev/null -O extglob -c 'open %f'",
        "sh +o noglob -c 'open %f'",
        "fish -c 'open %f'",
    ] {
        let parsed = read(exec);
        let expanded = commands(&parsed, &target, fields());
        let script = expanded[0].last().expect("script argument");
        assert_eq!(
            script, "open '/tmp/a; id'",
            "{exec}: expected quoted script argument, got {:?}",
            expanded[0]
        );
    }
}

#[test]
fn shell_quoting_guards_subshell_backtick_and_ansi_c_quotes() {
    let subshell_target = [Target::Path(PathBuf::from("/tmp/a); id; echo (b"))];
    let subshell_words = read(r#"sh -c 'open "$(dirname %f)"'"#);
    assert_eq!(
        commands(&subshell_words, &subshell_target, fields()),
        [vec![
            "sh",
            "-c",
            r#"open "$(dirname '/tmp/a); id; echo (b')""#,
        ]]
    );

    let backtick_target = [Target::Path(PathBuf::from("/tmp/a`; id; echo `b"))];
    let backtick_words = read(r#"sh -c 'open "`dirname %f`"'"#);
    assert_eq!(
        commands(&backtick_words, &backtick_target, fields()),
        [vec![
            "sh",
            "-c",
            r#"open "`dirname '/tmp/a`; id; echo `b'`""#,
        ]]
    );

    let ansi_target = [Target::Path(PathBuf::from("\\';id #\n\r\0"))];
    let ansi_words = read(r#"bash -c "open $'%f'""#);
    assert_eq!(
        commands(&ansi_words, &ansi_target, fields()),
        [vec!["bash", "-c", r"open $'\\\';id #\n\r\0'"]]
    );

    let split_target = [Target::Path(PathBuf::from("/tmp/a; id"))];
    let split_words = read(r#"env -S "sh -c 'open %f'""#);
    assert_eq!(
        commands(&split_words, &split_target, fields()),
        [vec![
            "env",
            "-S",
            r#"'sh' '-c' 'open '"'"'/tmp/a; id'"'"''"#
        ]]
    );
}
