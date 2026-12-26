use std::process::Command;

use super::*;

fn run(folder: &Path, args: &[&str]) {
    let status = Command::new("git")
        .args(["-c", "user.name=A", "-c", "user.email=a@example.org"])
        .args(args)
        .current_dir(folder)
        .status()
        .expect("git runs");
    assert!(status.success(), "git {args:?}");
}

fn commit(repository: &Path, name: &str) {
    std::fs::write(
        repository.join("applet.ini"),
        format!("[Applet]\nId=someone/x\nName={name}\nExec=run\n"),
    )
    .expect("the manifest");
    run(repository, &["add", "."]);
    run(repository, &["commit", "--quiet", "-m", name]);
}

#[test]
fn a_repository_cloned_checked_out_and_updated() {
    let folder = tempfile::tempdir().expect("a folder");
    let origin = folder.path().join("origin");
    std::fs::create_dir(&origin).expect("the origin");
    run(&origin, &["init", "--quiet"]);
    commit(&origin, "First");
    let clone_into = folder.path().join("clone");
    let first =
        zbus::block_on(clone(origin.to_str().expect("a path"), &clone_into)).expect("a clone");
    assert_eq!(head(&clone_into).as_deref(), Some(first.as_str()));
    assert_eq!(
        zbus::block_on(fetch(&clone_into)).expect("a fetch"),
        Update::default()
    );

    let approved = folder.path().join("checkouts").join(&first);
    zbus::block_on(check_out(&clone_into, &first, &approved)).expect("a checkout");
    let manifest = program::Manifest::read(&approved).expect("its manifest");
    assert_eq!(manifest.name, "First");

    commit(&origin, "Second");
    let new = zbus::block_on(fetch(&clone_into)).expect("a fetch").commits;
    assert_eq!(new.len(), 1);
    assert_eq!(new[0].subject, "Second");
    assert_eq!(head(&clone_into).as_deref(), Some(first.as_str()));
    zbus::block_on(move_to(&clone_into, &new[0].id)).expect("the update");
    assert_eq!(head(&clone_into).as_deref(), Some(new[0].id.as_str()));
    assert_eq!(
        program::Manifest::read(&approved)
            .expect("its manifest")
            .name,
        "First"
    );
}

#[test]
fn a_link_in_a_repository_is_checked_out_as_a_file() {
    let folder = tempfile::tempdir().expect("a folder");
    let origin = folder.path().join("origin");
    std::fs::create_dir(&origin).expect("the origin");
    run(&origin, &["init", "--quiet"]);
    std::os::unix::fs::symlink("/bin/true", origin.join("run")).expect("a link");
    commit(&origin, "Linked");
    let clone_into = folder.path().join("clone");
    let first =
        zbus::block_on(clone(origin.to_str().expect("a path"), &clone_into)).expect("a clone");
    let approved = folder.path().join("checkouts").join(&first);
    zbus::block_on(check_out(&clone_into, &first, &approved)).expect("a checkout");
    for checked_out in [clone_into.join("run"), approved.join("run")] {
        let kind = std::fs::symlink_metadata(&checked_out).expect("the program");
        assert!(kind.is_file(), "{}", checked_out.display());
    }
}

