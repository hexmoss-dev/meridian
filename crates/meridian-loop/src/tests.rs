use super::*;

#[test]
fn a_task_yielding_goes_on_in_a_later_turn() {
    let mut running = Loop::new().expect("a loop");
    let resumed = Rc::new(Cell::new(false));
    let told = Rc::clone(&resumed);
    spawn(async move {
        yield_now().await;
        told.set(true);
    });
    running.turn(Some(Duration::ZERO)).expect("the loop turns");
    assert!(!resumed.get(), "it went on in the turn it yielded in");
    running.turn_until(|| resumed.get());
}

#[test]
fn a_future_is_given_up_past_its_limit() {
    let mut running = Loop::new().expect("a loop");
    let told = Rc::new(std::cell::RefCell::new(Vec::new()));
    let kept = Rc::clone(&told);
    spawn(async move {
        let quick = within(Duration::from_secs(5), async { 1 }).await;
        let slow = within(Duration::from_millis(10), sleep(Duration::from_secs(5))).await;
        kept.borrow_mut().push((quick, slow.is_some()));
    });
    let waited = std::time::Instant::now();
    running.turn_until(|| !told.borrow().is_empty());
    assert_eq!(*told.borrow(), [(Some(1), false)]);
    assert!(waited.elapsed() < Duration::from_secs(1));
}

#[test]
fn settling_runs_what_running_made_ready() {
    let mut running = Loop::new().expect("a loop");
    let ran = Rc::new(Cell::new(false));
    let told = Rc::clone(&ran);
    idle(move || idle(move || told.set(true)));
    running.settle().expect("the loop settles");
    assert!(ran.get(), "an idle callback added by another ran");
}

#[test]
fn an_idle_callback_added_by_one_runs_without_waiting() {
    let mut running = Loop::new().expect("a loop");
    let ran = Rc::new(Cell::new(false));
    let told = Rc::clone(&ran);
    idle(move || idle(move || told.set(true)));
    running.turn(Some(Duration::ZERO)).expect("the loop turns");
    let waited = std::time::Instant::now();
    running
        .turn(Some(Duration::from_secs(5)))
        .expect("the loop turns");
    assert!(ran.get());
    assert!(
        waited.elapsed() < Duration::from_secs(1),
        "{:?}",
        waited.elapsed()
    );
}

#[test]
fn a_flagged_file_is_told_of_its_end_and_not_of_what_it_can_read() {
    use std::io::Write;
    let mut running = Loop::new().expect("a loop");
    let (reader, mut writer) = std::io::pipe().expect("a pipe");
    let told = Rc::new(Cell::new(0));
    let counted = Rc::clone(&told);
    let _watched = flagged(reader.into(), move || {
        counted.set(counted.get() + 1);
        false
    })
    .expect("the pipe watched");
    writer.write_all(b"read").expect("written");
    running
        .turn(Some(Duration::from_millis(50)))
        .expect("the loop turns");
    assert_eq!(told.get(), 0, "told of what can be read");
    drop(writer);
    running.turn_until(|| told.get() == 1);
}

#[test]
fn only_the_groups_followed_are_told() {
    use meridian_config::{
        Group, Store,
        groups::{Dock, Windows, Workspaces},
    };
    let root = tempfile::tempdir().expect("a temporary folder");
    let store = Store::at(root.path());
    let mut running = Loop::new().expect("a loop");
    let told = Rc::new(std::cell::RefCell::new(Vec::new()));
    let _followed = {
        let told = Rc::clone(&told);
        follow(&store, &[Dock::NAME, Windows::NAME], move |changed| {
            told.borrow_mut().push(changed.to_vec());
        })
    }
    .expect("the files watched");
    store
        .update::<Workspaces>(|workspaces| workspaces.dynamic = !workspaces.dynamic)
        .expect("written");
    store
        .update::<Dock>(|dock| dock.icon_size = 64)
        .expect("written");
    running.turn_until(|| !told.borrow().is_empty());
    running
        .turn(Some(Duration::from_millis(50)))
        .expect("the loop turns");
    assert_eq!(*told.borrow(), [[Dock::NAME.to_owned()]]);
}

