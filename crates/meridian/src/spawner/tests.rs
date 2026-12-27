use super::*;

#[test]
#[expect(unsafe_code, reason = "tests unsafe inherited fd validation")]
fn inherited_spawner_rejects_stdio_descriptors() {
    // SAFETY: stdio descriptors are rejected before borrowing or adopting.
    unsafe {
        assert!(Spawner::from_inherited_fd(0).is_err());
        assert!(Spawner::from_inherited_fd(2).is_err());
    }
}

#[test]
#[expect(unsafe_code, reason = "tests unsafe inherited fd validation")]
fn inherited_spawner_rejects_stream_socket() {
    let (a, _b) = std::os::unix::net::UnixStream::pair().unwrap();
    let raw = std::os::fd::IntoRawFd::into_raw_fd(a);
    // SAFETY: `raw` is exclusively owned here after `into_raw_fd`.
    let result = unsafe { Spawner::from_inherited_fd(raw) };
    let err = result.is_err();
    if err {
        // SAFETY: `from_inherited_fd` rejected `raw` without adopting it.
        let _ = unsafe { OwnedFd::from_raw_fd(raw) };
    }
    assert!(err);
}

fn threads_named(expected: &str) -> usize {
    std::fs::read_dir("/proc/self/task")
        .expect("proc task dir")
        .filter_map(Result::ok)
        .filter(|entry| {
            std::fs::read_to_string(entry.path().join("comm"))
                .is_ok_and(|name| name.trim() == expected)
        })
        .count()
}

#[test]
fn starting_many_children_reuses_a_single_reaper_thread() {
    let started: Vec<Started> = (0..10)
        .map(|index| {
            Program {
                program: "/bin/sh".into(),
                args: vec![
                    "-c".into(),
                    if index % 2 == 0 {
                        "sleep 0.1; exit 0".into()
                    } else {
                        "sleep 0.1; exit 7".into()
                    },
                ],
                ..Program::default()
            }
            .start()
            .expect("child started")
        })
        .collect();
    assert_eq!(threads_named("child-reaper"), 1);
    assert_eq!(threads_named("child-reaper-fallback"), 0);
    for (index, child) in started.iter().enumerate() {
        let status = child.wait().expect("reaped status");
        let expected = if index % 2 == 0 { 0 } else { 7 };
        assert_eq!(status.code(), Some(expected));
    }
}

#[test]
fn receive_reuses_caller_buffer_without_reallocating() {
    let (left, right) = rustix::net::socketpair(
        AddressFamily::UNIX,
        SocketType::SEQPACKET,
        SocketFlags::CLOEXEC,
        None,
    )
    .expect("socketpair");
    let mut buffer = vec![0; LONGEST];
    let ptr_before = buffer.as_ptr();
    let cap_before = buffer.capacity();
    for seq in 1_u64..=3 {
        send(left.as_fd(), &Answer::Started(seq, 42), &[]).expect("sent");
        let (answer, _) = receive::<Answer>(right.as_fd(), &mut buffer)
            .expect("received")
            .expect("message");
        assert!(matches!(answer, Answer::Started(got, 42) if got == seq));
        assert_eq!(buffer.as_ptr(), ptr_before);
        assert_eq!(buffer.capacity(), cap_before);
    }
}

#[test]
#[expect(
    unsafe_code,
    reason = "installs SIGUSR2 without SA_RESTART to induce real EINTR"
)]
fn client_run_retries_eintr_without_marking_spawner_lost() {
    use std::sync::atomic::{AtomicU64, Ordering};

    extern "C" fn interrupt_handler(_: libc::c_int) {}

    struct RestoreSig(libc::sigaction);
    impl Drop for RestoreSig {
        fn drop(&mut self) {
            // SAFETY: restores the prior SIGUSR2 disposition recorded on entry.
            unsafe {
                libc::sigaction(libc::SIGUSR2, &raw const self.0, std::ptr::null_mut());
            }
        }
    }

    let (client_fd, server_fd) = rustix::net::socketpair(
        AddressFamily::UNIX,
        SocketType::SEQPACKET,
        SocketFlags::CLOEXEC,
        None,
    )
    .expect("socketpair");
    rustix::net::sockopt::set_socket_timeout(
        client_fd.as_fd(),
        rustix::net::sockopt::Timeout::Recv,
        Some(std::time::Duration::from_secs(2)),
    )
    .expect("set client timeout");

    // SAFETY: installs a signal-safe empty handler with sa_flags = 0 (no SA_RESTART)
    // and restores the prior disposition via `RestoreSig` on scope exit.
    let restore_sig = unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = interrupt_handler as *const () as libc::sighandler_t;
        libc::sigemptyset(&raw mut action.sa_mask);
        action.sa_flags = 0;
        let mut old: libc::sigaction = std::mem::zeroed();
        assert_eq!(
            libc::sigaction(libc::SIGUSR2, &raw const action, &raw mut old),
            0
        );
        RestoreSig(old)
    };

    let worker_tid = std::sync::Arc::new(AtomicU64::new(0));
    let worker_tid_tx = std::sync::Arc::clone(&worker_tid);
    let worker = thread::spawn(move || {
        // SAFETY: pthread_self is always safe to call on the current thread.
        let tid = unsafe { libc::pthread_self() };
        worker_tid_tx.store(tid as u64, Ordering::Release);
        let mut client = Client::new(client_fd);
        let program = Program {
            program: "/bin/true".into(),
            ..Program::default()
        };
        let started = client.run(&program);
        (started, client.lost)
    });

    let mut buffer = vec![0; LONGEST];
    let received = receive::<Ask>(server_fd.as_fd(), &mut buffer)
        .expect("server received ask")
        .expect("ask message");
    let Ask::Run(run, _) = received.0 else {
        panic!("expected Ask::Run");
    };
    while worker_tid.load(Ordering::Acquire) == 0 {
        thread::yield_now();
    }
    // Give the worker thread a moment to enter recvmsg.
    thread::sleep(std::time::Duration::from_millis(20));
    let tid = worker_tid.load(Ordering::Acquire) as libc::pthread_t;
    // SAFETY: `tid` is the live joinable worker thread spawned above.
    unsafe {
        assert_eq!(libc::pthread_kill(tid, libc::SIGUSR2), 0);
    }
    thread::sleep(std::time::Duration::from_millis(20));
    let (read_end, _write_end) =
        rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC).expect("dummy pidfd pipe");
    send(
        server_fd.as_fd(),
        &Answer::Started(run, 4242),
        &[read_end.as_fd()],
    )
    .expect("server sent reply");

    let (started, lost) = worker.join().expect("worker joined");
    drop(restore_sig);
    assert!(
        !lost,
        "EINTR during Client::ask must not permanently mark the spawner lost"
    );
    let started = started.expect("Client::run must retry EINTR and receive Answer::Started");
    assert_eq!(started.pid, 4242);
}
