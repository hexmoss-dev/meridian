//! Pictures going out, on a thread of their own: spread out at a pace, they take
//! milliseconds that the next frame should be being encoded in.

use std::{
    collections::{BTreeSet, VecDeque},
    fs::File,
    io::{self, BufWriter, Write as _},
    net::{SocketAddr, UdpSocket},
    os::fd::{AsFd, BorrowedFd, OwnedFd},
    sync::{Arc, Condvar, Mutex, PoisonError},
    thread,
    time::{Duration, Instant},
};

use rustix::{
    event::{EventfdFlags, eventfd},
    io::Errno,
};

use crate::{
    net::{
        self, Carries,
        secure::Channel,
        shards,
        wire::{Repair, ShardHeader},
    },
    serve::{ServeError, clock_us, send_sealed},
};

const BURST: usize = 4;
/// Pictures encoded and waiting, past which encoding waits for them: the newest
/// frame is then the one encoded next, not one from a while ago.
const MAX_WAITING: usize = 1;
/// Bounds queued repair requests waiting on the sender thread.
const MAX_PENDING_REPAIRS: usize = 64;
/// Yields to a waiting picture after this many consecutive repairs.
const MAX_REPAIRS_BEFORE_PICTURE: usize = 4;
const KEPT_FOR: Duration = Duration::from_millis(100);

/// A picture encoded and on its way.
pub struct Picture {
    pub address: SocketAddr,
    pub channel: Arc<Channel>,
    pub number: u32,
    pub refers_to: Option<u32>,
    /// Whether it is the last frame coded again finer.
    pub refines: bool,
    /// The quantizer it starts from, where that could be read.
    pub quantizer: Option<i32>,
    pub key: bool,
    pub stream: Vec<u8>,
    pub told_us: u64,
    pub after_input: u32,
    /// How much of its shards can be lost, and how fast they go out.
    pub overhead: shards::Recovery,
    pub pace: u64,
    /// Bytes of the picture in each shard, for each to go in a datagram the
    /// way to the client carries whole.
    pub shard_bytes: usize,
    pub bits: u64,
    /// The rate the encoder was last told.
    pub told: u64,
}

#[derive(Default)]
struct Jobs {
    repairs: VecDeque<Repair>,
    pictures: VecDeque<Picture>,
    clear_kept: bool,
    ended: bool,
}

#[derive(Default)]
struct Queue {
    jobs: Mutex<Jobs>,
    changed: Condvar,
}

impl Queue {
    fn jobs(&self) -> std::sync::MutexGuard<'_, Jobs> {
        self.jobs.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

struct ExitGuard(Arc<Queue>);

impl Drop for ExitGuard {
    fn drop(&mut self) {
        self.0.jobs().ended = true;
        self.0.changed.notify_all();
    }
}

pub struct PictureSending {
    queue: Arc<Queue>,
    room_wake: Arc<OwnedFd>,
}

impl PictureSending {
    /// Starts the thread, sending on `socket` and throwing away `lost_hundredths`
    /// hundredths of a percent of what it sends, to see what loss does.
    ///
    /// # Errors
    /// When the thread cannot be started.
    pub fn start(
        socket: Arc<UdpSocket>,
        lost_hundredths: u32,
        log: Option<BufWriter<File>>,
    ) -> io::Result<Self> {
        let queue = Arc::new(Queue::default());
        let room_wake = Arc::new(
            eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK).map_err(io::Error::from)?,
        );
        let taking = Arc::clone(&queue);
        let waking = Arc::clone(&room_wake);
        thread::Builder::new()
            .name("picture sending".to_owned())
            .spawn(move || {
                let _exit = ExitGuard(Arc::clone(&taking));
                let tid = rustix::thread::gettid().as_raw_nonzero().get();
                meridian_realtime::join(tid);
                Sending {
                    socket,
                    lost_hundredths,
                    log,
                    // Xorshift: nothing here has to be unpredictable.
                    random: clock_us() | 1,
                    queue: taking,
                    room_wake: waking,
                    kept: VecDeque::new(),
                    repairs_in_row: 0,
                    plain_buf: Vec::with_capacity(net::DATAGRAM),
                    out_buf: Vec::with_capacity(net::DATAGRAM + 64),
                }
                .run();
                meridian_realtime::leave(tid);
            })?;
        Ok(Self { queue, room_wake })
    }

    /// Whether a picture can be queued without waiting on the sender thread.
    pub fn has_room(&self) -> bool {
        self.queue.jobs().pictures.len() < MAX_WAITING
    }

