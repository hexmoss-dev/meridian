//! The one thread of a session service and its loop: timers, files to
//! read, callbacks once the loop is idle, and futures, none of which has to
//! be `Send`.

pub mod bus;
mod realtime;

pub use realtime::{at_realtime, fallback_delay, realtime_timerfd};

use std::{
    any::Any,
    cell::{Cell, RefCell},
    collections::HashMap,
    future::Future,
    io,
    os::{
        fd::{AsFd, OwnedFd},
        unix::process::CommandExt,
    },
    process::Command,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use calloop::{
    Dispatcher, EventLoop, Interest, LoopHandle, LoopSignal, Mode, PostAction, RegistrationToken,
    futures::{Executor, Scheduler},
    generic::Generic,
    ping::Ping,
    signals::{Signal, Signals},
    timer::{TimeoutAction, TimeoutFuture, Timer},
};
use futures_util::future::{AbortHandle, abortable};
use rustix::{
    event::{PollFd, PollFlags, Timespec},
    fs::OFlags,
    io::Errno,
};

struct Running {
    handle: LoopHandle<'static, ()>,
    scheduler: Scheduler<()>,
    signal: LoopSignal,
    wake: Ping,
}

thread_local! {
    static RUNNING: RefCell<Option<Running>> = const { RefCell::new(None) };
}

fn with<T>(act: impl FnOnce(&Running) -> T) -> T {
    RUNNING.with_borrow(|running| act(running.as_ref().expect("the loop is made first")))
}

/// The loop of the thread that made it, which the functions here add to.
pub struct Loop {
    event_loop: EventLoop<'static, ()>,
    executor: Option<(RegistrationToken, Dispatcher<'static, Executor<()>, ()>)>,
}

impl Loop {
    /// Makes the loop of this thread.
    ///
    /// # Errors
    ///
    /// The system's poller cannot be made.
    pub fn new() -> io::Result<Self> {
        let event_loop = EventLoop::try_new().map_err(io::Error::other)?;
        let (executor, scheduler) = calloop::futures::executor().map_err(io::Error::other)?;
        let dispatcher = Dispatcher::new(executor, |(), (), ()| {});
        let executor_token = event_loop
            .handle()
            .register_dispatcher(dispatcher.clone())
            .map_err(io::Error::other)?;
        let (wake, woken) = calloop::ping::make_ping()?;
        event_loop
            .handle()
            .insert_source(woken, |(), &mut (), ()| {})
            .map_err(|error| io::Error::other(error.error))?;
        RUNNING.set(Some(Running {
            handle: event_loop.handle(),
            scheduler,
            signal: event_loop.get_signal(),
            wake,
        }));
        Ok(Self {
            event_loop,
            executor: Some((executor_token, dispatcher)),
        })
    }

    /// Runs until `quit`.
    ///
    /// # Errors
    ///
    /// Waiting for what is ready failed.
    pub fn run(&mut self) -> io::Result<()> {
        self.event_loop
            .run(None, &mut (), |()| {})
            .map_err(io::Error::other)
    }

    /// Turns the loop once: runs what is ready, waiting up to `wait` for
    /// something to be, or until something is with none.
    ///
    /// # Errors
    ///
    /// Waiting for what is ready failed.
    pub fn turn(&mut self, wait: Option<Duration>) -> io::Result<()> {
        self.event_loop
            .dispatch(wait, &mut ())
            .map_err(io::Error::other)
    }

    /// Turns the loop until nothing is ready: what is, and what running it
    /// makes ready, as callbacks once idle and futures woken.
    ///
    /// # Errors
    ///
    /// Waiting for what is ready failed.
    pub fn settle(&mut self) -> io::Result<()> {
        loop {
            self.turn(Some(Duration::ZERO))?;
            let mut ready = [PollFd::new(&self.event_loop, PollFlags::IN)];
            let polled = rustix::event::poll(&mut ready, Some(&Timespec::default()))?;
            if polled == 0 {
                return Ok(());
            }
        }
    }

    /// Turns the loop until `done` holds, for a test, which fails after a
    /// while.
    ///
    /// # Panics
    ///
    /// When it does not hold within five seconds.
    pub fn turn_until(&mut self, mut done: impl FnMut() -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !done() {
            assert!(std::time::Instant::now() < deadline, "it did not settle");
            self.event_loop
                .dispatch(Duration::from_millis(1), &mut ())
                .expect("the loop turns");
        }
    }
}

impl Drop for Loop {
    fn drop(&mut self) {
        struct ClearRunning;
        impl Drop for ClearRunning {
            fn drop(&mut self) {
                RUNNING.set(None);
                let stale = FOLLOWED
                    .try_with(|followed| std::mem::take(&mut *followed.borrow_mut()))
                    .unwrap_or_default();
                drop(stale);
            }
        }
        let _clear = ClearRunning;
        // Detach the executor before dropping it so task destructors see RUNNING with sources unborrowed.
        if let Some((token, executor)) = self.executor.take() {
            self.event_loop.handle().remove(token);
            drop(executor);
        }
    }
}

/// Ends `Loop::run`.
pub fn quit() {
    // Callbacks dropped during loop teardown may still request shutdown.
    let _ = RUNNING.try_with(|running| {
        if let Ok(running) = running.try_borrow()
            && let Some(running) = running.as_ref()
        {
            running.signal.stop();
        }
    });
}

/// Ends `Loop::run` when the process is asked to end, by SIGTERM or
/// SIGINT for clean shutdown instead of abrupt termination. Called before any thread is
/// made, as each takes the signals it is not to handle from the one that
/// made it.
///
/// # Errors
///
/// The signals cannot be taken.
pub fn quit_on_termination() -> io::Result<()> {
    let signals = Signals::new(&[Signal::SIGTERM, Signal::SIGINT]).map_err(io::Error::other)?;
    with(|running| {
        running
            .handle
            .insert_source(signals, |_, (), ()| quit())
            .map(drop)
            .map_err(|error| io::Error::other(error.error))
    })
}

/// Runs `future` on the loop until it ends.
pub fn spawn(future: impl Future<Output = ()> + 'static) {
    with(|running| {
        // Only once the loop is gone, when nothing is left to run it for.
        let _ = running.scheduler.schedule(future);
    });
}

/// Runs `future` on this thread's loop if one is active, returning `false`
/// otherwise.
pub fn try_spawn(future: impl Future<Output = ()> + 'static) -> bool {
    RUNNING
        .try_with(|running| {
            let Ok(running) = running.try_borrow() else {
                return false;
            };
            let Some(running) = running.as_ref() else {
                return false;
            };
            running.scheduler.schedule(future).is_ok()
        })
        .unwrap_or(false)
}

/// Has what `command` starts take every signal. The signals this process
/// leaves to its loop are blocked in all its threads, and a child inherits
/// that: it would not end when asked to, by SIGTERM or its parent's death.
#[expect(unsafe_code, reason = "pre_exec runs between fork and exec")]
pub fn unblock_signals(command: &mut Command) {
    // SAFETY: the closure calls sigemptyset and pthread_sigmask, which are
    // async-signal-safe, on a set of its own, as is all a child may do
    // before exec.
    unsafe {
        command.pre_exec(|| {
            let mut none = std::mem::MaybeUninit::<libc::sigset_t>::uninit();
            libc::sigemptyset(none.as_mut_ptr());
            libc::pthread_sigmask(libc::SIG_SETMASK, none.as_ptr(), std::ptr::null_mut());
            Ok(())
        });
    }
}

/// Waits for `duration` on the loop.
pub fn sleep(duration: Duration) -> TimeoutFuture {
    with(|running| TimeoutFuture::from_duration(&running.handle, duration))
}

/// What `future` comes to, unless `limit` passes first; dropped then.
pub async fn within<T>(limit: Duration, future: impl Future<Output = T>) -> Option<T> {
    let future = std::pin::pin!(future);
    match futures_util::future::select(future, sleep(limit)).await {
        futures_util::future::Either::Left((done, _)) => Some(done),
        futures_util::future::Either::Right(_) => None,
    }
}

fn panic_message(payload: &(dyn std::any::Any + Send)) -> &str {
    payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("unknown panic")
}

/// Runs `work` on a thread of a pool kept for work that blocks, a panic in
/// it logged and returned as an error without terminating the loop.
///
/// # Errors
///
/// `work` panicked.
pub async fn off_thread<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> std::thread::Result<T> {
    let result =
        blocking::unblock(move || std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)))
            .await;
    if let Err(ref payload) = result {
        tracing::error!(
            "off-thread work panicked: {}",
            panic_message(payload.as_ref())
        );
    }
    result
}

