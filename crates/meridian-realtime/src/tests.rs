use super::*;

static KEEPER_TEST_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn rtkit_clamps_time_nice_and_priority_without_raising_them() {
    assert_eq!(limits(None, None, None, 2), (200_000, -11, 2));
    assert_eq!(limits(Some(50_000), Some(-5), Some(1), 2), (50_000, -5, 1));
    assert_eq!(
        limits(Some(1_000_000), Some(-20), Some(20), 2),
        (200_000, -11, 2)
    );
    assert_eq!(limits(Some(0), None, Some(0), 2), (200_000, -11, 2));
    assert_eq!(limits(Some(-1), None, Some(-5), 0), (200_000, -11, 1));
}

#[test]
fn join_persists_across_stop_and_leave_removes_it() {
    let _serial = KEEPER_TEST_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let tid = 999_999_001;
    join(tid);
    stop();
    assert!(JOINED.lock().unwrap().contains(&tid));
    leave(tid);
    assert!(!JOINED.lock().unwrap().contains(&tid));
}

#[test]
fn prune_gone_removes_exited_threads() {
    let now = Instant::now();
    let self_tid = rustix::thread::gettid().as_raw_nonzero().get();
    let dead_tid = i32::MAX;
    let mut state = Keeper {
        generation: 1,
        priority: 2,
        threads: vec![self_tid, dead_tid],
        bus: None,
        asking: false,
        had: true,
        granted: false,
        due: false,
        paused: 0,
        resumed: false,
        next_ask: now,
        looked: now,
        ran_long: None,
        refused: 0,
    };
    JOINED.lock().unwrap().push(dead_tid);
    prune_gone(&mut state);
    assert_eq!(state.threads, vec![self_tid]);
    assert!(!JOINED.lock().unwrap().contains(&dead_tid));
}

#[test]
fn stale_rtkit_answer_does_not_clobber_newer_generation() {
    let _serial = KEEPER_TEST_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let now = Instant::now();
    let new_gen = {
        let mut guard = keeper();
        let generation = GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
        *guard = Some(Keeper {
            generation,
            priority: 2,
            threads: Vec::new(),
            bus: None,
            asking: true,
            had: false,
            granted: false,
            due: false,
            paused: 0,
            resumed: false,
            next_ask: now,
            looked: now,
            ran_long: None,
            refused: 0,
        });
        generation
    };
    answered(new_gen - 1, &[], Answer::Refused);
    {
        let guard = keeper();
        let current = guard.as_ref().expect("keeper active");
        assert!(current.asking);
        assert_eq!(current.refused, 0);
    }
    answered(new_gen, &[], Answer::Refused);
    {
        let guard = keeper();
        let current = guard.as_ref().expect("keeper active");
        assert!(!current.asking);
        assert_eq!(current.refused, 1);
    }
    stop();
}

#[test]
fn direct_fallback_runs_on_absent_or_refused_when_cap_sys_nice_held() {
    assert!(should_try_direct(Answer::Absent, true));
    assert!(should_try_direct(Answer::Refused, true));
    assert!(!should_try_direct(Answer::Granted, true));
    assert!(!should_try_direct(Answer::Absent, false));
    assert!(!should_try_direct(Answer::Refused, false));
}

#[test]
fn keep_drops_keeper_lock_before_requesting_renewal() {
    let _serial = KEEPER_TEST_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let now = Instant::now();
    let self_tid = rustix::thread::gettid().as_raw_nonzero().get();
    let generation = {
        let mut guard = keeper();
        let generation = GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
        *guard = Some(Keeper {
            generation,
            priority: 2,
            threads: vec![self_tid],
            bus: None,
            asking: false,
            had: false,
            granted: false,
            due: true,
            paused: 0,
            resumed: false,
            next_ask: now,
            looked: now,
            ran_long: None,
            refused: 0,
        });
        generation
    };
    let mut called = false;
    keep_with(|_, _, _, req_gen| {
        called = true;
        assert_eq!(req_gen, generation);
        assert!(
            KEEPER.try_lock().is_ok(),
            "KEEPER must not be held when spawning the worker"
        );
        answered(req_gen, &[], Answer::Refused);
    });
    assert!(called);
    {
        let guard = keeper();
        let current = guard.as_ref().expect("keeper active");
        assert!(!current.asking);
        assert_eq!(current.refused, 1);
    }
    stop();
}

