use std::os::unix::fs::{PermissionsExt as _, symlink};

use super::*;

const DIRECTORY: u32 = 0o040_000;

#[test]
fn a_sockets_folder_is_taken_only_where_no_other_account_can_swap_a_socket() {
    let me = 1000;
    assert!(fit_for_sockets(DIRECTORY | 0o1777, 0, me));
    assert!(fit_for_sockets(DIRECTORY | 0o1777, me, me));
    assert!(fit_for_sockets(DIRECTORY | 0o700, me, me));
    assert!(!fit_for_sockets(DIRECTORY | 0o1777, 1234, me));
    assert!(!fit_for_sockets(DIRECTORY | 0o777, me, me));
    assert!(!fit_for_sockets(DIRECTORY | 0o775, 0, me));
    assert!(!fit_for_sockets(0o100_000 | 0o700, me, me));
}

#[test]
fn a_sockets_folder_is_made_open_to_all_and_never_through_a_link() {
    let root = tempfile::tempdir().unwrap();
    let sockets = root.path().join(".X11-unix");
    sockets_directory(&sockets).unwrap();
    let mode = sockets.symlink_metadata().unwrap().permissions().mode();
    assert_eq!(mode & 0o7777, 0o1777);
    sockets_directory(&sockets).unwrap();

    let users = root.path().join("users");
    fs::create_dir(&users).unwrap();
    fs::set_permissions(&users, fs::Permissions::from_mode(0o700)).unwrap();
    let link = root.path().join("linked");
    symlink(&users, &link).unwrap();
    assert!(sockets_directory(&link).is_err());
    let mode = users.metadata().unwrap().permissions().mode();
    assert_eq!(mode & 0o7777, 0o700, "the folder linked to changed");
}

#[test]
fn readiness_fd_transfers_to_event_loop_and_unregisters_cleanly() {
    use std::os::fd::AsFd;

    use calloop::{EventLoop, Interest, Mode, PostAction, generic::Generic};
    use rustix::pipe::pipe_with;

    let (ready_read, ready_write) =
        pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK).expect("ready pipe");
    let (_wm_theirs, wm_ours) = UnixStream::pair().expect("wm pair");
    let mut server = Server {
        started: None,
        ready: Some(ready_read),
        wm: Some(wm_ours),
    };
    let fd = server.take_ready_fd().expect("ready fd transferred");
    assert!(
        server.take_ready_fd().is_none(),
        "sole ready fd ownership must move to the event loop"
    );

    let mut event_loop: EventLoop<'static, (Server, Option<bool>)> =
        EventLoop::try_new().expect("event loop");
    event_loop
        .handle()
        .insert_source(
            Generic::new(fd, Interest::READ, Mode::Level),
            |_, fd, (server, outcome)| match server.readiness(fd.as_fd()) {
                Readiness::Waiting => Ok(PostAction::Continue),
                Readiness::Ready(_) => {
                    *outcome = Some(true);
                    Ok(PostAction::Remove)
                }
                Readiness::Failed => {
                    *outcome = Some(false);
                    Ok(PostAction::Remove)
                }
            },
        )
        .expect("insert ready source");

    let mut state = (server, None);
    rustix::io::write(&ready_write, b"0\n").expect("write display number");
    event_loop
        .dispatch(Some(Duration::from_millis(50)), &mut state)
        .expect("dispatch ready");
    assert_eq!(state.1, Some(true));

    // Closing the write end without a newline reports Failed and removes cleanly.
    let (eof_read, eof_write) =
        pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK).expect("eof pipe");
    let mut failed_server = Server {
        started: None,
        ready: Some(eof_read),
        wm: None,
    };
    let eof_fd = failed_server.take_ready_fd().expect("eof fd transferred");
    event_loop
        .handle()
        .insert_source(
            Generic::new(eof_fd, Interest::READ, Mode::Level),
            |_, fd, (server, outcome)| match server.readiness(fd.as_fd()) {
                Readiness::Waiting => Ok(PostAction::Continue),
                Readiness::Ready(_) => {
                    *outcome = Some(true);
                    Ok(PostAction::Remove)
                }
                Readiness::Failed => {
                    *outcome = Some(false);
                    Ok(PostAction::Remove)
                }
            },
        )
        .expect("insert eof source");
    let mut failed_state = (failed_server, None);
    drop(eof_write);
    event_loop
        .dispatch(Some(Duration::from_millis(50)), &mut failed_state)
        .expect("dispatch eof");
    assert_eq!(failed_state.1, Some(false));
}

#[test]
fn holder_runs_fails_closed_on_fifo_symlink_and_oversized_lock_without_blocking() {
    let root = tempfile::tempdir().unwrap();

    // Obtain a guaranteed-exited child PID so dead-PID assertions are deterministic.
    let mut child = std::process::Command::new("true").spawn().unwrap();
    let dead_pid = child.id();
    assert!(child.wait().unwrap().success());

    let dead_lock = root.path().join("dead-lock");
    fs::write(&dead_lock, format!("{dead_pid:>10}\n")).unwrap();
    assert!(!holder_runs(&dead_lock), "dead child PID lock is stale");

    let own_lock = root.path().join("own-lock");
    fs::write(&own_lock, format!("{:>10}\n", std::process::id())).unwrap();
    assert!(holder_runs(&own_lock), "own PID lock is live");

    let link = root.path().join("link-lock");
    symlink(&dead_lock, &link).unwrap();
    assert!(
        holder_runs(&link),
        "symlink lock must fail closed without following target"
    );

    let oversized = root.path().join("oversized-lock");
    fs::write(&oversized, format!("{}{dead_pid}\n", " ".repeat(128))).unwrap();
    assert!(
        holder_runs(&oversized),
        "oversized lock must fail closed without reading past cap"
    );

    let fifo = root.path().join("fifo-lock");
    rustix::fs::mknodat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::FileType::Fifo,
        Mode::from_raw_mode(0o600),
        0,
    )
    .unwrap();
    let fifo_for_thread = fifo.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        let _ = tx.send(holder_runs(&fifo_for_thread));
    });
    if let Ok(runs) = rx.recv_timeout(Duration::from_millis(500)) {
        worker.join().unwrap();
        assert!(runs, "FIFO lock must fail closed");
    } else {
        // Unblock a hung reader on the unfixed path before failing the test.
        let _ = fs::OpenOptions::new().write(true).open(&fifo);
        let _ = worker.join();
        panic!("holder_runs blocked on FIFO");
    }
}