/// Runs `work` on the blocking pool without waiting for it to finish, logging
/// any panic instead of taking the process down.
pub fn spawn_off_thread(work: impl FnOnce() + Send + 'static) {
    blocking::unblock(move || {
        if let Err(payload) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)) {
            tracing::error!(
                "off-thread task panicked: {}",
                panic_message(payload.as_ref())
            );
        }
    })
    .detach();
}

/// A future run on the loop, stopped where it waits when this is dropped
/// unless let go of with [`Task::detach`].
#[must_use = "dropped, the task is stopped"]
pub struct Task(Option<AbortHandle>);

impl Task {
    pub fn start(future: impl Future<Output = ()> + 'static) -> Self {
        let (future, handle) = abortable(future);
        spawn(async move {
            let _ = future.await;
        });
        Self(Some(handle))
    }

    /// Lets it run to its end, kept or not.
    pub fn detach(mut self) {
        self.0 = None;
    }
}

impl Drop for Task {
    fn drop(&mut self) {
        if let Some(handle) = self.0.take() {
            handle.abort();
        }
    }
}

/// Lets the loop run what else is ready, and what waits for the loop to
/// be idle, before going on. A task woken again at once would run again
/// in the same turn, ahead of the rest.
pub async fn yield_now() {
    let mut yielded = false;
    std::future::poll_fn(|context| {
        if std::mem::replace(&mut yielded, true) {
            std::task::Poll::Ready(())
        } else {
            let waker = context.waker().clone();
            idle(move || waker.wake());
            std::task::Poll::Pending
        }
    })
    .await;
}

