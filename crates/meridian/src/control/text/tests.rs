use super::*;
use crate::control::FrameNumbers;

fn windows(matching: &WindowMatch) -> Vec<WindowId> {
    match matching {
        WindowMatch::Focused => vec![WindowId(7)],
        WindowMatch::Id(id) => vec![*id],
        WindowMatch::App(app) if app.as_str() == "terminal" => vec![WindowId(9)],
        WindowMatch::Identifier(id) if id == "toplevel-9" => vec![WindowId(9)],
        _ => Vec::new(),
    }
}

fn parse_line(line: &str) -> Result<Line, ParseError> {
    parse(&split(line), &windows)
}

fn requests(line: &str) -> Vec<Request> {
    parse_line(line).unwrap().requests
}

fn mistake(line: &str) -> String {
    parse_line(line).unwrap_err().to_string()
}

#[test]
fn words_split_on_the_unit_separator_when_there_is_one() {
    assert_eq!(
        split("test\x1fwait\x1fwindow\x1fa title\x1f500"),
        ["test", "wait", "window", "a title", "500"]
    );
    assert_eq!(split("window"), ["window"]);
    assert_eq!(split("window  focus 3"), ["window", "focus", "3"]);
}

#[test]
fn a_display_is_plugged_in_at_the_mode_asked() {
    assert_eq!(
        requests("test plug VIRTUAL-1 1440x900@90.05"),
        [Request::Plug {
            name: Some("VIRTUAL-1".to_owned()),
            mode: Some(PlugMode {
                width: 1440,
                height: 900,
                millihertz: 90_050,
            }),
        }]
    );
    assert_eq!(
        mistake("test plug VIRTUAL-1 1440x900"),
        "1440x900 is no mode, as 1440x900@90"
    );
    assert_eq!(
        mistake("test plug VIRTUAL-1 0x900@90"),
        "0x900@90 is no mode, as 1440x900@90"
    );
}

#[test]
fn plug_mode_rejects_non_finite_and_out_of_range_refresh_rates() {
    for bad in [
        "1280x720@inf",
        "1280x720@-inf",
        "1280x720@NaN",
        "1280x720@-60",
        "1280x720@0",
        "1280x720@0.0001",
        "1280x720@1e12",
        "1280x720@1e308",
    ] {
        assert_eq!(
            mistake(&format!("test plug VIRTUAL-1 {bad}")),
            format!("{bad} is no mode, as 1440x900@90")
        );
    }
}

#[test]
fn fingers_touch_down_move_and_lift() {
    assert_eq!(
        requests("input touch down 1 10 20.5"),
        [Request::Touch(TouchAction::Down {
            finger: 1,
            x: 10.0,
            y: 20.5
        })]
    );
    assert_eq!(
        requests("input touch up 1"),
        [Request::Touch(TouchAction::Up { finger: 1 })]
    );
    assert_eq!(mistake("input touch down x 1 2"), "x is no finger");
    assert_eq!(
        requests("test late 12.5 touch up 1"),
        [Request::LateTouch(
            TouchAction::Up { finger: 1 },
            Duration::from_micros(12_500)
        )]
    );
}

#[test]
fn a_touch_too_long_ago_or_at_no_place_is_refused() {
    assert_eq!(
        mistake("test late 1e300 touch up 1"),
        "1e300 milliseconds ago is too long ago"
    );
    assert_eq!(mistake("input touch down 1 nan 2"), "nan 2 is no place");
    assert_eq!(mistake("input touch move 1 3 inf"), "3 inf is no place");
}

#[test]
fn the_pointer_goes_to_finite_places_only() {
    assert_eq!(
        mistake("input pointer move nan 4"),
        "input pointer move needs x and y"
    );
    assert_eq!(
        mistake("input pointer move-by inf 0"),
        "input pointer move-by needs dx and dy"
    );
}

