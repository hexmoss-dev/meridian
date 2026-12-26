use std::process::Command;

use meridian_testing::{Session, wait_until};
use meridian_toolkit::{
    App, Body, Context, OpenTarget, Page, Program, Sender, label,
    surface::{Component, Surface, WindowOptions, window},
};

const AS_PROGRAM: &str = "MERIDIAN_TOOLKIT_PROGRAM";

const ID: &str = "org.hexmoss.meridian.ToolkitTest";

#[derive(Clone, Debug)]
enum Told {
    Close,
}

#[derive(Default)]
struct Closing {
    closed: bool,
}

impl Component for Closing {
    type Message = Told;

    fn update(&mut self, Told::Close: Told) {
        self.closed = true;
    }

    fn view(&self, _: &Context) -> Vec<Surface<Told>> {
        if self.closed {
            return Vec::new();
        }
        vec![
            window(
                "main",
                WindowOptions::new().title("Closing").app_id(ID),
                label("Open"),
            )
            .on_close(Told::Close),
        ]
    }
}

#[test]
fn program() {
    if std::env::var_os(AS_PROGRAM).is_none_or(|test| test != "program::program") {
        return;
    }
    let ran = Program::new(ID)
        .on_arguments(|given| {
            given
                .iter()
                .any(|argument| argument == "close")
                .then_some(Told::Close)
                .into_iter()
                .collect()
        })
        .action("close", Told::Close)
        .run_component(|_, _| Closing::default());
    assert_eq!(ran, std::process::ExitCode::SUCCESS);
}

struct Saving {
    sender: Sender<Asked>,
    asked: u32,
}

#[derive(Clone)]
enum Asked {
    Close,
}

impl App for Saving {
    type Message = Asked;

    fn update(&mut self, Asked::Close: Asked) {
        self.asked += 1;
        if self.asked == 2 {
            self.sender.close();
        }
    }

    fn body(&self, _: &Context) -> Body<Asked> {
        Body::page(Page::new(label("Unsaved"))).on_close(Asked::Close)
    }
}

#[test]
fn app() {
    if std::env::var_os(AS_PROGRAM).is_none_or(|test| test != "program::app") {
        return;
    }
    let ran = Program::new(ID)
        .name("Saving")
        .size(300, 200)
        .run(|sender| Saving { sender, asked: 0 });
    assert_eq!(ran, std::process::ExitCode::SUCCESS);
}

fn started(session: &Session, arguments: &[&str]) -> Command {
    started_as(session, "program::program", arguments)
}

fn started_as(session: &Session, test: &str, arguments: &[&str]) -> Command {
    let mut command = session.command(std::env::current_exe().expect("the test binary"));
    command
        .env(AS_PROGRAM, test)
        .args(["--exact", test, "--nocapture", "--test-threads", "1"])
        .args(arguments);
    command
}

#[test]
fn a_program_started_again_tells_the_one_running_which_ends_once_it_shows_nothing() {
    let session = Session::start();
    let mut first = session.client(started(&session, &[]));
    wait_until("its window", || !session.compositor().windows().is_empty());
    let mut again = session.client(started(&session, &["close"]));
    assert!(again.wait().success(), "{:?}", again.heard());
    assert!(first.wait().success(), "{:?}", first.heard());
}

#[test]
fn a_program_is_told_the_actions_asked_of_it() {
    let session = Session::start();
    let mut first = session.client(started(&session, &[]));
    wait_until("its window", || !session.compositor().windows().is_empty());
    let bus = session.session_bus().connect();
    let ask = |action: &str| {
        bus.call_method(
            Some(ID),
            "/org/hexmoss/meridian/ToolkitTest",
            Some("org.freedesktop.Application"),
            "ActivateAction",
            &(
                action,
                Vec::<zbus::zvariant::Value<'_>>::new(),
                std::collections::HashMap::<&str, zbus::zvariant::Value<'_>>::new(),
            ),
        )
    };
    assert!(ask("missing").is_err(), "an action it does not have");
    ask("close").expect("the action asked for");
    assert!(first.wait().success(), "{:?}", first.heard());
}

