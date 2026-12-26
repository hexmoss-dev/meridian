use super::*;

fn environment(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
    pairs
        .iter()
        .map(|&(name, value)| (name.into(), value.into()))
        .collect()
}

#[test]
fn the_session_sets_where_fonts_are() {
    let found = directories(&environment(&[
        ("HOME", "/home/someone"),
        ("XDG_DATA_HOME", "/data"),
        ("XDG_DATA_DIRS", "/one:relative:/two"),
    ]));
    assert_eq!(
        found,
        [
            "/home/someone/.fonts",
            "/data/fonts",
            "/one/fonts",
            "/two/fonts"
        ]
        .map(PathBuf::from)
    );
}

#[test]
fn a_relative_data_home_is_passed_over() {
    let found = directories(&environment(&[
        ("HOME", "/home/someone"),
        ("XDG_DATA_HOME", "data"),
        ("XDG_DATA_DIRS", "/usr/share"),
    ]));
    assert_eq!(
        found,
        [
            "/home/someone/.fonts",
            "/home/someone/.local/share/fonts",
            "/usr/share/fonts"
        ]
        .map(PathBuf::from)
    );
}

#[test]
#[expect(unsafe_code, reason = "fontconfig is read through its C library")]
fn a_folder_a_fontconfig_file_adds_is_a_font_directory() {
    let root = tempfile::tempdir().expect("a directory for the configuration");
    let file = root.path().join("fonts.conf");
    fs::write(
        &file,
        "<?xml version=\"1.0\"?>\n<fontconfig><dir>/opt/meridian-fonts</dir></fontconfig>\n",
    )
    .expect("the configuration written");
    let file = std::ffi::CString::new(file.into_os_string().into_encoded_bytes())
        .expect("a path without a nul");
    // SAFETY: a configuration made here and handed to `directories_in`,
    // which destroys it; the path lives through the call reading it.
    let config = unsafe {
        let config = fontconfig_sys::FcConfigCreate();
        assert_eq!(
            fontconfig_sys::FcConfigParseAndLoad(config, file.as_ptr().cast(), 1),
            1
        );
        config
    };
    assert!(directories_in(config).contains(&PathBuf::from("/opt/meridian-fonts")));
}

#[test]
fn only_files_in_the_font_directories_are_read() {
    let root = std::env::temp_dir().join(format!("meridian-fonts-{}", std::process::id()));
    let fonts = root.join("fonts");
    let elsewhere = root.join("elsewhere");
    fs::create_dir_all(&fonts).expect("the font directory");
    fs::create_dir_all(&elsewhere).expect("a directory outside");
    fs::write(fonts.join("in.ttf"), b"font").expect("a file in it");
    fs::write(root.join("out.ttf"), b"font").expect("a file outside");
    fs::write(elsewhere.join("linked.otf"), b"linked").expect("a file linked in");
    std::os::unix::fs::symlink(&elsewhere, fonts.join("linked"))
        .expect("a directory linked into it");
    let directories = [fs::canonicalize(&fonts).expect("its canonical path")];

    let (path, data) = read(&fonts.join("in.ttf"), &directories).expect("the file in it");
    assert_eq!(
        (path, data.as_slice()),
        (directories[0].join("in.ttf"), &b"font"[..])
    );
    let (path, data) =
        read(&fonts.join("linked/linked.otf"), &directories).expect("the file linked in");
    assert_eq!(
        (path, data.as_slice()),
        (
            fs::canonicalize(elsewhere.join("linked.otf")).expect("its canonical path"),
            &b"linked"[..]
        )
    );
    for refused in [
        root.join("out.ttf"),
        elsewhere.join("linked.otf"),
        fonts.join("../out.ttf"),
        fonts.join("linked/../../out.ttf"),
        fonts.clone(),
        PathBuf::from("fonts/in.ttf"),
    ] {
        assert!(
            read(&refused, &directories).is_err(),
            "{} was read",
            refused.display()
        );
    }
    fs::remove_dir_all(&root).expect("the files removed");
}

#[test]
fn a_font_file_registered_for_the_compositor_s_own_text_is_read_wherever_it_is() {
    let root =
        std::env::temp_dir().join(format!("meridian-registered-fonts-{}", std::process::id()));
    fs::create_dir_all(&root).expect("a directory outside the font directories");
    let registered = fs::canonicalize(&root)
        .expect("its canonical path")
        .join("registered.ttf");
    fs::write(&registered, b"font").expect("a file in it");
    fs::write(root.join("beside.ttf"), b"font").expect("another file in it");
    meridian_text::register_font_file(&registered).expect("the file registered");

    let (path, data) = read(&registered, &[]).expect("the file registered");
    assert_eq!((path, data.as_slice()), (registered.clone(), &b"font"[..]));
    assert!(read(&root.join("beside.ttf"), &[]).is_err());
    fs::remove_dir_all(&root).expect("the files removed");
}

#[test]
fn fifo_and_oversized_fonts_are_rejected_without_blocking() {
    let root = tempfile::tempdir().expect("tempdir");
    let fonts = fs::canonicalize(root.path()).expect("canonical dir");
    let directories = [fonts.clone()];

    let fifo = fonts.join("pipe.ttf");
    rustix::fs::mknodat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::from_raw_mode(0o600),
        0,
    )
    .expect("create fifo");
    assert!(matches!(
        read(&fifo, &directories),
        Err(OpenError::NotFile(_))
    ));

    let big = fonts.join("big.ttf");
    fs::write(&big, vec![b'a'; 64]).expect("write big");
    assert!(matches!(
        read_bounded(&big, &directories, 32),
        Err(OpenError::TooLarge(_))
    ));
}

#[test]
fn read_queue_caps_concurrent_workers_and_drains_remaining_paths() {
    let mut queue = ReadQueue::default();
    let total = MAX_CONCURRENT_READS + 4;
    let mut started = Vec::new();

    for index in 0..total {
        let path = PathBuf::from(format!("/fonts/f{index}.ttf"));
        if let Some(run) = queue.submit(path) {
            started.push(run);
        }
    }
    assert_eq!(started.len(), MAX_CONCURRENT_READS);
    assert_eq!(queue.in_flight, MAX_CONCURRENT_READS);
    assert_eq!(queue.pending.len(), 4);

    let mut completed = 0;
    while !started.is_empty() {
        started.remove(0);
        completed += 1;
        if let Some(next) = queue.complete() {
            started.push(next);
        }
        assert!(queue.in_flight <= MAX_CONCURRENT_READS);
    }
    assert_eq!(completed, total);
    assert_eq!(queue.in_flight, 0);
    assert_eq!(queue.pending.len(), 0);
}