#[test]
fn followers_of_the_same_files_share_one_watch_of_them() {
    use meridian_config::{
        Group, Store,
        groups::{Dock, Windows},
    };
    let root = tempfile::tempdir().expect("a temporary folder");
    let store = Store::at(root.path());
    let mut running = Loop::new().expect("a loop");
    let told = Rc::new(RefCell::new(Vec::new()));
    let following = |name: &'static str| {
        let told = Rc::clone(&told);
        follow_every(&store, move |written| {
            if written.includes(name) {
                told.borrow_mut().push(name);
            }
        })
        .expect("the files watched")
    };
    let dock = following(Dock::NAME);
    let windows = following(Windows::NAME);
    assert_eq!(FOLLOWED.with_borrow(Vec::len), 1);
    store
        .update::<Dock>(|dock| dock.icon_size = 64)
        .expect("written");
    running.turn_until(|| !told.borrow().is_empty());
    drop(dock);
    store
        .update::<Dock>(|dock| dock.icon_size = 32)
        .expect("written");
    store
        .update::<Windows>(|windows| windows.edge_tiling = !windows.edge_tiling)
        .expect("written");
    running.turn_until(|| told.borrow().len() == 2);
    assert_eq!(*told.borrow(), [Dock::NAME, Windows::NAME]);
    drop(windows);
    running.settle().expect("the loop settles");
    assert_eq!(FOLLOWED.with_borrow(Vec::len), 0);
}

#[test]
fn dropping_a_follower_that_owns_another_follower_does_not_panic() {
    use meridian_config::Store;
    let root_a = tempfile::tempdir().expect("temp dir a");
    let root_b = tempfile::tempdir().expect("temp dir b");
    let store_a = Store::at(root_a.path());
    let store_b = Store::at(root_b.path());
    let mut running = Loop::new().expect("a loop");

    let inner_same = follow_every(&store_a, |_| {}).expect("inner same");
    let outer_same = follow_every(&store_a, move |_| {
        let _keep = &inner_same;
    })
    .expect("outer same");
    drop(outer_same);
    running
        .settle()
        .expect("loop settles after same-store drop");
    assert_eq!(FOLLOWED.with_borrow(Vec::len), 0);

    let inner_other = follow_every(&store_b, |_| {}).expect("inner other");
    let outer_other = follow_every(&store_a, move |_| {
        let _keep = &inner_other;
    })
    .expect("outer other");
    drop(outer_other);
    running
        .settle()
        .expect("loop settles after cross-store drop");
    assert_eq!(FOLLOWED.with_borrow(Vec::len), 0);
}

#[test]
fn following_works_after_a_previous_loop_on_the_same_thread_is_dropped() {
    use meridian_config::{Group, Store, groups::Dock};
    let root = tempfile::tempdir().expect("temp dir");
    let store = Store::at(root.path());

    let held = {
        let first = Loop::new().expect("first loop");
        follow_every(&store, |_| {}).expect("kept watch").keep();
        let held = follow_every(&store, |_| {}).expect("held watch");
        drop(first);
        held
    };
    assert_eq!(FOLLOWED.with_borrow(Vec::len), 0);

    let mut second = Loop::new().expect("second loop");
    let told = Rc::new(RefCell::new(Vec::new()));
    let recorded = Rc::clone(&told);
    let active = follow_every(&store, move |written| {
        if written.includes(Dock::NAME) {
            recorded.borrow_mut().push(Dock::NAME);
        }
    })
    .expect("second watch");
    drop(held);
    store
        .update::<Dock>(|dock| dock.icon_size = 64)
        .expect("written");
    second.turn_until(|| !told.borrow().is_empty());
    assert_eq!(*told.borrow(), [Dock::NAME]);
    drop(active);
    second.settle().expect("second loop settles");
    assert_eq!(FOLLOWED.with_borrow(Vec::len), 0);
}