#[test]
fn an_app_asked_to_close_is_told_first_and_closes_its_window_itself() {
    let session = Session::start();
    let compositor = session.compositor();
    let mut app = session.client(started_as(&session, "program::app", &[]));
    wait_until("its window, named as the program is", || {
        compositor
            .windows()
            .iter()
            .any(|window| window.title == "Saving" && window.app_id == ID)
    });
    compositor.settle();
    compositor.chord(&["Control_L", "w"]);
    compositor.settle();
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(
        !compositor.windows().is_empty(),
        "asked first, the window stays"
    );
    compositor.chord(&["Control_L", "w"]);
    assert!(app.wait().success(), "{:?}", app.heard());
    assert_eq!(compositor.windows(), []);
}

#[test]
fn a_program_maps_its_window_without_a_session_bus() {
    let session = Session::start();
    let compositor = session.compositor();
    let mut command = started_as(&session, "program::app", &[]);
    command.env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent/bus");
    let mut app = session.client(command);
    wait_until("its window maps without a session bus", || {
        compositor
            .windows()
            .iter()
            .any(|window| window.title == "Saving" && window.app_id == ID)
    });
    compositor.settle();
    compositor.chord(&["Control_L", "w"]);
    compositor.settle();
    compositor.chord(&["Control_L", "w"]);
    assert!(app.wait().success(), "{:?}", app.heard());
}

const OPENER_ID: &str = "org.hexmoss.meridian.ToolkitOpenTest";
const OPENER_PATH: &str = "/org/hexmoss/meridian/ToolkitOpenTest";

#[derive(Clone)]
enum OpenerMsg {
    Opened(Vec<OpenTarget>),
}

struct Opener {
    sender: Sender<OpenerMsg>,
    received: Vec<OpenTarget>,
}

impl App for Opener {
    type Message = OpenerMsg;

    fn update(&mut self, OpenerMsg::Opened(targets): OpenerMsg) {
        for target in targets {
            let matches = match &target {
                OpenTarget::Path(path) => path.extension().is_some_and(|ext| ext == "torrent"),
                OpenTarget::Uri(uri) => uri.starts_with("magnet:"),
            };
            if matches {
                self.received.push(target);
            }
        }
        if self.received.len() >= 2 {
            if let Ok(log) = std::env::var("MERIDIAN_TOOLKIT_OPEN_LOG") {
                let lines: Vec<String> = self
                    .received
                    .iter()
                    .map(|target| match target {
                        OpenTarget::Path(path) => format!("path:{}", path.display()),
                        OpenTarget::Uri(uri) => format!("uri:{uri}"),
                    })
                    .collect();
                let _ = std::fs::write(log, lines.join("\n"));
            }
            self.sender.close();
        }
    }

    fn body(&self, _: &Context) -> Body<OpenerMsg> {
        Body::page(Page::new(label("Opener")))
    }
}

#[test]
fn opener() {
    if std::env::var_os(AS_PROGRAM).is_none_or(|test| test != "program::opener") {
        return;
    }
    let ran = Program::new(OPENER_ID)
        .name("Opener")
        .size(300, 200)
        .on_open(|targets| vec![OpenerMsg::Opened(targets.to_vec())])
        .run(|sender| Opener {
            sender,
            received: Vec::new(),
        });
    assert_eq!(ran, std::process::ExitCode::SUCCESS);
}

