use std::{
    fs::{self, OpenOptions},
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, PermissionsExt},
    },
};

use super::{
    tty::{
        TIOCSCTTY_STEAL, prepare_tty_fd, restore_tty_path, run_with_selinux_relabel,
        validate_tty_selinux_context,
    },
    *,
};

#[test]
fn unknown_pam_error_keeps_code_in_log_but_omits_it_for_greeter() {
    let unknown = PamError::Unknown(99);
    assert_eq!(unknown.to_string(), "PAM failed with 99");
    assert_eq!(greeter_text(&unknown), "");
    assert_eq!(
        greeter_text(&PamError::Failed("Authentication failure".to_owned())),
        "Authentication failure"
    );
}
#[test]
fn configured_shell_closes_inherited_non_stdio_fds() {
    let file = tempfile::tempfile().expect("tempfile creates");
    let leaked_fd = file.as_raw_fd();
    assert!(leaked_fd >= 3, "expected fd >= 3, got {leaked_fd}");
    rustix::io::fcntl_setfd(&file, rustix::io::FdFlags::empty()).expect("clear CLOEXEC");

    let account = Account {
        uid: rustix::process::getuid().as_raw(),
        gid: rustix::process::getgid().as_raw(),
        groups: Vec::new(),
        home: "/tmp".to_owned(),
        shell: "/bin/false".to_owned(),
    };
    let script = format!(
        "/bin/sh -c 'readlink /proc/$$/fd/0; if [ -e /proc/$$/fd/{leaked_fd} ]; then echo LEAKED; else echo CLOSED; fi'"
    );
    let (mut command, tty_path) =
        configure_shell(&account, &script, Vec::new(), None).expect("configure_shell");
    assert!(tty_path.is_none());
    command.stdout(Stdio::piped());
    let output = command.output().expect("spawn configured shell");
    drop(file);
    assert!(output.status.success(), "child status: {}", output.status);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines, vec!["/dev/null", "CLOSED"]);
}

#[test]
#[expect(unsafe_code, reason = "tests null pointer handling in passwd_strings")]
fn passwd_strings_rejects_null_pointers() {
    // SAFETY: null pointers are handled explicitly; c-strings are valid NUL-terminated literals.
    unsafe {
        assert!(passwd_strings(std::ptr::null(), c"/bin/sh".as_ptr()).is_none());
        assert!(passwd_strings(c"/home/ada".as_ptr(), std::ptr::null()).is_none());
        assert_eq!(
            passwd_strings(c"/home/ada".as_ptr(), c"/bin/sh".as_ptr()),
            Some(("/home/ada".to_owned(), "/bin/sh".to_owned()))
        );
    }
}

#[test]
fn prepare_and_restore_tty_set_expected_modes_and_ownership() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("tty");
    let file = OpenOptions::new()
        .create(true)
        .truncate(true)
        .read(true)
        .write(true)
        .open(&path)
        .expect("tty stub file");
    let uid = rustix::process::getuid().as_raw();
    let gid = rustix::process::getgid().as_raw();

    assert_eq!(TIOCSCTTY_STEAL, 1);
    prepare_tty_fd(file.as_fd(), uid, gid).expect("prepare_tty_fd succeeds");
    let prepared = fs::metadata(&path).expect("prepared metadata");
    assert_eq!(prepared.uid(), uid);
    assert_eq!(prepared.gid(), gid);
    assert_eq!(prepared.mode() & 0o777, 0o600);

    restore_tty_path(&path, uid, gid).expect("restore_tty_path succeeds");
    let restored = fs::metadata(&path).expect("restored metadata");
    assert_eq!(restored.mode() & 0o777, 0o620);
}

struct Silent;

impl Conversation for Silent {
    fn ask(&mut self, _: &str, _: bool) -> Option<Zeroizing<String>> {
        None
    }
    fn tell(&mut self, _: &str, _: bool) {}
}

#[test]
fn session_wait_timeout_terminates_wedged_worker() {
    let dir = tempfile::tempdir().expect("tempdir");
    let stub = dir.path().join("wedged-worker");
    fs::write(
        &stub,
        "#!/bin/sh\n\
         printf '{\"authenticated_as\":{\"user\":\"resolved-ada\"}}\\n'\n\
         read -r _start\n\
         printf '\"started\"\\n'\n\
         read -r _go\n\
         exec sleep 30\n",
    )
    .expect("stub worker writes");
    fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).expect("stub executable");

    let mut login = WorkerLogin::new(
        &stub,
        Seat {
            service: "meridian-login".to_owned(),
            class: "user".to_owned(),
            vt: None,
        },
    );
    login.authenticate("ada", &mut Silent).expect("auth");
    assert_eq!(login.authenticated_user(), Some("resolved-ada"));
    let mut session = login.open("true", Vec::new()).expect("open");
    session.go().expect("go");

    let started = Instant::now();
    let status = session
        .wait_timeout(Duration::from_millis(80))
        .expect("wait_timeout reaps worker");
    assert!(!status.success());
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "wait_timeout took too long: {:?}",
        started.elapsed()
    );
}

struct RecordedDrop {
    label: &'static str,
    events: Arc<Mutex<Vec<&'static str>>>,
}

