use std::{
    collections::HashSet,
    net::SocketAddr,
    os::fd::OwnedFd,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, Sender},
    },
    time::{Duration, Instant},
};

use meridian_media::{nal, place::Range, video::Rate};
use wayland_client::protocol::wl_output::Transform;

use super::{ServeError, clock_us};
use crate::{
    degrees,
    display_brightness::DisplayBrightness,
    encode::{Asked, EncodeError, Encoder, Took},
    frames::{self, Frame, FrameSource, FramesError},
    net::{
        control::Control,
        rate::RateControl,
        recovery::{Plan, Recovery},
        secure::Channel,
        wire::{self, Level, Message, Report, WantedDisplay},
    },
    pointer_look::{Seen, Watch},
    refinement::Refinement,
    sound::Sink,
};

/// Bits a pixel that look right at the start, before the link has been seen.
const START_BITS_A_PIXEL: f64 = 0.1;
const MAX_OVER_START: u64 = 2;
/// What an encoder is made with, before what suits its size is worked out.
const MIN_START: u64 = 2_000_000;
/// With nothing newer to send, how long the newest picture goes unconfirmed
/// before it is taken to be lost whole, which nothing else would show.
const UNCONFIRMED_FOR: Duration = Duration::from_millis(150);
/// Pixels a picture with nothing in it takes a byte for: about a coding block.
const EMPTY_PICTURE_PIXELS: u32 = 64 * 64;
/// How often the display refreshes while the client does not show the stream
/// and wants no preview of it: as seldom as windows out of sight draw.
const RESTING_PERIOD_NS: u32 = 1_000_000_000;
/// Hard floor on client-steered frame period (500 Hz) so a peer cannot drive
/// the compositor cadence arbitrarily fast.
const MIN_STEER_PERIOD_NS: u32 = 2_000_000;

pub(super) struct Active {
    pub(super) address: SocketAddr,
    pub(super) shard_bytes: usize,
    pub(super) channel: Arc<Channel>,
    pub(super) control: Control,
    pub(super) source: FrameSource,
    pub(super) encoder: Option<Encoder>,
    pub(super) codecs: u32,
    pub(super) panel_turn: Transform,
    pub(super) turn: Transform,
    pub(super) pictures_a_second: u32,
    pub(super) millihertz: u32,
    pub(super) sharper: bool,
    pub(super) hidden: Option<u32>,
    pub(super) sound_away: Arc<AtomicBool>,
    pub(super) to_try: u8,
    pub(super) last_trial: Option<Instant>,
    pub(super) trial_key_sent: bool,
    pub(super) recovery: Recovery,
    pub(super) rate: RateControl,
    pub(super) told_bits: u64,
    pub(super) refinement: Refinement,
    pub(super) kept_frame: Option<(u32, usize, Duration, Option<OwnedFd>)>,
    /// A frame arrived while the stream was paused (`hidden == Some(0)`) or
    /// the send queue was full, so `kept_frame` is ahead of what the client
    /// last saw.
    pub(super) dirty_while_hidden: bool,
    pub(super) accepted: bool,
    pub(super) ended: Option<(String, Instant)>,
    pub(super) last_sent: Option<(u32, Instant)>,
    pub(super) good: Option<u32>,
    pub(super) looks_seen: Receiver<Seen>,
    pub(super) _looks: Option<Watch>,
    pub(super) sink: Option<Sink>,
    pub(super) levels: Receiver<Level>,
    pub(super) brightness: Option<DisplayBrightness>,
    pub(super) brightness_set: Sender<f32>,
    pub(super) brightnesses: Receiver<f32>,
    pub(super) _awake: Option<OwnedFd>,
    pub(super) looks_told: HashSet<u64>,
    pub(super) look: Option<u64>,
    pub(super) held: bool,
}

