use std::{
    collections::VecDeque,
    io::{self, Write},
    os::fd::{AsFd, OwnedFd},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    time::{Duration, Instant},
};

use meridian_locale::tr;
use meridian_media::{
    decode::{DecodeError, Decoder, Fed},
    nal,
};
use rustix::event::PollFlags;
use wayland_client::protocol::wl_output::Transform;

use super::{
    ConnectError, codec_from_wire,
    handshake::{Reached, Reaching},
    metrics::{Counts, Line, Trial, Verdict, open_log, write_line},
    say,
    session::{Arrived, FromNetwork, Kept, ToPc},
};
use crate::{
    ConnectArgs,
    hands::{self, Link},
    levels,
    lines::Command,
    net::{
        steer::Steering,
        wire::{self, Message, Quality},
    },
    pads,
    panel::Panel,
    play,
    serve::clock_us,
    turn_from_degrees,
    window::{Asked, Window},
};

const LIVE_PREVIEW_MILLIHERTZ: u32 = 4000;
/// Maximum assembled pictures buffered ahead of the decoder.
const MAX_PLAYER_QUEUE: usize = 8;

fn frame_buffer_bytes(size: (u32, u32)) -> Option<usize> {
    let (width, height) = size;
    if !(1..=wire::MAX_DIMENSION).contains(&width) || !(1..=wire::MAX_DIMENSION).contains(&height) {
        return None;
    }
    usize::try_from(width)
        .ok()?
        .checked_mul(usize::try_from(height).ok()?)?
        .checked_mul(3)?
        .checked_div(2)
}

fn enqueue_picture(queue: &mut VecDeque<Arrived>, codec: nal::Codec, arrived: Arrived) -> u64 {
    let mut dropped = 0;
    if queue.len() >= MAX_PLAYER_QUEUE {
        let mut sets = nal::ParameterSets::default();
        sets.hear_ahead(codec, &arrived.bytes);
        if sets.sps.is_some() {
            dropped += queue.len() as u64;
            queue.clear();
        } else {
            while queue.len() >= MAX_PLAYER_QUEUE {
                queue.pop_front();
                dropped += 1;
            }
        }
    }
    queue.push_back(arrived);
    dropped
}

fn live_previews() -> bool {
    meridian_config::Store::desktop()
        .get::<meridian_config::groups::Stream>()
        .live_previews
}

fn hidden() -> Message {
    Message::Hidden(if live_previews() {
        LIVE_PREVIEW_MILLIHERTZ
    } else {
        0
    })
}

pub(super) struct Player {
    window: Window,
    pub(super) link: Link,
    _levels: Option<levels::Following>,
    steering: Steering,
    trying: Option<Trial>,
    pub(super) asks: ToPc,
    status: bool,
    rgb: bool,
    codec: nal::Codec,
    size: (u32, u32),
    log: Option<io::BufWriter<std::fs::File>>,
    counts: Counts,
    decoder: Option<Box<dyn Decoder>>,
    /// When the first picture was fed to a decoder whose capture buffers are
    /// not exported yet, so later pictures do not pile up behind initial setup.
    warming_since: Option<Instant>,
    queue: VecDeque<Arrived>,
    name: String,
    shown: bool,
    pub(super) playing: bool,
    pub(super) need_keyframe: Arc<AtomicBool>,
}

