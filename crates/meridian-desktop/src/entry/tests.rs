use super::*;

fn entry(text: &str) -> DesktopEntry {
    DesktopEntry::of(
        "org.example.Editor.desktop",
        Path::new("/usr/share/applications/org.example.Editor.desktop"),
        KeyFile::parse(text),
    )
    .unwrap()
}

fn desktops(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

#[test]
fn an_entry_tells_its_keys_and_actions() {
    let editor = entry(
        "[Desktop Entry]\nType=Application\nName=Editor\nIcon=editor\n\
             Exec=editor %U\nCategories=Utility;TextEditor;\nMimeType=text/plain;\n\
             Actions=new;missing;\nStartupWMClass=Editor\n\
             [Desktop Action new]\nName=New Window\nExec=editor --new-window\n",
    );
    assert_eq!(editor.app_id(), "org.example.Editor");
    assert_eq!(editor.kind().as_deref(), Some("Application"));
    assert_eq!(editor.categories(), ["Utility", "TextEditor"]);
    assert_eq!(editor.mime_types(), ["text/plain"]);
    assert_eq!(editor.startup_wm_class().as_deref(), Some("Editor"));
    assert_eq!(editor.icon(), Some(Icon::Named("editor".to_owned())));
    assert_eq!(editor.program().as_deref(), Some("editor"));
    assert_eq!(Icon::of("editor.png"), Icon::Named("editor".to_owned()));
    assert_eq!(
        Icon::of("/opt/editor/icon.png"),
        Icon::File(PathBuf::from("/opt/editor/icon.png"))
    );
    let actions = editor.actions();
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].name, "New Window");
    assert_eq!(
        editor.action_commands(&actions[0]),
        Some(vec![vec!["editor".to_owned(), "--new-window".to_owned()]])
    );
    assert_eq!(
        editor.commands(&[Target::Path(PathBuf::from("/tmp/a"))]),
        Some(vec![vec!["editor".to_owned(), "file:///tmp/a".to_owned()]])
    );
}

#[test]
fn the_first_desktop_named_decides_where_it_shows() {
    let only = entry("[Desktop Entry]\nOnlyShowIn=Meridian;Other;\n");
    let not = entry("[Desktop Entry]\nNotShowIn=Other;\n");
    let both = entry("[Desktop Entry]\nOnlyShowIn=Meridian;\nNotShowIn=Other;\n");
    assert!(only.shown_in(&desktops(&["Meridian"])));
    assert!(!only.shown_in(&desktops(&["Third"])));
    assert!(!only.shown_in(&[]));
    assert!(!not.shown_in(&desktops(&["Other", "Meridian"])));
    assert!(not.shown_in(&desktops(&["Meridian"])));
    assert!(both.shown_in(&desktops(&["Meridian", "Other"])));
    assert!(!both.shown_in(&desktops(&["Other", "Meridian"])));
}

#[test]
fn hidden_undisplayed_and_missing_programs_do_not_show() {
    let on = desktops(&["Meridian"]);
    assert!(entry("[Desktop Entry]\nTryExec=sh\n").shows_on(&on));
    assert!(!entry("[Desktop Entry]\nTryExec=no-such-program-here\n").shows_on(&on));
    assert!(!entry("[Desktop Entry]\nTryExec=/no/such/program\n").shows_on(&on));
    assert!(!entry("[Desktop Entry]\nNoDisplay=true\n").shows_on(&on));
    assert!(!entry("[Desktop Entry]\nHidden=true\n").shows_on(&on));
    assert!(find_program("sh").is_some());
}

fn run(exec: &str, target: &Path) -> Vec<Vec<String>> {
    entry(&format!(
        "[Desktop Entry]\nType=Application\nName=Viewer\nExec={exec}\n"
    ))
    .commands(&[Target::Path(target.to_owned())])
    .unwrap()
}

