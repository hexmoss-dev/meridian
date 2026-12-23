use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

use super::check_within;

fn process_running(pid: i32) -> bool {
    let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
        return false;
    };
    let Some((_, rest)) = stat.rsplit_once(") ") else {
        return false;
    };
    !matches!(rest.as_bytes().first(), Some(b'Z' | b'X' | b'x'))
}

#[test]
fn timed_out_custom_check_kills_grandchild_process_group() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pid_file = dir.path().join("child.pid");
    let script = format!("sleep 30 & echo $! > '{}'; wait", pid_file.display());

    let mut running = meridian_loop::Loop::new().expect("event loop");
    let done = Rc::new(Cell::new(false));
    let mark_done = Rc::clone(&done);
    meridian_loop::spawn(async move {
        let result = check_within(&script, Duration::from_millis(250)).await;
        assert!(result.is_none());
        mark_done.set(true);
    });
    running.turn_until(|| done.get());

    let pid: i32 = std::fs::read_to_string(&pid_file)
        .expect("grandchild pid written")
        .trim()
        .parse()
        .expect("numeric pid");
    let deadline = Instant::now() + Duration::from_millis(500);
    while process_running(pid) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    let alive = process_running(pid);
    if alive && let Some(raw) = rustix::process::Pid::from_raw(pid) {
        let _ = rustix::process::kill_process(raw, rustix::process::Signal::KILL);
    }
    assert!(
        !alive,
        "timed-out custom check left grandchild {pid} running"
    );
}

#[test]
fn custom_check_caps_stdout_and_returns_first_line() {
    let mut running = meridian_loop::Loop::new().expect("event loop");
    let got = Rc::new(std::cell::RefCell::new(None));
    let store = Rc::clone(&got);
    meridian_loop::spawn(async move {
        let outcome = check_within(
            "printf 'ready\\n'; head -c 262144 /dev/zero | tr '\\0' 'x'",
            Duration::from_secs(2),
        )
        .await;
        *store.borrow_mut() = Some(outcome);
    });
    running.turn_until(|| got.borrow().is_some());
    let outcome = got.borrow().clone().expect("completed");
    assert_eq!(outcome.map(|(_, line)| line), Some("ready".to_owned()));
}