impl Player {
    pub(super) fn open(
        cli: &ConnectArgs,
        reached: &Reached,
        link: Link,
    ) -> Result<(Self, Kept), ConnectError> {
        let wire::Accepted {
            width,
            height,
            turn,
            ..
        } = reached.accepted;
        let turn = turn_from_degrees(turn).unwrap_or(Transform::Normal);
        let window = Window::open(turn, false, cli.on.as_deref(), Some(&reached.machine.name))?;
        window.set_end_question(
            tr!("disconnect-from-pc", pc = reached.machine.name.as_str()),
            tr!("cancel"),
            tr!("disconnect"),
        );
        // Pictures come in the panel's rows; the PC's pointer is in the display's.
        let display = match turn {
            Transform::_90 | Transform::_270 => (height, width),
            _ => (width, height),
        };
        let taken = Arc::new(AtomicBool::new(false));
        let told = hands::start(
            window.connection(),
            window.surface().clone(),
            window.extent(),
            display,
            link.clone(),
            Arc::clone(&taken),
        )?;
        let (asks, said) = mpsc::channel();
        let asks = ToPc {
            sender: asks,
            link: link.clone(),
        };
        let levels = levels::Following::start(asks.clone())
            .inspect_err(|error| tracing::warn!("the levels here do not follow the PC's: {error}"))
            .ok();
        let (pads_said, pads) = mpsc::channel();
        let pads_said = ToPc {
            sender: pads_said,
            link: link.clone(),
        };
        let rumbles = pads::follow(link.clone(), taken, pads_said)
            .inspect_err(|error| tracing::warn!("gamepads here stay here: {error}"))
            .ok();
        let kept = Kept {
            told,
            pads,
            rumbles,
            levels: levels.as_ref().map(levels::Following::setter),
            said,
        };
        let player = Self {
            window,
            link,
            _levels: levels,
            steering: Steering::new(Instant::now(), None),
            trying: None,
            asks,
            status: cli.status,
            rgb: cli.rgb,
            codec: codec_from_wire(reached.accepted.codec),
            size: (width, height),
            log: open_log(cli.log.as_deref())?,
            counts: Counts::default(),
            decoder: None,
            warming_since: None,
            queue: VecDeque::new(),
            name: reached.machine.name.clone(),
            shown: true,
            playing: false,
            need_keyframe: Arc::new(AtomicBool::new(false)),
        };
        Ok((player, kept))
    }

    pub(super) fn begin(&mut self, cli: &ConnectArgs, reached: &Reached, panel: &Panel) {
        self.need_keyframe.store(false, Ordering::Release);
        let turn = turn_from_degrees(reached.accepted.turn).unwrap_or(Transform::Normal);
        self.window.set_turn(turn);
        self.codec = codec_from_wire(reached.accepted.codec);
        self.size = (reached.accepted.width, reached.accepted.height);
        if self.decoder.is_some() || self.warming_since.is_some() {
            self.reset_decoder();
        }
        self.steering = Steering::new(Instant::now(), Some(reached.millihertz));
        self.queue.clear();
        self.counts.lines.clear();
        let choosing_quality = cli.quality == Quality::Automatic && reached.accepted.qualities;
        self.trying = (reached.parts.len() > 1 || choosing_quality).then(|| Trial {
            panel: panel.clone(),
            parts: reached.parts,
            at: 0,
            millihertz: reached.millihertz,
            choosing_quality,
            awaiting_accept: false,
            encode_us: Vec::new(),
            decode_us: Vec::new(),
            since: None,
        });
        if self.trying.is_some() {
            let _ = self.asks.send(Message::TryPictures);
        }
        if !self.shown {
            let _ = self.asks.send(hidden());
        }
        self.playing = true;
    }

    pub(super) fn tell_counts(&self) {
        let counts = &self.counts;
        tracing::info!(
            "{} pictures arrived, {} shown, {} from their own buffers, {} replaced by newer ones",
            counts.arrived,
            counts.presented,
            counts.zero_copy,
            counts.replaced,
        );
    }

    pub(super) fn play_until_over(
        &mut self,
        from_network: &Receiver<FromNetwork>,
        wake: &OwnedFd,
        lines: Option<&Receiver<Command>>,
    ) -> Result<(ConnectError, Kept), ConnectError> {
        loop {
            let mut drained = [0; 8];
            let _ = rustix::io::read(wake, &mut drained);
            self.follow_lines(lines)?;
            let mut ended = None;
            for message in from_network.try_iter() {
                match message {
                    FromNetwork::Picture(arrived) => {
                        self.counts.arrived += 1;
                        self.counts.replaced +=
                            enqueue_picture(&mut self.queue, self.codec, arrived);
                    }
                    FromNetwork::Signal(bars) => self.window.set_signal(bars),
                    FromNetwork::Accepted(width, height, codec, turn) => {
                        tracing::info!("pictures of {width}x{height} ({codec:?}) from now on");
                        self.window.set_turn(turn);
                        if self.codec != codec || self.size != (width, height) {
                            self.codec = codec;
                            self.size = (width, height);
                            self.reset_decoder();
                            if !self.queue_has_sps() {
                                self.request_keyframe();
                            }
                        }
                        if self.trying.as_mut().is_some_and(Trial::accepted) {
                            let _ = self.asks.send(Message::TryPictures);
                        }
                    }
                    FromNetwork::EncodeTook(took) => {
                        if let Some(trying) = &mut self.trying {
                            trying.record_encode(took);
                        }
                    }
                    FromNetwork::InputHeard {
                        through,
                        pushed_us,
                        applied_us,
                    } => {
                        if let Some(log) = &mut self.log {
                            writeln!(
                                log,
                                "input through={through} pushed={:.3} applied={:.3}",
                                pushed_us as f64 / 1000.0,
                                applied_us as f64 / 1000.0,
                            )?;
                        }
                    }
                    FromNetwork::Ended(why, kept) => ended = Some((why, kept)),
                }
            }
            if let Some(ended) = ended {
                return Ok(ended);
            }
            self.decode()?;
            self.try_size();
            meridian_realtime::keep();
            self.wait(wake)?;
            self.follow_window()?;
        }
    }

