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

#[test]
fn register_watches_does_not_watch_user_session_slice() {
    let dir = tempfile::tempdir().unwrap();
    let users = dir.path().join("user.slice");
    let session_slice = users.join("user-1000.slice/user@1000.service/session.slice");
    std::fs::create_dir_all(&session_slice).unwrap();

    let watcher =
        inotify::init(inotify::CreateFlags::CLOEXEC | inotify::CreateFlags::NONBLOCK).unwrap();
    register_watches(&watcher, &users);

    std::fs::create_dir(session_slice.join("noisy.scope")).unwrap();
    let mut buffer = [MaybeUninit::uninit(); 4096];
    let mut events = inotify::Reader::new(&watcher, &mut buffer);
    assert_eq!(
        events.next().map(drop),
        Err(rustix::io::Errno::AGAIN),
        "user-owned session.slice must not trigger root daemon wakeups"
    );
}

#[test]
fn wait_debounced_coalesces_bursts_within_min_interval() {
    let mut slept = Vec::new();
    let mut phase = 0;
    let drained = wait_debounced(
        Instant::now(),
        Duration::from_millis(200),
        || Ok(()),
        || {
            phase += 1;
            match phase {
                1 | 3 | 4 => Ok(()),
                _ => Err(rustix::io::Errno::AGAIN),
            }
        },
        |duration| slept.push(duration),
    )
    .expect("debounced wait");
    assert_eq!(slept.len(), 1);
    assert!(slept[0] <= Duration::from_millis(200));
    assert_eq!(drained, 3);

    let mut skipped_sleep = Vec::new();
    let old = Instant::now().checked_sub(Duration::from_secs(1)).unwrap();
    let drained_old = wait_debounced(
        old,
        Duration::from_millis(200),
        || Ok(()),
        || Err::<(), _>(rustix::io::Errno::AGAIN),
        |duration| skipped_sleep.push(duration),
    )
    .expect("elapsed wait");
    assert_eq!(skipped_sleep, Vec::<Duration>::new());
    assert_eq!(drained_old, 0);
}

#[test]
fn sync_pass_recovers_late_regions_transient_errors_and_bus_reconnect() {
    let dir = tempfile::tempdir().expect("tempdir");
    let places = Places {
        cgroups: dir.path().join("cgroup"),
        processes: dir.path().join("proc"),
    };
    std::fs::create_dir_all(&places.cgroups).expect("create cgroup root");

    let mut state: CycleState<u32> = CycleState::new(&places, None);
    assert_eq!(state.regions, []);
    assert!(state.protector.is_none());

    let mut setup_calls = 0;
    let mut clamp_calls = 0;
    let mut connect_attempts = 0;
    let mut synced_ids = Vec::new();

    // Pass 1: GPU regions absent, system bus unavailable.
    state.sync_pass(
        &places,
        |_, _, _| {
            setup_calls += 1;
            Ok(Vec::new())
        },
        |_| {
            clamp_calls += 1;
            true
        },
        || {
            connect_attempts += 1;
            None
        },
        |id, _| {
            synced_ids.push(*id);
            (None, true)
        },
    );
    assert_eq!(setup_calls, 0);
    assert_eq!(clamp_calls, 1);
    assert_eq!(connect_attempts, 1);
    assert_eq!(synced_ids, [] as [u32; 0]);

    // GPU finishes probing after boot and system bus comes up, but set_up hits EBUSY.
    std::fs::write(
        places.cgroups.join("dmem.capacity"),
        "drm/0000:01:00.0/vram0 4294967296\n",
    )
    .expect("write dmem.capacity");
    state.sync_pass(
        &places,
        |_, regions, _| {
            setup_calls += 1;
            assert_eq!(regions.len(), 1);
            Err(io::Error::from(rustix::io::Errno::BUSY))
        },
        |_| {
            clamp_calls += 1;
            true
        },
        || {
            connect_attempts += 1;
            Some(connect_attempts)
        },
        |id, _| {
            synced_ids.push(*id);
            (None, false)
        },
    );
    assert_eq!(setup_calls, 1);
    assert_eq!(clamp_calls, 2);
    assert_eq!(synced_ids, [2]);
    assert!(
        state.protector.is_none(),
        "disconnected protector must be dropped for lazy reconnect"
    );

    // Pass 3: set_up succeeds and protector reconnects with a fresh connection.
    state.sync_pass(
        &places,
        |_, regions, _| {
            setup_calls += 1;
            assert_eq!(regions.len(), 1);
            Ok(Vec::new())
        },
        |_| {
            clamp_calls += 1;
            true
        },
        || {
            connect_attempts += 1;
            Some(connect_attempts)
        },
        |id, _| {
            synced_ids.push(*id);
            (None, true)
        },
    );
    assert_eq!(setup_calls, 2);
    assert_eq!(clamp_calls, 3);
    assert_eq!(synced_ids, [2, 3]);
    assert_eq!(state.protector, Some(3));
}