#[test]
fn second_instance_forwards_relative_files_and_uris_to_on_open() {
    let session = Session::start();
    let work_dir = tempfile::tempdir().expect("temp working dir");
    let log_path = work_dir.path().join("opened.txt");

    let mut primary_cmd = started_as(&session, "program::opener", &[]);
    primary_cmd.env("MERIDIAN_TOOLKIT_OPEN_LOG", &log_path);
    let mut first = session.client(primary_cmd);
    wait_until("opener window", || {
        !session.compositor().windows().is_empty()
    });

    let mut second_cmd = started_as(
        &session,
        "program::opener",
        &["sample.torrent", "magnet:?xt=urn:btih:deadbeef"],
    );
    second_cmd.current_dir(work_dir.path());
    let mut again = session.client(second_cmd);
    assert!(again.wait().success(), "{:?}", again.heard());
    assert!(first.wait().success(), "{:?}", first.heard());

    let recorded = std::fs::read_to_string(&log_path).expect("recorded opened targets");
    let expected_path = work_dir.path().join("sample.torrent");
    assert_eq!(
        recorded,
        format!(
            "path:{}\nuri:magnet:?xt=urn:btih:deadbeef",
            expected_path.display()
        )
    );
}

#[test]
fn dbus_open_forwards_file_and_magnet_uris_to_on_open() {
    let session = Session::start();
    let work_dir = tempfile::tempdir().expect("temp working dir");
    let log_path = work_dir.path().join("opened-dbus.txt");

    let mut primary_cmd = started_as(&session, "program::opener", &[]);
    primary_cmd.env("MERIDIAN_TOOLKIT_OPEN_LOG", &log_path);
    let mut first = session.client(primary_cmd);
    wait_until("opener window", || {
        !session.compositor().windows().is_empty()
    });

    let bus = session.session_bus().connect();
    bus.call_method(
        Some(OPENER_ID),
        OPENER_PATH,
        Some("org.freedesktop.Application"),
        "Open",
        &(
            vec![
                "file:///tmp/my%20file.torrent",
                "magnet:?xt=urn:btih:01234567",
            ],
            std::collections::HashMap::<&str, zbus::zvariant::Value<'_>>::new(),
        ),
    )
    .expect("D-Bus Open call");
    assert!(first.wait().success(), "{:?}", first.heard());

    let recorded = std::fs::read_to_string(&log_path).expect("recorded dbus targets");
    assert_eq!(
        recorded,
        "path:/tmp/my file.torrent\nuri:magnet:?xt=urn:btih:01234567"
    );
}

const BG_ID: &str = "org.hexmoss.meridian.ToolkitBackgroundTest";
const BG_PATH: &str = "/org/hexmoss/meridian/ToolkitBackgroundTest";

#[derive(Clone)]
enum BgMsg {
    Args(Vec<String>),
    Opened(Vec<OpenTarget>),
    SetKeepInBackground(bool),
    Close,
}

struct BackgroundPlayer {
    sender: Sender<BgMsg>,
    entries: Vec<String>,
}

impl BackgroundPlayer {
    fn flush_log(&self) {
        if let Ok(path) = std::env::var("MERIDIAN_TOOLKIT_BG_LOG") {
            let _ = std::fs::write(path, self.entries.join("\n"));
        }
    }
}

impl App for BackgroundPlayer {
    type Message = BgMsg;

    fn update(&mut self, msg: BgMsg) {
        match msg {
            BgMsg::Args(flags) => {
                for flag in flags {
                    self.entries.push(format!("flag:{flag}"));
                }
                self.flush_log();
            }
            BgMsg::Opened(targets) => {
                for target in targets {
                    let line = match target {
                        OpenTarget::Path(path) => format!("open:{}", path.display()),
                        OpenTarget::Uri(uri) => format!("uri:{uri}"),
                    };
                    self.entries.push(line);
                }
                self.flush_log();
            }
            BgMsg::SetKeepInBackground(keep) => {
                self.sender.set_keep_in_background(keep);
                self.entries.push(format!("keep:{keep}"));
                self.flush_log();
            }
            BgMsg::Close => self.sender.close(),
        }
    }

    fn body(&self, _: &Context) -> Body<BgMsg> {
        Body::page(Page::new(label("BackgroundPlayer")))
    }
}