#[test]
fn settings_writer_tracks_pending_groups_until_last_write_finishes() {
    use meridian_config::{Group, Store, groups::Dock};
    let root = tempfile::tempdir().expect("a temporary folder");
    let store = Store::at(root.path());
    let mut running = Loop::new().expect("a loop");
    let done = Rc::new(RefCell::new(Vec::new()));
    let recorded = Rc::clone(&done);
    let writer = SettingsWriter::start(move |name, last| {
        recorded.borrow_mut().push((name, last));
    })
    .expect("settings writer starts");
    let initial: Dock = store.get();
    assert!(writer.change(store.clone(), &initial, |_| {}).is_none());
    let first = writer
        .change(store.clone(), &initial, |dock| dock.icon_size = 52)
        .expect("first change queued");
    assert_eq!(first.icon_size, 52);
    let second = writer
        .change(store.clone(), &first, |dock| dock.icon_size = 60)
        .expect("second change queued");
    assert_eq!(second.icon_size, 60);
    assert!(writer.is_pending(Dock::NAME));
    assert_eq!(writer.pending::<Dock>().expect("pending").icon_size, 60);
    running.turn_until(|| done.borrow().len() == 2);
    assert_eq!(*done.borrow(), [(Dock::NAME, false), (Dock::NAME, true)]);
    assert!(!writer.is_pending(Dock::NAME));
    assert!(writer.pending::<Dock>().is_none());
    assert_eq!(store.get::<Dock>().icon_size, 60);
}

#[test]
fn settings_writer_coalesces_rapid_updates_to_latest_value() {
    use meridian_config::{
        Group, Store,
        groups::{Dock, Windows},
    };
    let root = tempfile::tempdir().expect("a temporary folder");
    let store = Store::at(root.path());
    let mut running = Loop::new().expect("a loop");
    let done = Rc::new(RefCell::new(Vec::new()));
    let recorded = Rc::clone(&done);
    let writer = SettingsWriter::start(move |name, last| {
        recorded.borrow_mut().push((name, last));
    })
    .expect("settings writer starts");
    let mut dock: Dock = store.get();
    for step in 0..20_u32 {
        let size = 40 + step;
        let magnify = step >= 10;
        dock = writer
            .change(store.clone(), &dock, move |d| {
                d.icon_size = size;
                if magnify {
                    d.magnification = true;
                }
            })
            .expect("dock change queued");
    }
    let windows_before: Windows = store.get();
    let windows_after = writer
        .change(store.clone(), &windows_before, |w| {
            w.edge_tiling = !w.edge_tiling;
        })
        .expect("windows change queued");
    assert!(writer.is_pending(Dock::NAME));
    assert!(writer.is_pending(Windows::NAME));
    assert_eq!(
        writer.pending::<Dock>().expect("pending dock").icon_size,
        59
    );
    running.turn_until(|| !writer.is_pending(Dock::NAME) && !writer.is_pending(Windows::NAME));

    let dock_done: Vec<bool> = done
        .borrow()
        .iter()
        .filter(|&&(name, _)| name == Dock::NAME)
        .map(|&(_, last)| last)
        .collect();
    assert!(
        dock_done.len() <= 2,
        "20 rapid updates should coalesce into at most 2 writes, got {dock_done:?}"
    );
    assert_eq!(dock_done.last(), Some(&true));
    assert!(dock_done[..dock_done.len() - 1].iter().all(|&last| !last));

    let saved_dock: Dock = store.get();
    assert_eq!(saved_dock.icon_size, 59);
    assert!(saved_dock.magnification);
    assert_eq!(
        store.get::<Windows>().edge_tiling,
        windows_after.edge_tiling
    );
}

#[test]
fn settings_writer_drop_flushes_coalesced_updates_before_returning() {
    use meridian_config::{Store, groups::Dock};
    let root = tempfile::tempdir().expect("a temporary folder");
    let store = Store::at(root.path());
    let _running = Loop::new().expect("a loop");
    let writer = SettingsWriter::start(|_, _| {}).expect("settings writer starts");
    let initial: Dock = store.get();
    let first = writer
        .change(store.clone(), &initial, |dock| dock.icon_size = 52)
        .expect("first change queued");
    let second = writer
        .change(store.clone(), &first, |dock| dock.icon_size = 60)
        .expect("second change coalesced");
    let _third = writer
        .change(store.clone(), &second, |dock| dock.magnification = true)
        .expect("third change coalesced");
    drop(writer);
    let saved: Dock = store.get();
    assert_eq!(saved.icon_size, 60);
    assert!(saved.magnification);
}