    pub(super) fn connect_again(
        &mut self,
        reaching: &Reaching,
        wake: &OwnedFd,
        why: Option<&str>,
    ) -> Result<Reached, ConnectError> {
        let base = tr!("the-connection-to-pc-was-lost", pc = self.name.as_str());
        let lost = match why {
            Some(why) if !why.is_empty() => format!("{base}: {why}"),
            _ => base,
        };
        self.window.set_lost(lost, tr!("close"), tr!("connect"));
        self.window.set_signal(0);
        say(self.status, "lost");
        loop {
            self.wait_for_connect(wake, reaching.lines)?;
            say(self.status, "connecting");
            match reaching.reach(&mut || self.meanwhile()) {
                Ok(reached) => {
                    self.window.set_connected();
                    return Ok(reached);
                }
                Err(ConnectError::Left) => return Err(ConnectError::Left),
                Err(error) => {
                    tracing::info!("the PC was not reached again: {error}");
                    say(self.status, "lost");
                }
            }
        }
    }

    fn wait_for_connect(
        &mut self,
        wake: &OwnedFd,
        lines: Option<&Receiver<Command>>,
    ) -> Result<(), ConnectError> {
        loop {
            let mut drained = [0; 8];
            let _ = rustix::io::read(wake, &mut drained);
            if self.follow_lines(lines)? | self.follow_workspace()? {
                return Ok(());
            }
            self.give_back_buffers()?;
            self.window.wait(&[(wake.as_fd(), PollFlags::IN)], None)?;
        }
    }

    fn meanwhile(&mut self) -> Result<(), ConnectError> {
        self.window.wait(&[], Some(Duration::ZERO))?;
        self.follow_workspace()?;
        self.give_back_buffers()
    }

    fn follow_lines(&self, lines: Option<&Receiver<Command>>) -> Result<bool, ConnectError> {
        let mut connect = false;
        for command in lines.into_iter().flat_map(Receiver::try_iter) {
            match command {
                Command::Show => self.window.show_workspace(),
                Command::Connect => connect = true,
                Command::Bye => return Err(ConnectError::Left),
                Command::Password(_) => {}
            }
        }
        Ok(connect)
    }

    fn follow_workspace(&mut self) -> Result<bool, ConnectError> {
        // A stream not shown needs no pictures, nor sound, unless its preview
        // plays on.
        if let Some(shown) = self.window.take_shown() {
            if shown && !self.shown {
                self.steering.reset(Instant::now());
            }
            self.shown = shown;
            if self.playing {
                let _ = self
                    .asks
                    .send(if shown { Message::Shown } else { hidden() });
            }
        }
        let mut connect = false;
        for asked in self.window.take_asked() {
            match asked {
                Asked::Disconnect if self.status => say(self.status, "disconnect-asked"),
                // With nothing to have the user confirm, it ends at once.
                Asked::Disconnect | Asked::End => return Err(ConnectError::Left),
                Asked::Connect => connect = true,
            }
        }
        Ok(connect)
    }

    fn give_back_buffers(&mut self) -> Result<(), ConnectError> {
        if let Some(decoder) = &mut self.decoder {
            for buffer in self.window.take_released() {
                decoder.give_back(buffer)?;
            }
        }
        Ok(())
    }

    fn try_size(&mut self) {
        let Some(trying) = &mut self.trying else {
            return;
        };
        match trying.judge(Instant::now()) {
            None => {}
            Some(Verdict::Stay) => self.trying = None,
            Some(Verdict::Faster) => {
                tracing::info!("pictures coded faster, as sharper ones take too long here");
                let _ = self.asks.send(Message::Quality(Quality::Faster));
                self.trying = None;
            }
            Some(Verdict::Fit(wanted)) => {
                tracing::info!("trying {}x{}", wanted.width, wanted.height);
                let _ = self.asks.send(Message::Fit(wanted));
            }
        }
    }