#[test]
fn background_app() {
    if std::env::var_os(AS_PROGRAM).is_none_or(|test| test != "program::background_app") {
        return;
    }
    let ran = Program::new(BG_ID)
        .name("BackgroundPlayer")
        .size(300, 200)
        .keep_in_background(true)
        .on_arguments_in(|args, cwd| {
            let mut flags = Vec::new();
            for arg in args {
                if arg == "--append" || arg == "--replace" {
                    flags.push(arg.clone());
                } else if std::path::Path::new(arg)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("flac"))
                    && let OpenTarget::Path(path) = OpenTarget::of_argument_in(arg, cwd)
                {
                    flags.push(format!("cwd:{}", path.display()));
                }
            }
            if flags.is_empty() {
                Vec::new()
            } else {
                vec![BgMsg::Args(flags)]
            }
        })
        .on_open(|targets| {
            let matching: Vec<OpenTarget> = targets
                .iter()
                .filter(|target| match target {
                    OpenTarget::Path(path) => path.extension().is_some_and(|ext| ext == "flac"),
                    OpenTarget::Uri(_) => false,
                })
                .cloned()
                .collect();
            if matching.is_empty() {
                Vec::new()
            } else {
                vec![BgMsg::Opened(matching)]
            }
        })
        .action("present-mode", BgMsg::SetKeepInBackground(false))
        .action("background-mode", BgMsg::SetKeepInBackground(true))
        .action("close", BgMsg::Close)
        .run(|sender| BackgroundPlayer {
            sender,
            entries: Vec::new(),
        });
    assert_eq!(ran, std::process::ExitCode::SUCCESS);
}

fn bg_action(bus: &zbus::blocking::Connection, action: &str) {
    bus.call_method(
        Some(BG_ID),
        BG_PATH,
        Some("org.freedesktop.Application"),
        "ActivateAction",
        &(
            action,
            Vec::<zbus::zvariant::Value<'_>>::new(),
            std::collections::HashMap::<&str, zbus::zvariant::Value<'_>>::new(),
        ),
    )
    .expect("ActivateAction");
}

fn bg_open(bus: &zbus::blocking::Connection, uris: Vec<&str>, token: Option<&str>) {
    let mut data = std::collections::HashMap::<&str, zbus::zvariant::Value<'_>>::new();
    if let Some(tok) = token {
        data.insert("activation-token", zbus::zvariant::Value::from(tok));
    }
    bus.call_method(
        Some(BG_ID),
        BG_PATH,
        Some("org.freedesktop.Application"),
        "Open",
        &(uris, data),
    )
    .expect("D-Bus Open");
}

fn bg_command_line(
    bus: &zbus::blocking::Connection,
    args: Vec<&str>,
    cwd: Option<&str>,
    token: Option<&str>,
) {
    let mut options = std::collections::HashMap::<&str, zbus::zvariant::Value<'_>>::new();
    if let Some(dir) = cwd {
        options.insert("cwd", zbus::zvariant::Value::from(dir));
    }
    if let Some(tok) = token {
        options.insert("activation-token", zbus::zvariant::Value::from(tok));
    }
    bus.call_method(
        Some(BG_ID),
        BG_PATH,
        Some("org.hexmoss.meridian.Program"),
        "CommandLine",
        &(args, options),
    )
    .expect("Program::CommandLine");
}

