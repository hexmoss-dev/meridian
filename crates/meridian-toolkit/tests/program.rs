use std::process::Command;

use meridian_testing::{Session, wait_until};
use meridian_toolkit::{
    App, Body, Context, OpenTarget, Page, Program, Sender, label,
    surface::{Component, Surface, WindowOptions, window},
};

const AS_PROGRAM: &str = "MERIDIAN_TOOLKIT_PROGRAM";

const ID: &str = "io.github.meridian_de.ToolkitTest";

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
            "/io/github/meridian_de/ToolkitTest",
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

const OPENER_ID: &str = "io.github.meridian_de.ToolkitOpenTest";
const OPENER_PATH: &str = "/io/github/meridian_de/ToolkitOpenTest";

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