fn set_plain_other(tid: i32) {
    // SAFETY: zeroed `sched_param` is priority 0 for `SCHED_OTHER`.
    let normal: libc::sched_param = unsafe { std::mem::zeroed() };
    // SAFETY: `sched_setscheduler` on a live thread id with `SCHED_OTHER`.
    let rc = unsafe { libc::sched_setscheduler(tid, libc::SCHED_OTHER, &raw const normal) };
    assert_eq!(rc, 0, "sched_setscheduler(SCHED_OTHER) failed");
}

fn policy_of(tid: i32) -> libc::c_int {
    // SAFETY: `sched_getscheduler` is a plain syscall reading `tid`'s policy.
    unsafe { libc::sched_getscheduler(tid) }
}

struct TestCleanup;

impl Drop for TestCleanup {
    fn drop(&mut self) {
        RAN_LONG.store(false, Ordering::Relaxed);
        set_suspended(false);
        stop();
    }
}

fn install_keeper(threads: Vec<i32>, had: bool, due: bool, looked: Instant) -> u64 {
    let now = Instant::now();
    let mut guard = keeper();
    let generation = GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
    *guard = Some(Keeper {
        generation,
        priority: 2,
        threads,
        bus: None,
        asking: false,
        had,
        granted: false,
        due,
        paused: 0,
        resumed: false,
        next_ask: now,
        looked,
        ran_long: None,
        refused: 0,
    });
    generation
}

#[test]
fn put_back_demotes_signal_receiving_thread_absent_from_tracked_threads() {
    let _serial = KEEPER_TEST_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let _cleanup = TestCleanup;
    put_back_on_signal(&[]);
    RAN_LONG.store(false, Ordering::Relaxed);

    let policy = thread::spawn(|| {
        set_plain_other(0);
        assert_eq!(policy_of(0), libc::SCHED_OTHER);
        put_back(libc::SIGXCPU);
        policy_of(0)
    })
    .join()
    .expect("signal worker completed");

    assert_eq!(policy, libc::SCHED_OTHER | libc::SCHED_RESET_ON_FORK);
    assert!(RAN_LONG.swap(false, Ordering::Relaxed));
}

#[test]
fn leave_demotes_thread_back_to_normal_policy() {
    let _serial = KEEPER_TEST_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let _cleanup = TestCleanup;

    let (tid_tx, tid_rx) = std::sync::mpsc::channel();
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    let worker = thread::spawn(move || {
        set_plain_other(0);
        assert_eq!(policy_of(0), libc::SCHED_OTHER);
        let tid = rustix::thread::gettid().as_raw_nonzero().get();
        let _ = tid_tx.send(tid);
        let _ = done_rx.recv();
    });
    let worker_tid = tid_rx.recv().expect("worker tid");

    join(worker_tid);
    leave(worker_tid);

    let policy = policy_of(worker_tid);
    drop(done_tx);
    worker.join().expect("worker exited");

    assert_eq!(policy, libc::SCHED_OTHER | libc::SCHED_RESET_ON_FORK);
    assert!(!JOINED.lock().unwrap().contains(&worker_tid));
}

#[test]
fn without_realtime_demotes_thread_and_marks_renewal_due() {
    let _serial = KEEPER_TEST_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let _cleanup = TestCleanup;
    let self_tid = rustix::thread::gettid().as_raw_nonzero().get();
    let generation = install_keeper(vec![self_tid], true, false, Instant::now());
    set_plain_other(0);
    assert_eq!(policy_of(0), libc::SCHED_OTHER);

    let output = without_realtime(|| {
        assert_eq!(policy_of(0), libc::SCHED_OTHER | libc::SCHED_RESET_ON_FORK);
        assert!(
            KEEPER.try_lock().is_ok(),
            "KEEPER must not be held while running without_realtime closure"
        );
        keep_with(|_, _, _, _| panic!("keep_with must not renew while inside without_realtime"));
        42
    });
    assert_eq!(output, 42);

    {
        let guard = keeper();
        let current = guard.as_ref().expect("keeper active");
        assert!(!current.had);
        assert!(current.due);
    }

    let mut renewed = false;
    keep_with(|threads, _, _, req_gen| {
        renewed = true;
        assert_eq!(threads, &[self_tid]);
        assert_eq!(req_gen, generation);
    });
    assert!(renewed);
}