/// A timer, a file or a follower of settings on the loop, taken off when
/// this is dropped.
#[must_use]
pub struct Source(Kept);

enum Kept {
    Registered(RegistrationToken),
    Following(u64),
}

impl Source {
    /// Leaves it on the loop for as long as it runs.
    pub fn keep(self) {
        std::mem::forget(self);
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        match self.0 {
            Kept::Registered(token) => {
                // The loop is gone first at the end, with what was on it.
                let _ = RUNNING.try_with(|running| {
                    if let Some(running) = running.borrow().as_ref() {
                        running.handle.remove(token);
                    }
                });
            }
            Kept::Following(number) => stop_following(number),
        }
    }
}

/// Calls `tick` every `period`, the first time a period from now.
pub fn every(period: Duration, mut tick: impl FnMut() + 'static) -> Source {
    insert_timer(period, move || {
        tick();
        TimeoutAction::ToDuration(period)
    })
}

/// Calls `once` after `delay`.
pub fn after(delay: Duration, once: impl FnOnce() + 'static) -> Source {
    let mut once = Some(once);
    insert_timer(delay, move || {
        if let Some(once) = once.take() {
            once();
        }
        TimeoutAction::Drop
    })
}

fn insert_timer(delay: Duration, mut fired: impl FnMut() -> TimeoutAction + 'static) -> Source {
    with(|running| {
        let token = running
            .handle
            .insert_source(Timer::from_duration(delay), move |_, (), ()| fired())
            .expect("a timer takes no file to fail on");
        Source(Kept::Registered(token))
    })
}

/// Calls `ready` each time `fd` can be read, or is closed at its other
/// end, until it says to stop.
///
/// # Errors
///
/// The file cannot be waited for.
pub fn readable(fd: OwnedFd, ready: impl FnMut() -> bool + 'static) -> io::Result<Source> {
    watch(fd, Interest::READ, ready)
}