#[test]
fn an_update_tells_what_it_changes() {
    use std::os::unix::fs::PermissionsExt;

    let folder = tempfile::tempdir().expect("a folder");
    let origin = folder.path().join("origin");
    std::fs::create_dir(&origin).expect("the origin");
    run(&origin, &["init", "--quiet"]);
    std::fs::write(origin.join("run"), "#!/bin/sh\n").expect("the program");
    std::fs::set_permissions(origin.join("run"), std::fs::Permissions::from_mode(0o755))
        .expect("its mode");
    commit(&origin, "First");
    let clone_into = folder.path().join("clone");
    zbus::block_on(clone(origin.to_str().expect("a path"), &clone_into)).expect("a clone");

    std::fs::write(origin.join("run"), "#!/bin/sh\necho\necho\n").expect("the program");
    std::fs::write(origin.join("logo.png"), [0, 159, 146, 150]).expect("a picture");
    std::fs::write(origin.join("README"), "Weather\n").expect("a readme");
    run(&origin, &["add", "."]);
    run(
        &origin,
        &["commit", "--quiet", "-m", "Faster \u{202E}txt.exe\u{1b}[2J"],
    );
    let update = zbus::block_on(fetch(&clone_into)).expect("a fetch");
    assert_eq!(update.commits[0].subject, "Faster txt.exe[2J");
    let file = |path: &str, lines, kind| ChangedFile {
        path: path.to_owned(),
        lines,
        kind,
    };
    assert_eq!(
        update.files,
        [
            file("run", Some((2, 0)), FileKind::Program),
            file("README", Some((1, 0)), FileKind::Other),
            file("logo.png", None, FileKind::Other),
        ]
    );
    assert!(!update.rewritten);
    let newest = &update.commits[0].id;
    let changes = zbus::block_on(changes(&clone_into, newest)).expect("the changes");
    assert!(changes.contains("+Weather"), "{changes}");

    zbus::block_on(move_to(&clone_into, newest)).expect("the update");
    commit(&origin, "Second");
    run(
        &origin,
        &["commit", "--quiet", "--amend", "-m", "Second, again"],
    );
    run(&origin, &["reset", "--quiet", "--hard", "HEAD~2"]);
    commit(&origin, "Third");
    let update = zbus::block_on(fetch(&clone_into)).expect("a fetch");
    assert_eq!(
        update.files[0],
        file("applet.ini", Some((1, 1)), FileKind::Manifest)
    );
    assert!(update.rewritten);
}

#[test]
fn git_runs_no_hook_or_monitor_it_is_set_to() {
    use std::os::unix::fs::PermissionsExt;

    let folder = tempfile::tempdir().expect("a folder");
    let origin = folder.path().join("origin");
    std::fs::create_dir(&origin).expect("the origin");
    run(&origin, &["init", "--quiet"]);
    commit(&origin, "First");
    let clone_into = folder.path().join("clone");
    zbus::block_on(clone(origin.to_str().expect("a path"), &clone_into)).expect("a clone");
    commit(&origin, "Second");
    let new = zbus::block_on(fetch(&clone_into)).expect("a fetch").commits;

    let ran = folder.path().join("ran");
    let hooks = folder.path().join("hooks");
    std::fs::create_dir(&hooks).expect("the hooks");
    let monitor = folder.path().join("monitor");
    for (program, name) in [
        (hooks.join("post-checkout"), "hook"),
        (monitor.clone(), "monitor"),
    ] {
        std::fs::write(
            &program,
            format!("#!/bin/sh\necho {name} >> '{}'\n", ran.display()),
        )
        .expect("the program");
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
            .expect("its mode");
    }
    let (hooks, monitor) = (
        hooks.to_str().expect("a path"),
        monitor.to_str().expect("a path"),
    );
    run(&clone_into, &["config", "core.hooksPath", hooks]);
    run(&clone_into, &["config", "core.fsmonitor", monitor]);
    zbus::block_on(move_to(&clone_into, &new[0].id)).expect("the update");
    assert_eq!(std::fs::read_to_string(&ran).unwrap_or_default(), "");
}

#[test]
fn a_remote_that_never_answers_is_given_up() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("its address").port();
    let folder = tempfile::tempdir().expect("a folder");
    let into = folder.path().join("clone");
    let (sender, cloned) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let url = format!("http://127.0.0.1:{port}/applets");
        let _ = sender.send(zbus::block_on(clone(&url, &into)).is_err());
    });
    let given_up = cloned.recv_timeout(std::time::Duration::from_mins(1));
    assert_eq!(given_up.ok(), Some(true));
    drop(listener);
}

#[test]
fn a_name_or_commit_that_could_lead_out_of_its_folder_is_none() {
    for name in ["weather", "weather-2", "a.b_c"] {
        assert!(is_name(name), "{name}");
    }
    for name in ["", ".", "..", ".hidden", "a/b", "a b"] {
        assert!(!is_name(name), "{name}");
    }
    assert!(is_commit(&"a1".repeat(20)));
    assert!(is_commit(&"0f".repeat(32)));
    for commit in [
        "",
        "..",
        "a1b2",
        &"g".repeat(40),
        &format!("../{}", "a".repeat(37)),
    ] {
        assert!(!is_commit(commit), "{commit}");
    }
}