#[test]
fn settings_writer_coalescing_preserves_concurrent_sibling_key_edits() {
    use meridian_config::{Group, Store, groups::Dock};
    let root = tempfile::tempdir().expect("a temporary folder");
    let store = Store::at(root.path());
    let mut running = Loop::new().expect("a loop");
    let writer = SettingsWriter::start(|_, _| {}).expect("settings writer starts");
    let initial: Dock = store.get();
    assert!(!initial.magnification);
    let first = writer
        .change(store.clone(), &initial, |dock| dock.icon_size = 52)
        .expect("first change queued");
    let deadline = Instant::now() + Duration::from_secs(5);
    while store.get::<Dock>().icon_size != 52 {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for first write"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    store
        .update::<Dock>(|dock| dock.magnification = true)
        .expect("external sibling edit written");
    let second = writer
        .change(store.clone(), &first, |dock| dock.icon_size = 60)
        .expect("second change coalesced");
    let _third = writer
        .change(store.clone(), &second, |dock| dock.icon_size = 64)
        .expect("third change coalesced");
    running.turn_until(|| !writer.is_pending(Dock::NAME));
    let saved: Dock = store.get();
    assert_eq!(saved.icon_size, 64);
    assert!(
        saved.magnification,
        "coalesced write overwrote concurrent external edit to sibling key"
    );
}

#[test]
fn off_thread_catches_worker_panics() {
    let mut running = Loop::new().expect("a loop");
    let outcome = Rc::new(RefCell::new(None));
    let recorded = Rc::clone(&outcome);
    spawn(async move {
        let result = off_thread(|| -> () { panic!("worker boom") }).await;
        recorded.replace(Some(result.is_err()));
    });
    running.turn_until(|| outcome.borrow().is_some());
    assert_eq!(*outcome.borrow(), Some(true));
}

#[cfg(target_os = "linux")]
#[test]
fn idle_off_thread_worker_exits_after_idle_timeout() {
    let mut running = Loop::new().expect("a loop");
    let worker = Rc::new(RefCell::new(None::<(std::path::PathBuf, String)>));
    let recorded = Rc::clone(&worker);
    spawn(async move {
        let spawned = off_thread(|| {
            let link = std::fs::read_link("/proc/thread-self").expect("proc thread-self");
            let tid = link.file_name().expect("thread tid").to_os_string();
            let task_dir = std::path::PathBuf::from("/proc/self/task").join(tid);
            let comm = std::fs::read_to_string(task_dir.join("comm")).expect("worker comm");
            (task_dir, comm)
        })
        .await
        .expect("off_thread succeeded");
        recorded.replace(Some(spawned));
    });
    running.turn_until(|| worker.borrow().is_some());
    let (task_dir, comm) = worker.borrow().clone().expect("recorded worker");
    assert!(
        comm.trim().starts_with("blocking-"),
        "expected blocking pool worker, got {comm:?}"
    );

    let deadline = Instant::now() + Duration::from_millis(1_500);
    while task_dir.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(
        !task_dir.exists(),
        "idle blocking worker {} ({}) stayed alive past idle timeout",
        task_dir.display(),
        comm.trim()
    );
}

#[test]
fn quit_during_loop_teardown_does_not_panic() {
    struct QuitOnDrop(Rc<Cell<bool>>);
    impl Drop for QuitOnDrop {
        fn drop(&mut self) {
            quit();
            self.0.set(true);
        }
    }

    let dropped = Rc::new(Cell::new(false));
    {
        let running = Loop::new().expect("a loop");
        let guard = QuitOnDrop(Rc::clone(&dropped));
        spawn(async move {
            let _guard = guard;
            std::future::pending::<()>().await;
        });
        drop(running);
    }
    assert!(dropped.get(), "QuitOnDrop should run during loop teardown");
    quit();
}

#[test]
fn task_drop_during_loop_teardown_sees_running_loop() {
    struct LoopCallOnDrop {
        ran: Rc<Cell<bool>>,
        source: Option<Source>,
    }
    impl Drop for LoopCallOnDrop {
        fn drop(&mut self) {
            let _ = self.source.take();
            idle(|| {});
            let timer = after(Duration::from_secs(1), || {});
            drop(timer);
            spawn(async {});
            self.ran.set(true);
        }
    }

    let ran = Rc::new(Cell::new(false));
    let mut running = Loop::new().expect("a loop");
    let source = after(Duration::from_secs(10), || {});
    let guard = LoopCallOnDrop {
        ran: Rc::clone(&ran),
        source: Some(source),
    };
    spawn(async move {
        let _guard = guard;
        std::future::pending::<()>().await;
    });
    running.turn(Some(Duration::ZERO)).expect("the loop turns");
    drop(running);
    assert!(ran.get(), "task drop ran during loop teardown");
    assert!(RUNNING.with_borrow(Option::is_none));
}

fn nonblocking_pipe() -> (OwnedFd, OwnedFd) {
    let (read, write) = std::io::pipe().expect("pipe");
    let (read, write) = (OwnedFd::from(read), OwnedFd::from(write));
    rustix::fs::fcntl_setfl(&read, OFlags::NONBLOCK).expect("nonblocking read");
    rustix::fs::fcntl_setfl(&write, OFlags::NONBLOCK).expect("nonblocking write");
    (read, write)
}

fn turn_for(looping: &mut Loop, long: Duration) {
    let until = Instant::now() + long;
    while Instant::now() < until {
        looping.turn(Some(Duration::from_millis(5))).expect("turn");
    }
}

fn drained(read: &OwnedFd, into: &mut Vec<u8>) -> bool {
    let mut more = vec![0_u8; 1 << 16];
    loop {
        match rustix::io::read(read, &mut more) {
            Ok(0) => return true,
            Ok(count) => into.extend_from_slice(&more[..count]),
            Err(Errno::AGAIN) => return false,
            Err(Errno::INTR) => {}
            Err(error) => panic!("read failed: {error}"),
        }
    }
}

fn write_pipe(bytes: &Arc<[u8]>, stalled: Duration) -> OwnedFd {
    let (read, write) = nonblocking_pipe();
    write_fd_within(write, Arc::clone(bytes), stalled);
    read
}

#[test]
fn write_fd_delivers_payload_and_closes() {
    let mut looping = Loop::new().expect("loop");
    let (read, write) = nonblocking_pipe();
    write_fd(write, Arc::from(&b"hello-fd"[..]));
    let mut buf = Vec::new();
    while !drained(&read, &mut buf) {
        looping.turn(Some(Duration::from_millis(50))).expect("turn");
    }
    assert_eq!(buf, b"hello-fd");
}

#[test]
fn write_fd_preserves_existing_file_status_flags() {
    let mut looping = Loop::new().expect("loop");
    let (read, write) = nonblocking_pipe();
    rustix::fs::fcntl_setfl(&write, OFlags::APPEND).expect("set append");
    let probe = write.try_clone().expect("clone fd");
    write_fd(write, Arc::from(&b"second"[..]));
    let flags = rustix::fs::fcntl_getfl(&probe).expect("getfl");
    assert!(
        flags.contains(OFlags::APPEND),
        "write_fd must preserve O_APPEND alongside O_NONBLOCK, got {flags:?}"
    );
    assert!(flags.contains(OFlags::NONBLOCK));
    drop(probe);
    let mut buf = Vec::new();
    while !drained(&read, &mut buf) {
        looping.turn(Some(Duration::from_millis(50))).expect("turn");
    }
    assert_eq!(buf, b"second");
}

#[test]
fn write_fd_caps_unread_descriptors_and_reuses_slots() {
    let mut looping = Loop::new().expect("loop");
    let bytes: Arc<[u8]> = (0..1 << 20).map(|at: u32| at.to_le_bytes()[0]).collect();
    let readers: Vec<OwnedFd> = (0..100)
        .map(|_| {
            let (read, write) = nonblocking_pipe();
            write_fd(write, Arc::clone(&bytes));
            read
        })
        .collect();
    looping.turn(Some(Duration::from_millis(10))).expect("turn");
    let mut chunk = [0_u8; 64];
    let ended: Vec<bool> = readers
        .iter()
        .map(|read| matches!(rustix::io::read(read, &mut chunk), Ok(0)))
        .collect();
    assert!(ended[..MAX_WRITING].iter().all(|ended| !ended));
    assert!(ended[MAX_WRITING..].iter().all(|ended| *ended));

    let mut read = chunk.to_vec();
    while !drained(&readers[0], &mut read) {
        looping.turn(Some(Duration::from_millis(10))).expect("turn");
    }
    assert_eq!(read, *bytes);

    let (again, write) = nonblocking_pipe();
    write_fd(write, Arc::clone(&bytes));
    looping.turn(Some(Duration::from_millis(10))).expect("turn");
    assert!(rustix::io::read(&again, &mut chunk).is_ok_and(|count| count > 0));
}

#[test]
fn write_fd_evicts_stalled_slot_and_keeps_slow_reader() {
    let stalled = Duration::from_millis(200);
    let mut looping = Loop::new().expect("loop");
    let bytes: Arc<[u8]> = vec![7; 1 << 20].into();
    let never_read: Vec<OwnedFd> = (0..MAX_WRITING)
        .map(|_| write_pipe(&bytes, stalled))
        .collect();
    turn_for(&mut looping, Duration::from_millis(10));
    let refused = write_pipe(&bytes, stalled);
    assert!(drained(&refused, &mut Vec::new()), "slot given up early");

    turn_for(&mut looping, stalled + Duration::from_millis(50));
    let taken = write_pipe(&bytes, stalled);
    turn_for(&mut looping, Duration::from_millis(10));
    let mut read = Vec::new();
    assert!(!drained(&taken, &mut read) && !read.is_empty());
    let closed = never_read
        .iter()
        .filter(|read| drained(read, &mut Vec::new()))
        .count();
    assert_eq!(closed, 1);
}

#[test]
fn try_spawn_returns_false_without_a_loop() {
    let ran = Rc::new(Cell::new(false));
    let flag = Rc::clone(&ran);
    assert!(!try_spawn(async move {
        flag.set(true);
    }));
    assert!(!ran.get());
}

#[test]
fn try_spawn_runs_future_when_loop_is_active() {
    let mut running = Loop::new().expect("a loop");
    let ran = Rc::new(Cell::new(false));
    let flag = Rc::clone(&ran);
    assert!(try_spawn(async move {
        flag.set(true);
    }));
    running.turn_until(|| ran.get());
    assert!(ran.get());
    drop(running);
    assert!(!try_spawn(async {}));
}

#[test]
fn fallback_delay_clamps_past_equal_and_sub_millisecond_targets() {
    use std::time::SystemTime;

    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    assert_eq!(
        fallback_delay(now, now - Duration::from_secs(60)),
        Duration::from_millis(1)
    );
    assert_eq!(fallback_delay(now, now), Duration::from_millis(1));
    assert_eq!(
        fallback_delay(now, now + Duration::from_micros(250)),
        Duration::from_millis(1)
    );
    assert_eq!(
        fallback_delay(now, now + Duration::from_secs(42)),
        Duration::from_secs(42)
    );
}

#[test]
fn realtime_timerfd_arms_and_fires_for_past_and_near_future_targets() {
    use std::time::SystemTime;

    let past_fd = realtime_timerfd(SystemTime::UNIX_EPOCH).expect("epoch timerfd");
    let mut expirations = [0u8; 8];
    let read = rustix::io::read(&past_fd, &mut expirations).expect("past timerfd readable");
    assert_eq!(read, 8);
    assert!(u64::from_ne_bytes(expirations) >= 1);

    let soon = SystemTime::now() + Duration::from_millis(15);
    let soon_fd = realtime_timerfd(soon).expect("near-future timerfd");
    let mut poll = [PollFd::new(&soon_fd, PollFlags::IN)];
    let ready = rustix::event::poll(
        &mut poll,
        Some(&Timespec {
            tv_sec: 1,
            tv_nsec: 0,
        }),
    )
    .expect("poll timerfd");
    assert_eq!(ready, 1);
    let read = rustix::io::read(&soon_fd, &mut expirations).expect("soon timerfd readable");
    assert_eq!(read, 8);
    assert!(u64::from_ne_bytes(expirations) >= 1);
}

#[test]
fn at_realtime_fires_once_and_respects_drop_cancellation() {
    use std::time::SystemTime;

    let mut running = Loop::new().expect("a loop");
    let fired = Rc::new(Cell::new(0u32));
    let count = Rc::clone(&fired);
    let now = SystemTime::now();
    let _source = at_realtime(now, now + Duration::from_millis(15), move || {
        count.set(count.get() + 1);
    });
    running.turn_until(|| fired.get() == 1);
    turn_for(&mut running, Duration::from_millis(25));
    assert_eq!(fired.get(), 1);

    let canceled = Rc::new(Cell::new(false));
    let flag = Rc::clone(&canceled);
    let now = SystemTime::now();
    let source = at_realtime(now, now + Duration::from_millis(15), move || {
        flag.set(true);
    });
    drop(source);
    turn_for(&mut running, Duration::from_millis(40));
    assert!(!canceled.get());
}