/// Calls `ready` each time `fd` can be written to, or is closed at its
/// other end, until it says to stop.
///
/// # Errors
///
/// The file cannot be waited for.
pub fn writable(fd: OwnedFd, ready: impl FnMut() -> bool + 'static) -> io::Result<Source> {
    watch(fd, Interest::WRITE, ready)
}

const WRITE_CHUNK: usize = 4096;
/// Bounds concurrent non-blocking descriptor writes per thread so unread
/// pipes cannot exhaust file descriptors.
const MAX_WRITING: usize = 64;
/// Stalled writes past this idle duration yield their slot to new writes.
const STALLED_WRITE: Duration = Duration::from_secs(10);

thread_local! {
    static WRITING: RefCell<Vec<WritePlace>> = const { RefCell::new(Vec::new()) };
}

struct WritePlace {
    moved: Rc<Cell<Instant>>,
    source: Option<Source>,
}

/// Writes `bytes` to `fd` on this thread's loop as the peer reads them, then
/// closes `fd`. Up to 64 writes stay active at once; past that limit, the
/// write stalled longest past 10 seconds gives way, or `fd` is closed at once.
pub fn write_fd(fd: OwnedFd, bytes: Arc<[u8]>) {
    write_fd_within(fd, bytes, STALLED_WRITE);
}

fn write_fd_within(fd: OwnedFd, bytes: Arc<[u8]>, stalled: Duration) {
    let Some(mut writing) = Writing::start(fd, bytes, stalled) else {
        tracing::debug!("descriptor write past {MAX_WRITING} limit dropped");
        return;
    };
    let flags = match rustix::fs::fcntl_getfl(&writing.fd) {
        Ok(flags) => flags,
        Err(error) => {
            tracing::warn!("cannot read flags for descriptor write: {error}");
            return;
        }
    };
    if let Err(error) = rustix::fs::fcntl_setfl(&writing.fd, flags | OFlags::NONBLOCK) {
        tracing::warn!("cannot set non-blocking mode for descriptor write: {error}");
        return;
    }
    let waited = match writing.fd.try_clone() {
        Ok(waited) => waited,
        Err(error) => {
            tracing::warn!("cannot clone descriptor for writing: {error}");
            return;
        }
    };
    let moved = Rc::clone(&writing.moved);
    match writable(waited, move || writing.more()) {
        Ok(source) => WRITING.with_borrow_mut(|places| {
            if let Some(place) = places
                .iter_mut()
                .find(|place| Rc::ptr_eq(&place.moved, &moved))
            {
                place.source = Some(source);
            }
        }),
        Err(error) => tracing::warn!("cannot watch descriptor for writing: {error}"),
    }
}

struct Writing {
    moved: Rc<Cell<Instant>>,
    fd: OwnedFd,
    bytes: Arc<[u8]>,
    written: usize,
}

impl Writing {
    fn start(fd: OwnedFd, bytes: Arc<[u8]>, stalled: Duration) -> Option<Self> {
        let now = Instant::now();
        let given_up = WRITING.with_borrow_mut(|places| {
            if places.len() < MAX_WRITING {
                return Some(None);
            }
            let longest = (0..places.len()).min_by_key(|&at| places[at].moved.get())?;
            (now.duration_since(places[longest].moved.get()) > stalled)
                .then(|| Some(places.swap_remove(longest)))
        })?;
        // Dropped outside the borrow because ending its write invokes Writing::drop.
        drop(given_up);
        let moved = Rc::new(Cell::new(now));
        WRITING.with_borrow_mut(|places| {
            places.push(WritePlace {
                moved: Rc::clone(&moved),
                source: None,
            });
        });
        Some(Self {
            moved,
            fd,
            bytes,
            written: 0,
        })
    }

    fn more(&mut self) -> bool {
        while self.written < self.bytes.len() {
            let end = self.bytes.len().min(self.written + WRITE_CHUNK);
            match rustix::io::write(&self.fd, &self.bytes[self.written..end]) {
                Ok(0) => break,
                Ok(count) => {
                    self.written += count;
                    self.moved.set(Instant::now());
                }
                Err(Errno::AGAIN) => return true,
                Err(Errno::INTR) => {}
                Err(error) => {
                    tracing::warn!("descriptor write failed: {error}");
                    break;
                }
            }
        }
        false
    }
}