    /// Eventfd signaled when the sender pops a picture and frees queue room.
    pub fn room_wake(&self) -> BorrowedFd<'_> {
        self.room_wake.as_fd()
    }

    /// Clears pending room-available notifications before polling.
    pub fn drain_room_wake(&self) {
        let mut drained = [0_u8; 8];
        if let Err(error) = rustix::io::read(&*self.room_wake, &mut drained)
            && error != Errno::AGAIN
        {
            tracing::warn!("could not drain picture-sending wakeup: {error}");
        }
    }

    /// Sends a picture, waiting while the one before it is still going out.
    pub fn send(&self, picture: Picture) {
        let mut jobs = self.queue.jobs();
        while !jobs.ended && jobs.pictures.len() >= MAX_WAITING {
            jobs = self
                .queue
                .changed
                .wait(jobs)
                .unwrap_or_else(PoisonError::into_inner);
        }
        if jobs.ended {
            return;
        }
        jobs.pictures.push_back(picture);
        self.queue.changed.notify_all();
    }

    /// Sends again the shards a client asks for, if their picture is kept.
    pub fn repair(&self, repair: Repair) {
        let mut jobs = self.queue.jobs();
        if jobs.ended {
            return;
        }
        while jobs.repairs.len() >= MAX_PENDING_REPAIRS {
            jobs.repairs.pop_front();
        }
        jobs.repairs.push_back(repair);
        self.queue.changed.notify_all();
    }

    /// Drops kept pictures and pending repairs from an ended session so they
    /// cannot match picture numbers in the next one.
    pub fn clear_kept(&self) {
        let mut jobs = self.queue.jobs();
        jobs.repairs.clear();
        jobs.clear_kept = true;
        self.queue.changed.notify_all();
    }
}

impl Drop for PictureSending {
    fn drop(&mut self) {
        self.queue.jobs().ended = true;
        self.queue.changed.notify_all();
    }
}

struct Sent {
    number: u32,
    at: Instant,
    address: SocketAddr,
    channel: Arc<Channel>,
    headers: Vec<ShardHeader>,
    shards: Vec<Vec<u8>>,
    repaired: BTreeSet<u16>,
}

enum Job {
    ClearKept,
    Repair(Repair),
    Picture(Picture),
}

struct Sending {
    socket: Arc<UdpSocket>,
    lost_hundredths: u32,
    log: Option<BufWriter<File>>,
    random: u64,
    queue: Arc<Queue>,
    room_wake: Arc<OwnedFd>,
    kept: VecDeque<Sent>,
    repairs_in_row: usize,
    plain_buf: Vec<u8>,
    out_buf: Vec<u8>,
}

fn loses_one(random: &mut u64, lost_hundredths: u32) -> bool {
    let mut x = *random;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *random = x;
    (x % 10_000) < u64::from(lost_hundredths)
}

impl Sending {
    fn signal_room(&self) {
        if let Err(error) = rustix::io::write(&*self.room_wake, &1_u64.to_ne_bytes())
            && error != Errno::AGAIN
        {
            tracing::warn!("could not signal picture-sending wakeup: {error}");
        }
    }
    fn run(&mut self) {
        while let Some(job) = self.next_job() {
            match job {
                Job::ClearKept => self.kept.clear(),
                Job::Repair(repair) => self.repair(&repair),
                Job::Picture(picture) => {
                    let encoded_us = clock_us();
                    match self.send(picture) {
                        Ok((picture, shards, took)) => {
                            if let Err(error) = self.write_line(&picture, shards, encoded_us, took)
                            {
                                tracing::warn!("the log of pictures stops: {error}");
                                self.log = None;
                            }
                        }
                        // What is lost for good is told by silence.
                        Err(error) => tracing::warn!("cannot send a picture: {error}"),
                    }
                }
            }
        }
    }