impl Drop for RecordedDrop {
    fn drop(&mut self) {
        self.events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(self.label);
    }
}

fn dummy_session_tty() -> SessionTty {
    SessionTty {
        terminal: tempfile::tempfile().expect("tempfile creates"),
        path: Some(CString::new("/dev/tty2").expect("cstring")),
    }
}

fn run_recorded_session(
    open_result: Result<(), WorkError>,
    child_result: impl FnOnce(Option<SessionTty>) -> Result<ExitStatus, WorkError>,
) -> (Result<ExitStatus, WorkError>, Vec<&'static str>) {
    let events: Arc<Mutex<Vec<&'static str>>> = Arc::new(Mutex::new(Vec::new()));
    let pam = RecordedDrop {
        label: "close_pam",
        events: Arc::clone(&events),
    };
    let outcome = run_authenticated_session(
        pam,
        || {
            events.lock().unwrap().push("prepare_tty");
            Ok(Some((
                dummy_session_tty(),
                RecordedDrop {
                    label: "restore_tty",
                    events: Arc::clone(&events),
                },
            )))
        },
        |_| {
            events.lock().unwrap().push("open_session");
            open_result
        },
        |_, tty| {
            events.lock().unwrap().push("run_child");
            child_result(tty)
        },
    );
    let recorded = events.lock().unwrap().clone();
    (outcome, recorded)
}

#[test]
fn tty_is_prepared_before_pam_open_and_restored_after_pam_close() {
    let (outcome, events) = run_recorded_session(Ok(()), |tty| {
        assert!(tty.is_some());
        Ok(Command::new("true").status().expect("true runs"))
    });
    assert!(outcome.expect("session succeeds").success());
    assert_eq!(
        events,
        vec![
            "prepare_tty",
            "open_session",
            "run_child",
            "close_pam",
            "restore_tty",
        ]
    );
}

#[test]
fn pam_closes_before_tty_restore_when_spawn_fails() {
    let (outcome, events) = run_recorded_session(Ok(()), |_| {
        Err(WorkError::Start {
            command: "/usr/bin/meridian --session".to_owned(),
            source: io::Error::from_raw_os_error(libc::EACCES),
        })
    });
    assert!(matches!(outcome, Err(WorkError::Start { .. })));
    assert_eq!(
        events,
        vec![
            "prepare_tty",
            "open_session",
            "run_child",
            "close_pam",
            "restore_tty",
        ]
    );
}

#[test]
fn tty_restores_when_pam_open_session_fails() {
    let (outcome, events) = run_recorded_session(
        Err(WorkError::Pam(PamError::Failed(
            "session denied".to_owned(),
        ))),
        |_| unreachable!("child must not spawn after PAM open fails"),
    );
    assert!(matches!(outcome, Err(WorkError::Pam(_))));
    assert_eq!(
        events,
        vec!["prepare_tty", "open_session", "close_pam", "restore_tty"]
    );
}

#[test]
fn selinux_relabel_recovers_from_permission_denied_and_preserves_other_errors() {
    let mut attempts = 0;
    let mut relabeled = false;
    run_with_selinux_relabel(
        || {
            attempts += 1;
            if attempts == 1 {
                Err(io::Error::from_raw_os_error(libc::EACCES))
            } else {
                Ok(())
            }
        },
        || {
            relabeled = true;
            Ok(())
        },
    )
    .expect("retry after relabel succeeds");
    assert_eq!(attempts, 2);
    assert!(relabeled);

    let mut called_relabel = false;
    let non_eacces = run_with_selinux_relabel(
        || Err(io::Error::from_raw_os_error(libc::EBADF)),
        || {
            called_relabel = true;
            Ok(())
        },
    );
    assert_eq!(
        non_eacces.unwrap_err().raw_os_error(),
        Some(libc::EBADF),
        "non-EACCES errors must not trigger SELinux relabel"
    );
    assert!(!called_relabel);

    let failed_relabel = run_with_selinux_relabel(
        || Err(io::Error::from_raw_os_error(libc::EACCES)),
        || Err(io::Error::from_raw_os_error(libc::ENOTSUP)),
    );
    assert_eq!(
        failed_relabel.unwrap_err().raw_os_error(),
        Some(libc::EACCES),
        "failed relabel must return the original EACCES error"
    );
}

#[test]
fn validate_tty_selinux_context_accepts_tty_device_t_and_rejects_user_labels() {
    assert_eq!(
        validate_tty_selinux_context(b"system_u:object_r:tty_device_t:s0"),
        Some(b"system_u:object_r:tty_device_t:s0\0".to_vec())
    );
    assert_eq!(
        validate_tty_selinux_context(b"system_u:object_r:tty_device_t:s0\0"),
        Some(b"system_u:object_r:tty_device_t:s0\0".to_vec())
    );
    assert_eq!(
        validate_tty_selinux_context(b"unconfined_u:object_r:user_tty_device_t:s0\0"),
        None
    );
    assert_eq!(validate_tty_selinux_context(b""), None);
    assert_eq!(
        validate_tty_selinux_context(b"system_u:object_r:tty_device_t:s0\n"),
        None
    );
    assert_eq!(
        validate_tty_selinux_context(b"system_u:object_r:tty_device_t:s0\0trailing"),
        None
    );
}