#[test]
fn keep_in_background_skips_present_for_paths_and_honors_bare_launch_and_runtime_toggle() {
    let session = Session::start();
    let compositor = session.compositor();
    let work_dir = tempfile::tempdir().expect("temp working dir");
    let log_path = work_dir.path().join("bg-log.txt");

    let mut primary_cmd = started_as(&session, "program::background_app", &[]);
    primary_cmd.env("MERIDIAN_TOOLKIT_BG_LOG", &log_path);
    let mut primary = session.client(primary_cmd);
    let bg_window = compositor.wait_window("BackgroundPlayer");

    let mut other = session.client(started_as(&session, "program::app", &[]));
    let other_window = compositor.wait_window("Saving");
    wait_until("Saving focused", || {
        compositor.window(other_window.id).focused
    });

    // 1. Secondary process handoff with a relative path stays in the background.
    let mut second_cmd = started_as(&session, "program::background_app", &["song.flac"]);
    second_cmd.current_dir(work_dir.path());
    second_cmd.env("XDG_ACTIVATION_TOKEN", "ignored-token");
    let mut second = session.client(second_cmd);
    assert!(second.wait().success(), "{:?}", second.heard());

    let expected_song = work_dir.path().join("song.flac");
    wait_until("secondary process path recorded", || {
        std::fs::read_to_string(&log_path).is_ok_and(|text| {
            text.contains(&format!("flag:cwd:{}", expected_song.display()))
                && text.contains(&format!("open:{}", expected_song.display()))
        })
    });
    compositor.settle();
    let bg = compositor.window(bg_window.id);
    assert!(!bg.focused && !bg.attention, "must stay background: {bg:?}");
    assert!(compositor.window(other_window.id).focused);

    // 2. CommandLine with --append, relative path, cwd, and token stays in the background.
    let bus = session.session_bus().connect();
    bg_command_line(
        &bus,
        vec!["--append", "album.flac"],
        Some(work_dir.path().to_str().expect("utf8 temp dir")),
        Some("ignored-cli-token"),
    );
    let expected_album = work_dir.path().join("album.flac");
    wait_until("CLI flag and cwd-resolved path recorded", || {
        std::fs::read_to_string(&log_path).is_ok_and(|text| {
            text.contains("flag:--append")
                && text.contains(&format!("flag:cwd:{}", expected_album.display()))
                && text.contains(&format!("open:{}", expected_album.display()))
        })
    });
    compositor.settle();
    let bg = compositor.window(bg_window.id);
    assert!(!bg.focused && !bg.attention, "must stay background: {bg:?}");

    // 3. D-Bus Open with a file URI stays in the background while keep_in_background is true.
    bg_open(&bus, vec!["file:///tmp/bg%20track.flac"], Some("dbus-tok"));
    wait_until("D-Bus background Open recorded", || {
        std::fs::read_to_string(&log_path)
            .is_ok_and(|text| text.contains("open:/tmp/bg track.flac"))
    });
    compositor.settle();
    let bg = compositor.window(bg_window.id);
    assert!(!bg.focused && !bg.attention, "must stay background: {bg:?}");

    // 4. Bare CommandLine launch still presents the primary window.
    bg_command_line(&bus, Vec::new(), None, None);
    wait_until("bare launch activates BackgroundPlayer", || {
        let info = compositor.window(bg_window.id);
        info.focused || info.attention
    });

    compositor.focus(bg_window.id);
    wait_until("bg focused", || compositor.window(bg_window.id).focused);
    compositor.focus(other_window.id);
    wait_until("Saving refocused", || {
        let bg = compositor.window(bg_window.id);
        compositor.window(other_window.id).focused && !bg.focused && !bg.attention
    });

    // 5. Runtime toggle via Sender::set_keep_in_background(false) restores presentation on Open.
    bg_action(&bus, "present-mode");
    wait_until("keep:false logged", || {
        std::fs::read_to_string(&log_path).is_ok_and(|text| text.contains("keep:false"))
    });
    bg_open(&bus, vec!["file:///tmp/fg%20track.flac"], None);
    wait_until("D-Bus Open after runtime toggle activates window", || {
        let info = compositor.window(bg_window.id);
        std::fs::read_to_string(&log_path)
            .is_ok_and(|text| text.contains("open:/tmp/fg track.flac"))
            && (info.focused || info.attention)
    });

    bg_action(&bus, "close");
    assert!(primary.wait().success(), "{:?}", primary.heard());
    compositor.focus(other_window.id);
    compositor.settle();
    compositor.chord(&["Control_L", "w"]);
    compositor.settle();
    compositor.chord(&["Control_L", "w"]);
    assert!(other.wait().success(), "{:?}", other.heard());
}