impl Drop for Writing {
    fn drop(&mut self) {
        let place = WRITING
            .try_with(|places| {
                let mut places = places.borrow_mut();
                let at = places
                    .iter()
                    .position(|place| Rc::ptr_eq(&place.moved, &self.moved))?;
                Some(places.swap_remove(at))
            })
            .ok()
            .flatten();
        // A still-registered place means the loop is dropping this callback itself.
        if let Some(source) = place.and_then(|place| place.source) {
            source.keep();
        }
    }
}

/// Calls `ready` each time `fd` is flagged with an error or a hang-up,
/// until it says to stop: how the mount table and other files of the
/// kernel's tell of a change. That it can be read does not call it.
///
/// # Errors
///
/// The file cannot be waited for.
pub fn flagged(fd: OwnedFd, ready: impl FnMut() -> bool + 'static) -> io::Result<Source> {
    watch(fd, Interest::EMPTY, ready)
}

fn watch(
    fd: OwnedFd,
    interest: Interest,
    mut ready: impl FnMut() -> bool + 'static,
) -> io::Result<Source> {
    with(|running| {
        running
            .handle
            .insert_source(Generic::new(fd, interest, Mode::Level), move |_, _, ()| {
                Ok(if ready() {
                    PostAction::Continue
                } else {
                    PostAction::Remove
                })
            })
            .map(|token| Source(Kept::Registered(token)))
            .map_err(|error| error.error.into())
    })
}

/// Calls `once` when the loop has nothing else to do.
pub fn idle(once: impl FnOnce() + 'static) {
    with(|running| {
        running.handle.insert_idle(move |()| once());
        running.wake.ping();
    });
}

/// Calls `changed` with those of `groups` whose files in `store` are
/// written, until the source it gives is dropped; none when the files
/// cannot be followed.
pub fn follow(
    store: &meridian_config::Store,
    groups: &'static [&'static str],
    mut changed: impl FnMut(&[String]) + 'static,
) -> Option<Source> {
    follow_every(store, move |written| {
        let written: Vec<String> = (groups.iter())
            .filter(|group| written.includes(group))
            .map(|&group| group.to_owned())
            .collect();
        if !written.is_empty() {
            changed(&written);
        }
    })
}

/// Calls `changed` with what is written of the files in `store`, until the
/// source it gives is dropped; none when the files cannot be followed.
/// Every follower of the same files on this thread shares one watch of
/// them, as the system allows a user few.
pub fn follow_every(
    store: &meridian_config::Store,
    changed: impl FnMut(&meridian_config::Written) + 'static,
) -> Option<Source> {
    let number = FOLLOWER_NUMBER.replace(FOLLOWER_NUMBER.get() + 1);
    let follower: Follower = Rc::new(RefCell::new(changed));
    let joined = FOLLOWED.with_borrow(|followed| {
        let watched = followed.iter().find(|watched| watched.store == *store)?;
        watched
            .followers
            .borrow_mut()
            .push((number, Rc::clone(&follower)));
        Some(())
    });
    if joined.is_none() {
        let followers = Rc::new(RefCell::new(vec![(number, follower)]));
        let source = watch_files(store, Rc::clone(&followers))?;
        FOLLOWED.with_borrow_mut(|followed| {
            followed.push(Watched {
                store: store.clone(),
                followers,
                source,
            });
        });
    }
    Some(Source(Kept::Following(number)))
}

type Follower = Rc<RefCell<dyn FnMut(&meridian_config::Written)>>;
type Followers = Rc<RefCell<Vec<(u64, Follower)>>>;

struct Watched {
    store: meridian_config::Store,
    followers: Followers,
    source: RegistrationToken,
}