#[test]
fn the_style_is_read_gone_to_and_picked() {
    assert_eq!(requests("style"), [Request::Style(StyleAsk::InUse)]);
    assert_eq!(
        requests("style dark"),
        [Request::Style(StyleAsk::Go(Switch::On))]
    );
    assert_eq!(
        requests("style toggle"),
        [Request::Style(StyleAsk::Go(Switch::Toggle))]
    );
    assert_eq!(
        requests("style icon"),
        [Request::Style(StyleAsk::Choices(StyleKind::Icon))]
    );
    assert_eq!(
        requests("style gtk classic-theme"),
        [Request::Style(StyleAsk::Pick(
            StyleKind::Gtk,
            "classic-theme".to_owned()
        ))]
    );
    assert_eq!(
        requests("style cursor Classic --dark"),
        [Request::Style(StyleAsk::Cursor {
            name: Some("Classic".to_owned()),
            side: Some(StyleSide::Dark),
            size: None,
        })]
    );
    assert_eq!(
        requests("style cursor --size 32"),
        [Request::Style(StyleAsk::Cursor {
            name: None,
            side: None,
            size: Some(32),
        })]
    );
    assert_eq!(
        requests("style wallpaper /a.png --light"),
        [Request::Style(StyleAsk::Wallpaper {
            name: "/a.png".to_owned(),
            side: Some(StyleSide::Light),
        })]
    );
    assert_eq!(
        mistake("style icon Outline --dark"),
        "icon is the same for both styles"
    );
    assert_eq!(mistake("style icon --size 3"), "--size is for the cursor");
    assert_eq!(
        mistake("style cursor --dark"),
        "--light and --dark go with a name"
    );
    assert_eq!(mistake("style cursor --size x"), "x is no cursor size");
}

#[test]
fn the_on_screen_keyboard_is_brought_up_and_sent_down() {
    assert_eq!(
        requests("on-screen-keyboard"),
        [Request::OnScreenKeyboard(None)]
    );
    assert_eq!(
        requests("on-screen-keyboard toggle"),
        [Request::OnScreenKeyboard(Some(Switch::Toggle))]
    );
}

#[test]
fn tests_fake_a_touchscreen() {
    assert_eq!(
        requests("test touchscreen plug"),
        [Request::Fake(Fake::Touchscreen(true))]
    );
}

#[test]
fn frame_numbers_are_told_in_milliseconds() {
    assert_eq!(requests("performance"), [Request::Performance]);
    let ms = Duration::from_millis;
    let told = encode(&Response::Performance(FrameNumbers {
        frames: 60,
        drawing: (ms(1), ms(3)),
        gpu: None,
        input: Some((ms(12), ms(20))),
        late: 2,
        hitch: ms(25),
        skipped: 3,
    }));
    assert_eq!(told["performance"]["frames"], 60);
    assert_eq!(told["performance"]["drawing_ms"][1], 3.0);
    assert!(told["performance"]["gpu_ms"].is_null());
    assert_eq!(told["performance"]["input_ms"][0], 12.0);
    assert_eq!(told["performance"]["late"], 2);
    assert_eq!(told["performance"]["hitch_ms"], 25.0);
    assert_eq!(told["performance"]["skipped"], 3);
}

#[test]
fn the_gpu_is_told_by_its_name() {
    assert_eq!(requests("gpu"), [Request::Gpu]);
    assert_eq!(mistake("gpu all"), "gpu does not take all");
    let told = encode(&Response::Gpu("Graphics 650 (DRIVER)".to_owned()));
    assert_eq!(told["gpu"], "Graphics 650 (DRIVER)");
}

#[test]
fn gpu_memory_is_told_by_what_holds_it() {
    assert_eq!(requests("gpu-memory"), [Request::GpuMemory]);
    let told = encode(&Response::GpuMemory {
        held: vec![meridian_vulkan::Holding {
            what: "group picture",
            textures: 2,
            bytes: 40 << 20,
        }],
        spare: 1 << 20,
    });
    assert_eq!(told["gpu_memory"]["held"][0]["what"], "group picture");
    assert_eq!(told["gpu_memory"]["held"][0]["textures"], 2);
    assert_eq!(told["gpu_memory"]["held"][0]["bytes"], 40 << 20);
    assert_eq!(told["gpu_memory"]["spare_bytes"], 1 << 20);
}

#[test]
fn a_colour_picked_is_told_as_hex_and_in_each_notation() {
    assert_eq!(requests("color"), [Request::PickColor]);
    let told = encode(&Response::Color([0x12, 0xAB, 0]));
    assert_eq!(told["color"], "#12ab00");
    assert_eq!(told["formats"]["hex"], "#12ab00");
    assert_eq!(told["formats"]["rgb"], "rgb(18, 171, 0)");
    assert_eq!(
        told["formats"]
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>(),
        ["cmyk", "hex", "hsl", "hsv", "oklch", "rgb"]
    );
}

#[test]
fn a_click_is_a_press_and_a_release() {
    assert_eq!(
        requests("input pointer button left"),
        [
            Request::Pointer(PointerAction::Press(BTN_LEFT)),
            Request::Pointer(PointerAction::Release(BTN_LEFT))
        ]
    );
}

