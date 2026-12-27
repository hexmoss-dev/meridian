//! The PC's end: waits for a paired device with the right password, then sends
//! it a display as it is drawn.

mod active;
mod handshake;

use std::{
    collections::HashMap,
    io,
    net::{SocketAddr, UdpSocket},
    os::fd::AsFd,
    path::PathBuf,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use meridian_watchdog::Heart;

#[cfg(test)]
use active::PendingEncode;
use active::{
    Active, Encoded, FrameDisposition, WaitAction, decide_active_wait, encodable,
    frame_disposition, pictures_of,
};
use handshake::{GreetingsLately, Pending, prune_and_send_pending};
#[cfg(test)]
use handshake::{
    PASSWORD_TRIES, Refusing, Talking, admit_talking, evictable_pending, poll_auth_channel,
};

#[cfg(test)]
use crate::net::{
    control::Control,
    secure::{self, SESSION},
    wire::WantedDisplay,
};
use crate::{
    ServeArgs,
    arrivals::{Arrival, Arrivals},
    display_brightness::DisplayBrightness,
    encode::{EncodeError, Encoder, RunError},
    frames::FramesError,
    net::{
        self, Carries,
        identity::{Identity, IdentityError},
        secure::Channel,
        shards::ShardError,
        steer::Steer,
        wire::{self, Message, Quality, Repair, Report},
    },
    password,
    picture_sending::{Picture, PictureSending},
};

/// How fast a picture goes out. Fast enough to hardly add to the wait, and
/// well below what bursts on Wi-Fi lose.
const MIN_PACE: u64 = 200_000_000;
const MAX_PACE: u64 = 800_000_000;
const PACE_OVER_RATE: u64 = 4;

/// Silence after which the other end is taken to be gone.
const SILENCE: Duration = Duration::from_secs(5);
const LOOK_EVERY: Duration = Duration::from_millis(25);
const KNOCK_EVERY: Duration = Duration::from_millis(250);
const PICTURES_TRIED: u8 = 5;
/// How long an ending stream waits for its last control message (`Bye`) to be
/// heard before dropping.
const GOODBYE_PATIENCE: Duration = Duration::from_millis(250);
// Pacing interval between retries while a non-blocking UDP send buffer drains.
const SEND_RETRY_WAIT: Duration = Duration::from_micros(100);
// Caps video shard retries (0.5 ms total) before dropping under congestion.
const PICTURE_SEND_RETRIES: usize = 5;
// Caps urgent control and handshake retries (10 ms total) before dropping.
const URGENT_SEND_RETRIES: usize = 100;

#[derive(Debug, thiserror::Error)]
pub enum ServeError {
    #[error("cannot talk on the network: {0}")]
    Socket(#[from] io::Error),
    #[error(transparent)]
    Identity(#[from] IdentityError),
    #[error(transparent)]
    Secure(#[from] snow::Error),
    #[error(transparent)]
    Frames(#[from] FramesError),
    #[error(transparent)]
    Encode(#[from] EncodeError),
    #[error(transparent)]
    Shards(#[from] ShardError),
    #[error(transparent)]
    Run(#[from] RunError),
}

/// This machine's clock, as a stream's pictures say when they were told and
/// sent.
pub fn clock_us() -> u64 {
    let now = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    now.tv_sec.cast_unsigned() * 1_000_000 + now.tv_nsec.cast_unsigned() / 1000
}

struct Server<'a> {
    cli: &'a ServeArgs,
    socket: Arc<UdpSocket>,
    identity: Identity,
    pending: HashMap<SocketAddr, Pending>,
    guesses: password::Guesses,
    greetings: GreetingsLately,
    active: Option<Active>,
    pictures: PictureSending,
    arrivals: Arrivals,
    last_knock: Option<Instant>,
    reports: Option<io::BufWriter<std::fs::File>>,
    out_buf: Vec<u8>,
}

pub(crate) fn send_sealed(
    socket: &UdpSocket,
    to: SocketAddr,
    channel: &Channel,
    plain: &[u8],
    out: &mut Vec<u8>,
    carries: Carries,
) -> Result<(), ServeError> {
    out.clear();
    out.push(wire::SEALED);
    channel.seal(plain, out)?;
    send_datagram(socket, to, out, carries)
}

fn send_datagram(
    socket: &UdpSocket,
    to: SocketAddr,
    datagram: &[u8],
    carries: Carries,
) -> Result<(), ServeError> {
    send_with_retries(to, carries, SEND_RETRY_WAIT, || {
        net::send_to(socket, to, datagram, carries)
    })
}

fn send_with_retries(
    to: SocketAddr,
    carries: Carries,
    retry_wait: Duration,
    mut try_send: impl FnMut() -> io::Result<usize>,
) -> Result<(), ServeError> {
    let max_retries = match carries {
        Carries::Pictures => PICTURE_SEND_RETRIES,
        Carries::Urgent => URGENT_SEND_RETRIES,
    };
    let mut retries = 0usize;
    loop {
        match try_send() {
            Ok(_) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                if retries >= max_retries {
                    tracing::debug!("dropping saturated {carries:?} datagram to {to}: {error}");
                    return Ok(());
                }
                retries += 1;
                if !retry_wait.is_zero() {
                    thread::sleep(retry_wait);
                }
            }
            // A port nobody is on just then, or a network going away: the
            // silence is what ends a session.
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::ConnectionRefused
                        | io::ErrorKind::HostUnreachable
                        | io::ErrorKind::NetworkUnreachable
                        | io::ErrorKind::NetworkDown
                ) || error.raw_os_error() == Some(libc::ENOBUFS) =>
            {
                tracing::debug!("cannot send to {to}: {error}");
                return Ok(());
            }
            Err(error) => return Err(error.into()),
        }
    }
}

impl Server<'_> {
    fn plain(&mut self, plain: &[u8]) {
        let Some(active) = &mut self.active else {
            return;
        };
        match plain.first() {
            Some(&wire::REPORT) => {
                if let Some(report) = Report::read(plain) {
                    if let Some(log) = &mut self.reports
                        && let Err(error) = write_report(log, &report)
                    {
                        tracing::warn!("the log of reports stops: {error}");
                        self.reports = None;
                    }
                    active.report(&report);
                }
            }
            Some(&wire::REPAIR) => {
                if let Some(repair) = Repair::read(plain) {
                    self.pictures.repair(repair);
                }
            }
            Some(&wire::CONTROL) => match active.control.heard(plain) {
                Some(Message::Bye(why)) => active.ended = Some((why, Instant::now())),
                Some(Message::Fit(wanted)) => {
                    active.pictures_a_second =
                        self.cli.rate.unwrap_or_else(|| pictures_of(&wanted));
                    active.millihertz = wanted.millihertz;
                    let device = active.source.device().ok();
                    let wanted = encodable(
                        wanted,
                        device.and_then(|dev| Encoder::largest(dev, active.codecs)),
                    );
                    active.to_try = 0;
                    let current_size = active
                        .source
                        .images()
                        .first()
                        .map(|image| (image.width, image.height));
                    active.source.fit(&wanted);
                    if fit_keeps_size(self.cli.output.is_some(), current_size, &wanted)
                        && let Some(accepted) = active.accepted_message()
                    {
                        active.control.send(&accepted);
                    }
                }
                Some(Message::TryPictures) => {
                    active.to_try = PICTURES_TRIED;
                    active.last_trial = None;
                    active.trial_key_sent = false;
                }
                Some(Message::Quality(quality)) => {
                    let sharper = quality != Quality::Faster;
                    if active.sharper != sharper {
                        active.sharper = sharper;
                        active.encode_again(self.cli.bits);
                    }
                }
                Some(Message::Hidden(millihertz)) => active.hide(millihertz),
                Some(Message::Shown) => active.show(),
                Some(Message::PadAdded(pad)) => self.arrivals.add_pad(&pad),
                Some(Message::PadGone(pad)) => self.arrivals.remove_pad(pad),
                Some(Message::Volume(level)) => {
                    if let Some(sink) = &active.sink {
                        sink.set_level(level);
                    }
                }
                Some(Message::Brightness(level)) => match &active.brightness {
                    Some(brightness) => brightness.tell(level),
                    None => {
                        active.brightness = self
                            .arrivals
                            .wake()
                            .try_clone()
                            .and_then(|wake| {
                                DisplayBrightness::start(
                                    active.source.display().to_owned(),
                                    level,
                                    active.brightness_set.clone(),
                                    wake,
                                )
                            })
                            .inspect_err(|error| {
                                tracing::warn!(
                                    "the PC cannot set the client's brightness: {error}"
                                );
                            })
                            .ok();
                    }
                },
                _ => {}
            },
            Some(&wire::STEER) if active.hidden.is_none() => {
                if let Some(steer) = Steer::read(plain) {
                    let (period_ns, shift_ns) =
                        active::clamp_steer(active.millihertz, steer.period_ns, steer.shift_ns);
                    active.source.steer(period_ns, shift_ns);
                }
            }
            _ => {}
        }
    }

    fn say_what_is_due(&mut self) -> Result<(), ServeError> {
        let now = Instant::now();
        prune_and_send_pending(&mut self.pending, &self.socket, now, &mut self.out_buf)?;
        if let Some(active) = &mut self.active
            && let Some(word) = active.control.due(now)
        {
            send_sealed(
                &self.socket,
                active.address,
                &active.channel,
                &word,
                &mut self.out_buf,
                Carries::Urgent,
            )?;
        }
        Ok(())
    }

    /// Knocks on the client's address, for a PC it could not otherwise reach.
    fn knock(&mut self) -> Result<(), ServeError> {
        let Some(to) = self.cli.knock.map(|to| net::peer_addr(&self.socket, to)) else {
            return Ok(());
        };
        let due = self
            .last_knock
            .is_none_or(|last| last.elapsed() >= KNOCK_EVERY);
        if due && self.active.is_none() && !self.pending.contains_key(&to) {
            send_datagram(&self.socket, to, &[wire::KNOCK], Carries::Urgent)?;
            self.last_knock = Some(Instant::now());
        }
        Ok(())
    }

    fn stream_step(&mut self) {
        let bits = self.cli.bits;
        let Some(active) = &mut self.active else {
            return;
        };
        if active.ended.is_some() {
            return;
        }
        let after_input = self.arrivals.inputs();
        // A GPU that cannot do this ends this stream, and the next may be fine.
        if let Err(error) = active.take_events(bits) {
            tracing::warn!("cannot encode for {}: {error}", active.address);
            active
                .control
                .send(&Message::Bye(format!("the PC cannot encode this: {error}")));
            active.ended = Some((error.to_string(), Instant::now()));
            return;
        }
        if active.ended.is_some() {
            return;
        }
        active.tell_pointer();
        active.tell_levels();
        let mut frames = active.source.take_frames();
        let newest = frames.pop();
        for older in frames {
            active.source.release(older.serial);
        }
        match frame_disposition(
            active.encoder.is_some(),
            active.hidden == Some(0),
            self.pictures.has_room(),
        ) {
            FrameDisposition::Release => {
                if let Some(frame) = newest {
                    active.source.release(frame.serial);
                }
                return;
            }
            FrameDisposition::Stash => {
                active.stash_hidden(newest);
                return;
            }
            FrameDisposition::Encode => {}
        }
        let Some(Encoded {
            took,
            plan,
            told_us,
            encode_us,
            refines,
        }) = active.encode_due(newest)
        else {
            return;
        };
        if active.to_try > 0 {
            active.to_try -= 1;
            active.last_trial = Some(Instant::now());
            active.control.send(&Message::EncodeTook(encode_us));
        }
        let (number, refers_to) = active.recovery.encoded(&plan, took.order);
        active.last_sent = Some((number, Instant::now()));
        let bits = active.rate.bits();
        let picture = Picture {
            address: active.address,
            channel: Arc::clone(&active.channel),
            number,
            refers_to,
            refines,
            quantizer: took.quantizer,
            key: took.key,
            stream: took.stream,
            told_us,
            after_input,
            overhead: active.rate.overhead(),
            shard_bytes: active.shard_bytes,
            pace: self
                .cli
                .pace
                .unwrap_or_else(|| (bits * PACE_OVER_RATE).clamp(MIN_PACE, MAX_PACE)),
            bits,
            told: active.told_bits,
        };
        self.pictures.send(picture);
    }

    fn end_if_over(&mut self) {
        let now = Instant::now();
        let over = self.active.as_ref().and_then(|active| {
            if let Some((why, since)) = &active.ended {
                let done =
                    active.control.is_settled() || now.duration_since(*since) >= GOODBYE_PATIENCE;
                return done.then(|| why.clone());
            }
            let quiet_us = clock_us().saturating_sub(self.arrivals.heard_us());
            (quiet_us > SILENCE.as_micros() as u64).then(|| "nothing heard".to_owned())
        });
        if let Some(why) = over {
            tracing::info!("the stream is over: {why}");
            self.active = None;
            self.arrivals.stream_to(None);
            self.pictures.clear_kept();
        }
    }

    fn wait(&mut self, watchdog: Option<Duration>) -> Result<(), ServeError> {
        if let Some(active) = &mut self.active {
            let now = Instant::now();
            let pending = active.pending_encode(now);
            let mut within = active
                .refinement
                .next()
                .filter(|next| *next > now && active.to_try == 0 && active.hidden.is_none())
                .map_or(LOOK_EVERY, |next| {
                    next.saturating_duration_since(now).min(LOOK_EVERY)
                });
            if active.to_try > 0 {
                let period = Duration::from_secs(1) / active.pictures_a_second.max(1);
                within = within.min(period);
            }
            if let Some(due) = active.control.due_at(now) {
                within = within.min(due.saturating_duration_since(now));
            }
            self.pictures.drain_room_wake();
            let room_wake = match decide_active_wait(pending, || self.pictures.has_room()) {
                WaitAction::Immediate => return Ok(()),
                WaitAction::Poll { watch_room } => watch_room.then(|| self.pictures.room_wake()),
            };
            active
                .source
                .wait(self.arrivals.wake().as_fd(), room_wake, Some(within))?;
            return Ok(());
        }
        let knock_in = self.cli.knock.map(|_| {
            self.last_knock.map_or(Duration::ZERO, |last| {
                KNOCK_EVERY.saturating_sub(last.elapsed())
            })
        });
        let timeout = idle_wait_timeout(!self.pending.is_empty(), knock_in, watchdog).map(|wait| {
            rustix::time::Timespec {
                tv_sec: i64::try_from(wait.as_secs()).unwrap_or(i64::MAX),
                tv_nsec: i64::from(wait.subsec_nanos()),
            }
        });
        let mut fds = [rustix::event::PollFd::new(
            self.arrivals.wake(),
            rustix::event::PollFlags::IN,
        )];
        match rustix::event::poll(&mut fds, timeout.as_ref()) {
            Ok(_) | Err(rustix::io::Errno::INTR) => Ok(()),
            Err(error) => Err(io::Error::from(error).into()),
        }
    }

    fn take_arrivals(&mut self) -> Result<(), ServeError> {
        for arrival in self.arrivals.take() {
            match arrival {
                Arrival::Raw(datagram, from) => self.heard(&datagram, from)?,
                Arrival::Plain(plain) => self.plain(&plain),
                Arrival::Failed(error) => return Err(error.into()),
            }
        }
        Ok(())
    }
}

fn write_report(log: &mut impl io::Write, report: &Report) -> io::Result<()> {
    let arrival = report.arrival.unwrap_or_default();
    writeln!(
        log,
        "report at={} good={} got={} lost={} repaired={} given_up={} sent={} came={} n={} first_sent={} first_came={} last_came={} bytes={}",
        clock_us(),
        report
            .good
            .map_or_else(|| "-".to_owned(), |good| good.to_string()),
        report.shards_got,
        report.shards_lost,
        report.shards_repaired,
        report.shards_given_up,
        report.sent_us,
        report.came_us,
        arrival.number,
        arrival.first_sent_us,
        arrival.first_came_us,
        arrival.last_came_us,
        arrival.bytes,
    )
}

fn opened_log(path: Option<&PathBuf>) -> Result<Option<io::BufWriter<std::fs::File>>, ServeError> {
    use std::os::unix::fs::OpenOptionsExt;
    path.map(|path| {
        std::fs::File::options()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)
            .map(io::BufWriter::new)
            .map_err(ServeError::Socket)
    })
    .transpose()
}

/// Serves until killed.
///
/// # Errors
/// When the port cannot be had, or the GPU fails.
pub fn run(cli: &ServeArgs) -> Result<(), ServeError> {
    let socket = net::bind_udp(cli.port, cli.knock)?;
    socket.set_nonblocking(true)?;
    net::tune(&socket, net::Carries::Pictures);
    tracing::info!("waiting on port {}", cli.port);
    let arrivals = Arrivals::start(&socket)?;
    let socket = Arc::new(socket);
    let pictures = PictureSending::start(
        Arc::clone(&socket),
        cli.lose_hundredths,
        opened_log(cli.log.as_ref())?,
    )?;
    let mut heart = Heart::start();
    let mut realtime = false;
    let mut server = Server {
        cli,
        socket,
        arrivals,
        identity: Identity::load()?,
        pending: HashMap::new(),
        guesses: password::Guesses::default(),
        active: None,
        pictures,
        last_knock: None,
        reports: opened_log(
            cli.log
                .as_ref()
                .map(|log| log.with_added_extension("reports"))
                .as_ref(),
        )?,
        greetings: GreetingsLately::new(Instant::now()),
        out_buf: Vec::with_capacity(net::DATAGRAM + 64),
    };
    loop {
        heart.beat();
        server.wait(heart.until_beat())?;
        server.take_arrivals()?;
        server.check_passwords()?;
        server.say_what_is_due()?;
        server.stream_step();
        server.end_if_over();
        server.knock()?;
        if server.active.is_some() {
            if !realtime {
                // Priority 1 stays below the compositor (2) and audio (20).
                meridian_realtime::start(None, 1);
                realtime = true;
            }
            meridian_realtime::keep();
        } else if realtime {
            meridian_realtime::stop();
            realtime = false;
        }
    }
}

fn idle_wait_timeout(
    has_pending: bool,
    knock_in: Option<Duration>,
    watchdog: Option<Duration>,
) -> Option<Duration> {
    let mut timeout = match (knock_in, watchdog) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    };
    if has_pending {
        timeout = Some(timeout.map_or(LOOK_EVERY, |current| current.min(LOOK_EVERY)));
    }
    timeout
}

fn fit_keeps_size(
    named_output: bool,
    current_image_size: Option<(u32, u32)>,
    wanted: &wire::WantedDisplay,
) -> bool {
    named_output || current_image_size == Some((wanted.width, wanted.height))
}

#[cfg(test)]
mod tests;