pub(super) struct Encoded {
    pub(super) took: Took,
    pub(super) plan: Plan,
    pub(super) told_us: u64,
    pub(super) encode_us: u32,
    pub(super) refines: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FrameDisposition {
    Release,
    Stash,
    Encode,
}

pub(super) fn frame_disposition(
    has_encoder: bool,
    hidden_paused: bool,
    has_room: bool,
) -> FrameDisposition {
    if !has_encoder {
        FrameDisposition::Release
    } else if hidden_paused || !has_room {
        FrameDisposition::Stash
    } else {
        FrameDisposition::Encode
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct PendingEncode {
    pub(super) can_encode: bool,
    pub(super) dirty: bool,
    pub(super) recovery: bool,
    pub(super) trial: bool,
    pub(super) refinement: bool,
}

impl PendingEncode {
    pub(super) const fn is_due(self) -> bool {
        self.can_encode && (self.dirty || self.recovery || self.trial || self.refinement)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WaitAction {
    Immediate,
    Poll { watch_room: bool },
}

pub(super) fn decide_active_wait(
    pending: PendingEncode,
    mut has_room: impl FnMut() -> bool,
) -> WaitAction {
    if !pending.is_due() {
        return WaitAction::Poll { watch_room: false };
    }
    if has_room() {
        WaitAction::Immediate
    } else {
        WaitAction::Poll { watch_room: true }
    }
}

struct PickedEncode {
    picture: Result<(Took, u64), EncodeError>,
    refines: bool,
}

pub(super) fn encodable(wanted: WantedDisplay, largest: Option<(u32, u32)>) -> WantedDisplay {
    let Some((most_wide, most_high)) = largest else {
        return wanted;
    };
    let fits = |(width, height)| width <= most_wide && height <= most_high;
    let (width, height) = (wanted.width, wanted.height);
    if fits((width, height)) || fits((height, width)) || width == 0 || height == 0 {
        return wanted;
    }
    let (over, under) =
        if u64::from(width) * u64::from(most_high) > u64::from(height) * u64::from(most_wide) {
            (most_wide, width)
        } else {
            (most_high, height)
        };
    let shrunk = |side: u32| {
        u32::try_from(u64::from(side) * u64::from(over) / u64::from(under)).unwrap_or(side)
    };
    let fitted = WantedDisplay {
        width: shrunk(width) & !1,
        height: shrunk(height) & !1,
        scale: u16::try_from(shrunk(u32::from(wanted.scale))).unwrap_or(wanted.scale),
        ..wanted
    };
    tracing::info!(
        "the GPU encodes nothing as large as {width}x{height}: the display is {}x{}",
        fitted.width,
        fitted.height
    );
    fitted
}

pub(super) fn pictures_of(wanted: &WantedDisplay) -> u32 {
    wanted.millihertz.div_ceil(1000).clamp(1, 240)
}

fn start_rate(picture: (u32, u32), pictures: u32) -> u64 {
    let pixels = f64::from(picture.0) * f64::from(picture.1) * f64::from(pictures);
    (pixels * START_BITS_A_PIXEL) as u64
}

pub(super) fn can_encode(
    wanted: &WantedDisplay,
    turn: Transform,
    codecs: u32,
) -> Result<(), EncodeFailure> {
    let device = FrameSource::gpu_of_session()?;
    let size = (wanted.width, wanted.height);
    let pictures = pictures_of(wanted);
    Encoder::check(device, size, turn, pictures, codecs)
        .or_else(|error| match turn {
            Transform::Normal => Err(error),
            _ => {
                Encoder::check(device, size, Transform::Normal, pictures, codecs).map_err(|_| error)
            }
        })
        .map_err(EncodeFailure::from)
}

#[derive(Debug, thiserror::Error)]
pub(super) enum SourceError {
    #[error("the PC cannot encode this: {0}")]
    Encode(EncodeFailure),
    #[error("the PC has no display for this: {0}")]
    Display(FramesError),
}

#[derive(Debug, thiserror::Error)]
pub(super) enum EncodeFailure {
    #[error(transparent)]
    Frames(#[from] FramesError),
    #[error(transparent)]
    Encode(#[from] EncodeError),
}

impl Active {
    pub(super) fn pending_encode(&self, now: Instant) -> PendingEncode {
        let period = Duration::from_secs(1) / self.pictures_a_second.max(1);
        PendingEncode {
            can_encode: self.ended.is_none()
                && self.hidden != Some(0)
                && self.encoder.is_some()
                && self.kept_frame.is_some(),
            dirty: self.dirty_while_hidden,
            recovery: self.recovery.needs_a_picture(),
            trial: self.to_try > 0
                && self
                    .last_trial
                    .is_none_or(|at| now.duration_since(at) >= period),
            refinement: self.to_try == 0 && self.hidden.is_none() && self.refinement.is_due(now),
        }
    }

    pub(super) fn take_events(&mut self, bits: Option<u64>) -> Result<(), ServeError> {
        for event in self.source.take_events() {
            match event {
                frames::Event::Images => self.start_encoding(bits)?,
                frames::Event::Reset => {
                    self.encoder = None;
                    self.recovery.start_over();
                    self.kept_frame = None;
                    self.dirty_while_hidden = false;
                }
                frames::Event::Stopped => {
                    let why = "stopped on the PC".to_owned();
                    self.control.send(&Message::Bye(why.clone()));
                    self.ended = Some((why, Instant::now()));
                }
                frames::Event::PointerHeld(held) => {
                    if self.held != held {
                        self.held = held;
                        self.control.send(&Message::PointerHeld(held));
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn stash_hidden(&mut self, newest: Option<Frame>) {
        if let Some(mut frame) = newest {
            let fence = frame.fence.take();
            if let Some((serial, ..)) =
                self.kept_frame
                    .replace((frame.serial, frame.image, frame.shown, fence))
            {
                self.source.release(serial);
            }
            self.dirty_while_hidden = true;
        }
    }

    fn report_unconfirmed_loss(&mut self) {
        if let Some((number, sent)) = self.last_sent
            && self.good.is_none_or(|good| good < number)
            && sent.elapsed() >= UNCONFIRMED_FOR
        {
            self.recovery.report(&Report {
                good: self.good,
                lost: Some(number),
                ..Report::default()
            });
        }
    }

    fn encode_kept(
        &mut self,
        plan: &Plan,
        changed_at: Option<(Instant, Duration)>,
        refines: bool,
    ) -> Option<Result<(Took, u64), EncodeError>> {
        let encoder = self.encoder.as_mut()?;
        let (_, image, shown, fence) = self.kept_frame.as_mut()?;
        let fence = fence.take();
        if let Some((at, period)) = changed_at {
            self.refinement.changed(at, period, self.pictures_a_second);
        }
        let told_us = clock_us();
        let took = encoder.encode(*image, fence, *shown, Some(plan), || {});
        if refines {
            self.refinement.refined(Instant::now());
        }
        Some(took.map(|took| (took, told_us)))
    }

    fn pick_encode(
        &mut self,
        newest: Option<Frame>,
        plan: &mut Plan,
        now: Instant,
        period: Duration,
    ) -> Option<PickedEncode> {
        if let Some(mut frame) = newest {
            let encoder = self.encoder.as_mut()?;
            self.dirty_while_hidden = false;
            let told_us = clock_us() - frame.told.elapsed().as_micros() as u64;
            let fence = frame.fence.take();
            let held = self
                .kept_frame
                .replace((frame.serial, frame.image, frame.shown, None));
            let source = &self.source;
            let took = encoder.encode(frame.image, fence, frame.shown, Some(plan), || {
                if let Some((serial, ..)) = held {
                    source.release(serial);
                }
            });
            self.refinement
                .changed(frame.told, period, self.pictures_a_second);
            return Some(PickedEncode {
                picture: took.map(|took| (took, told_us)),
                refines: false,
            });
        }
        if self.dirty_while_hidden && self.kept_frame.is_some() {
            self.dirty_while_hidden = false;
            return self
                .encode_kept(plan, Some((now, period)), false)
                .map(|picture| PickedEncode {
                    picture,
                    refines: false,
                });
        }
        if self.recovery.needs_a_picture() && self.kept_frame.is_some() {
            // Gone around from an older picture, it may come out coarser.
            return self
                .encode_kept(plan, Some((now, period)), false)
                .map(|picture| PickedEncode {
                    picture,
                    refines: false,
                });
        }
        if self.to_try > 0
            && self
                .last_trial
                .is_none_or(|at| now.duration_since(at) >= period)
            && self.kept_frame.is_some()
        {
            if !self.trial_key_sent {
                *plan = Recovery::plan_on_its_own();
                self.trial_key_sent = true;
            }
            return self
                .encode_kept(plan, Some((now, period)), false)
                .map(|picture| PickedEncode {
                    picture,
                    refines: false,
                });
        }
        if self.to_try == 0
            && self.hidden.is_none()
            && self.refinement.is_due(now)
            && self.kept_frame.is_some()
        {
            return self
                .encode_kept(plan, None, true)
                .map(|picture| PickedEncode {
                    picture,
                    refines: true,
                });
        }
        None
    }

    fn fail_encoding(&mut self, error: &EncodeError) {
        // A GPU failing ends this stream, said why, and the next starts on a
        // fresh encoder.
        tracing::warn!("cannot encode for {}: {error}", self.address);
        let why = format!("the PC cannot encode: {error}");
        self.control.send(&Message::Bye(why.clone()));
        self.ended = Some((why, Instant::now()));
        self.encoder = None;
    }

    pub(super) fn encode_due(&mut self, newest: Option<Frame>) -> Option<Encoded> {
        if self.encoder.is_none() {
            if let Some(frame) = newest {
                self.source.release(frame.serial);
            }
            return None;
        }
        if self.hidden == Some(0) {
            self.stash_hidden(newest);
            return None;
        }
        if newest.is_none() {
            self.report_unconfirmed_loss();
        }
        let supports_refs = self
            .encoder
            .as_ref()
            .is_some_and(Encoder::supports_long_term_refs);
        let mut plan = self.recovery.plan(supports_refs);
        let now = Instant::now();
        let period = Duration::from_secs(1) / self.pictures_a_second.max(1);
        let started = Instant::now();
        let PickedEncode { picture, refines } = self.pick_encode(newest, &mut plan, now, period)?;
        let (took, told_us) = match picture {
            Ok(picture) => picture,
            Err(error) => {
                self.fail_encoding(&error);
                return None;
            }
        };
        let encoder = self.encoder.as_ref()?;
        let (width, height) = encoder.picture();
        // From when the frame was drawn, as a refinement waits for nothing.
        let from = took.fenced.map_or(started, |fenced| fenced.max(started));
        let encode_took = took.encoded.saturating_duration_since(from);
        self.refinement.coded(
            took.quantizer,
            encoder.finest_quantizer(),
            took.stream.len(),
            (width * height / EMPTY_PICTURE_PIXELS) as usize + 64,
            encode_took,
        );
        Some(Encoded {
            took,
            plan,
            told_us,
            encode_us: u32::try_from(encode_took.as_micros()).unwrap_or(u32::MAX),
            refines,
        })
    }

    pub(super) fn tell_levels(&mut self) {
        for level in self.levels.try_iter() {
            self.control.send(&Message::Volume(level));
        }
        for level in self.brightnesses.try_iter() {
            self.control.send(&Message::Brightness(level));
        }
    }

    pub(super) fn tell_pointer(&mut self) {
        if !self.accepted {
            return;
        }
        for seen in self.looks_seen.try_iter() {
            match seen {
                Seen::Looks(look) => {
                    let id = look.id();
                    if !self.looks_told.contains(&id)
                        && self.control.send_bulk_all(&look.messages())
                    {
                        self.looks_told.insert(id);
                    }
                    if self.looks_told.contains(&id) {
                        self.look = Some(id);
                    }
                }
                Seen::Shown => {
                    if let Some(look) = self.look {
                        self.control.send(&Message::ShowShape(look));
                    }
                }
                Seen::Hidden => self.control.send(&Message::HideShape),
            }
        }
    }

    fn start_encoding(&mut self, bits: Option<u64>) -> Result<(), ServeError> {
        let rate = self.pictures_a_second;
        let device = self.source.device()?;
        let asked = Asked {
            codecs: self.codecs,
            pictures: rate,
            turn: self.panel_turn,
            rate: Rate::Bits(MIN_START),
            kept: 3,
            range: Range::Limited,
            sharper: self.sharper,
        };
        let (mut encoder, chosen_turn) = match Encoder::new_gpu(device, self.source.images(), asked)
        {
            Ok(encoder) => (encoder, self.panel_turn),
            Err(turned_error) if self.panel_turn != Transform::Normal => {
                let unturned = Asked {
                    turn: Transform::Normal,
                    ..asked
                };
                match Encoder::new_gpu(device, self.source.images(), unturned) {
                    Ok(encoder) => {
                        tracing::info!(
                            "pictures go in the display's rows, as they cannot be coded turned for \
                             the client's panel: {turned_error}"
                        );
                        (encoder, Transform::Normal)
                    }
                    Err(_) => (
                        Encoder::new(device, self.source.images(), asked)?,
                        self.panel_turn,
                    ),
                }
            }
            Err(_) => (
                Encoder::new(device, self.source.images(), asked)?,
                self.panel_turn,
            ),
        };
        self.turn = chosen_turn;
        let codec_bit = match encoder.codec() {
            nal::Codec::H265 => wire::CODEC_H265,
            nal::Codec::H264 => wire::CODEC_H264,
        };
        if self.codecs & codec_bit == 0 {
            let why = "this machine encodes only what the other machine does not decode".to_owned();
            self.control.send(&Message::Bye(why.clone()));
            self.ended = Some((why, Instant::now()));
            return Ok(());
        }
        let picture = encoder.picture();
        let start = bits.unwrap_or_else(|| start_rate(picture, rate));
        self.rate = RateControl::new(
            start,
            start * MAX_OVER_START,
            Duration::from_secs(1) / rate.max(1),
            self.shard_bytes,
            Instant::now(),
        );
        encoder.set_rate(start);
        self.told_bits = start;
        self.refinement = Refinement::default();
        tracing::info!("sending {picture:?} from {start} bits a second");
        self.encoder = Some(encoder);
        self.accepted = true;
        if let Some(accepted) = self.accepted_message() {
            self.control.send(&accepted);
        }
        Ok(())
    }

    pub(super) fn accepted_message(&self) -> Option<Message> {
        let encoder = self.encoder.as_ref()?;
        let codec = match encoder.codec() {
            nal::Codec::H265 => wire::CODEC_H265,
            nal::Codec::H264 => wire::CODEC_H264,
        };
        let picture = encoder.picture();
        Some(Message::Accepted(wire::Accepted {
            codec,
            width: picture.0,
            height: picture.1,
            rate: self.pictures_a_second,
            turn: degrees(self.turn),
            qualities: encoder.has_qualities(),
        }))
    }

    pub(super) fn encode_again(&mut self, bits: Option<u64>) {
        self.encoder = None;
        self.recovery.start_over();
        if let Err(error) = self.start_encoding(bits) {
            tracing::warn!("cannot encode for {}: {error}", self.address);
            let why = format!("the PC cannot encode: {error}");
            self.control.send(&Message::Bye(why.clone()));
            self.ended = Some((why, Instant::now()));
        }
    }

    pub(super) fn hide(&mut self, millihertz: u32) {
        self.hidden = Some(millihertz);
        self.sound_away.store(true, Ordering::Relaxed);
        let period_ns = hidden_period_ns(self.millihertz, millihertz);
        self.source.steer(period_ns, 0);
    }

    pub(super) fn show(&mut self) {
        self.hidden = None;
        self.sound_away.store(false, Ordering::Relaxed);
        let period_ns = u32::try_from(1_000_000_000_000 / u64::from(self.millihertz.max(1000)))
            .unwrap_or(RESTING_PERIOD_NS);
        self.source.steer(period_ns, 0);
    }

    pub(super) fn report(&mut self, report: &Report) {
        let now = Instant::now();
        if report.good.is_none()
            && report
                .lost
                .is_some_and(|lost| lost >= self.recovery.dealt_with_before())
        {
            self.good = None;
        } else {
            self.good = report.good.max(self.good);
        }
        if self.recovery.report(report) {
            self.rate.lost_a_picture(now);
        }
        self.rate.report(report, now);
        if let Some(bits) = self.rate.tell_encoder(now)
            && let Some(encoder) = &mut self.encoder
        {
            encoder.set_rate(bits);
            self.told_bits = bits;
        }
    }
}

pub(super) fn hidden_period_ns(display_millihertz: u32, millihertz: u32) -> u32 {
    if millihertz == 0 {
        return RESTING_PERIOD_NS;
    }
    let requested =
        u32::try_from(1_000_000_000_000_u64 / u64::from(millihertz)).unwrap_or(RESTING_PERIOD_NS);
    let display_period =
        u32::try_from(1_000_000_000_000_u64 / u64::from(display_millihertz.max(1_000)))
            .unwrap_or(RESTING_PERIOD_NS);
    let floor = display_period.clamp(MIN_STEER_PERIOD_NS, RESTING_PERIOD_NS);
    requested.clamp(floor, RESTING_PERIOD_NS)
}

pub(super) fn clamp_steer(display_millihertz: u32, period_ns: u32, shift_ns: i32) -> (u32, i32) {
    let display_period =
        u32::try_from(1_000_000_000_000_u64 / u64::from(display_millihertz.max(1_000)))
            .unwrap_or(RESTING_PERIOD_NS);
    // Allow 10% clock-drift margin faster than the nominal mode period without
    // dropping below MIN_STEER_PERIOD_NS.
    let floor = (display_period / 10 * 9).clamp(MIN_STEER_PERIOD_NS, RESTING_PERIOD_NS);
    let clamped_period = period_ns.clamp(floor, RESTING_PERIOD_NS);
    let max_shift = i32::try_from(clamped_period).unwrap_or(i32::MAX);
    (clamped_period, shift_ns.clamp(-max_shift, max_shift))
}