#[test]
fn without_realtime_restores_renewal_across_panic_and_nesting() {
    let _serial = KEEPER_TEST_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let _cleanup = TestCleanup;
    let self_tid = rustix::thread::gettid().as_raw_nonzero().get();
    let generation = install_keeper(vec![self_tid], true, false, Instant::now());

    without_realtime(|| {
        let panicked = std::panic::catch_unwind(|| {
            without_realtime(|| panic!("simulated modeset panic"));
        });
        assert!(panicked.is_err());
        keep_with(|_, _, _, _| panic!("outer without_realtime must keep renewal paused"));
    });

    let mut renewed = false;
    keep_with(|_, _, _, req_gen| {
        renewed = true;
        assert_eq!(req_gen, generation);
    });
    assert!(renewed);

    let next_gen = install_keeper(vec![self_tid], true, false, Instant::now());
    let panicked = std::panic::catch_unwind(|| {
        without_realtime(|| panic!("simulated top-level panic"));
    });
    assert!(panicked.is_err());

    {
        let guard = keeper();
        let current = guard.as_ref().expect("keeper active");
        assert!(!current.had);
        assert!(current.due);
    }

    let mut renewed_after_panic = false;
    keep_with(|_, _, _, req_gen| {
        renewed_after_panic = true;
        assert_eq!(req_gen, next_gen);
    });
    assert!(renewed_after_panic);
}

#[test]
fn without_realtime_skips_demotion_when_realtime_inactive() {
    let _serial = KEEPER_TEST_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let _cleanup = TestCleanup;
    stop();
    set_plain_other(0);

    let policy = without_realtime(|| policy_of(0));
    assert_eq!(policy, libc::SCHED_OTHER);
}

#[test]
fn set_suspended_pauses_keep_and_resets_looked_on_resume() {
    let _serial = KEEPER_TEST_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let _cleanup = TestCleanup;
    let self_tid = rustix::thread::gettid().as_raw_nonzero().get();
    let generation = install_keeper(vec![self_tid], false, true, Instant::now());

    set_suspended(true);
    keep_with(|_, _, _, _| panic!("keep_with must pause while suspended"));

    set_suspended(false);
    let mut renewed = false;
    keep_with(|_, _, _, req_gen| {
        renewed = true;
        assert_eq!(req_gen, generation);
    });
    assert!(renewed);

    let stale = Instant::now()
        .checked_sub(LOOK * 2)
        .expect("monotonic clock past 2s");
    let resume_gen = install_keeper(vec![self_tid], true, false, stale);

    set_suspended(true);
    keep_with(|_, _, _, _| panic!("keep_with must pause while suspended"));

    let resumed_at = Instant::now();
    set_suspended(false);
    {
        let guard = keeper();
        let current = guard.as_ref().expect("keeper active");
        assert!(current.looked >= resumed_at);
        assert!(!current.had);
    }

    keep_with(|_, _, _, _| panic!("keep_with must wait LOOK after resume"));

    {
        let mut guard = keeper();
        let current = guard.as_mut().expect("keeper active");
        current.looked = Instant::now()
            .checked_sub(LOOK + Duration::from_millis(10))
            .expect("monotonic clock past LOOK");
    }

    let mut renewed_after_look = false;
    keep_with(|_, _, _, req_gen| {
        renewed_after_look = true;
        assert_eq!(req_gen, resume_gen);
    });
    assert!(renewed_after_look);
}

#[test]
fn answered_granted_during_without_realtime_demotes_and_marks_due() {
    let _serial = KEEPER_TEST_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let _cleanup = TestCleanup;

    let (tid_tx, tid_rx) = std::sync::mpsc::channel();
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    let worker = thread::spawn(move || {
        set_plain_other(0);
        assert_eq!(policy_of(0), libc::SCHED_OTHER);
        let tid = rustix::thread::gettid().as_raw_nonzero().get();
        let _ = tid_tx.send(tid);
        let _ = done_rx.recv();
    });
    let worker_tid = tid_rx.recv().expect("worker tid");
    let self_tid = rustix::thread::gettid().as_raw_nonzero().get();
    let generation = install_keeper(vec![self_tid, worker_tid], false, false, Instant::now());
    keeper().as_mut().expect("keeper active").asking = true;

    let policy_after_grant = without_realtime(|| {
        answered(generation, &[self_tid, worker_tid], Answer::Granted);
        let (asking, due) = {
            let guard = keeper();
            let current = guard.as_ref().expect("keeper active");
            (current.asking, current.due)
        };
        assert!(!asking);
        assert!(due);
        policy_of(worker_tid)
    });

    drop(done_tx);
    worker.join().expect("worker exited");

    assert_eq!(
        policy_after_grant,
        libc::SCHED_OTHER | libc::SCHED_RESET_ON_FORK
    );

    let mut renewed = false;
    keep_with(|_, _, _, req_gen| {
        renewed = true;
        assert_eq!(req_gen, generation);
    });
    assert!(renewed);
}