    fn reset_decoder(&mut self) {
        self.window.forget_buffers();
        self.decoder = None;
        self.warming_since = None;
    }

    fn request_keyframe(&self) {
        self.need_keyframe.store(true, Ordering::Release);
        self.link.nudge();
    }

    fn queue_has_sps(&self) -> bool {
        self.queue
            .iter()
            .any(|arrived| frame_sps_size(self.codec, &arrived.bytes).0)
    }

    fn is_size_changed(error: &DecodeError) -> bool {
        matches!(
            error,
            DecodeError::SizeChanged | DecodeError::Gpu(meridian_media::gpu::GpuError::SizeChanged)
        )
    }

    fn take_decoded(&mut self) -> Result<bool, ConnectError> {
        let Some(decoder) = &mut self.decoder else {
            return Ok(false);
        };
        let window = &mut self.window;
        let warming_since = &mut self.warming_since;
        let counts = &mut self.counts;
        let trying = &mut self.trying;
        let mut replaced = Vec::new();
        let mut sync_failed = false;
        let latest = take_latest_decoded(
            decoder,
            |decoder| decoder.take(),
            |decoder, number| {
                if sync_failed {
                    return;
                }
                let had_buffers = window.has_buffers();
                if !window.sync_buffers(decoder.buffers()) {
                    sync_failed = true;
                    return;
                }
                if !had_buffers && window.has_buffers() {
                    *warming_since = None;
                }
                if let Some(line) = counts.lines.get_mut(&number) {
                    line.decoded_us = clock_us();
                    if let Some(trying) = trying {
                        let took = line.decoded_us.saturating_sub(line.fed_us);
                        trying.record_decode(u32::try_from(took).unwrap_or(u32::MAX), line.warming);
                    }
                }
            },
            |decoder, old_index, old_number| {
                decoder.give_back(old_index)?;
                replaced.push(old_number);
                Ok(())
            },
        );
        for old_number in replaced {
            self.counts.replaced += 1;
            self.counts.lines.remove(&old_number);
        }
        if sync_failed {
            if let Ok(Some((index, _))) = latest {
                let _ = decoder.give_back(index);
            }
            return Err(DecodeError::NoDecoder.into());
        }
        match latest {
            Ok(Some((index, number))) => {
                if let Some(line) = self.counts.lines.get_mut(&number) {
                    line.committed_us = clock_us();
                }
                // At once, whatever the display is doing: a picture waiting to hear
                // the last one was shown would miss the refresh it arrived in time
                // for, and the compositor shows the newest it has anyway.
                self.window.show(index, number)?;
                Ok(false)
            }
            Ok(None) => Ok(false),
            Err(error) if Self::is_size_changed(&error) => {
                self.reset_decoder();
                Ok(true)
            }
            Err(error) => Err(error.into()),
        }
    }

    fn decode(&mut self) -> Result<(), ConnectError> {
        const WARMUP_WAIT: Duration = Duration::from_millis(100);
        let mut retried = false;
        while !self.queue.is_empty() {
            if !self.window.has_buffers()
                && self
                    .warming_since
                    .is_some_and(|since| since.elapsed() < WARMUP_WAIT)
            {
                break;
            }
            let (has_sps, told) = {
                let next = self.queue.front().expect("checked non-empty");
                frame_sps_size(self.codec, &next.bytes)
            };
            if let Some(told) = told
                && self.decoder.is_some()
                && told != self.size
            {
                self.reset_decoder();
            }
            if self.decoder.is_none() {
                if !has_sps {
                    self.queue.pop_front();
                    self.request_keyframe();
                    continue;
                }
                self.size = told.unwrap_or(self.size);
                let largest = frame_buffer_bytes(self.size)
                    .ok_or(ConnectError::InvalidSize(self.size.0, self.size.1))?;
                let first = &self.queue.front().expect("checked non-empty").bytes;
                self.decoder = Some(play::decoder(
                    &self.window,
                    self.codec,
                    first,
                    self.size,
                    largest,
                    self.rgb,
                )?);
                self.warming_since = None;
            }
            let (number, fed) = {
                let next = self.queue.front().expect("checked non-empty");
                let number = u64::from(next.number);
                let Some(decoder) = &mut self.decoder else {
                    return Ok(());
                };
                (number, decoder.feed(number, &next.bytes))
            };
            match fed {
                Ok(Fed::Full) => break,
                Ok(Fed::Skipped) => {
                    retried = false;
                    self.queue.pop_front();
                }
                Ok(Fed::Accepted) => {
                    let next = self.queue.pop_front().expect("checked front");
                    self.record_fed(number, &next);
                    let size_changed = self.take_decoded()?;
                    finish_accepted_frame(
                        &mut self.queue,
                        next,
                        has_sps,
                        size_changed,
                        &mut retried,
                    );
                }
                Err(error) if Self::is_size_changed(&error) && !retried => {
                    retried = true;
                    self.reset_decoder();
                }
                Err(error) => return Err(error.into()),
            }
        }
        let _ = self.take_decoded()?;
        Ok(())
    }