#[test]
fn a_repository_over_plain_http_or_git_is_unencrypted() {
    for url in [
        "http://example.org/a",
        "HTTP://example.org/a",
        "git://example.org/a",
    ] {
        assert!(is_unencrypted(url), "{url}");
    }
    for url in [
        "https://example.org/a",
        "ssh://example.org/a",
        "git@example.org:a",
        "/home/someone/a",
        "file:///home/someone/a",
    ] {
        assert!(!is_unencrypted(url), "{url}");
    }
}

#[test]
fn a_repository_that_is_not_there() {
    let folder = tempfile::tempdir().expect("a folder");
    let missing = folder.path().join("missing");
    let result = zbus::block_on(clone(
        missing.to_str().expect("a path"),
        &folder.path().join("clone"),
    ));
    assert!(result.is_err());
}

fn cloned_repo(root: &Path) -> (PathBuf, String) {
    let origin = root.join("origin");
    std::fs::create_dir(&origin).expect("the origin");
    run(&origin, &["init", "--quiet"]);
    commit(&origin, "First");
    let clone_into = root.join("clone");
    let first =
        zbus::block_on(clone(origin.to_str().expect("a path"), &clone_into)).expect("a clone");
    (clone_into, first)
}

#[test]
fn a_checkout_succeeds_when_another_process_populates_the_target_first() {
    use std::task::{Context, Waker};

    let folder = tempfile::tempdir().expect("a folder");
    let (clone_into, first) = cloned_repo(folder.path());
    let prebuilt = folder.path().join("prebuilt");
    zbus::block_on(check_out(&clone_into, &first, &prebuilt)).expect("prebuilt checkout");

    let checkouts = folder.path().join("checkouts");
    let approved = checkouts.join(&first);
    let mut checkout = std::pin::pin!(check_out(&clone_into, &first, &approved));
    let mut cx = Context::from_waker(Waker::noop());
    assert!(checkout.as_mut().poll(&mut cx).is_pending());

    std::fs::rename(&prebuilt, &approved).expect("peer publishes checkout");
    zbus::block_on(checkout).expect("concurrent checkout succeeds once target exists");
    assert_eq!(
        program::Manifest::read(&approved)
            .expect("its manifest")
            .name,
        "First"
    );
    assert_eq!(
        std::fs::read_dir(&checkouts)
            .expect("checkouts dir")
            .count(),
        1
    );
}

#[test]
fn a_checkout_still_fails_when_a_file_occupies_the_target_path() {
    let folder = tempfile::tempdir().expect("a folder");
    let (clone_into, first) = cloned_repo(folder.path());
    let checkouts = folder.path().join("checkouts");
    std::fs::create_dir(&checkouts).expect("checkouts dir");
    let approved = checkouts.join(&first);
    std::fs::write(&approved, b"not a directory").expect("blocking file");

    let error = zbus::block_on(check_out(&clone_into, &first, &approved))
        .expect_err("file at target path must fail");
    assert!(matches!(error, SourceError::Folder { .. }), "{error}");
    assert_eq!(
        std::fs::read_dir(&checkouts)
            .expect("checkouts dir")
            .count(),
        1
    );
}

#[test]
fn invalid_commit_arguments_are_rejected() {
    let folder = tempfile::tempdir().expect("a folder");
    let (clone_into, _first) = cloned_repo(folder.path());

    let changes_out = folder.path().join("changes-out");
    let changes_flag = format!("--output={}", changes_out.display());
    assert!(matches!(
        zbus::block_on(changes(&clone_into, &changes_flag)),
        Err(SourceError::InvalidCommit(_))
    ));
    assert!(!changes_out.exists());

    let files_out = folder.path().join("files-out");
    let files_flag = format!("--output={}", files_out.display());
    assert!(matches!(
        zbus::block_on(changed_files(&clone_into, &files_flag)),
        Err(SourceError::InvalidCommit(_))
    ));
    assert!(!files_out.exists());

    assert!(matches!(
        zbus::block_on(move_to(&clone_into, "HEAD")),
        Err(SourceError::InvalidCommit(_))
    ));
    assert!(matches!(
        zbus::block_on(move_to(&clone_into, "--detach")),
        Err(SourceError::InvalidCommit(_))
    ));

    let target = folder.path().join("bad-checkout");
    assert!(matches!(
        zbus::block_on(check_out(&clone_into, "HEAD", &target)),
        Err(SourceError::InvalidCommit(_))
    ));
    assert!(!target.exists());
}

