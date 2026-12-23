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
        due: false,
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
            due: false,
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
            due: true,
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
