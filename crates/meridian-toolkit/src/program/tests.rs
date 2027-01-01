use zbus::{Variant, fdo};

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
    let owned: HashMap<String, OwnedVariant> = raw
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.try_to_owned().expect("owned value")))
        .collect();
    assert_eq!(token_in(&owned).as_deref(), Some("tok-123"));
    assert_eq!(cwd_in(&owned).as_deref(), Some(Path::new("/tmp/work")));

    let empty = command_line_options(None, Some(""));
    let owned_empty: HashMap<String, OwnedVariant> = empty
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.try_to_owned().expect("owned value")))
        .collect();
    assert_eq!(token_in(&owned_empty), None);
    assert_eq!(cwd_in(&owned_empty), None);

    let fallback = HashMap::from([(
        "desktop-startup-id".to_owned(),
        Variant::from("startup-456")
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
        arguments: Some(Box::new(|args, _| vec![Msg::Args(args.to_vec())])),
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
        arguments: Some(Box::new(|args, _| vec![Msg::Args(args.to_vec())])),
        open: None,
        started: None,
        actions: HashMap::new(),
    };
    assert_eq!(
        args_only.messages_for_open(&["file:///tmp/legacy.txt".to_owned()]),
        vec![Msg::Args(vec!["file:///tmp/legacy.txt".to_owned()])]
    );
}

#[test]
fn keep_in_background_controls_hand_over_token_and_presentation() {
    let paths = vec!["--append".to_owned(), "track.flac".to_owned()];
    let dash_path = vec!["--".to_owned(), "-track.flac".to_owned()];
    let flags_only = vec!["--replace".to_owned(), "--append".to_owned()];
    let bare: Vec<String> = Vec::new();

    // Secondary launcher omits activation token only when keep_in_background is enabled
    // and open targets are present.
    assert_eq!(hand_over_token(true, &paths, Some("tok")), None);
    assert_eq!(hand_over_token(true, &dash_path, Some("tok")), None);
    assert_eq!(hand_over_token(true, &bare, Some("tok")), Some("tok"));
    assert_eq!(hand_over_token(true, &flags_only, Some("tok")), Some("tok"));
    assert_eq!(hand_over_token(false, &paths, Some("tok")), Some("tok"));
    assert_eq!(hand_over_token(false, &bare, None), None);

    // Primary CommandLine delivery suppresses presentation only when
    // keep_in_background is enabled and open targets are present.
    assert!(!should_present_command_line(true, &paths));
    assert!(!should_present_command_line(true, &dash_path));
    assert!(should_present_command_line(true, &bare));
    assert!(should_present_command_line(true, &flags_only));
    assert!(should_present_command_line(false, &paths));

    // Primary Open delivery suppresses presentation only when
    // keep_in_background is enabled and at least one non-empty URI is present.
    let uris = vec!["file:///tmp/song.flac".to_owned()];
    let empty_uris = vec![String::new()];
    assert!(!should_present_open(true, &uris));
    assert!(should_present_open(true, &empty_uris));
    assert!(should_present_open(true, &[]));
    assert!(should_present_open(false, &uris));
}

#[test]
fn program_on_arguments_in_receives_cwd_with_flags_and_preserves_delivery_order() {
    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Msg {
        Flag(String),
        Resolved(OpenTarget),
        Opened(Vec<OpenTarget>),
        Started,
    }

    let program = Program::<Msg>::new("org.example.Player")
        .keep_in_background(true)
        .on_arguments_in(|args, cwd| {
            let mut out = Vec::new();
            for arg in args {
                if arg == "--replace" || arg == "--append" {
                    out.push(Msg::Flag(arg.clone()));
                } else {
                    out.push(Msg::Resolved(OpenTarget::of_argument_in(arg, cwd)));
                }
            }
            out
        })
        .on_open(|targets| vec![Msg::Opened(targets.to_vec())])
        .on_started(Msg::Started);

    assert!(program.keep_in_background);

    let handlers = Handlers {
        arguments: program.arguments,
        open: program.open,
        started: program.started,
        actions: HashMap::new(),
    };
    let messages = handlers.messages_for_start(
        &[
            "--append".to_owned(),
            "album/01.flac".to_owned(),
            "--replace".to_owned(),
        ],
        Some(Path::new("/music")),
    );
    assert_eq!(
        messages,
        vec![
            Msg::Flag("--append".to_owned()),
            Msg::Resolved(OpenTarget::Path(PathBuf::from("/music/album/01.flac"))),
            Msg::Flag("--replace".to_owned()),
            Msg::Opened(vec![OpenTarget::Path(PathBuf::from(
                "/music/album/01.flac"
            ))]),
            Msg::Started,
        ]
    );
}

#[test]
fn sender_set_keep_in_background_updates_runtime_preference() {
    use crate::{App, Body, Context, Page, Sender, label, testing::AppDriver};

    struct BgApp {
        sender: Sender<bool>,
    }

    impl App for BgApp {
        type Message = bool;

        fn update(&mut self, keep: bool) {
            self.sender.set_keep_in_background(keep);
        }

        fn body(&self, _: &Context) -> Body<bool> {
            Body::page(Page::new(label("Player")))
        }
    }

    let mut driver = AppDriver::new(|sender| BgApp { sender });
    assert_eq!(driver.keep_in_background(), None);
    driver.send(true);
    assert_eq!(driver.keep_in_background(), Some(true));
    driver.send(false);
    assert_eq!(driver.keep_in_background(), Some(false));
}

#[test]
fn allows_command_line_enforces_sandbox_trust_matrix() {
    assert!(allows_command_line(false, None, false, None));
    assert!(!allows_command_line(
        false,
        None,
        true,
        Some("org.example.A")
    ));
    assert!(!allows_command_line(false, None, true, None));
    assert!(allows_command_line(
        true,
        Some("org.example.A"),
        false,
        None
    ));
    assert!(allows_command_line(
        true,
        Some("org.example.A"),
        true,
        Some("org.example.A")
    ));
    assert!(!allows_command_line(
        true,
        Some("org.example.A"),
        true,
        Some("org.example.B")
    ));
    assert!(!allows_command_line(
        true,
        Some("org.example.A"),
        true,
        None
    ));
    assert!(!allows_command_line(true, None, true, None));
}

#[test]
fn call_bounds_reject_oversized_counts_and_strings() {
    let at_limit = vec!["a".to_owned(); MAX_CALL_ITEMS];
    assert!(validate_call_strings(&at_limit, "arguments").is_ok());
    let over_count = vec!["a".to_owned(); MAX_CALL_ITEMS + 1];
    assert!(matches!(
        validate_call_strings(&over_count, "arguments"),
        Err(fdo::Error::InvalidArgs(_))
    ));

    let max_item = vec!["a".repeat(MAX_CALL_STRING_BYTES)];
    assert!(validate_call_strings(&max_item, "uris").is_ok());
    let oversized_item = vec!["a".repeat(MAX_CALL_STRING_BYTES + 1)];
    assert!(matches!(
        validate_call_strings(&oversized_item, "uris"),
        Err(fdo::Error::InvalidArgs(_))
    ));

    let oversized_token = HashMap::from([(
        "activation-token".to_owned(),
        Variant::from("t".repeat(MAX_CALL_STRING_BYTES + 1))
            .try_to_owned()
            .expect("owned value"),
    )]);
    assert!(matches!(
        checked_token_in(&oversized_token),
        Err(fdo::Error::InvalidArgs(_))
    ));

    let oversized_cwd = HashMap::from([(
        "cwd".to_owned(),
        Variant::from("p".repeat(MAX_CALL_STRING_BYTES + 1))
            .try_to_owned()
            .expect("owned value"),
    )]);
    assert!(matches!(
        checked_cwd_in(&oversized_cwd),
        Err(fdo::Error::InvalidArgs(_))
    ));
}

#[test]
fn bounded_call_queue_returns_limits_exceeded_when_full() {
    let (asking, asked) = async_channel::bounded(MAX_PENDING_CALLS);
    for _ in 0..MAX_PENDING_CALLS {
        assert!(enqueue(&asking, Asked::Activate(None)).is_ok());
    }
    assert!(matches!(
        enqueue(&asking, Asked::Activate(None)),
        Err(fdo::Error::LimitsExceeded(_))
    ));
    assert!(asked.try_recv().is_ok());
    assert!(enqueue(&asking, Asked::Activate(None)).is_ok());
}

#[test]
fn cli_action_detects_help_and_version_and_stops_at_double_dash() {
    let args = |items: &[&str]| {
        items
            .iter()
            .map(|item| (*item).to_owned())
            .collect::<Vec<_>>()
    };

    assert_eq!(cli_action(&args(&["--help"])), Some(CliAction::Help));
    assert_eq!(cli_action(&args(&["-h"])), Some(CliAction::Help));
    assert_eq!(cli_action(&args(&["--version"])), Some(CliAction::Version));
    assert_eq!(cli_action(&args(&["-V"])), Some(CliAction::Version));
    assert_eq!(
        cli_action(&args(&["--verbose", "-h"])),
        Some(CliAction::Help)
    );
    assert_eq!(
        cli_action(&args(&["-V", "--help"])),
        Some(CliAction::Version)
    );
    assert_eq!(cli_action(&args(&["--", "--help"])), None);
    assert_eq!(cli_action(&args(&["--", "-h"])), None);
    assert_eq!(cli_action(&args(&["--", "--version"])), None);
    assert_eq!(cli_action(&args(&["--", "-V"])), None);
    assert_eq!(cli_action(&args(&["file.txt", "--other"])), None);
}

#[test]
fn format_help_and_version_use_program_metadata_and_handlers() {
    let with_open = Program::<()>::new("org.example.Demo")
        .name("Demo App")
        .about(
            About::default()
                .version("2.4.0")
                .comments("Inspect media files."),
        )
        .on_open(|_| Vec::new());

    assert_eq!(with_open.format_version(), "Demo App 2.4.0\n");
    assert_eq!(
        with_open.format_help("/usr/bin/demo-app"),
        "Demo App 2.4.0\n\
         Inspect media files.\n\n\
         Usage: demo-app [OPTIONS] [FILE|URI]...\n\n\
         Options:\n  -h, --help     Print help\n  -V, --version  Print version\n"
    );

    let with_args = Program::<()>::new("org.example.Runner")
        .name("Runner")
        .on_arguments(|_| Vec::new());
    assert_eq!(with_args.format_version(), "Runner\n");
    assert_eq!(
        with_args.format_help("runner"),
        "Runner\n\n\
         Usage: runner [OPTIONS] [ARGS]...\n\n\
         Options:\n  -h, --help     Print help\n  -V, --version  Print version\n"
    );

    let bare = Program::<()>::new("org.example.Minimal");
    assert_eq!(bare.format_version(), "org.example.Minimal\n");
    assert_eq!(
        bare.format_help(""),
        "org.example.Minimal\n\n\
         Usage: org.example.Minimal [OPTIONS]\n\n\
         Options:\n  -h, --help     Print help\n  -V, --version  Print version\n"
    );
}

#[test]
fn start_with_args_handles_help_and_version_without_wayland_or_dbus() {
    struct NeverRuns;
    impl Component for NeverRuns {
        type Message = ();
        fn update(&mut self, (): ()) {}
        fn view(&self, _: &crate::Context) -> Vec<crate::surface::Surface<()>> {
            Vec::new()
        }
    }

    for (flag, expected) in [
        ("--help", "Usage: demo [OPTIONS] [FILE|URI]..."),
        ("-h", "Usage: demo [OPTIONS] [FILE|URI]..."),
        ("--version", "Demo 1.2.3\n"),
        ("-V", "Demo 1.2.3\n"),
    ] {
        let mut program = Program::<()>::new("org.example.Demo")
            .name("Demo")
            .about(About::default().version("1.2.3"))
            .on_open(|_| Vec::new());
        // Mirrors Program::run calling made() before start_with_args.
        let _made = program.made();
        let launch = LaunchArgs::from_iter(["/usr/bin/demo".to_owned(), flag.to_owned()]);
        let mut output = Vec::new();
        let exit = program.start_with_args(
            launch,
            &mut output,
            move |_, _| -> NeverRuns { panic!("build must not run for {flag}") },
            Sender::clone,
        );
        assert_eq!(exit, ExitCode::SUCCESS, "{flag} must exit 0");
        let printed = String::from_utf8(output).expect("utf-8 output");
        assert!(
            printed.contains(expected),
            "expected {expected:?} in output for {flag}: {printed:?}"
        );
    }

    let service_launch = LaunchArgs::from_iter([
        "demo".to_owned(),
        "--service".to_owned(),
        "--help".to_owned(),
    ]);
    let program = Program::<()>::new("org.example.Demo");
    let mut output = Vec::new();
    assert_eq!(program.handle_cli(&service_launch, &mut output), None);
    assert_eq!(output, Vec::<u8>::new());
}

const CLI_CHILD_ENV: &str = "MERIDIAN_TOOLKIT_CLI_CHILD";

struct NeverApp;

impl crate::App for NeverApp {
    type Message = ();
    fn update(&mut self, (): ()) {}
    fn body(&self, _: &crate::Context) -> crate::Body<()> {
        crate::Body::page(crate::Page::new(crate::empty()))
    }
}

#[test]
fn cli_help_child() {
    let Ok(flag) = std::env::var(CLI_CHILD_ENV) else {
        return;
    };
    assert!(std::env::var_os("WAYLAND_DISPLAY").is_none());
    assert!(std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none());

    let mut program = Program::<()>::new("org.example.Headless")
        .name("Headless App")
        .about(About::default().version("0.9.0").comments("Runs CLI help."))
        .on_open(|_| Vec::new());
    let made = program.made();
    let launch = LaunchArgs::from_iter(["headless-app".to_owned(), flag]);
    let exit = program.start_with_args(
        launch,
        &mut io::stdout(),
        move |sender, display| Windowed::new(&sender, Some(display), made, |_| NeverApp),
        Sender::clone,
    );
    assert_eq!(exit, ExitCode::SUCCESS);
}

#[test]
fn program_help_and_version_succeed_in_subprocess_without_wayland_or_dbus_env() {
    for (flag, expected_snippet) in [
        ("--help", "Usage: headless-app [OPTIONS] [FILE|URI]..."),
        ("-h", "  -h, --help     Print help"),
        ("--version", "Headless App 0.9.0"),
        ("-V", "Headless App 0.9.0"),
    ] {
        let output = std::process::Command::new(std::env::current_exe().expect("test binary"))
            .args([
                "--exact",
                "program::tests::cli_help_child",
                "--nocapture",
                "--test-threads",
                "1",
            ])
            .env(CLI_CHILD_ENV, flag)
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("WAYLAND_SOCKET")
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .env_remove("XDG_RUNTIME_DIR")
            .output()
            .expect("runs cli_help_child");
        assert!(
            output.status.success(),
            "{flag} failed without Wayland/D-Bus:\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            stdout.contains(expected_snippet),
            "expected {expected_snippet:?} in stdout for {flag}, got:\n{stdout}"
        );
    }
}