thread_local! {
    static FOLLOWED: RefCell<Vec<Watched>> = const { RefCell::new(Vec::new()) };
    static FOLLOWER_NUMBER: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn watch_files(store: &meridian_config::Store, followers: Followers) -> Option<RegistrationToken> {
    let mut watcher = store
        .watch()
        .inspect_err(|error| tracing::warn!("the settings files are not followed: {error}"))
        .ok()?;
    let fd = watcher.as_fd().try_clone_to_owned().ok()?;
    let source = readable(fd, move || {
        let written = watcher.changed();
        if written.is_empty() {
            return true;
        }
        // Taken out first: a follower may follow more, or stop another.
        let told: Vec<(u64, Follower)> = followers.borrow().clone();
        for (number, follower) in told {
            let still = (followers.borrow().iter()).any(|(kept, _)| *kept == number);
            if still {
                (follower.borrow_mut())(&written);
            }
        }
        true
    })
    .inspect_err(|error| tracing::warn!("the settings files are not followed: {error}"))
    .ok()?;
    let token = match &source.0 {
        Kept::Registered(token) => *token,
        Kept::Following(_) => unreachable!("a file is registered"),
    };
    std::mem::forget(source);
    Some(token)
}

fn stop_following(number: u64) {
    let mut removed_follower = None;
    let mut removed_watched = None;
    let _ = FOLLOWED.try_with(|followed| {
        let mut followed = followed.borrow_mut();
        let Some(index) = followed.iter().position(|watched| {
            let mut followers = watched.followers.borrow_mut();
            let Some(pos) = followers.iter().position(|(kept, _)| *kept == number) else {
                return false;
            };
            removed_follower = Some(followers.remove(pos));
            true
        }) else {
            return;
        };
        if followed[index].followers.borrow().is_empty() {
            removed_watched = Some(followed.remove(index));
        }
    });
    drop(removed_follower);
    if let Some(watched) = removed_watched {
        let token = watched.source;
        drop(watched);
        // Not at once: the last follower may stop as its files are told.
        let _ = RUNNING.try_with(|running| {
            if let Some(running) = running.borrow().as_ref() {
                let handle = running.handle.clone();
                running.handle.insert_idle(move |()| handle.remove(token));
                running.wake.ping();
            }
        });
    }
}

type GroupChange<G> = Box<dyn FnOnce(&mut G) + Send>;

trait PendingFlush {
    fn as_any_mut(&mut self) -> &mut dyn Any;
    fn flush(
        self: Box<Self>,
        writer: &meridian_config::Writer,
        made: async_channel::Sender<(&'static str, Option<String>)>,
    );
}

struct PendingBatch<G: meridian_config::Group + Send> {
    store: meridian_config::Store,
    changes: Vec<GroupChange<G>>,
}

impl<G: meridian_config::Group + Send> PendingFlush for PendingBatch<G> {
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn flush(
        self: Box<Self>,
        writer: &meridian_config::Writer,
        made: async_channel::Sender<(&'static str, Option<String>)>,
    ) {
        let Self { store, changes } = *self;
        writer.update(
            store,
            move |disk: &mut G| {
                for change in changes {
                    change(disk);
                }
            },
            move |written: Result<G, _>| report_write(&made, G::NAME, written),
        );
    }
}

fn report_write<G>(
    made: &async_channel::Sender<(&'static str, Option<String>)>,
    name: &'static str,
    written: Result<G, meridian_config::Error>,
) {
    let error = written.err().map(|error| error.to_string());
    if let Err(async_channel::SendError((_, Some(error)))) = made.send_blocking((name, error)) {
        tracing::warn!("{name} was not changed: {error}");
    }
}

struct PendingGroup {
    value: Rc<dyn Any>,
    next: Option<Box<dyn PendingFlush>>,
}

type PendingGroups = HashMap<&'static str, PendingGroup>;

/// Writes settings groups on a worker thread, coalescing pending updates per
/// group so at most one write per group is in flight while keeping the latest
/// pending value until the final write completes on disk.
pub struct SettingsWriter {
    writer: Rc<RefCell<Option<meridian_config::Writer>>>,
    made: async_channel::Sender<(&'static str, Option<String>)>,
    pending: Rc<RefCell<PendingGroups>>,
}

impl SettingsWriter {
    /// Starts the writer thread and delivers each write completion on the loop
    /// to `on_done(group_name, last)`, where `last` is true once no more writes
    /// for that group remain queued.
    ///
    /// # Errors
    /// Returns an error if the writer thread cannot be spawned.
    pub fn start(on_done: impl Fn(&'static str, bool) + 'static) -> io::Result<Self> {
        let writer = Rc::new(RefCell::new(Some(meridian_config::Writer::start()?)));
        let (made, heard) = async_channel::unbounded::<(&'static str, Option<String>)>();
        let pending: Rc<RefCell<PendingGroups>> = Rc::default();
        let tracked = Rc::clone(&pending);
        let flush_writer = Rc::clone(&writer);
        let flush_made = made.clone();
        spawn(async move {
            while let Ok((name, failed)) = heard.recv().await {
                if flush_writer.borrow().is_none() {
                    break;
                }
                if let Some(error) = failed {
                    tracing::warn!("{name} was not changed: {error}");
                }
                let next = {
                    let mut map = tracked.borrow_mut();
                    match map.get_mut(name) {
                        Some(group) if group.next.is_some() => group.next.take(),
                        Some(_) => {
                            map.remove(name);
                            None
                        }
                        None => None,
                    }
                };
                let last = next.is_none();
                if let Some(batch) = next
                    && let Some(writer) = flush_writer.borrow().as_ref()
                {
                    batch.flush(writer, flush_made.clone());
                }
                on_done(name, last);
            }
        });
        Ok(Self {
            writer,
            made,
            pending,
        })
    }

    /// Returns the latest queued value for group `G`, while writes for it are
    /// in flight.
    #[must_use]
    pub fn pending<G: meridian_config::Group>(&self) -> Option<G> {
        let group = self
            .pending
            .borrow()
            .get(G::NAME)
            .map(|group| Rc::clone(&group.value))?;
        group.downcast::<G>().ok().map(|group| G::clone(&group))
    }

    /// Whether writes for the group named `name` are currently in flight.
    #[must_use]
    pub fn is_pending(&self, name: &str) -> bool {
        self.pending.borrow().contains_key(name)
    }

    /// Applies `change` to `current`; if the group changed, queues or coalesces
    /// the write on `store` and returns the updated value.
    pub fn change<G: meridian_config::Group + Send>(
        &self,
        store: meridian_config::Store,
        current: &G,
        change: impl FnOnce(&mut G) + Clone + Send + 'static,
    ) -> Option<G> {
        let mut now = current.clone();
        change.clone()(&mut now);
        if now == *current {
            return None;
        }
        let queued = {
            let mut pending = self.pending.borrow_mut();
            if let Some(group) = pending.get_mut(G::NAME) {
                group.value = Rc::new(now.clone());
                if let Some(batch) = group
                    .next
                    .as_mut()
                    .and_then(|next| next.as_any_mut().downcast_mut::<PendingBatch<G>>())
                {
                    batch.store = store;
                    batch.changes.push(Box::new(change));
                } else {
                    group.next = Some(Box::new(PendingBatch {
                        store,
                        changes: vec![Box::new(change)],
                    }));
                }
                None
            } else {
                pending.insert(
                    G::NAME,
                    PendingGroup {
                        value: Rc::new(now.clone()),
                        next: None,
                    },
                );
                Some((store, change))
            }
        };
        if let Some((store, change)) = queued
            && let Some(writer) = self.writer.borrow().as_ref()
        {
            let made = self.made.clone();
            writer.update(store, change, move |written: Result<G, _>| {
                report_write(&made, G::NAME, written);
            });
        }
        Some(now)
    }
}

impl Drop for SettingsWriter {
    fn drop(&mut self) {
        let pending: Vec<Box<dyn PendingFlush>> = self
            .pending
            .borrow_mut()
            .drain()
            .filter_map(|(_, group)| group.next)
            .collect();
        let writer = self.writer.borrow_mut().take();
        self.made.close();
        if let Some(writer) = writer {
            for batch in pending {
                batch.flush(&writer, self.made.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests;
