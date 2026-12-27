use std::{
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    io,
    net::SocketAddr,
    os::fd::OwnedFd,
    sync::{
        Arc, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};

use meridian_media::nal;
use rustix::{
    event::{PollFd, PollFlags, poll},
    io::Errno,
};
use wayland_client::protocol::wl_output::Transform;

use super::{ConnectError, SILENCE, codec_from_wire, metrics::Signal};
use crate::{
    hands::{FromPc, Link, PeerEvents, Way},
    levels::Setter,
    net::{
        self,
        control::Control,
        input,
        look::Gathering,
        shards::{Assembler, seq_after, seq_before, seq_cmp},
        wire::{self, Arrival, Message, Reader, Repair, Report, Rumble, ShardHeader},
    },
    pads::RumbleTold,
    serve::clock_us,
    sound::Speakers,
    turn_from_degrees,
};

const PING_EVERY: Duration = Duration::from_millis(250);
const LOSS_AGAIN_EVERY: Duration = Duration::from_millis(30);
const LOOK_EVERY: Duration = Duration::from_millis(2);
/// Shards keep their order on the way, nearly always: a picture still short
/// this long after the next one started will not be finished.
const NEXT_PICTURE_STARTED_FOR: Duration = Duration::from_millis(4);
const NOTHING_MORE_FOR: Duration = Duration::from_millis(30);
const TRAIN_ENDED_FOR: Duration = Duration::from_millis(3);
/// The most a picture is waited for once shards of it were asked for again:
/// less than the PC keeps them.
const MAX_REPAIR_WAIT: Duration = Duration::from_millis(60);
/// How far ahead of the one awaited a picture can be: seconds of a display's
/// fastest rate, more than a stream goes without being heard.
const MAX_AHEAD: u32 = 4096;
const INPUT_AGAIN_EVERY: Duration = Duration::from_millis(20);
const GOOD_REMEMBERED: usize = 512;
/// Complete pictures kept waiting on an earlier one: matches `MAX_COMING` in
/// `net::shards`, bounding reorder memory even while waiting on a repair.
const MAX_WHOLE: usize = 64;
/// Bounds messages queued from the network thread to the player thread.
const MAX_FROM_NETWORK: usize = 64;

pub(super) struct Arrived {
    pub(super) number: u32,
    pub(super) bytes: Vec<u8>,
    pub(super) refines: bool,
    pub(super) told_us: u64,
    pub(super) after_input: u32,
    pub(super) first_sent_us: u64,
    pub(super) first_us: u64,
    pub(super) last_us: u64,
    pub(super) shards: u16,
}

pub(super) enum FromNetwork {
    Picture(Arrived),
    Signal(u32),
    Accepted(u32, u32, nal::Codec, Transform),
    EncodeTook(u32),
    InputHeard {
        through: u32,
        pushed_us: u64,
        applied_us: u64,
    },
    Ended(ConnectError, Kept),
}

pub(super) struct Kept {
    pub(super) told: PeerEvents,
    pub(super) pads: Receiver<Message>,
    pub(super) rumbles: Option<RumbleTold>,
    pub(super) levels: Option<Setter>,
    pub(super) said: Receiver<Message>,
}

struct Listening {
    link: Link,
    way: Way,
    kept: Kept,
    speakers: Option<Speakers>,
    gathering: Gathering,
    control: Control,
    assembler: Assembler,
    whole: BTreeMap<u32, Arrived>,
    refers: HashMap<u32, Option<u32>>,
    expected: u32,
    good: BTreeSet<u32>,
    good_order: VecDeque<u32>,
    lost: Option<u32>,
    newest_seen: Option<(u32, Instant)>,
    last_sent_us: u64,
    last_came_us: u64,
    last_arrival: Option<Arrival>,
    repair_asked: Option<(u32, Instant)>,
    offset_us: i64,
    quickest_ping_us: u64,
    signal: Signal,
    pictures: SyncSender<FromNetwork>,
    wake: OwnedFd,
    need_keyframe: Arc<AtomicBool>,
    plain_scratch: Vec<u8>,
    sealed_scratch: Vec<u8>,
}

/// Messages for the PC, for the thread listening to it to send, which each
/// wakes.
#[derive(Clone)]
pub struct ToPc {
    pub(super) sender: Sender<Message>,
    pub(super) link: Link,
}

impl ToPc {
    #[cfg(test)]
    pub(crate) fn for_test(sender: Sender<Message>, link: Link) -> Self {
        Self { sender, link }
    }

    /// # Errors
    /// When the thread listening to the PC is gone.
    pub fn send(&self, message: Message) -> Result<(), mpsc::SendError<Message>> {
        self.sender.send(message)?;
        self.link.nudge();
        Ok(())
    }
}

enum SessionEnd {
    Left,
    Lost,
    Bye(String),
}

struct LoopTimers {
    last_ping: Option<Instant>,
    last_loss_said: Instant,
    last_input_said: Instant,
}

impl LoopTimers {
    fn new(now: Instant) -> Self {
        Self {
            last_ping: None,
            last_loss_said: now,
            last_input_said: now,
        }
    }
}

fn seal_and_send(
    way: &Way,
    link: &Link,
    plain: &[u8],
    out: &mut Vec<u8>,
) -> Result<(), ConnectError> {
    out.clear();
    out.push(wire::SEALED);
    way.channel.seal(plain, out)?;
    link.socket.send_to(out, way.pc)?;
    Ok(())
}

impl Listening {
    fn send(&mut self, plain: &[u8]) -> Result<(), ConnectError> {
        seal_and_send(&self.way, &self.link, plain, &mut self.sealed_scratch)
    }

    fn report(&mut self) -> Result<(), ConnectError> {
        self.plain_scratch.clear();
        Report {
            good: self.good_order.back().copied(),
            lost: self.lost,
            shards_got: self.assembler.got,
            shards_lost: self.assembler.lost,
            shards_repaired: self.assembler.repaired,
            shards_given_up: self.assembler.given_up,
            sent_us: self.last_sent_us,
            came_us: self.last_came_us,
            arrival: self.last_arrival,
        }
        .write(&mut self.plain_scratch);
        seal_and_send(
            &self.way,
            &self.link,
            &self.plain_scratch,
            &mut self.sealed_scratch,
        )
    }

    fn prune_stale_whole(&mut self) {
        self.whole
            .retain(|&number, _| !seq_before(number, self.expected));
        self.refers
            .retain(|&number, _| !seq_before(number, self.expected));
    }

    fn keep_whole(&mut self, arrived: Arrived, refers_to: Option<u32>) {
        self.prune_stale_whole();
        if seq_before(arrived.number, self.expected) {
            return;
        }
        let number = arrived.number;
        self.whole.insert(number, arrived);
        self.refers.insert(number, refers_to);
        while self.whole.len() > MAX_WHOLE {
            if let Some(oldest) = self.whole.keys().copied().min_by(|&a, &b| seq_cmp(a, b)) {
                self.whole.remove(&oldest);
                self.refers.remove(&oldest);
            }
        }
    }

    fn pass_on(&mut self, arrived: Arrived) -> bool {
        let sent = self
            .pictures
            .try_send(FromNetwork::Picture(arrived))
            .is_ok();
        if sent {
            let _ = rustix::io::write(&self.wake, &1_u64.to_ne_bytes());
        }
        sent
    }

    fn take_shard(&mut self, plain: &[u8], now: Instant) -> Result<(), ConnectError> {
        let Some((header, bytes)) = ShardHeader::read(plain) else {
            return Ok(());
        };
        let ahead = header.number.wrapping_sub(self.expected).cast_signed();
        if ahead < 0 {
            return Ok(());
        }
        if ahead.cast_unsigned() > MAX_AHEAD {
            tracing::warn!(
                expected = self.expected,
                arrived = header.number,
                "stream jumped far ahead, fast-forwarding"
            );
            self.whole.clear();
            self.refers.clear();
            self.repair_asked = None;
            self.assembler = Assembler::default();
            self.lost = Some(header.number.wrapping_sub(1));
            self.expected = header.number;
            self.newest_seen = None;
        }
        self.last_sent_us = header.sent_us;
        self.last_came_us = clock_us().saturating_sub(
            u64::try_from(Instant::now().duration_since(now).as_micros()).unwrap_or(u64::MAX),
        );
        if self
            .newest_seen
            .is_none_or(|(newest, _)| seq_after(header.number, newest))
        {
            self.newest_seen = Some((header.number, now));
        }
        if let Some(whole) = self.assembler.take(&header, bytes, now)? {
            let since =
                |at: Instant| u64::try_from(now.duration_since(at).as_micros()).unwrap_or(u64::MAX);
            let told_us = (i128::from(whole.told_us) - i128::from(self.offset_us))
                .clamp(0, i128::from(u64::MAX)) as u64;
            self.keep_whole(
                Arrived {
                    number: whole.number,
                    refines: whole.refines,
                    told_us,
                    after_input: whole.after_input,
                    first_sent_us: whole.first_sent_us,
                    first_us: self.last_came_us.saturating_sub(since(whole.first)),
                    last_us: self.last_came_us.saturating_sub(since(whole.last)),
                    shards: whole.shards,
                    bytes: whole.bytes,
                },
                whole.refers_to,
            );
        }
        Ok(())
    }

    fn record_good(&mut self, expected: u32) {
        if self.good.insert(expected) {
            self.good_order.push_back(expected);
        }
        while self.good_order.len() > GOOD_REMEMBERED {
            if let Some(oldest) = self.good_order.pop_front() {
                self.good.remove(&oldest);
            }
        }
    }

    fn advance(&mut self, now: Instant) -> Result<(), ConnectError> {
        loop {
            self.prune_stale_whole();
            let expected = self.expected;
            if let Some(arrived) = self.whole.remove(&expected) {
                let refers_to = self.refers.remove(&expected).flatten();
                if refers_to.is_none_or(|to| self.good.contains(&to)) {
                    let arrival = (!arrived.refines).then(|| Arrival {
                        number: arrived.number,
                        first_sent_us: arrived.first_sent_us,
                        first_came_us: arrived.first_us,
                        last_came_us: arrived.last_us,
                        bytes: u32::try_from(arrived.bytes.len()).unwrap_or(u32::MAX),
                        shards: arrived.shards,
                    });
                    if self.pass_on(arrived) {
                        self.record_good(expected);
                        self.lost = None;
                        if let Some(arrival) = arrival {
                            self.last_arrival = Some(arrival);
                        }
                    } else {
                        self.lost = Some(expected);
                    }
                } else {
                    self.lost = Some(expected);
                }
                self.expected = self.expected.wrapping_add(1);
                if self
                    .repair_asked
                    .is_some_and(|(asked, _)| seq_before(asked, self.expected))
                {
                    self.repair_asked = None;
                }
                self.assembler.done_with(expected);
                self.report()?;
                continue;
            }
            let passed = self.newest_seen.is_some_and(|(newest, seen)| {
                seq_after(newest, expected.wrapping_add(1))
                    || (seq_after(newest, expected)
                        && now.duration_since(seen) >= NEXT_PICTURE_STARTED_FOR)
            });
            let stopped = self.assembler.oldest().is_some_and(|(oldest, last)| {
                oldest == expected && now.duration_since(last) >= NOTHING_MORE_FOR
            });
            let train_ended = self
                .newest_seen
                .is_some_and(|(newest, _)| seq_after(newest, expected))
                || self.assembler.oldest().is_some_and(|(oldest, last)| {
                    oldest == expected && now.duration_since(last) >= TRAIN_ENDED_FOR
                });
            let superseded = self.whole.keys().any(|&n| {
                seq_after(n, expected)
                    && self
                        .refers
                        .get(&n)
                        .copied()
                        .flatten()
                        .is_none_or(|to| self.good.contains(&to))
            });
            if !superseded {
                if train_ended && self.ask_again(expected, now)? {
                    return Ok(());
                }
                if !passed && !stopped {
                    return Ok(());
                }
                let waits_for_repair = self.repair_asked.is_some_and(|(number, asked)| {
                    number == expected && now.duration_since(asked) < self.repair_wait()
                });
                if waits_for_repair {
                    return Ok(());
                }
            }
            tracing::debug!(picture = expected, "a picture was lost on the way");
            // What came of it still tells how full the link is, when on a
            // link far too thin for the rate nothing comes whole.
            if let Some(came) = self.assembler.came(expected) {
                let now_us = clock_us();
                let since = |at: Instant| {
                    u64::try_from(now.duration_since(at).as_micros()).unwrap_or(u64::MAX)
                };
                self.last_arrival = Some(Arrival {
                    number: expected,
                    first_sent_us: came.first_sent_us,
                    first_came_us: now_us.saturating_sub(since(came.first)),
                    last_came_us: now_us.saturating_sub(since(came.last)),
                    bytes: u32::try_from(came.bytes).unwrap_or(u32::MAX),
                    shards: came.shards,
                });
            }
            self.lost = Some(expected);
            self.expected = self.expected.wrapping_add(1);
            if self
                .repair_asked
                .is_some_and(|(asked, _)| seq_before(asked, self.expected))
            {
                self.repair_asked = None;
            }
            self.assembler.done_with(expected);
            self.report()?;
        }
    }

    fn ask_again(&mut self, number: u32, now: Instant) -> Result<bool, ConnectError> {
        if self.repair_asked.is_some_and(|(asked, _)| asked == number)
            || self.signal.round_trip_us.is_none()
        {
            return Ok(false);
        }
        let Some(indices) = self.assembler.missing(number) else {
            return Ok(false);
        };
        self.plain_scratch.clear();
        Repair { number, indices }.write(&mut self.plain_scratch);
        seal_and_send(
            &self.way,
            &self.link,
            &self.plain_scratch,
            &mut self.sealed_scratch,
        )?;
        self.repair_asked = Some((number, now));
        Ok(true)
    }

    fn repair_wait(&self) -> Duration {
        let trip = Duration::from_micros(self.signal.round_trip_us.unwrap_or(0));
        (trip * 3 / 2 + Duration::from_millis(2)).min(MAX_REPAIR_WAIT)
    }

    fn listen(&mut self) -> ConnectError {
        match self.run() {
            Ok(SessionEnd::Left) => ConnectError::Left,
            Ok(SessionEnd::Lost) => ConnectError::Lost,
            Ok(SessionEnd::Bye(why)) => ConnectError::Bye(why),
            Err(error) => error,
        }
    }

    fn run(&mut self) -> Result<SessionEnd, ConnectError> {
        let mut datagram = [0; 2048];
        let mut plain = [0; net::DATAGRAM];
        let mut heard = Instant::now();
        let mut timers = LoopTimers::new(heard);
        let mut leaving = false;
        self.send_ping(heard, &mut timers)?;
        loop {
            let now = Instant::now();
            let due = self.next_due(
                now,
                timers.last_ping,
                timers.last_loss_said,
                timers.last_input_said,
                leaving,
            );
            if let Some(ended) = self.receive_step(
                due.saturating_duration_since(now),
                &mut datagram,
                &mut plain,
                &mut heard,
            )? {
                return Ok(ended);
            }
            let now = Instant::now();
            if now.duration_since(heard) > SILENCE {
                return Ok(SessionEnd::Lost);
            }
            leaving |= self.tick(now, &mut timers)?;
            if leaving && self.control.is_settled() {
                return Ok(SessionEnd::Left);
            }
        }
    }

    fn receive_step(
        &mut self,
        wait: Duration,
        datagram: &mut [u8],
        plain: &mut [u8],
        heard: &mut Instant,
    ) -> Result<Option<SessionEnd>, ConnectError> {
        const MAX_RECV_BATCH: usize = 64;
        if let Some(ended) =
            self.handle_received(self.receive(wait, datagram), datagram, plain, heard)?
        {
            return Ok(Some(ended));
        }
        if !self.whole.is_empty() {
            return Ok(None);
        }
        for _ in 1..MAX_RECV_BATCH {
            match net::try_receive(&self.link.socket, datagram) {
                Ok(got) => {
                    if let Some(ended) = self.handle_received(Ok(got), datagram, plain, heard)? {
                        return Ok(Some(ended));
                    }
                    if !self.whole.is_empty() {
                        break;
                    }
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock
                            | io::ErrorKind::TimedOut
                            | io::ErrorKind::ConnectionRefused
                    ) =>
                {
                    break;
                }
                Err(error) => return Err(error.into()),
            }
        }
        Ok(None)
    }

    fn handle_received(
        &mut self,
        received: io::Result<(usize, SocketAddr, Instant)>,
        datagram: &[u8],
        plain: &mut [u8],
        heard: &mut Instant,
    ) -> Result<Option<SessionEnd>, ConnectError> {
        match received {
            Ok((length, from, came)) if from == self.way.pc => {
                let [wire::SEALED, sealed @ ..] = &datagram[..length] else {
                    return Ok(None);
                };
                let Some(read) = self.way.channel.open(sealed, plain) else {
                    return Ok(None);
                };
                *heard = Instant::now();
                self.dispatch_plain(&plain[..read], came)
            }
            Ok(_) => Ok(None),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::ConnectionRefused
                ) =>
            {
                Ok(None)
            }
            Err(error) => Err(error.into()),
        }
    }

    fn dispatch_plain(
        &mut self,
        plain: &[u8],
        came: Instant,
    ) -> Result<Option<SessionEnd>, ConnectError> {
        match plain.first() {
            Some(&wire::SHARD) => self.take_shard(plain, came)?,
            Some(&wire::PONG) => self.heard_pong(plain),
            Some(&wire::AUDIO) => {
                if let Some(speakers) = &mut self.speakers {
                    speakers.heard(plain);
                }
            }
            Some(&wire::RUMBLE) => {
                if let (Some(rumbles), Some(rumble)) = (&self.kept.rumbles, Rumble::read(plain)) {
                    rumbles.tell(rumble);
                }
            }
            Some(&wire::INPUT_HEARD) => {
                if let Some((through, applied)) = input::read_heard(plain) {
                    self.input_heard(through, applied);
                }
            }
            Some(&wire::CONTROL) => return Ok(self.dispatch_control(plain)),
            _ => {}
        }
        Ok(None)
    }

    fn dispatch_control(&mut self, plain: &[u8]) -> Option<SessionEnd> {
        match self.control.heard(plain)? {
            Message::Bye(why) => Some(SessionEnd::Bye(why)),
            Message::Accepted(accepted) => {
                let turn = turn_from_degrees(accepted.turn).unwrap_or(Transform::Normal);
                let display = match turn {
                    Transform::_90 | Transform::_270 => (accepted.height, accepted.width),
                    _ => (accepted.width, accepted.height),
                };
                self.kept.told.tell(FromPc::Display(display.0, display.1));
                self.tell_player(FromNetwork::Accepted(
                    accepted.width,
                    accepted.height,
                    codec_from_wire(accepted.codec),
                    turn,
                ));
                None
            }
            Message::EncodeTook(took) => {
                self.tell_player(FromNetwork::EncodeTook(took));
                None
            }
            message => {
                self.follow_pointer(message);
                None
            }
        }
    }

    fn send_ping(&mut self, now: Instant, timers: &mut LoopTimers) -> Result<(), ConnectError> {
        timers.last_ping = Some(now);
        let mut ping = [0_u8; 9];
        ping[0] = wire::PING;
        ping[1..].copy_from_slice(&clock_us().to_le_bytes());
        self.send(&ping)
    }

    fn tick(&mut self, now: Instant, timers: &mut LoopTimers) -> Result<bool, ConnectError> {
        if self.need_keyframe.swap(false, Ordering::AcqRel) {
            self.good.clear();
            self.lost = Some(self.expected.saturating_sub(1));
            self.report()?;
        }
        self.advance(now)?;
        if self.lost.is_some() && now.duration_since(timers.last_loss_said) >= LOSS_AGAIN_EVERY {
            timers.last_loss_said = now;
            self.report()?;
        }
        if now.duration_since(timers.last_input_said) >= INPUT_AGAIN_EVERY {
            timers.last_input_said = now;
            self.link.say_unheard();
        }
        if timers
            .last_ping
            .is_none_or(|last| now.duration_since(last) >= PING_EVERY)
        {
            self.send_ping(now, timers)?;
        }
        let leaving = self.pass_on_said();
        if let Some(word) = self.control.due(now) {
            self.send(&word)?;
        }
        let (got, lost) = (self.assembler.got, self.assembler.lost);
        if let Some(bars) = self.signal.changed(now, got, lost) {
            self.tell_player(FromNetwork::Signal(bars));
        }
        Ok(leaving)
    }

    fn next_due(
        &self,
        now: Instant,
        last_ping: Option<Instant>,
        last_loss_said: Instant,
        last_input_said: Instant,
        leaving: bool,
    ) -> Instant {
        let mut due = last_ping.map_or(now, |last| last + PING_EVERY);
        if self.picture_on_its_way() || leaving {
            due = due.min(now + LOOK_EVERY);
        }
        if self.lost.is_some() {
            due = due.min(last_loss_said + LOSS_AGAIN_EVERY);
        }
        if self.link.has_unheard() {
            due = due.min(last_input_said + INPUT_AGAIN_EVERY);
        }
        self.control.due_at(now).map_or(due, |at| due.min(at))
    }

    fn picture_on_its_way(&self) -> bool {
        self.assembler.oldest().is_some()
            || !self.whole.is_empty()
            || self.repair_asked.is_some()
            || self
                .newest_seen
                .is_some_and(|(newest, _)| newest >= self.expected)
    }

    fn receive(
        &self,
        longest: Duration,
        datagram: &mut [u8],
    ) -> io::Result<(usize, SocketAddr, Instant)> {
        let nudged = self.link.nudged();
        let mut fds = [
            PollFd::new(&*self.link.socket, PollFlags::IN),
            PollFd::new(nudged, PollFlags::IN),
        ];
        let timeout = rustix::event::Timespec::try_from(longest).ok();
        match poll(&mut fds, timeout.as_ref()) {
            Ok(_) | Err(Errno::INTR) => {}
            Err(error) => return Err(error.into()),
        }
        if fds[1].revents().contains(PollFlags::IN) {
            let _ = rustix::io::read(nudged, &mut [0; 8]);
        }
        if fds[0].revents().contains(PollFlags::IN) {
            net::receive(&self.link.socket, datagram)
        } else {
            Err(io::ErrorKind::WouldBlock.into())
        }
    }

    fn pass_on_said(&mut self) -> bool {
        for said in self.kept.pads.try_iter() {
            self.control.send(&said);
        }
        let mut leaving = false;
        for said in self.kept.said.try_iter() {
            leaving |= matches!(said, Message::Bye(_));
            self.control.send(&said);
        }
        leaving
    }

    fn tell_player(&self, what: FromNetwork) {
        let sent = if matches!(what, FromNetwork::Accepted(..)) {
            self.pictures.send(what).is_ok()
        } else {
            self.pictures.try_send(what).is_ok()
        };
        if sent {
            let _ = rustix::io::write(&self.wake, &1_u64.to_ne_bytes());
        }
    }

    fn input_heard(&self, through: u32, applied: u64) {
        let pushed = self
            .link
            .sending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .heard(through);
        if let Some(pushed_us) = pushed {
            let applied_us = (applied.cast_signed() - self.offset_us).cast_unsigned();
            if self
                .pictures
                .try_send(FromNetwork::InputHeard {
                    through,
                    pushed_us,
                    applied_us,
                })
                .is_ok()
            {
                let _ = rustix::io::write(&self.wake, &1_u64.to_ne_bytes());
            }
        }
    }

    fn follow_pointer(&mut self, message: Message) {
        match message {
            Message::Shape {
                look,
                width,
                height,
                hotspot,
                last,
                bytes,
            } => {
                let whole = self
                    .gathering
                    .take(look, (width, height), hotspot, last, &bytes);
                if let Some((id, look)) = whole {
                    self.kept.told.tell(FromPc::Look(id, look));
                }
            }
            Message::ShowShape(look) => self.kept.told.tell(FromPc::Show(look)),
            Message::HideShape => self.kept.told.tell(FromPc::Hide),
            Message::PointerHeld(held) => self.kept.told.tell(FromPc::Held(held)),
            Message::Volume(level) => {
                if let Some(levels) = &self.kept.levels {
                    levels.set_volume(level);
                }
            }
            Message::Brightness(level) => {
                if let Some(levels) = &self.kept.levels {
                    levels.set_brightness(level);
                }
            }
            _ => {}
        }
    }

    fn heard_pong(&mut self, plain: &[u8]) {
        let mut reader = Reader(&plain[1..]);
        let (Some(sent), Some(theirs)) = (reader.u64(), reader.u64()) else {
            return;
        };
        let now = clock_us();
        let took = now.saturating_sub(sent);
        self.signal.round_trip_us = Some(took);
        if took <= self.quickest_ping_us {
            self.quickest_ping_us = took;
            let middle = sent.saturating_add(took / 2);
            let diff = i128::from(theirs) - i128::from(middle);
            self.offset_us = diff.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64;
        }
    }
}