    fn next_job(&mut self) -> Option<Job> {
        let mut jobs = self.queue.jobs();
        loop {
            if std::mem::take(&mut jobs.clear_kept) {
                return Some(Job::ClearKept);
            }
            let prefer_picture =
                self.repairs_in_row >= MAX_REPAIRS_BEFORE_PICTURE && !jobs.pictures.is_empty();
            if !prefer_picture && let Some(repair) = jobs.repairs.pop_front() {
                self.repairs_in_row += 1;
                return Some(Job::Repair(repair));
            }
            if let Some(picture) = jobs.pictures.pop_front() {
                self.repairs_in_row = 0;
                let has_room = jobs.pictures.len() < MAX_WAITING;
                self.queue.changed.notify_all();
                drop(jobs);
                if has_room {
                    self.signal_room();
                }
                return Some(Job::Picture(picture));
            }
            if let Some(repair) = jobs.repairs.pop_front() {
                self.repairs_in_row += 1;
                return Some(Job::Repair(repair));
            }
            if jobs.ended {
                return None;
            }
            jobs = self
                .queue
                .changed
                .wait(jobs)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn repairs_meanwhile(&mut self) {
        let (clear, repairs): (bool, Vec<Repair>) = {
            let mut jobs = self.queue.jobs();
            let count = jobs.repairs.len().min(MAX_REPAIRS_BEFORE_PICTURE);
            (
                std::mem::take(&mut jobs.clear_kept),
                jobs.repairs.drain(..count).collect(),
            )
        };
        if clear {
            self.kept.clear();
        }
        for repair in &repairs {
            self.repair(repair);
        }
    }

    fn repair(&mut self, repair: &Repair) {
        let Some(sent) = self
            .kept
            .iter_mut()
            .rev()
            .find(|sent| sent.number == repair.number)
        else {
            return;
        };
        let mut again = 0;
        for &index in &repair.indices {
            if sent.repaired.len() >= Repair::MOST {
                break;
            }
            if !sent.repaired.insert(index) {
                continue;
            }
            let index = usize::from(index);
            let (Some(header), Some(shard)) = (sent.headers.get(index), sent.shards.get(index))
            else {
                continue;
            };
            if loses_one(&mut self.random, self.lost_hundredths) {
                continue;
            }
            let header = ShardHeader {
                again: true,
                sent_us: clock_us(),
                ..*header
            };
            self.plain_buf.clear();
            header.write(&mut self.plain_buf);
            self.plain_buf.extend_from_slice(shard);
            if let Err(error) = send_sealed(
                &self.socket,
                sent.address,
                &sent.channel,
                &self.plain_buf,
                &mut self.out_buf,
                Carries::Pictures,
            ) {
                tracing::warn!("cannot send shards again: {error}");
                return;
            }
            again += 1;
        }
        if let Some(log) = &mut self.log
            && let Err(error) = writeln!(log, "repair n={} shards={again}", repair.number)
        {
            tracing::warn!("the log of pictures stops: {error}");
            self.log = None;
        }
    }

    fn write_line(
        &mut self,
        picture: &Picture,
        shards: usize,
        encoded_us: u64,
        took: Duration,
    ) -> io::Result<()> {
        let Some(log) = &mut self.log else {
            return Ok(());
        };
        writeln!(
            log,
            "picture n={} key={} refines={} qp={} refers={} bytes={} shards={shards} recovery={} encoded={:.3} sending={:.3} bits={} told={}",
            picture.number,
            u8::from(picture.key),
            u8::from(picture.refines),
            picture
                .quantizer
                .map_or_else(|| "-".to_owned(), |qp| qp.to_string()),
            picture
                .refers_to
                .map_or_else(|| "-".to_owned(), |to| to.to_string()),
            picture.stream.len(),
            shards::counts(picture.stream.len(), picture.overhead, picture.shard_bytes).1,
            encoded_us.saturating_sub(picture.told_us) as f64 / 1000.0,
            took.as_secs_f64() * 1000.0,
            picture.bits,
            picture.told,
        )?;
        log.flush()
    }

    fn send(&mut self, picture: Picture) -> Result<(Picture, usize, Duration), ServeError> {
        let cut = shards::cut(&picture.stream, picture.overhead, picture.shard_bytes)?;
        let counts = shards::counts(picture.stream.len(), picture.overhead, picture.shard_bytes);
        let headers = shards::headers(
            picture.number,
            picture.refers_to,
            picture.refines,
            picture.stream.len(),
            picture.told_us,
            picture.after_input,
            counts,
        );
        let started = Instant::now();
        let mut sent_bytes: u64 = 0;
        let headers: Vec<ShardHeader> = headers.collect();
        for (at, (header, shard)) in headers.iter().zip(&cut).enumerate() {
            if at % BURST == 0 {
                self.repairs_meanwhile();
                let due = Duration::from_secs_f64(sent_bytes as f64 * 8.0 / picture.pace as f64);
                if let Some(left) = due.checked_sub(started.elapsed()) {
                    thread::sleep(left);
                }
            }
            let mut header = *header;
            if loses_one(&mut self.random, self.lost_hundredths) {
                continue;
            }
            header.sent_us = clock_us();
            self.plain_buf.clear();
            header.write(&mut self.plain_buf);
            self.plain_buf.extend_from_slice(shard);
            send_sealed(
                &self.socket,
                picture.address,
                &picture.channel,
                &self.plain_buf,
                &mut self.out_buf,
                Carries::Pictures,
            )?;
            sent_bytes += self.out_buf.len() as u64;
        }
        let took = started.elapsed();
        let now = Instant::now();
        while self
            .kept
            .front()
            .is_some_and(|sent| now.duration_since(sent.at) > KEPT_FOR)
        {
            self.kept.pop_front();
        }
        let count = cut.len();
        self.kept.push_back(Sent {
            number: picture.number,
            at: now,
            address: picture.address,
            channel: Arc::clone(&picture.channel),
            headers,
            shards: cut,
            repaired: BTreeSet::new(),
        });
        Ok((picture, count, took))
    }
}

#[cfg(test)]
mod tests;