#[test]
fn a_window_is_the_focused_one_unless_named() {
    assert_eq!(requests("window close"), [Request::Close(WindowId(7))]);
    assert_eq!(requests("window close 4"), [Request::Close(WindowId(4))]);
    assert_eq!(requests("window kill"), [Request::Kill(WindowId(7))]);
    assert_eq!(requests("window kill 4"), [Request::Kill(WindowId(4))]);
    assert_eq!(
        requests("window kill identifier:toplevel-9"),
        [Request::Kill(WindowId(9))]
    );
    assert_eq!(
        requests("window identifier:toplevel-9"),
        [Request::Windows(Some(WindowMatch::Identifier(
            "toplevel-9".to_owned()
        )))]
    );
    assert_eq!(
        mistake("window kill identifier:"),
        "identifier cannot be empty"
    );
    assert_eq!(
        requests("action kill-window"),
        [Request::Action(Action::KillWindow)]
    );
    assert_eq!(
        requests("window focus app:terminal"),
        [Request::Focus(WindowId(9))]
    );
    assert_eq!(requests("window focused"), [Request::Window(WindowId(7))]);
    assert_eq!(
        requests("window move 10 -20"),
        [Request::Move {
            window: WindowId(7),
            x: 10,
            y: -20
        }]
    );
    assert_eq!(
        requests("window resize 4 300 200"),
        [Request::Resize {
            window: WindowId(4),
            width: 300,
            height: 200
        }]
    );
    assert_eq!(
        mistake("window close app:editor"),
        "no window matches app:editor"
    );
    assert_eq!(
        mistake("window close browser"),
        "browser names no window: give an ID, app:, title: or pid:"
    );
}

#[test]
fn windows_are_listed_all_or_by_match() {
    assert_eq!(requests("window"), [Request::Windows(None)]);
    assert_eq!(
        requests("window title:^Inbox"),
        [Request::Windows(Some(WindowMatch::Title(
            Pattern::compile("^Inbox").expect("valid pattern")
        )))]
    );
    assert_eq!(
        requests("window pid:41"),
        [Request::Windows(Some(WindowMatch::Pid(41)))]
    );
    assert!(mistake("window app:(").starts_with("app:( is no pattern"));
}

#[test]
fn oversized_window_match_pattern_is_rejected() {
    let app_error = mistake("window app:a{100000}");
    assert!(
        app_error.starts_with("app:a{100000} is no pattern"),
        "{app_error}"
    );
    let title_error = mistake("window title:a{100000}");
    assert!(
        title_error.starts_with("title:a{100000} is no pattern"),
        "{title_error}"
    );
}

#[test]
fn unicode_and_cached_window_match_patterns_compile_and_match() {
    let parsed = requests(r"window title:(?i)^[\w\s-]+$");
    let [Request::Windows(Some(WindowMatch::Title(pattern)))] = parsed.as_slice() else {
        panic!("expected compiled title pattern: {parsed:?}");
    };
    assert!(pattern.is_match("Inbox 2026"));
    assert!(!pattern.is_match("Inbox/2026"));
    for index in 0..40 {
        let source = format!("^app-{index}$");
        let compiled = Pattern::compile(&source).expect("bounded pattern");
        assert!(compiled.is_match(&format!("app-{index}")));
        let repeated = Pattern::compile(&source).expect("cached pattern");
        assert_eq!(compiled, repeated);
    }
}

#[test]
fn a_state_without_a_switch_toggles() {
    assert_eq!(
        requests("window maximize 4"),
        [Request::Maximize(WindowId(4), Switch::Toggle)]
    );
    assert_eq!(
        requests("window maximize"),
        [Request::Maximize(WindowId(7), Switch::Toggle)]
    );
    assert_eq!(
        requests("window fullscreen off"),
        [Request::Fullscreen(WindowId(7), Switch::Off)]
    );
    assert_eq!(
        requests("window above 4 on"),
        [Request::Above(WindowId(4), Switch::On)]
    );
    assert_eq!(
        requests("window sticky app:terminal"),
        [Request::Sticky(WindowId(9), Switch::Toggle)]
    );
}

#[test]
fn a_window_alone_is_named_by_its_id_either_way_round() {
    for line in [
        "screenshot --window 2 --alone /tmp/shot.png",
        "screenshot --alone --window 2 /tmp/shot.png",
    ] {
        assert_eq!(
            parse_line(line).unwrap().requests,
            [Request::Screenshot(Shot::WindowAlone(WindowId(2)))]
        );
    }
    assert!(parse_line("screenshot --alone /tmp/shot.png").is_err());
}

