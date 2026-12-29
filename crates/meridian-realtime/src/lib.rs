//! Realtime scheduling for a loop and the threads it waits on, asked of rtkit
//! first so its starvation watchdog remains active, with `CAP_SYS_NICE` direct
//! promotion when rtkit is absent.
//!
//! A realtime thread that never sleeps would starve the CPU. The kernel counts
//! continuous CPU time against `RLIMIT_RTTIME`; at the soft limit the loop and
//! its threads drop back to normal scheduling at a raised nice level, well
//! before the hard limit, and ask again later with exponential backoff.

#![expect(
    unsafe_code,
    reason = "the time limit is kept by a signal handler and raw system calls"
)]

pub mod capabilities;
mod sched;

use std::{
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use rustix::process::{Resource, Rlimit};
use sched::{ThreadState, promote_direct, set_util_min, thread_state};
use tracing::{debug, info, warn};

const RTKIT: &str = "org.freedesktop.RealtimeKit1";

const NICE: i32 = -11;

/// Maximum continuous realtime CPU time in microseconds before the kernel
/// terminates the process; the soft limit demotes back to normal at half.
const HARD: u64 = 200_000;

const AGAIN: Duration = Duration::from_secs(2);
const AGAIN_MOST: Duration = Duration::from_secs(64);

const REFUSED: Duration = Duration::from_secs(5);
const REFUSED_MOST: Duration = Duration::from_secs(320);

const LOOK: Duration = Duration::from_secs(1);

const MAX_THREADS: usize = 16;

static THREADS: [AtomicI32; MAX_THREADS] = [const { AtomicI32::new(0) }; MAX_THREADS];
static SOFT_LIMIT: AtomicU64 = AtomicU64::new(HARD / 2);
static HARD_LIMIT: AtomicU64 = AtomicU64::new(HARD);
static RAN_LONG: AtomicBool = AtomicBool::new(false);
static POWER_SAVER: AtomicBool = AtomicBool::new(false);
static SUSPENDED: AtomicBool = AtomicBool::new(false);
static GENERATION: AtomicU64 = AtomicU64::new(0);
static KEEPER: Mutex<Option<Keeper>> = Mutex::new(None);
static JOINED: Mutex<Vec<i32>> = Mutex::new(Vec::new());

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    Granted,
    Refused,
    Absent,
}

struct Keeper {
    generation: u64,
    priority: u32,
    threads: Vec<i32>,
    bus: Option<Arc<str>>,
    asking: bool,
    had: bool,
    granted: bool,
    due: bool,
    paused: usize,
    resumed: bool,
    next_ask: Instant,
    looked: Instant,
    ran_long: Option<(Instant, Duration)>,
    refused: u32,
}

