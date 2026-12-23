use super::*;

#[test]
fn retries_wait_and_drains_queued_events() {
    let mut wait_attempts = 0;
    let mut reads = 0;
    let result = wait_and_drain(
        || {
            wait_attempts += 1;
            if wait_attempts < 3 {
                Err(rustix::io::Errno::INTR)
            } else {
                Ok(())
            }
        },
        || {
            reads += 1;
            match reads {
                1 | 2 | 4 => Ok(()),
                3 => Err(rustix::io::Errno::INTR),
                _ => Err(rustix::io::Errno::AGAIN),
            }
        },
    );
    assert_eq!(result, Ok(3));
    assert_eq!(wait_attempts, 3);
    assert_eq!(reads, 5);

    let fatal_wait = wait_and_drain::<()>(|| Err(rustix::io::Errno::BADF), || Ok(()));
    assert_eq!(fatal_wait, Err(rustix::io::Errno::BADF));

    let fatal_read = wait_and_drain::<()>(|| Ok(()), || Err(rustix::io::Errno::BADF));
    assert_eq!(fatal_read, Err(rustix::io::Errno::BADF));
}

#[test]
fn drains_burst_inotify_events_in_one_pass() {
    let dir = tempfile::tempdir().unwrap();
    let watcher =
        inotify::init(inotify::CreateFlags::CLOEXEC | inotify::CreateFlags::NONBLOCK).unwrap();
    follow_dir(&watcher, dir.path()).unwrap();

    for i in 0..5 {
        std::fs::create_dir(dir.path().join(format!("user-{i}.slice"))).unwrap();
    }

    let mut buffer = [MaybeUninit::uninit(); 4096];
    let mut events = inotify::Reader::new(&watcher, &mut buffer);
    let drained = wait_and_drain(|| poll_readable(&watcher), || events.next().map(drop)).unwrap();
    assert_eq!(drained, 5);
    assert_eq!(events.next().map(drop), Err(rustix::io::Errno::AGAIN));
}