    fn record_fed(&mut self, number: u64, next: &Arrived) {
        if self.counts.lines.len() >= 256 {
            let floor = number.saturating_sub(256);
            self.counts.lines.retain(|&n, _| n >= floor);
        }
        let warming = !self.window.has_buffers();
        if warming {
            self.warming_since = Some(Instant::now());
        }
        self.counts.lines.insert(
            number,
            Line {
                refines: next.refines,
                warming,
                told_us: next.told_us,
                after_input: next.after_input,
                committed_us: 0,
                first_us: next.first_us,
                last_us: next.last_us,
                bytes: next.bytes.len(),
                fed_us: clock_us(),
                decoded_us: 0,
            },
        );
    }

    fn wait(&mut self, wake: &OwnedFd) -> Result<(), ConnectError> {
        let ready = self
            .decoder
            .as_ref()
            .and_then(|decoder| decoder.ready_on().map(|fd| (fd, decoder.ready_for())));
        let mut others = vec![(wake.as_fd(), PollFlags::IN)];
        others.extend(ready);
        let within = self.trying.is_some().then_some(Duration::from_millis(200));
        Ok(self.window.wait(&others, within)?)
    }

    fn follow_window(&mut self) -> Result<(), ConnectError> {
        self.follow_workspace()?;
        self.give_back_buffers()?;
        for presented in self.window.take_presented() {
            let line = self.counts.lines.remove(&presented.picture);
            if presented.discarded {
                self.counts.replaced += 1;
            } else {
                self.counts.presented += 1;
                self.counts.zero_copy += u64::from(presented.zero_copy);
                // Refinements are coded when a frame did not come, so they
                // arrive apart from where frames do and say nothing of it.
                if self.shown
                    && let Some(line) = line.as_ref().filter(|line| !line.refines)
                {
                    let took = presented.shown_us.cast_signed() - line.committed_us.cast_signed();
                    self.steering.shown(
                        took,
                        presented.shown_us.cast_signed(),
                        presented.period_ns,
                    );
                }
            }
            if let Some(line) = line {
                write_line(&mut self.log, presented.picture, line, &presented)?;
            }
        }
        if let Some(steer) = self.steering.due(Instant::now()) {
            self.link.say(&steer.datagram());
            if let Some(log) = &mut self.log {
                writeln!(
                    log,
                    "steer period_ns={} shift_ns={} need_us={}",
                    steer.period_ns,
                    steer.shift_ns,
                    self.steering.need_us()
                )?;
            }
        }
        Ok(())
    }
}

fn frame_sps_size(codec: nal::Codec, bytes: &[u8]) -> (bool, Option<(u32, u32)>) {
    let mut sets = nal::ParameterSets::default();
    sets.hear_ahead(codec, bytes);
    let told = sets.sps.as_deref().and_then(|sps| nal::size(codec, sps));
    (sets.sps.is_some(), told)
}

fn finish_accepted_frame(
    queue: &mut VecDeque<Arrived>,
    frame: Arrived,
    has_sps: bool,
    size_changed: bool,
    retried: &mut bool,
) {
    if size_changed {
        if has_sps && !*retried {
            queue.push_front(frame);
            *retried = true;
        }
    } else {
        *retried = false;
    }
}

fn take_latest_decoded<S, E>(
    source: &mut S,
    mut take: impl FnMut(&mut S) -> Result<Option<(usize, u64)>, E>,
    mut on_frame: impl FnMut(&S, u64),
    mut on_replaced: impl FnMut(&mut S, usize, u64) -> Result<(), E>,
) -> Result<Option<(usize, u64)>, E> {
    let mut latest: Option<(usize, u64)> = None;
    while let Some((index, number)) = take(source)? {
        on_frame(source, number);
        if let Some((old_index, old_number)) = latest.replace((index, number)) {
            on_replaced(source, old_index, old_number)?;
        }
    }
    Ok(latest)
}

#[cfg(test)]
mod tests;
