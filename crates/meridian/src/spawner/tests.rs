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