#[test]
fn a_screenshot_is_written_where_asked() {
    let line = parse_line("screenshot --window 2 /tmp/shot.png").unwrap();
    assert_eq!(
        line.requests,
        [Request::Screenshot(Shot::Window(WindowId(2)))]
    );
    assert_eq!(
        line.png,
        Some(Png {
            path: PathBuf::from("/tmp/shot.png"),
            small: false
        })
    );
    let line = parse_line("screenshot --small --window-at 40 -8 /tmp/shot.png").unwrap();
    assert_eq!(line.requests, [Request::Screenshot(Shot::WindowAt(40, -8))]);
    assert!(line.png.is_some_and(|png| png.small));
}

#[test]
fn mistakes_are_named() {
    assert_eq!(mistake("window move 1"), "window move needs two numbers");
    assert_eq!(mistake("window move 1 a"), "window move needs two numbers");
    assert_eq!(mistake("fly"), "unknown request fly");
    assert_eq!(mistake("windows"), "unknown request windows");
    assert_eq!(mistake("window fly"), "unknown window request fly");
    assert_eq!(mistake("output DP-1"), "output does not take DP-1");
    assert_eq!(
        mistake("input key a hold"),
        "expected press, release or tap"
    );
    assert_eq!(mistake("input type"), "input type needs text");
}

#[test]
fn a_key_is_tapped_unless_said_otherwise() {
    assert_eq!(
        requests("input key Control_L press"),
        [Request::Key {
            keysym: "Control_L".to_owned(),
            action: KeyAction::Press
        }]
    );
    assert_eq!(
        requests("input key F4"),
        [Request::Key {
            keysym: "F4".to_owned(),
            action: KeyAction::Tap
        }]
    );
}

#[test]
fn workspaces_are_named_by_number_or_from_the_one_shown() {
    assert_eq!(requests("workspace"), [Request::WorkspaceList]);
    assert_eq!(
        requests("workspace go 2"),
        [Request::GoToWorkspace {
            output: None,
            target: WorkspaceTarget::Number(2)
        }]
    );
    assert_eq!(
        requests("workspace go back --output DP-1"),
        [Request::GoToWorkspace {
            output: Some("DP-1".to_owned()),
            target: WorkspaceTarget::Back
        }]
    );
    assert_eq!(
        requests("window workspace 4 next"),
        [Request::MoveToWorkspace {
            window: WindowId(4),
            workspace: WorkspaceTarget::Right
        }]
    );
    assert_eq!(
        requests("window workspace empty"),
        [Request::MoveToWorkspace {
            window: WindowId(7),
            workspace: WorkspaceTarget::Empty
        }]
    );
    assert_eq!(mistake("workspace go 0"), "no workspace 0");
    assert_eq!(
        mistake("window workspace"),
        "window workspace needs a workspace"
    );
}

#[test]
fn keyboard_layouts_go_by_number_or_in_turn() {
    assert_eq!(
        requests("keyboard-layout"),
        [Request::KeyboardLayouts(None)]
    );
    assert_eq!(
        requests("keyboard-layout 2"),
        [Request::KeyboardLayouts(Some(LayoutSwitch::Number(2)))]
    );
    assert_eq!(
        requests("keyboard-layout prev"),
        [Request::KeyboardLayouts(Some(LayoutSwitch::Previous))]
    );
    assert_eq!(
        mistake("keyboard-layout sideways"),
        "no keyboard layout sideways"
    );
}

#[test]
fn the_pointer_moves_to_a_point_or_by_an_amount() {
    assert_eq!(
        requests("input pointer move-by -3 4.5"),
        [Request::Pointer(PointerAction::MoveBy {
            dx: -3.0,
            dy: 4.5
        })]
    );
    assert_eq!(
        requests("input pointer move 3 4"),
        [Request::Pointer(PointerAction::MoveTo { x: 3.0, y: 4.0 })]
    );
}