pub(super) fn start_listening(
    link: Link,
    way: Way,
    control: Control,
    kept: Kept,
    wake: OwnedFd,
    need_keyframe: Arc<AtomicBool>,
) -> Receiver<FromNetwork> {
    let (pictures, from_network) = mpsc::sync_channel(MAX_FROM_NETWORK);
    let speakers = Speakers::start()
        .inspect_err(|error| tracing::warn!("the PC's sound does not play here: {error}"))
        .ok();
    let mut listening = Listening {
        link,
        way,
        kept,
        speakers,
        gathering: Gathering::default(),
        control,
        assembler: Assembler::default(),
        whole: BTreeMap::new(),
        refers: HashMap::new(),
        expected: 0,
        good: BTreeSet::new(),
        good_order: VecDeque::new(),
        lost: None,
        newest_seen: None,
        last_sent_us: 0,
        last_came_us: 0,
        last_arrival: None,
        repair_asked: None,
        offset_us: 0,
        quickest_ping_us: u64::MAX,
        signal: Signal::new(Instant::now()),
        pictures,
        wake,
        need_keyframe,
        plain_scratch: Vec::with_capacity(64),
        sealed_scratch: Vec::with_capacity(net::DATAGRAM + 64),
    };
    thread::spawn(move || {
        let tid = rustix::thread::gettid().as_raw_nonzero().get();
        meridian_realtime::join(tid);
        let ended = listening.listen();
        meridian_realtime::leave(tid);
        let Listening {
            pictures,
            wake,
            kept,
            ..
        } = listening;
        let _ = pictures.send(FromNetwork::Ended(ended, kept));
        let _ = rustix::io::write(&wake, &1_u64.to_ne_bytes());
    });
    from_network
}

#[cfg(test)]
mod tests;
