//! Peer-credential sandbox detection on the main Wayland listening socket.

#![expect(
    clippy::unwrap_used,
    reason = "helpers fail the test by panicking, as the tests do"
)]

use std::{
    collections::BTreeSet,
    io::{BufRead, BufReader, Read, Write},
    os::unix::{fs::FileTypeExt, net::UnixStream},
    path::{Path, PathBuf},
    process::{Child, ChildStdout, Command, Stdio},
    time::{Duration, Instant},
};

use meridian_testing::sandbox::globals;

use crate::support::{Solid, wait_until};

const SOCKET_ENV: &str = "MERIDIAN_TEST_MAIN_WAYLAND_SOCKET";

const PRIVILEGED_CHECKED: &[&str] = &[
    "zwp_virtual_keyboard_manager_v1",
    "zwlr_virtual_pointer_manager_v1",
    "meridian_eis_v1",
    "meridian_input_capture_v1",
    "ext_data_control_manager_v1",
    "zwlr_data_control_manager_v1",
    "ext_image_copy_capture_manager_v1",
    "zwlr_screencopy_manager_v1",
    "ext_session_lock_manager_v1",
    "zwlr_layer_shell_v1",
    "wp_security_context_manager_v1",
];

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn wait_for_path(path: &Path) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !path.exists() {
        assert!(
            Instant::now() < deadline,
            "{} never appeared",
            path.display()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn wayland_socket(runtime: &Path) -> PathBuf {
    std::fs::read_dir(runtime)
        .unwrap()
        .filter_map(Result::ok)
        .find(|entry| {
            entry.file_type().is_ok_and(|kind| kind.is_socket())
                && entry.file_name().to_string_lossy().starts_with("wayland-")
        })
        .expect("a Wayland socket")
        .path()
}

fn ask_control(control: &Path, words: &[&str]) -> serde_json::Value {
    let mut stream = UnixStream::connect(control).expect("meridian control socket");
    stream
        .write_all(format!("{}\n", words.join("\x1f")).as_bytes())
        .unwrap();
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).unwrap();
    serde_json::from_str(&line).expect("control JSON response")
}

fn spawn_headless_meridian(runtime: &Path, control: &Path) -> Running {
    let child = Command::new(env!("CARGO_BIN_EXE_meridian"))
        .args(["--headless", "--output-size", "640x480", "--control"])
        .arg(control)
        .env("XDG_RUNTIME_DIR", runtime)
        .env_remove("WAYLAND_DISPLAY")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("meridian runs");
    wait_for_path(control);
    Running(child)
}

fn spawn_sandboxed_probe(socket: &Path) -> (Running, BufReader<ChildStdout>, BTreeSet<String>) {
    let mut probe = Running(
        Command::new("unshare")
            .args(["-Urpf", "--mount-proc"])
            .arg(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "security::sandboxed_main_socket_probe",
                "--nocapture",
            ])
            .env(SOCKET_ENV, socket)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("unshare runs sandboxed probe"),
    );
    let mut reader = BufReader::new(probe.0.stdout.take().expect("probe stdout"));
    let mut boxed_globals = BTreeSet::new();
    let mut line = String::new();
    while reader.read_line(&mut line).expect("probe output line") > 0 {
        let trimmed = line.trim();
        if trimmed == "---" {
            break;
        }
        if !trimmed.is_empty() && !trimmed.starts_with("running ") && !trimmed.starts_with("test ")
        {
            boxed_globals.insert(trimmed.to_owned());
        }
        line.clear();
    }
    (probe, reader, boxed_globals)
}

fn wait_for_window(control: &Path, app_id: &str) -> serde_json::Value {
    let mut found = None;
    wait_until(
        || {
            let reply = ask_control(control, &["window"]);
            found = reply["windows"]
                .as_array()
                .and_then(|windows| windows.iter().find(|entry| entry["app_id"] == app_id))
                .cloned();
            found.is_some()
        },
        "sandboxed window mapped",
    );
    found.expect("sandboxed window")
}

#[test]
#[ignore = "helper spawned inside a child PID namespace by the test below"]
fn sandboxed_main_socket_probe() {
    let socket = std::env::var_os(SOCKET_ENV).expect("test Wayland socket env");
    let listed = globals(UnixStream::connect(&socket).expect("connect for globals"));
    let mut out = std::io::stdout().lock();
    for interface in listed {
        writeln!(out, "{interface}").unwrap();
    }
    writeln!(out, "---").unwrap();
    out.flush().unwrap();

    let _window = Solid::new("direct-boxed", 0x0000FF)
        .run(UnixStream::connect(&socket).expect("connect for window"));
    let mut byte = [0_u8; 1];
    let _ = std::io::stdin().read(&mut byte);
}

#[test]
fn main_socket_detects_sandboxed_peers_and_hides_privileged_globals() {
    let directory = tempfile::tempdir().unwrap();
    let control = directory.path().join("control.sock");
    let _meridian = spawn_headless_meridian(directory.path(), &control);
    let socket = wayland_socket(directory.path());

    let host_globals = globals(UnixStream::connect(&socket).expect("host connects"));
    for interface in PRIVILEGED_CHECKED {
        assert!(
            host_globals.contains(*interface),
            "host client missing {interface}: {host_globals:?}"
        );
    }

    let (mut probe, mut reader, boxed_globals) = spawn_sandboxed_probe(&socket);
    assert!(
        boxed_globals.contains("wl_compositor") && boxed_globals.contains("xdg_wm_base"),
        "sandboxed peer did not list core globals: {boxed_globals:?}"
    );
    for interface in PRIVILEGED_CHECKED {
        assert!(
            !boxed_globals.contains(*interface),
            "sandboxed peer on main socket unexpectedly saw {interface}"
        );
    }

    let window = wait_for_window(&control, "direct-boxed");
    assert_eq!(
        window["sandbox"]["engine"].as_str(),
        Some("detected"),
        "expected detected sandbox on direct-socket peer: {window}"
    );
    drop(probe.0.stdin.take());
    let mut rest = String::new();
    let _ = reader.read_to_string(&mut rest);
    let _ = probe.0.wait();
}
