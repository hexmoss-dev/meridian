//! A display's frames committed from a thread of its own, at realtime
//! priority with the loop. A commit that blocks has the kernel wait for the
//! frame's fences and set the display up in the thread that made it; a
//! nonblocking one leaves both to a kernel worker, which on a busy system
//! waits behind every app and shows the frame a refresh late.
//!
//! A commit may be held back until just before its refresh, to put the
//! cursor at the latest pointer position instead of where it was when
//! the frame was drawn.

use std::{
    any::Any,
    sync::{
        Arc, Condvar, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use calloop::channel::Sender;
use meridian_kms::{
    Card, Commit, KmsError, Request,
    drm::control::{RawResourceHandle, crtc, property},
};
use tracing::warn;

use crate::{
    clock,
    geometry::{Physical, Point},
};

/// How long a commit made on the loop waits at most for the thread to be
/// done with those handed to it.
const IDLE_WAIT: Duration = Duration::from_secs(1);

static SERIAL: AtomicU64 = AtomicU64::new(0);

/// Outcome reported back to the main loop from a committer thread.
pub enum CommitEvent {
    Done { crtc: crtc::Handle, serial: u64 },
    Failed(Failed),
}

/// A commit the card refused once the thread made it.
pub struct Failed {
    pub crtc: crtc::Handle,
    pub serial: u64,
    pub error: KmsError,
}

type CommitFn = Arc<dyn Fn(&Request, Commit) -> Result<(), KmsError> + Send + Sync>;

struct Job {
    request: Request,
    how: Commit,
    serial: u64,
    kept: Box<dyn Any + Send>,
    hold: Option<Hold>,
    notify_done: bool,
}

pub(super) struct CursorHold {
    pub plane: RawResourceHandle,
    pub x: property::Handle,
    pub y: property::Handle,
    pub feed: Arc<CursorFeed>,
}

pub(super) struct Hold {
    pub until: Instant,
    pub cursor: Option<CursorHold>,
}

pub(super) fn merge_hold(cursor_hold: Option<Hold>, timed_until: Option<Instant>) -> Option<Hold> {
    match (cursor_hold, timed_until) {
        (Some(mut hold), Some(until)) => {
            hold.until = hold.until.max(until);
            Some(hold)
        }
        (Some(hold), None) => Some(hold),
        (None, Some(until)) => Some(Hold {
            until,
            cursor: None,
        }),
        (None, None) => None,
    }
}

#[derive(Debug, Default)]
pub(super) struct CursorFeed {
    waiting: AtomicBool,
    newest: Mutex<Option<Point<i32, Physical>>>,
    made: Mutex<Option<Made>>,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Made {
    pub at: Instant,
    pub cursor: Option<Point<i32, Physical>>,
}

impl CursorFeed {
    /// A commit is about to be held back: the pointer has moved nowhere
    /// since its frame.
    pub fn hold(&self) {
        *lock(&self.newest) = None;
        self.waiting.store(true, Ordering::Release);
    }

    pub fn waiting(&self) -> bool {
        self.waiting.load(Ordering::Acquire)
    }

    /// The pointer took the cursor to `at` on the panel.
    pub fn moved(&self, at: Point<i32, Physical>) {
        *lock(&self.newest) = Some(at);
    }

    /// When the commit held back last was made and where it put the cursor,
    /// once.
    pub fn take_made(&self) -> Option<Made> {
        lock(&self.made).take()
    }
}

impl Hold {
    fn wait_and_move(&self, request: &mut Request) {
        if let Some(early) = self.until.checked_sub(clock::WAKE_EARLY) {
            sleep_until(early);
        }
        sleep_until(self.until);
        let Some(cursor) = &self.cursor else {
            return;
        };
        let latest = lock(&cursor.feed.newest).take();
        if let Some(at) = latest {
            request.set_raw(cursor.plane, cursor.x, i64::from(at.x).cast_unsigned());
            request.set_raw(cursor.plane, cursor.y, i64::from(at.y).cast_unsigned());
        }
        *lock(&cursor.feed.made) = Some(Made {
            at: Instant::now(),
            cursor: latest,
        });
        cursor.feed.waiting.store(false, Ordering::Release);
    }

    fn forget(&self) {
        let Some(cursor) = &self.cursor else {
            return;
        };
        *lock(&cursor.feed.made) = None;
        cursor.feed.waiting.store(false, Ordering::Release);
    }
}

fn sleep_until(at: Instant) {
    let ahead = at.saturating_duration_since(Instant::now());
    if !ahead.is_zero() {
        thread::sleep(ahead);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn commit_card(card: &Card, request: &Request, how: Commit) -> Result<(), KmsError> {
    if how.modeset {
        meridian_realtime::without_realtime(|| card.commit(request, how))
    } else {
        card.commit(request, how)
    }
}

pub(super) struct Committer {
    commit_fn: CommitFn,
    crtc: crtc::Handle,
    events: Sender<CommitEvent>,
    jobs: Option<mpsc::Sender<Job>>,
    thread: Option<thread::JoinHandle<()>>,
    tid: Option<i32>,
    handed: Arc<(Mutex<usize>, Condvar)>,
    done: Arc<Mutex<Option<Done>>>,
}

#[derive(Debug, Clone, Copy)]
struct Done {
    serial: u64,
    at: Instant,
}

impl Done {
    fn now(serial: u64) -> Self {
        Self {
            serial,
            at: Instant::now(),
        }
    }
}

fn run_commit_loop(
    received: mpsc::Receiver<Job>,
    commit_fn: &CommitFn,
    crtc: crtc::Handle,
    events: &Sender<CommitEvent>,
    counted: &(Mutex<usize>, Condvar),
    thread_done: &Mutex<Option<Done>>,
) {
    for mut job in received {
        if let Some(hold) = &job.hold {
            hold.wait_and_move(&mut job.request);
        }
        let committed = commit_fn(&job.request, job.how);
        *lock(thread_done) = Some(Done::now(job.serial));
        if let Some(hold) = job.hold.as_ref().filter(|_| committed.is_err()) {
            hold.forget();
        }
        drop(job.kept);
        let (count, done) = counted;
        *count.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
        done.notify_all();
        match committed {
            Ok(()) if job.notify_done => {
                let _ = events.send(CommitEvent::Done {
                    crtc,
                    serial: job.serial,
                });
            }
            Ok(()) => {}
            Err(error) => {
                let _ = events.send(CommitEvent::Failed(Failed {
                    crtc,
                    serial: job.serial,
                    error,
                }));
            }
        }
    }
}

impl Committer {
    /// A thread committing for the CRTC `crtc` of `card`, telling `events`
    /// of refused commits and opt-in completions. Where no thread starts,
    /// commits are made on the loop.
    pub fn new(card: Arc<Card>, crtc: crtc::Handle, events: Sender<CommitEvent>) -> Self {
        let commit_fn: CommitFn = Arc::new(move |request, how| commit_card(&card, request, how));
        Self::with_runner(commit_fn, crtc, events)
    }

    pub(super) fn with_runner(
        commit_fn: CommitFn,
        crtc: crtc::Handle,
        events: Sender<CommitEvent>,
    ) -> Self {
        let handed = Arc::new((Mutex::new(0_usize), Condvar::new()));
        let (jobs, received) = mpsc::channel::<Job>();
        let (tell, told) = mpsc::sync_channel(1);
        let counted = Arc::clone(&handed);
        let done = Arc::new(Mutex::new(None));
        let thread_done = Arc::clone(&done);
        let thread_commit = Arc::clone(&commit_fn);
        let thread_events = events.clone();
        let spawned = thread::Builder::new()
            .name("commits".to_owned())
            .spawn(move || {
                let _ = tell.send(rustix::thread::gettid().as_raw_nonzero().get());
                run_commit_loop(
                    received,
                    &thread_commit,
                    crtc,
                    &thread_events,
                    &counted,
                    &thread_done,
                );
            });
        let (jobs, thread, tid) = match spawned {
            Ok(thread) => {
                let tid = told.recv().ok();
                if let Some(tid) = tid {
                    meridian_realtime::join(tid);
                }
                (Some(jobs), Some(thread), tid)
            }
            Err(error) => {
                warn!("frames are committed on the loop: {error}");
                (None, None, None)
            }
        };
        Self {
            commit_fn,
            crtc,
            events,
            jobs,
            thread,
            tid,
            handed,
            done,
        }
    }

    /// Hands `request` over to be committed as `how` says, `kept` living
    /// until it is, and as `hold` says when given: its number, which a
    /// failure names. With no thread, it is committed at once.
    ///
    /// # Errors
    /// When committed on the loop, with no thread to hand it to, and the
    /// card refuses it.
    pub fn commit(
        &self,
        request: Request,
        how: Commit,
        kept: impl Any + Send,
        hold: Option<Hold>,
    ) -> Result<u64, KmsError> {
        self.enqueue(request, how, kept, hold, false)
    }

    /// Like [`Self::commit`], and also sends [`CommitEvent::Done`] once the
    /// commit succeeds.
    ///
    /// # Errors
    /// When committed on the loop, with no thread to hand it to, and the
    /// card refuses it.
    pub fn commit_notifying(
        &self,
        request: Request,
        how: Commit,
        kept: impl Any + Send,
        hold: Option<Hold>,
    ) -> Result<u64, KmsError> {
        self.enqueue(request, how, kept, hold, true)
    }

    fn enqueue(
        &self,
        request: Request,
        how: Commit,
        kept: impl Any + Send,
        hold: Option<Hold>,
        notify_done: bool,
    ) -> Result<u64, KmsError> {
        let serial = SERIAL.fetch_add(1, Ordering::Relaxed) + 1;
        let (count, _) = &*self.handed;
        let Some(jobs) = &self.jobs else {
            return self.commit_inline(&request, how, serial, notify_done);
        };
        if let Some(cursor) = hold.as_ref().and_then(|hold| hold.cursor.as_ref()) {
            cursor.feed.hold();
        }
        let job = Job {
            request,
            how,
            serial,
            kept: Box::new(kept),
            hold,
            notify_done,
        };
        *count.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        if let Err(mpsc::SendError(job)) = jobs.send(job) {
            *count.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
            if let Some(hold) = &job.hold {
                hold.forget();
            }
            return self.commit_inline(&job.request, job.how, serial, notify_done);
        }
        Ok(serial)
    }

    fn commit_inline(
        &self,
        request: &Request,
        how: Commit,
        serial: u64,
        notify_done: bool,
    ) -> Result<u64, KmsError> {
        let committed = (self.commit_fn)(request, how);
        *lock(&self.done) = Some(Done::now(serial));
        committed?;
        if notify_done {
            let _ = self.events.send(CommitEvent::Done {
                crtc: self.crtc,
                serial,
            });
        }
        Ok(serial)
    }

    /// By when the commit numbered `serial` was made, the card taking it or
    /// not; none while it is still to be made. A blocking commit returns
    /// once the display shows it, which a modeset that powers a panel off
    /// and on again can take a second or more to.
    pub fn made_by(&self, serial: u64) -> Option<Instant> {
        lock(&self.done)
            .filter(|done| done.serial >= serial)
            .map(|done| done.at)
    }

    /// Waits a while at most for the thread to be done with the commits
    /// handed to it, for one made on the loop to come after them.
    pub fn idle(&self) {
        let (count, done) = &*self.handed;
        let count = count.lock().unwrap_or_else(PoisonError::into_inner);
        let (count, waited) = done
            .wait_timeout_while(count, IDLE_WAIT, |count| *count > 0)
            .unwrap_or_else(PoisonError::into_inner);
        drop(count);
        if waited.timed_out() {
            warn!("a commit handed over is still not done");
        }
    }
}

impl Drop for Committer {
    fn drop(&mut self) {
        if let Some(tid) = self.tid {
            meridian_realtime::leave(tid);
        }
        self.jobs = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests;