fn run_sandboxed_dbus_script(dir: &std::path::Path, bus_address: &str, script: &str) {
    let info = dir.join("sandbox-flatpak-info");
    std::fs::write(&info, "[Application]\nname=org.example.Sandboxed\n").expect("flatpak-info");
    let socket_dir = bus_address
        .strip_prefix("unix:path=")
        .and_then(|rest| rest.split(',').next())
        .map(std::path::Path::new)
        .and_then(std::path::Path::parent)
        .expect("bus socket directory");
    let output = Command::new("bwrap")
        .args(["--die-with-parent"])
        .args(["--ro-bind", "/usr", "/usr"])
        .args(["--symlink", "usr/lib64", "/lib64"])
        .args(["--symlink", "usr/lib", "/lib"])
        .args(["--symlink", "usr/bin", "/bin"])
        .args(["--proc", "/proc", "--dev", "/dev"])
        .arg("--bind")
        .args([socket_dir, socket_dir])
        .arg("--ro-bind")
        .arg(&info)
        .arg("/.flatpak-info")
        .env("DBUS_SESSION_BUS_ADDRESS", bus_address)
        .args(["python3", "-c", script])
        .output()
        .expect("bwrap runs");
    assert!(
        output.status.success(),
        "sandboxed CommandLine check failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn sandboxed_caller_is_denied_command_line_and_oversized_args_are_rejected() {
    let session = Session::start();
    let mut first = session.client(started(&session, &[]));
    wait_until("its window", || !session.compositor().windows().is_empty());

    let script = r"
import sys
import gi
gi.require_version('Gio', '2.0')
from gi.repository import Gio, GLib

bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
try:
    bus.call_sync(
        'org.hexmoss.meridian.ToolkitTest',
        '/org/hexmoss/meridian/ToolkitTest',
        'org.hexmoss.meridian.Program',
        'CommandLine',
        GLib.Variant('(asa{sv})', (['close'], {})),
        None,
        Gio.DBusCallFlags.NONE,
        5000,
        None,
    )
    sys.exit('CommandLine unexpectedly succeeded from sandbox')
except GLib.Error as err:
    assert 'AccessDenied' in err.message, err.message
";
    run_sandboxed_dbus_script(session.directory(), session.session_bus().address(), script);
    assert_eq!(session.compositor().windows().len(), 1);

    let bus = session.session_bus().connect();
    let empty_options: std::collections::HashMap<&str, zbus::zvariant::Value<'_>> =
        std::collections::HashMap::new();
    let too_many_args: Vec<&str> = vec!["arg"; 1025];
    let arg_error = bus
        .call_method(
            Some(ID),
            "/org/hexmoss/meridian/ToolkitTest",
            Some("org.hexmoss.meridian.Program"),
            "CommandLine",
            &(too_many_args, &empty_options),
        )
        .expect_err("oversized CommandLine argument list must fail");
    assert!(arg_error.to_string().contains("InvalidArgs"), "{arg_error}");

    let too_many_uris: Vec<&str> = vec!["file:///tmp/a"; 1025];
    let uri_error = bus
        .call_method(
            Some(ID),
            "/org/hexmoss/meridian/ToolkitTest",
            Some("org.freedesktop.Application"),
            "Open",
            &(too_many_uris, &empty_options),
        )
        .expect_err("oversized Open URI list must fail");
    assert!(uri_error.to_string().contains("InvalidArgs"), "{uri_error}");

    bus.call_method(
        Some(ID),
        "/org/hexmoss/meridian/ToolkitTest",
        Some("org.hexmoss.meridian.Program"),
        "CommandLine",
        &(vec!["close"], &empty_options),
    )
    .expect("unsandboxed CommandLine succeeds");
    assert!(first.wait().success(), "{:?}", first.heard());
}