#[test]
fn suspend_within_look_of_granted_renews_silently_on_resume() {
    let _serial = KEEPER_TEST_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let _cleanup = TestCleanup;
    let self_tid = rustix::thread::gettid().as_raw_nonzero().get();
    let generation = install_keeper(vec![self_tid], false, false, Instant::now());
    keeper().as_mut().expect("keeper active").asking = true;
    answered(generation, &[self_tid], Answer::Granted);

    set_suspended(true);
    set_suspended(false);
    keep_with(|_, _, _, _| panic!("keep_with must wait LOOK after resume"));

    {
        let mut guard = keeper();
        let current = guard.as_mut().expect("keeper active");
        current.looked = Instant::now()
            .checked_sub(LOOK + Duration::from_millis(10))
            .expect("monotonic clock past LOOK");
    }

    let mut renewed = false;
    keep_with(|_, _, _, req_gen| {
        renewed = true;
        assert_eq!(req_gen, generation);
    });
    assert!(renewed);

    let absent_gen = install_keeper(vec![self_tid], false, false, Instant::now());
    keeper().as_mut().expect("keeper active").asking = true;
    answered(absent_gen, &[self_tid], Answer::Absent);

    set_suspended(true);
    set_suspended(false);
    {
        let mut guard = keeper();
        let current = guard.as_mut().expect("keeper active");
        current.looked = Instant::now()
            .checked_sub(LOOK + Duration::from_millis(10))
            .expect("monotonic clock past LOOK");
    }
    keep_with(|_, _, _, _| panic!("absent rtkit must not retry after resume"));
}

#[test]
fn join_ignores_non_positive_tids_and_caps_joined_list() {
    let _serial = KEEPER_TEST_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let _cleanup = TestCleanup;
    JOINED.lock().unwrap().clear();

    join(0);
    join(-1);
    join(i32::MIN);
    assert!(
        JOINED.lock().unwrap().is_empty(),
        "non-positive tids must not be recorded in JOINED"
    );

    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    let done_rx = Arc::new(Mutex::new(done_rx));
    let mut handles = Vec::new();
    let mut live_tids = Vec::new();
    for _ in 0..(MAX_THREADS + 2) {
        let (tid_tx, tid_rx) = std::sync::mpsc::channel();
        let rx = Arc::clone(&done_rx);
        handles.push(std::thread::spawn(move || {
            let tid = rustix::thread::gettid().as_raw_nonzero().get();
            let _ = tid_tx.send(tid);
            let _ = rx.lock().unwrap().recv();
        }));
        live_tids.push(tid_rx.recv().expect("worker tid"));
    }
    for &tid in &live_tids {
        join(tid);
    }
    let joined_len = JOINED.lock().unwrap().len();
    for &tid in &live_tids {
        leave(tid);
    }
    drop(done_tx);
    for handle in handles {
        handle.join().expect("worker exited");
    }
    assert!(
        joined_len <= MAX_THREADS,
        "JOINED grew to {joined_len} past MAX_THREADS ({MAX_THREADS})"
    );
}

#[test]
fn answered_granted_while_suspended_demotes_and_marks_due() {
    let _serial = KEEPER_TEST_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let _cleanup = TestCleanup;
    let (tid_tx, tid_rx) = std::sync::mpsc::channel();
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    let worker = std::thread::spawn(move || {
        let tid = rustix::thread::gettid().as_raw_nonzero().get();
        set_plain_other(tid);
        tid_tx.send(tid).expect("send tid");
        let _ = done_rx.recv();
    });
    let worker_tid = tid_rx.recv().expect("worker tid");
    let self_tid = rustix::thread::gettid().as_raw_nonzero().get();
    let generation = install_keeper(vec![self_tid, worker_tid], true, false, Instant::now());
    keeper().as_mut().expect("keeper active").asking = true;

    set_suspended(true);
    answered(generation, &[self_tid, worker_tid], Answer::Granted);

    let (had, due) = {
        let guard = keeper();
        let current = guard.as_ref().expect("keeper active");
        (current.had, current.due)
    };
    let policy_after_grant = policy_of(worker_tid);
    drop(done_tx);
    worker.join().expect("worker exited");

    assert!(!had, "had must be cleared when demoted under suspend");
    assert!(due, "due must be set when demoted under suspend");
    assert_eq!(
        policy_after_grant,
        libc::SCHED_OTHER | libc::SCHED_RESET_ON_FORK
    );
}
