use std::{fs, path::Path};

use super::*;

fn run_shell(
    script: &str,
    current: &str,
    new: &str,
    patience: Duration,
    kill_on_abort: bool,
) -> io::Result<Changed> {
    run_with_killer(
        OsStr::new("sh"),
        &[OsStr::new("-c"), OsStr::new(script)],
        current,
        new,
        patience,
        kill_on_abort,
    )
}

#[test]
fn timed_out_passwd_child_is_killed_and_reaped() {
    let folder = tempfile::tempdir().expect("temp folder");
    let pid_file = folder.path().join("pid");
    let script = format!("echo $$ > \"{}\"\nexec sleep 60\n", pid_file.display());

    let outcome = run_shell(&script, "old", "new", Duration::from_millis(300), true);
    assert_eq!(
        outcome.expect_err("stalled child times out").kind(),
        io::ErrorKind::TimedOut
    );

    let pid: i32 = fs::read_to_string(&pid_file)
        .expect("script wrote its pid")
        .trim()
        .parse()
        .expect("numeric pid");
    let leaked = Path::new(&format!("/proc/{pid}")).exists();
    if leaked && let Some(raw) = rustix::process::Pid::from_raw(pid) {
        let _ = rustix::process::kill_process(raw, rustix::process::Signal::KILL);
    }
    assert!(
        !leaked,
        "timed-out passwd child {pid} was not killed and reaped"
    );
}

#[test]
fn passwords_with_line_breaks_or_nul_are_rejected_before_spawning() {
    let folder = tempfile::tempdir().expect("temp folder");
    let ran = folder.path().join("ran");
    let script = format!("touch \"{}\"\n", ran.display());

    for (current, new) in [
        ("old\ninjected", "new"),
        ("old", "new\rinjected"),
        ("old", "new\0injected"),
    ] {
        let error = run_shell(&script, current, new, Duration::from_secs(2), true)
            .expect_err("control characters must be rejected");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }
    assert!(
        !ran.exists(),
        "passwd must not spawn when input has line breaks or NUL"
    );
}

#[test]
fn refused_passwd_exits_on_pty_eof_without_needing_kill() {
    let folder = tempfile::tempdir().expect("temp folder");
    let pid_file = folder.path().join("pid");
    let script = format!(
        "trap '' HUP\n\
             echo $$ > \"{}\"\n\
             printf 'Current password: '\n\
             IFS= read -r _ || exit 1\n\
             printf '\\nNew password: '\n\
             IFS= read -r _ || exit 1\n\
             printf '\\nBAD PASSWORD: too short\\nNew password: '\n\
             IFS= read -r _ || exit 1\n\
             exit 1\n",
        pid_file.display()
    );

    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        let outcome = run_shell(&script, "old", "short", Duration::from_secs(2), false);
        let _ = done_tx.send(outcome);
    });

    let outcome = done_rx.recv_timeout(Duration::from_secs(2));
    if outcome.is_err() {
        if let Ok(text) = fs::read_to_string(&pid_file)
            && let Ok(pid) = text.trim().parse::<i32>()
            && let Some(raw) = rustix::process::Pid::from_raw(pid)
        {
            let _ = rustix::process::kill_process(raw, rustix::process::Signal::KILL);
        }
        let _ = worker.join();
        panic!("run_with deadlocked waiting on passwd after refusal");
    }
    let _ = worker.join();
    assert_eq!(
        outcome.expect("finished").expect("refusal parsed"),
        Changed::Refused("too short".to_owned())
    );
}

#[test]
fn pty_output_buffer_stays_bounded_and_keeps_latest_refusal() {
    let mut said = Said::default();
    let filler = "a".repeat(MAX_PTY_OUTPUT_BYTES);
    said.push(&filler);
    said.push("\nBAD PASSWORD: too weak\n");
    assert!(said.text.len() <= MAX_PTY_OUTPUT_BYTES);
    assert_eq!(said.refusal().as_deref(), Some("too weak"));
}
