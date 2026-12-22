use super::*;

#[test]
fn about_macro_and_program_made_fill_defaults_and_preserve_overrides() {
    let info = crate::about!();
    assert_eq!(info.name, "");
    assert_eq!(info.icon, "");
    assert_eq!(info.version, env!("CARGO_PKG_VERSION"));

    let filled = Program::<()>::new("org.example.Demo")
        .name("Demo App")
        .about(info)
        .made();
    assert_eq!(filled.about.name, "Demo App");
    assert_eq!(filled.about.icon, "org.example.Demo");

    let overridden = Program::<()>::new("org.example.Demo")
        .name("Demo App")
        .about(crate::about!().name("Custom Name").icon("custom-icon"))
        .made();
    assert_eq!(overridden.about.name, "Custom Name");
    assert_eq!(overridden.about.icon, "custom-icon");

    let fallback = Program::<()>::new("org.example.Fallback").made();
    assert_eq!(fallback.about.name, "org.example.Fallback");
    assert_eq!(fallback.about.icon, "org.example.Fallback");
    assert!(fallback.options.resizable);
    assert_eq!(fallback.options.max_size, (0, 0));

    let fixed = Program::<()>::new("org.example.Fixed")
        .size(420, 560)
        .max_size(420, 560)
        .resizable(false)
        .maximized(true)
        .made();
    assert!(!fixed.options.resizable);
    assert_eq!(fixed.options.max_size, (420, 560));
    assert!(!fixed.options.maximized);

    let extra = crate::ExtraWindow::new("tool", "Tool", |_| {
        crate::Body::page(crate::Page::new(crate::empty::<()>()))
    })
    .size(320, 240)
    .max_size(500, 400)
    .resizable(false);
    assert!(!extra.options.resizable);
    assert_eq!(extra.options.max_size, (500, 400));
}

#[test]
fn command_line_options_marshal_token_and_cwd() {
    let raw = command_line_options(Some("tok-123"), Some("/tmp/work"));
    let owned: HashMap<String, OwnedValue> = raw
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.try_to_owned().expect("owned value")))
        .collect();
    assert_eq!(token_in(&owned).as_deref(), Some("tok-123"));
    assert_eq!(cwd_in(&owned).as_deref(), Some(Path::new("/tmp/work")));

    let empty = command_line_options(None, Some(""));
    let owned_empty: HashMap<String, OwnedValue> = empty
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.try_to_owned().expect("owned value")))
        .collect();
    assert_eq!(token_in(&owned_empty), None);
    assert_eq!(cwd_in(&owned_empty), None);

    let fallback = HashMap::from([(
        "desktop-startup-id".to_owned(),
        Value::from("startup-456")
            .try_to_owned()
            .expect("owned value"),
    )]);
    assert_eq!(token_in(&fallback).as_deref(), Some("startup-456"));
}

#[test]
fn targets_from_arguments_and_uris_normalize_paths_flags_and_schemes() {
    let args = vec![
        "--verbose".to_owned(),
        "./movie.mkv".to_owned(),
        "file:///tmp/My%20File.torrent".to_owned(),
        "magnet:?xt=urn:btih:0123456789abcdef".to_owned(),
        "--".to_owned(),
        "-leading-dash.txt".to_owned(),
    ];
    let targets = targets_from_arguments(&args, Some(Path::new("/home/user/dl")));
    assert_eq!(
        targets,
        vec![
            OpenTarget::Path(PathBuf::from("/home/user/dl/./movie.mkv")),
            OpenTarget::Path(PathBuf::from("/tmp/My File.torrent")),
            OpenTarget::Uri("magnet:?xt=urn:btih:0123456789abcdef".to_owned()),
            OpenTarget::Path(PathBuf::from("/home/user/dl/-leading-dash.txt")),
        ]
    );

    let uris = vec![
        "file:///tmp/track%201.flac".to_owned(),
        "magnet:?xt=urn:btih:deadbeef".to_owned(),
        String::new(),
    ];
    assert_eq!(
        targets_from_uris(&uris),
        vec![
            OpenTarget::Path(PathBuf::from("/tmp/track 1.flac")),
            OpenTarget::Uri("magnet:?xt=urn:btih:deadbeef".to_owned()),
        ]
    );
}

#[test]
fn handlers_dispatch_open_command_line_and_activate_cleanly() {
    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Msg {
        Args(Vec<String>),
        Open(Vec<OpenTarget>),
        Started,
    }

    let with_open = Handlers {
        arguments: Some(Box::new(|args| vec![Msg::Args(args.to_vec())])),
        open: Some(Box::new(|targets| vec![Msg::Open(targets.to_vec())])),
        started: Some(Msg::Started),
        actions: HashMap::new(),
    };

    assert_eq!(
        with_open.messages_for_open(&[
            "file:///tmp/a%20b.torrent".to_owned(),
            "magnet:?xt=urn:btih:abc".to_owned(),
        ]),
        vec![
            Msg::Open(vec![
                OpenTarget::Path(PathBuf::from("/tmp/a b.torrent")),
                OpenTarget::Uri("magnet:?xt=urn:btih:abc".to_owned()),
            ]),
            Msg::Started,
        ]
    );

    assert_eq!(
        with_open.messages_for_start(&["rel.torrent".to_owned()], Some(Path::new("/work"))),
        vec![
            Msg::Args(vec!["rel.torrent".to_owned()]),
            Msg::Open(vec![OpenTarget::Path(PathBuf::from("/work/rel.torrent"))]),
            Msg::Started,
        ]
    );

    assert_eq!(
        with_open.messages_for_activate(),
        vec![Msg::Args(Vec::new()), Msg::Started]
    );

    let args_only = Handlers {
        arguments: Some(Box::new(|args| vec![Msg::Args(args.to_vec())])),
        open: None,
        started: None,
        actions: HashMap::new(),
    };
    assert_eq!(
        args_only.messages_for_open(&["file:///tmp/legacy.txt".to_owned()]),
        vec![Msg::Args(vec!["file:///tmp/legacy.txt".to_owned()])]
    );
}