#[test]
fn check_out_treats_flag_like_repository_as_path() {
    let folder = tempfile::tempdir().expect("a folder");
    let (_clone_into, first) = cloned_repo(folder.path());
    let target = folder.path().join("target");

    let error = zbus::block_on(check_out(Path::new("--upload-pack=false"), &first, &target))
        .expect_err("missing repository must fail");
    assert!(error.to_string().contains("--upload-pack=false"), "{error}");
}

#[test]
fn git_isolates_config_and_blocks_file_protocol_by_default() {
    let folder = tempfile::tempdir().expect("a folder");
    let origin = folder.path().join("origin");
    std::fs::create_dir(&origin).expect("the origin");
    run(&origin, &["init", "--quiet"]);
    commit(&origin, "First");

    let recurse = zbus::block_on(git(
        None,
        &[
            "config".as_ref(),
            "--get".as_ref(),
            "submodule.recurse".as_ref(),
        ],
    ))
    .expect("submodule.recurse is configured");
    assert_eq!(recurse.trim(), "false");

    let attributes = zbus::block_on(git(
        None,
        &[
            "config".as_ref(),
            "--get".as_ref(),
            "core.attributesFile".as_ref(),
        ],
    ))
    .expect("core.attributesFile is configured");
    assert_eq!(attributes.trim(), "/dev/null");

    let env = zbus::block_on(git(
        None,
        &[
            "-c".as_ref(),
            "alias.envcheck=!printf '%s|%s|%s' \"$GIT_CONFIG_GLOBAL\" \"$GIT_CONFIG_NOSYSTEM\" \"$GIT_ALLOW_PROTOCOL\""
                .as_ref(),
            "envcheck".as_ref(),
        ],
    ))
    .expect("git env check runs");
    let mut parts = env.split('|');
    assert_eq!(parts.next(), Some("/dev/null"));
    assert_eq!(parts.next(), Some("1"));
    let protocols = parts.next().expect("GIT_ALLOW_PROTOCOL is set");
    assert!(
        !protocols.split(':').any(|protocol| protocol == "file"),
        "default git allows file protocol: {protocols}"
    );

    let error = zbus::block_on(git(
        None,
        &["ls-remote".as_ref(), "--".as_ref(), origin.as_os_str()],
    ))
    .expect_err("default git must reject file transport");
    assert!(error.to_string().contains("not allowed"), "{error}");

    let remote_error = zbus::block_on(git_with(
        None,
        Transport::Remote,
        &["ls-remote".as_ref(), "--".as_ref(), origin.as_os_str()],
    ))
    .expect_err("remote transport must reject file protocol");
    assert!(
        remote_error.to_string().contains("not allowed"),
        "{remote_error}"
    );
}

#[test]
fn local_repository_classification_matches_only_local_locations() {
    for location in [
        "/home/someone/a",
        "file:///home/someone/a",
        "FILE:///home/someone/a",
    ] {
        assert!(is_local_repository(location), "{location}");
    }
    for location in [
        "https://example.org/a",
        "http://example.org/a",
        "ssh://example.org/a",
        "git://example.org/a",
        "git@example.org:a",
        "ext::sh -c id",
        " file:///home/someone/a",
        "--upload-pack=false",
    ] {
        assert!(!is_local_repository(location), "{location}");
    }
}

#[test]
fn git_with_limit_rejects_oversized_stdout() {
    let folder = tempfile::tempdir().expect("a folder");
    let origin = folder.path().join("origin");
    std::fs::create_dir(&origin).expect("the origin");
    run(&origin, &["init", "--quiet"]);
    commit(&origin, "First");
    std::fs::write(origin.join("large.txt"), "x".repeat(4096)).expect("large file");
    run(&origin, &["add", "large.txt"]);
    run(&origin, &["commit", "--quiet", "-m", "Large"]);

    let error = zbus::block_on(git_with_limit(
        Some(&origin),
        Transport::None,
        &["diff".as_ref(), "HEAD~1".as_ref(), "HEAD".as_ref()],
        512,
    ))
    .expect_err("oversized git stdout must be rejected");
    assert!(
        error.to_string().contains("512"),
        "expected size limit error, got: {error}"
    );
}