/// Asks for `SCHED_RR` at `priority` (`>= 1`) for the calling thread and any
/// joined threads, asking rtkit on `bus` (or the system bus) first and falling
/// back to `CAP_SYS_NICE` when rtkit is absent.
pub fn start(bus: Option<&str>, priority: u32) {
    let priority = priority.max(1);
    let bus: Option<Arc<str>> = bus.map(Arc::from);
    if let Err(error) = limit_time(HARD_LIMIT.load(Ordering::Relaxed)) {
        warn!("the loop is not realtime: the time it may run is not limited: {error}");
        return;
    }
    let threads = collect_initial_threads();
    put_back_on_signal(&threads);
    if let Err(error) = put_back_when_too_long() {
        warn!("the loop is not realtime: nothing puts it back once it runs too long: {error}");
        return;
    }
    RAN_LONG.store(false, Ordering::Relaxed);
    let now = Instant::now();
    let generation = {
        let mut guard = keeper();
        let generation = GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
        *guard = Some(Keeper {
            generation,
            priority,
            threads: threads.clone(),
            bus: bus.clone(),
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
    ask(&threads, priority, bus, generation);
}

fn collect_initial_threads() -> Vec<i32> {
    let mut threads = vec![rustix::thread::gettid().as_raw_nonzero().get()];
    let mut joined = JOINED.lock().unwrap_or_else(PoisonError::into_inner);
    joined.retain(|&tid| thread_state(tid) != ThreadState::Gone);
    for &tid in joined.iter() {
        if !threads.contains(&tid) {
            threads.push(tid);
        }
    }
    threads.truncate(MAX_THREADS);
    threads
}

/// Restores every thread promoted by [`start`] back to `SCHED_OTHER` and stops
/// renewing realtime scheduling until [`start`] is called again.
pub fn stop() {
    let keeper = {
        let mut guard = keeper();
        GENERATION.fetch_add(1, Ordering::AcqRel);
        guard.take()
    };
    let Some(keeper) = keeper else {
        return;
    };
    if POWER_SAVER.load(Ordering::Relaxed) {
        apply_uclamp(&keeper.threads, false);
    }
    demote_to_normal(&keeper.threads);
    put_back_on_signal(&[]);
}

/// Lowers tracked realtime threads' `sched_util_min` to 0 while `saving` is
/// true so small wakes do not force prime-core max clocks on power saver, and
/// resets them to the kernel default when `saving` is false.
pub fn set_power_saver(saving: bool) {
    if POWER_SAVER.swap(saving, Ordering::Relaxed) == saving {
        return;
    }
    let threads = {
        let guard = keeper();
        guard
            .as_ref()
            .map(|keeper| keeper.threads.clone())
            .unwrap_or_default()
    };
    apply_uclamp(&threads, saving);
}

fn apply_uclamp(threads: &[i32], saving: bool) {
    let min = saving.then_some(0);
    for &tid in threads {
        if let Err(error) = set_util_min(tid, min) {
            debug!("realtime uclamp unchanged for thread {tid}: {error}");
        }
    }
}

fn demote_to_normal(threads: &[i32]) {
    // SAFETY: zeroed `sched_param` is priority 0 for `SCHED_OTHER`.
    let normal: libc::sched_param = unsafe { std::mem::zeroed() };
    for &tid in threads {
        // SAFETY: `sched_setscheduler` on a tracked thread id with `SCHED_OTHER`.
        unsafe {
            libc::sched_setscheduler(
                tid,
                libc::SCHED_OTHER | libc::SCHED_RESET_ON_FORK,
                &raw const normal,
            );
        }
    }
}

/// Has thread `tid` run at realtime priority with the loop, asked for on the
/// next [`keep`] call unless the limit has been reached.
pub fn join(tid: i32) {
    if tid <= 0 {
        return;
    }
    {
        let mut joined = JOINED.lock().unwrap_or_else(PoisonError::into_inner);
        if !joined.contains(&tid) {
            if joined.len() >= MAX_THREADS {
                joined.retain(|&kept| thread_state(kept) != ThreadState::Gone);
            }
            if joined.len() >= MAX_THREADS {
                warn!("thread {tid} is not realtime: the loop has {MAX_THREADS} already");
                return;
            }
            joined.push(tid);
        }
    }
    let mut keeper = keeper();
    let Some(keeper) = keeper.as_mut() else {
        return;
    };
    if keeper.threads.contains(&tid) {
        return;
    }
    if keeper.threads.len() >= MAX_THREADS {
        prune_gone(keeper);
    }
    if keeper.threads.len() >= MAX_THREADS {
        warn!("thread {tid} is not realtime: the loop has {MAX_THREADS} already");
        return;
    }
    keeper.threads.push(tid);
    put_back_on_signal(&keeper.threads);
    keeper.due = true;
}

/// Removes `tid` from the threads kept at realtime priority and restores it to
/// `SCHED_OTHER`.
pub fn leave(tid: i32) {
    JOINED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .retain(|&kept| kept != tid);
    {
        let mut keeper = keeper();
        if let Some(keeper) = keeper.as_mut() {
            keeper.threads.retain(|&kept| kept != tid);
            put_back_on_signal(&keeper.threads);
        }
    }
    if tid > 0 {
        demote_to_normal(&[tid]);
    }
}

struct RealtimePause {
    generation: u64,
}

impl Drop for RealtimePause {
    fn drop(&mut self) {
        let mut guard = keeper();
        let Some(keeper) = guard.as_mut() else {
            return;
        };
        if keeper.generation != self.generation {
            return;
        }
        keeper.paused = keeper.paused.saturating_sub(1);
        keeper.had = false;
        keeper.due = true;
    }
}

/// Runs `f` with the calling thread demoted to `SCHED_OTHER` when realtime
/// scheduling is active, preventing blocking kernel calls from exhausting
/// `RLIMIT_RTTIME`, and marks renewal due for the next [`keep`] call.
pub fn without_realtime<T>(f: impl FnOnce() -> T) -> T {
    let pause = {
        let mut guard = keeper();
        guard.as_mut().map(|keeper| {
            keeper.paused += 1;
            keeper.had = false;
            RealtimePause {
                generation: keeper.generation,
            }
        })
    };
    if pause.is_some() {
        demote_to_normal(&[0]);
    }
    let outcome = f();
    drop(pause);
    outcome
}

/// Pauses realtime renewal while the system is suspending (`suspended` is true)
/// and resumes checking once it wakes, resetting the look timer so rtkit's own
/// suspend demotion does not log a spurious priority loss.
pub fn set_suspended(suspended: bool) {
    let mut guard = keeper();
    let was = SUSPENDED.swap(suspended, Ordering::AcqRel);
    if suspended == was || suspended {
        return;
    }
    if let Some(keeper) = guard.as_mut() {
        keeper.looked = Instant::now();
        if keeper.had || keeper.granted {
            keeper.had = false;
            keeper.resumed = true;
        }
    }
}

fn put_back_on_signal(threads: &[i32]) {
    for (index, kept) in THREADS.iter().enumerate() {
        kept.store(threads.get(index).copied().unwrap_or(0), Ordering::Relaxed);
    }
}

fn prune_gone(keeper: &mut Keeper) {
    let before = keeper.threads.len();
    let mut gone = Vec::new();
    keeper.threads.retain(|&tid| {
        if thread_state(tid) == ThreadState::Gone {
            gone.push(tid);
            false
        } else {
            true
        }
    });
    if keeper.threads.len() == before {
        return;
    }
    put_back_on_signal(&keeper.threads);
    JOINED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .retain(|tid| !gone.contains(tid));
}

/// Called as the loop turns: renews realtime scheduling after a soft-limit
/// demotion, rtkit watchdog demotion, or newly joined thread.
pub fn keep() {
    keep_with(ask);
}

type Renewal = (Vec<i32>, u32, Option<Arc<str>>, u64);

fn keep_with(request: impl FnOnce(&[i32], u32, Option<Arc<str>>, u64)) {
    let pending = {
        let mut keeper = keeper();
        let Some(keeper) = keeper.as_mut() else {
            return;
        };
        next_renewal(keeper, Instant::now())
    };
    if let Some((threads, priority, bus, generation)) = pending {
        request(&threads, priority, bus, generation);
    }
}

fn next_renewal(keeper: &mut Keeper, now: Instant) -> Option<Renewal> {
    handle_ran_long(keeper, now);
    if SUSPENDED.load(Ordering::Acquire) || keeper.paused > 0 {
        return None;
    }
    if keeper.asking || now < keeper.next_ask {
        return None;
    }
    if !keeper.due && now < keeper.looked + LOOK {
        return None;
    }
    keeper.looked = now;
    prune_gone(keeper);
    let has = !keeper.threads.is_empty()
        && keeper
            .threads
            .iter()
            .all(|&tid| thread_state(tid) == ThreadState::Realtime);
    if has {
        keeper.had = true;
        keeper.due = false;
        keeper.resumed = false;
        return None;
    }
    if keeper.had && !keeper.due {
        warn!("the loop lost realtime priority, asking again");
        keeper.due = true;
    } else if keeper.resumed {
        keeper.due = true;
    }
    keeper.had = false;
    keeper.resumed = false;
    if !keeper.due || keeper.threads.is_empty() {
        return None;
    }
    keeper.due = false;
    keeper.asking = true;
    Some((
        keeper.threads.clone(),
        keeper.priority,
        keeper.bus.clone(),
        keeper.generation,
    ))
}

fn handle_ran_long(keeper: &mut Keeper, now: Instant) {
    if !RAN_LONG.swap(false, Ordering::Relaxed) {
        return;
    }
    let normal = match keeper.ran_long {
        Some((at, normal)) if now.saturating_duration_since(at + normal) < AGAIN_MOST => {
            (normal * 2).min(AGAIN_MOST)
        }
        _ => AGAIN,
    };
    info!(
        "the loop ran too long at realtime priority, asking again in {}s",
        normal.as_secs()
    );
    keeper.ran_long = Some((now, normal));
    keeper.had = false;
    keeper.due = true;
    keeper.next_ask = now + normal;
}

fn keeper() -> MutexGuard<'static, Option<Keeper>> {
    KEEPER.lock().unwrap_or_else(PoisonError::into_inner)
}

fn limit_time(hard: u64) -> rustix::io::Result<()> {
    rustix::process::setrlimit(
        Resource::Rttime,
        Rlimit {
            current: Some(hard / 2),
            maximum: Some(hard),
        },
    )?;
    SOFT_LIMIT.store(hard / 2, Ordering::Relaxed);
    HARD_LIMIT.store(hard, Ordering::Relaxed);
    Ok(())
}

fn should_try_direct(answer: Answer, has_sys_nice: bool) -> bool {
    answer != Answer::Granted && has_sys_nice
}

fn should_skip_ask(generation: u64) -> bool {
    let mut guard = keeper();
    let Some(keeper) = guard.as_mut() else {
        return true;
    };
    if keeper.generation != generation {
        return true;
    }
    if SUSPENDED.load(Ordering::Acquire) || keeper.paused > 0 {
        keeper.asking = false;
        keeper.due = true;
        return true;
    }
    false
}

fn ask(threads: &[i32], priority: u32, bus: Option<Arc<str>>, generation: u64) {
    let raw_tids: Vec<i32> = threads.to_vec();
    let asked = thread::Builder::new()
        .name("realtime".to_owned())
        .spawn(move || {
            if GENERATION.load(Ordering::Acquire) != generation || should_skip_ask(generation) {
                return;
            }
            let mut answer = zbus::block_on(async {
                let Some(bus) = system_bus(bus.as_deref()).await else {
                    return Answer::Absent;
                };
                ask_rtkit(&bus, &raw_tids, priority).await
            });
            if should_try_direct(answer, capabilities::has_sys_nice()) {
                answer = ask_direct(&raw_tids, priority);
            }
            if answer == Answer::Granted && POWER_SAVER.load(Ordering::Relaxed) {
                apply_uclamp(&raw_tids, true);
            }
            answered(generation, &raw_tids, answer);
        });
    if let Err(error) = asked {
        warn!("the loop is not realtime: {error}");
        answered(generation, &[], Answer::Refused);
    }
}

fn ask_direct(threads: &[i32], priority: u32) -> Answer {
    let Some((&looping, others)) = threads.split_first() else {
        return Answer::Absent;
    };
    if let Err(error) = promote_direct(looping, priority, NICE) {
        warn!("the loop is not realtime via CAP_SYS_NICE: {error}");
        return Answer::Refused;
    }
    let mut promoted = 0;
    for &tid in others {
        if thread_state(tid) == ThreadState::Gone {
            continue;
        }
        match promote_direct(tid, priority, NICE) {
            Ok(()) => promoted += 1,
            Err(_) if thread_state(tid) == ThreadState::Gone => {}
            Err(error) => {
                warn!("thread {tid} the loop waits on is not realtime: {error}");
                return Answer::Refused;
            }
        }
    }
    info!(
        "the loop and {promoted} threads it waits on run at realtime priority {priority} via CAP_SYS_NICE"
    );
    Answer::Granted
}

async fn ask_rtkit(bus: &zbus::Connection, threads: &[i32], wanted_priority: u32) -> Answer {
    let rtkit = match zbus::Proxy::new(bus, RTKIT, "/org/freedesktop/RealtimeKit1", RTKIT).await {
        Ok(rtkit) => rtkit,
        Err(error) => {
            warn!("the loop is not realtime: {error}");
            return Answer::Absent;
        }
    };
    let (hard, nice, priority) = limits(
        rtkit.get_property("RTTimeUSecMax").await.ok(),
        rtkit.get_property("MinNiceLevel").await.ok(),
        rtkit.get_property("MaxRealtimePriority").await.ok(),
        wanted_priority,
    );
    if hard < HARD_LIMIT.load(Ordering::Relaxed)
        && let Err(error) = limit_time(hard)
    {
        warn!("the loop is not realtime: rtkit wants it to run {hard}µs at most: {error}");
        return Answer::Absent;
    }
    let Some((&looping, others)) = threads.split_first() else {
        return Answer::Absent;
    };
    if let Err((answer, error)) = promote_rtkit_thread(&rtkit, looping, nice, priority, true).await
    {
        warn!("the loop is not realtime: {error}");
        return answer;
    }
    let mut promoted = 0;
    for &tid in others {
        if thread_state(tid) == ThreadState::Gone {
            continue;
        }
        match promote_rtkit_thread(&rtkit, tid, nice, priority, false).await {
            Ok(()) => promoted += 1,
            Err(_) if thread_state(tid) == ThreadState::Gone => {}
            Err((answer, error)) => {
                warn!("thread {tid} the loop waits on is not realtime: {error}");
                return answer;
            }
        }
    }
    info!("the loop and {promoted} threads it waits on run at realtime priority {priority}");
    Answer::Granted
}

async fn promote_rtkit_thread(
    rtkit: &zbus::Proxy<'_>,
    tid: i32,
    nice: i32,
    priority: u32,
    is_loop: bool,
) -> Result<(), (Answer, zbus::Error)> {
    let raw = u64::from(tid.unsigned_abs());
    if let Err(error) = rtkit
        .call::<_, _, ()>("MakeThreadHighPriority", &(raw, nice))
        .await
    {
        if is_loop {
            warn!("the loop runs at normal priority out of realtime: {error}");
        } else {
            debug!("thread {tid} runs at normal priority out of realtime: {error}");
        }
    }
    if let Err(error) = rtkit
        .call::<_, _, ()>("MakeThreadRealtime", &(raw, priority))
        .await
    {
        return Err((refusal(&error), error));
    }
    Ok(())
}

async fn system_bus(address: Option<&str>) -> Option<zbus::Connection> {
    let connected = match address {
        Some(address) => zbus::connection::Builder::address(address).build().await,
        None => zbus::Connection::system().await,
    };
    connected
        .inspect_err(|error| warn!("the loop is not realtime: no system bus: {error}"))
        .ok()
}

fn refusal(error: &zbus::Error) -> Answer {
    let absent = match error {
        zbus::Error::FDO(fdo) => matches!(
            fdo.as_ref(),
            zbus::fdo::Error::ServiceUnknown(_) | zbus::fdo::Error::NameHasNoOwner(_)
        ),
        zbus::Error::MethodError(name, ..) => {
            name.as_str() == "org.freedesktop.DBus.Error.ServiceUnknown"
                || name.as_str() == "org.freedesktop.DBus.Error.NameHasNoOwner"
        }
        _ => false,
    };
    if absent {
        Answer::Absent
    } else {
        Answer::Refused
    }
}

fn limits(
    most_time: Option<i64>,
    least_nice: Option<i32>,
    max_priority: Option<i32>,
    wanted_priority: u32,
) -> (u64, i32, u32) {
    let hard = most_time
        .and_then(|most| u64::try_from(most).ok())
        .filter(|&most| most > 0)
        .map_or(HARD, |most| most.min(HARD));
    let nice = least_nice.map_or(NICE, |least| NICE.max(least));
    let max_priority = max_priority
        .and_then(|max| u32::try_from(max).ok())
        .filter(|&max| max > 0);
    let priority = max_priority.map_or(wanted_priority, |max| wanted_priority.min(max));
    (hard, nice, priority.max(1))
}

fn answered(generation: u64, threads: &[i32], answer: Answer) {
    let mut guard = keeper();
    let Some(keeper) = guard.as_mut() else {
        drop(guard);
        if answer == Answer::Granted {
            demote_to_normal(threads);
        }
        return;
    };
    if keeper.generation != generation {
        return;
    }
    keeper.asking = false;
    match answer {
        Answer::Granted => {
            keeper.refused = 0;
            keeper.granted = true;
            if keeper.paused > 0 || SUSPENDED.load(Ordering::Acquire) {
                keeper.had = false;
                keeper.due = true;
                drop(guard);
                demote_to_normal(threads);
            }
        }
        Answer::Refused => {
            keeper.refused += 1;
            keeper.due = true;
            let wait = REFUSED * 2_u32.pow(keeper.refused.min(7) - 1);
            keeper.next_ask = Instant::now() + wait.min(REFUSED_MOST);
        }
        Answer::Absent => {
            keeper.granted = false;
        }
    }
}

fn put_back_when_too_long() -> std::io::Result<()> {
    // SAFETY: an all-zero sigaction is a valid one to fill in.
    let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
    action.sa_sigaction = put_back as extern "C" fn(libc::c_int) as libc::sighandler_t;
    action.sa_flags = libc::SA_RESTART;
    // SAFETY: the handler only makes system calls and touches atomics, which
    // a signal handler may, and `action` lives through the call.
    let set = unsafe { libc::sigaction(libc::SIGXCPU, &raw const action, std::ptr::null_mut()) };
    if set == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

extern "C" fn put_back(_: libc::c_int) {
    // SAFETY: a scheduling parameter is plain integers, and zero is priority 0.
    let normal: libc::sched_param = unsafe { std::mem::zeroed() };
    let limit = libc::rlimit {
        rlim_cur: SOFT_LIMIT.load(Ordering::Relaxed),
        rlim_max: HARD_LIMIT.load(Ordering::Relaxed),
    };
    // SAFETY: async-signal-safe syscalls and atomics; errno is preserved.
    unsafe {
        let errno = *libc::__errno_location();
        libc::sched_setscheduler(
            0,
            libc::SCHED_OTHER | libc::SCHED_RESET_ON_FORK,
            &raw const normal,
        );
        for thread in &THREADS {
            let tid = thread.load(Ordering::Relaxed);
            if tid != 0 {
                libc::sched_setscheduler(
                    tid,
                    libc::SCHED_OTHER | libc::SCHED_RESET_ON_FORK,
                    &raw const normal,
                );
            }
        }
        libc::setrlimit(libc::RLIMIT_RTTIME, &raw const limit);
        *libc::__errno_location() = errno;
    }
    RAN_LONG.store(true, Ordering::Relaxed);
}

#[cfg(test)]
mod tests;