#[test]
fn a_name_filled_in_a_shell_s_quotes_stays_one_word_of_it() {
    let target = Path::new("/tmp/a'b$(touch x)");
    let quoted = r"cat '/tmp/a'\''b$(touch x)'";
    assert_eq!(run(r#"sh -c "cat %f""#, target), [["sh", "-c", quoted]]);
    assert_eq!(run("sh -c 'cat %f'", target), [["sh", "-c", quoted]]);
    assert_eq!(
        run("foo --file=%f", target),
        [["foo", "--file=/tmp/a'b$(touch x)"]]
    );
}

#[test]
fn a_shell_handed_a_name_does_not_run_what_it_holds() {
    let folder = tempfile::tempdir().unwrap();
    let ran = folder.path().join("ran");
    let target = PathBuf::from(format!("/tmp/a'b$(touch {})", ran.display()));
    let commands = run(r#"sh -c "printf %%s %f""#, &target);
    let [command] = commands.as_slice() else {
        panic!("one command: {commands:?}");
    };
    let output = std::process::Command::new(&command[0])
        .args(&command[1..])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, target.as_os_str().as_encoded_bytes());
    assert!(!ran.exists(), "the name ran");
}

#[test]
fn a_shell_with_quoted_field_codes_does_not_run_what_a_name_holds() {
    let folder = tempfile::tempdir().unwrap();
    let ran = folder.path().join("ran");
    let single_target = PathBuf::from(format!("/tmp/a'b$(touch {})", ran.display()));
    let double_target = PathBuf::from(format!(
        r#"/tmp/a"b\c$(touch {})`touch {}`$HOME"#,
        ran.display(),
        ran.display()
    ));
    for (exec, target) in [
        (r#"sh -c "printf %%s '%f'""#, &single_target),
        (r#"sh -c 'printf %%s "%f"'"#, &double_target),
    ] {
        let commands = run(exec, target);
        let [command] = commands.as_slice() else {
            panic!("one command: {commands:?}");
        };
        let output = std::process::Command::new(&command[0])
            .args(&command[1..])
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(output.stdout, target.as_os_str().as_encoded_bytes());
        assert!(!ran.exists(), "the name ran for {exec}");
    }
}

#[test]
fn notification_icon_parses_paths_file_uris_names_and_fallbacks() {
    assert_eq!(
        Icon::from_notification(""),
        Icon::Named(Icon::NOTIFICATION_FALLBACK.to_owned())
    );
    assert_eq!(
        Icon::from_notification("mail-unread"),
        Icon::Named("mail-unread".to_owned())
    );
    assert_eq!(
        Icon::from_notification("/usr/share/pixmaps/app.png"),
        Icon::File(PathBuf::from("/usr/share/pixmaps/app.png"))
    );
    assert_eq!(
        Icon::from_notification("file:///tmp/my%20icon.png"),
        Icon::File(PathBuf::from("/tmp/my icon.png"))
    );
    assert_eq!(
        Icon::from_notification("FILE:///tmp/upper.png"),
        Icon::File(PathBuf::from("/tmp/upper.png"))
    );
    assert_eq!(
        Icon::from_notification("file://remote-host/tmp/icon.png"),
        Icon::Named(Icon::NOTIFICATION_FALLBACK.to_owned())
    );
}

#[test]
fn startup_window_mode_and_launch_args_round_trip() {
    assert_eq!(
        StartupWindowMode::parse("minimized"),
        StartupWindowMode::Minimized
    );
    assert_eq!(
        StartupWindowMode::parse("TRUE"),
        StartupWindowMode::Minimized
    );
    assert_eq!(
        StartupWindowMode::parse(" hidden "),
        StartupWindowMode::Hidden
    );
    assert_eq!(StartupWindowMode::parse("false"), StartupWindowMode::Normal);
    assert_eq!(
        StartupWindowMode::parse("normal"),
        StartupWindowMode::Normal
    );

    let mut file = KeyFile::parse("[Desktop Entry]\nType=Application\nName=Chat\nExec=chat\n");
    set_startup_window_mode(&mut file, StartupWindowMode::Hidden);
    set_launch_args(&mut file, r#" --tray "with space" "#);
    let parsed = DesktopEntry::of(
        "org.example.Chat.desktop",
        Path::new("/tmp/org.example.Chat.desktop"),
        KeyFile::parse(&file.to_string()),
    )
    .unwrap();
    assert_eq!(parsed.startup_window_mode(), StartupWindowMode::Hidden);
    assert_eq!(
        parsed.launch_args().as_deref(),
        Some(r#"--tray "with space""#)
    );
    assert_eq!(
        parsed.launch_args_split(),
        Some(vec!["--tray".to_owned(), "with space".to_owned()])
    );

    set_startup_window_mode(&mut file, StartupWindowMode::Normal);
    set_launch_args(&mut file, "   ");
    let cleared = file.to_string();
    assert!(!cleared.contains(START_IN_BACKGROUND_KEY));
    assert!(!cleared.contains(LAUNCH_ARGS_KEY));
}