#[test]
fn a_touchpad_swipes_and_pinches() {
    assert_eq!(
        requests("input pointer swipe 3 40 -10"),
        [Request::Pointer(PointerAction::Swipe {
            fingers: 3,
            dx: 40.0,
            dy: -10.0
        })]
    );
    assert_eq!(
        requests("input pointer pinch 2 1.5 10"),
        [Request::Pointer(PointerAction::Pinch {
            fingers: 2,
            scale: 1.5,
            rotation: 10.0
        })]
    );
    assert_eq!(
        requests("input pointer swipe-begin 3"),
        [Request::Pointer(PointerAction::SwipeBegin { fingers: 3 })]
    );
    assert_eq!(
        requests("input pointer swipe-by 12 -4"),
        [Request::Pointer(PointerAction::SwipeBy {
            dx: 12.0,
            dy: -4.0
        })]
    );
    assert_eq!(
        requests("input pointer swipe-cancel"),
        [Request::Pointer(PointerAction::SwipeEnd {
            cancelled: true
        })]
    );
    assert_eq!(
        requests("input pointer scroll-fingers 30 0"),
        [Request::Pointer(PointerAction::ScrollFingers {
            dx: 30.0,
            dy: 0.0
        })]
    );
    assert_eq!(
        requests("input pointer scroll-lifted"),
        [Request::Pointer(PointerAction::ScrollLifted)]
    );
    assert_eq!(
        mistake("input pointer swipe three 1 1"),
        "input pointer swipe needs fingers, dx and dy"
    );
}

#[test]
fn actions_are_named_as_shortcuts_run_them() {
    assert_eq!(requests("action"), [Request::Actions]);
    assert_eq!(
        requests("action tile left"),
        [Request::Action(Action::Tile(crate::settings::Side::Left))]
    );
    assert_eq!(
        requests("action switch-workspace back"),
        [Request::Action(Action::SwitchWorkspace(
            WorkspaceTarget::Back
        ))]
    );
    assert_eq!(
        requests("action screenshot-window"),
        [Request::Action(Action::Shell(
            crate::settings::ShellAction::ScreenshotWindow
        ))]
    );
    assert_eq!(requests("lock"), [Request::Action(Action::LockScreen)]);
    assert_eq!(mistake("action switch-windows"), "no action switch-windows");
    assert_eq!(mistake("action tile up"), "no action tile up");
}

#[test]
fn displays_go_dark_one_or_all() {
    assert_eq!(
        requests("output DP-1 power off"),
        [Request::OutputPower {
            output: Some("DP-1".to_owned()),
            on: false
        }]
    );
    assert_eq!(
        requests("output all power on"),
        [Request::OutputPower {
            output: None,
            on: true
        }]
    );
    assert_eq!(mistake("output power dim"), "power is on or off, not dim");
}

#[test]
fn activity_request_parses_with_no_arguments() {
    assert_eq!(requests("activity"), [Request::Activity]);
    assert_eq!(mistake("activity now"), "activity takes nothing");
}

#[test]
fn typed_words_keep_their_spaces() {
    assert_eq!(
        requests("input type hello world"),
        [Request::Type("hello world".to_owned())]
    );
}

#[test]
fn autostart_and_tray_requests_parse_and_enforce_bounds() {
    assert_eq!(
        requests(
            "autostart-background register hidden org.example.Chat Chat 42 app-meridian-chat-1.scope"
        ),
        [Request::AutostartBackground {
            mode: meridian_desktop::StartupWindowMode::Hidden,
            app_id: "org.example.Chat".to_owned(),
            wm_class: Some("Chat".to_owned()),
            pid: Some(42),
            scope: Some("app-meridian-chat-1.scope".to_owned()),
        }]
    );
    assert_eq!(
        requests("autostart-background attach org.example.Chat 42 -"),
        [Request::AutostartAttach {
            app_id: "org.example.Chat".to_owned(),
            pid: Some(42),
            scope: None,
        }]
    );
    assert_eq!(
        requests("tray-item add :1.5/StatusNotifierItem 100 chat -"),
        [Request::TrayItem(TrayItemUpdate::Add {
            key: ":1.5/StatusNotifierItem".to_owned(),
            pid: Some(100),
            app_id: Some("chat".to_owned()),
            scope: None,
        })]
    );
    assert_eq!(
        requests("tray-item remove :1.5/StatusNotifierItem"),
        [Request::TrayItem(TrayItemUpdate::Remove(
            ":1.5/StatusNotifierItem".to_owned()
        ))]
    );
    assert_eq!(
        requests("tray-item clear"),
        [Request::TrayItem(TrayItemUpdate::Clear)]
    );
    assert_eq!(
        requests("autostart-reveal org.example.Chat"),
        [Request::AutostartReveal("org.example.Chat".to_owned())]
    );
    let oversized = "a".repeat(MAX_FIELD_BYTES + 1);
    assert!(parse_line(&format!("autostart-reveal {oversized}")).is_err());
    assert!(parse_line("autostart-background register normal app - 0 -").is_err());
}
