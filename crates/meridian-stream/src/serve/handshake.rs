use std::{
    collections::{HashMap, HashSet},
    net::{SocketAddr, UdpSocket},
    sync::{
        Arc,
        atomic::AtomicBool,
        mpsc::{self, Receiver},
    },
    time::{Duration, Instant},
};

use meridian_paired::List;
use snow::HandshakeState;
use wayland_client::protocol::wl_output::Transform;
use zeroize::Zeroize;

use super::{
    SILENCE, ServeError, Server,
    active::{Active, SourceError, can_encode, encodable, pictures_of},
    send_datagram, send_sealed,
};
use crate::{
    arrivals::Live,
    at_pc,
    encode::Encoder,
    frames::FrameSource,
    net::{
        self, Carries,
        control::Control,
        rate::RateControl,
        recovery::Recovery,
        secure::{self, Channel, SESSION},
        shards,
        wire::{self, Message, Quality, WantedDisplay},
    },
    password, pointer_look,
    refinement::Refinement,
    sound::{Listener, Sink},
    turn_from_degrees,
};

pub(super) const PASSWORD_TRIES: u8 = 3;
/// Connections being talked to at once, before the oldest is let go of.
const MAX_PENDING: usize = 4;
/// Answering a greeting costs key agreement on the thread sending pictures, and
/// anyone can greet: more than this in a second wait for the next.
const MAX_GREETINGS_A_SECOND: u32 = 32;

pub(super) enum Pending {
    /// The second message of the handshake, in case it was lost.
    Greeting(Box<HandshakeState>, Vec<u8>, Instant),
    Talking(Box<Talking>),
    Refusing(Box<Refusing>),
}

impl Pending {
    fn evictable(&self) -> bool {
        match self {
            Self::Greeting(..) | Self::Refusing(..) => true,
            Self::Talking(talking) => talking.tries_left == 0,
        }
    }
}

pub(super) struct Refusing {
    pub(super) channel: Arc<Channel>,
    pub(super) control: Control,
    pub(super) heard: Instant,
}

impl Refusing {
    pub(super) fn new(channel: Arc<Channel>, why: String, heard: Instant) -> Self {
        let mut control = Control::default();
        control.send(&Message::Bye(why));
        Self {
            channel,
            control,
            heard,
        }
    }
}

pub(super) fn evictable_pending(pending: &HashMap<SocketAddr, Pending>) -> Option<SocketAddr> {
    pending
        .iter()
        .find(|(_, entry)| entry.evictable())
        .map(|(address, _)| *address)
}

pub(super) struct Talking {
    pub(super) channel: Channel,
    pub(super) control: Control,
    pub(super) tries_left: u8,
    pub(super) checking: Option<Receiver<bool>>,
    pub(super) key: Vec<u8>,
    pub(super) asking: Option<Receiver<bool>>,
    pub(super) device: String,
    pub(super) codecs: u32,
    pub(super) turn: Option<Transform>,
    pub(super) wanted: Option<WantedDisplay>,
    pub(super) quality: Quality,
    pub(super) heard: Instant,
}

pub(super) struct GreetingsLately {
    since: Instant,
    answered: u32,
}

impl GreetingsLately {
    pub(super) fn new(since: Instant) -> Self {
        Self { since, answered: 0 }
    }

    fn one_more(&mut self, now: Instant) -> bool {
        if now.duration_since(self.since) >= Duration::from_secs(1) {
            self.since = now;
            self.answered = 0;
        }
        self.answered += 1;
        self.answered <= MAX_GREETINGS_A_SECOND
    }
}

pub(super) fn admit_talking(
    pending: &mut HashMap<SocketAddr, Pending>,
    from: SocketAddr,
    channel: Channel,
    key: Vec<u8>,
    device: String,
    now: Instant,
) {
    let existing = pending.iter().find_map(|(&addr, entry)| match entry {
        Pending::Talking(talking) if addr != from && talking.key == key => {
            Some((addr, talking.checking.is_some() || talking.asking.is_some()))
        }
        _ => None,
    });
    let tries_left = match existing {
        Some((_, true)) => {
            let refusing = Refusing::new(
                Arc::new(channel),
                "authentication already in progress".to_owned(),
                now,
            );
            pending.insert(from, Pending::Refusing(Box::new(refusing)));
            return;
        }
        Some((old_addr, false)) => match pending.remove(&old_addr) {
            Some(Pending::Talking(old)) if old.tries_left == 0 => {
                let refusing = Refusing::new(
                    Arc::new(channel),
                    "too many wrong passwords".to_owned(),
                    now,
                );
                pending.insert(from, Pending::Refusing(Box::new(refusing)));
                return;
            }
            Some(Pending::Talking(old)) => old.tries_left,
            _ => PASSWORD_TRIES,
        },
        None => PASSWORD_TRIES,
    };
    let talking = Talking {
        channel,
        control: Control::default(),
        tries_left,
        checking: None,
        key,
        asking: None,
        device,
        codecs: wire::CODEC_H265,
        turn: None,
        wanted: None,
        quality: Quality::Automatic,
        heard: now,
    };
    pending.insert(from, Pending::Talking(Box::new(talking)));
}

pub(super) fn poll_auth_channel(slot: &mut Option<Receiver<bool>>) -> Option<bool> {
    let got = slot.as_ref()?;
    match got.try_recv() {
        Ok(answer) => {
            *slot = None;
            Some(answer)
        }
        Err(mpsc::TryRecvError::Empty) => None,
        Err(mpsc::TryRecvError::Disconnected) => {
            *slot = None;
            Some(false)
        }
    }
}

impl Server<'_> {
    pub(super) fn heard(&mut self, datagram: &[u8], from: SocketAddr) -> Result<(), ServeError> {
        match datagram {
            [wire::HANDSHAKE, 0, message @ ..] => self.first_message(message, from),
            [wire::HANDSHAKE, 2, message @ ..] => self.third_message(message, from),
            [wire::SEALED, sealed @ ..] => {
                self.sealed(sealed, from);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn first_message(&mut self, message: &[u8], from: SocketAddr) -> Result<(), ServeError> {
        handle_first_message(
            &mut self.pending,
            &mut self.greetings,
            &self.identity.private,
            &self.socket,
            message,
            from,
            Instant::now(),
        )
    }

    fn third_message(&mut self, message: &[u8], from: SocketAddr) -> Result<(), ServeError> {
        if !matches!(self.pending.get(&from), Some(Pending::Greeting(..))) {
            return Ok(());
        }
        let Some(Pending::Greeting(mut noise, _, _)) = self.pending.remove(&from) else {
            return Ok(());
        };
        let mut read = vec![0; secure::NOISE_MESSAGE];
        if noise.read_message(message, &mut read).is_err() {
            return Ok(());
        }
        let Some(key) = noise.get_remote_static().map(<[u8]>::to_vec) else {
            tracing::warn!("handshake from {from} lacked remote static key");
            return Ok(());
        };
        let channel = Channel::new(*noise)?;
        let now = Instant::now();
        let Some(device) = self.identity.name_of(List::Devices, &key) else {
            tracing::info!("a device that was not paired came from {from}");
            let refusing = Refusing::new(
                Arc::new(channel),
                "this device is not paired with the PC".to_owned(),
                now,
            );
            self.pending
                .insert(from, Pending::Refusing(Box::new(refusing)));
            return Ok(());
        };
        if !self.guesses.may_try(&key, now) {
            tracing::info!("{device} has to wait to try again");
            let refusing = Refusing::new(
                Arc::new(channel),
                "too many wrong passwords".to_owned(),
                now,
            );
            self.pending
                .insert(from, Pending::Refusing(Box::new(refusing)));
            return Ok(());
        }
        tracing::info!("a paired device came from {from}");
        admit_talking(&mut self.pending, from, channel, key, device, now);
        Ok(())
    }

    fn sealed(&mut self, sealed: &[u8], from: SocketAddr) {
        let mut plain = [0; net::DATAGRAM];
        match self.pending.get_mut(&from) {
            Some(Pending::Talking(talking)) => {
                if let Some(read) = talking.channel.open(sealed, &mut plain) {
                    talking.heard = Instant::now();
                    if let Some(message) = talking.control.heard(&plain[..read]) {
                        Self::to_talking(talking, message, self.cli.pam_service.as_deref());
                    }
                    plain.zeroize();
                }
            }
            Some(Pending::Refusing(refusing)) => {
                if let Some(read) = refusing.channel.open(sealed, &mut plain) {
                    refusing.heard = Instant::now();
                    let _ = refusing.control.heard(&plain[..read]);
                    plain.zeroize();
                }
            }
            _ => {}
        }
    }

    pub(super) fn to_talking(talking: &mut Talking, message: Message, service: Option<&str>) {
        match message {
            Message::Hello {
                version,
                codecs,
                turn,
                wanted,
                quality,
            } => {
                if talking.tries_left == 0
                    || talking.wanted.is_some()
                    || talking.checking.is_some()
                    || talking.asking.is_some()
                {
                    return;
                }
                if version != wire::VERSION || codecs & (wire::CODEC_H265 | wire::CODEC_H264) == 0 {
                    talking.tries_left = 0;
                    talking
                        .control
                        .close("the two machines do not speak the same version".to_owned());
                    return;
                }
                let Some(parsed_turn) = turn_from_degrees(turn) else {
                    talking.tries_left = 0;
                    talking
                        .control
                        .close("unsupported display rotation".to_owned());
                    return;
                };
                talking.codecs = codecs;
                talking.turn = Some(parsed_turn);
                talking.wanted = Some(wanted);
                talking.quality = quality;
                talking.control.send(&Message::AskPassword);
            }
            Message::Password(given) => {
                if talking.checking.is_none()
                    && talking.asking.is_none()
                    && talking.tries_left > 0
                    && talking.turn.is_some()
                {
                    let service = service.unwrap_or(password::SERVICE).to_owned();
                    talking.checking = Some(password::check(service, given));
                }
            }
            Message::Bye(_) => talking.tries_left = 0,
            _ => {}
        }
    }

    pub(super) fn check_passwords(&mut self) -> Result<(), ServeError> {
        let mut right = None;
        for (address, pending) in &mut self.pending {
            let Pending::Talking(talking) = pending else {
                continue;
            };
            if let Some(allowed) = poll_auth_channel(&mut talking.asking) {
                if allowed {
                    right = Some(*address);
                    break;
                }
                tracing::info!("{} at {address} was not allowed in", talking.device);
                talking.tries_left = 0;
                talking
                    .control
                    .send(&Message::Bye("nobody at the PC allowed this".to_owned()));
                continue;
            }
            let Some(answer) = poll_auth_channel(&mut talking.checking) else {
                continue;
            };
            let now = Instant::now();
            // Tried on another connection meanwhile, it may be too late for this one.
            let answer = answer && self.guesses.may_try(&talking.key, now);
            if answer {
                self.guesses.right(&talking.key);
            }
            if answer && at_pc::confirm_connections() {
                tracing::info!("asking at the PC about {} at {address}", talking.device);
                talking.asking = Some(at_pc::ask_to_allow(talking.device.clone()));
                talking.control.send(&Message::AskingAtPc);
                continue;
            }
            if answer {
                right = Some(*address);
                break;
            }
            talking.tries_left = self
                .guesses
                .wrong(&talking.key, now)
                .min(u32::from(talking.tries_left).saturating_sub(1))
                .try_into()
                .unwrap_or(0);
            tracing::info!(
                "a wrong password from {address}, {} left",
                talking.tries_left
            );
            talking.control.send(&if talking.tries_left == 0 {
                Message::Bye("too many wrong passwords".to_owned())
            } else {
                Message::WrongPassword {
                    left: talking.tries_left,
                }
            });
        }
        if let Some(address) = right
            && let Some(Pending::Talking(talking)) = self.pending.remove(&address)
        {
            self.take_over(address, *talking)?;
        }
        Ok(())
    }

    fn replace_active(&mut self, address: SocketAddr) -> Result<(), ServeError> {
        if let Some(mut old) = self.active.take() {
            tracing::info!("{address} takes the stream over from {}", old.address);
            self.arrivals.stream_to(None);
            let now = Instant::now();
            old.control
                .close("another device took the stream over".to_owned());
            if let Some(word) = old.control.due(now) {
                let (mut out, socket, urgent) = (Vec::new(), &self.socket, Carries::Urgent);
                send_sealed(socket, old.address, &old.channel, &word, &mut out, urgent)?;
            }
            if old.address != address && !old.control.is_settled() {
                self.pending.insert(
                    old.address,
                    Pending::Refusing(Box::new(Refusing {
                        channel: old.channel,
                        control: old.control,
                        heard: now,
                    })),
                );
            }
        }
        self.pictures.clear_kept();
        Ok(())
    }

    fn take_over(&mut self, address: SocketAddr, talking: Talking) -> Result<(), ServeError> {
        self.replace_active(address)?;
        let wanted = talking.wanted.unwrap_or(WantedDisplay {
            width: 1920,
            height: 1080,
            millihertz: 60_000,
            scale: 120,
        });
        let turn = talking.turn.unwrap_or(Transform::Normal);
        let codecs = talking.codecs;
        let source = match self.source_for(address, &wanted, turn, codecs) {
            Ok(source) => source,
            Err(why) => {
                self.refuse(address, talking, why.to_string());
                return Ok(());
            }
        };
        let channel = Arc::new(talking.channel);
        let display = source.display().to_owned();
        let now = Instant::now();
        self.arrivals.stream_to(Some(Live {
            address,
            channel: Arc::clone(&channel),
            output: display.clone(),
        }));
        let (seen, looks_seen) = mpsc::channel();
        let looks = pointer_look::watch(&display, seen, self.arrivals.wake().try_clone()?)
            .inspect_err(|error| tracing::warn!("the pointer's look is not told: {error}"))
            .ok();
        let (levels_told, levels) = mpsc::channel();
        let sound_away = Arc::new(AtomicBool::new(false));
        let sink = Sink::start(
            Listener {
                socket: Arc::clone(&self.socket),
                address,
                channel: Arc::clone(&channel),
                away: Arc::clone(&sound_away),
            },
            levels_told,
            self.arrivals.wake().try_clone()?,
        )
        .inspect_err(|error| tracing::warn!("the PC's sound stays on the PC: {error}"))
        .ok();
        let (brightness_set, brightnesses) = mpsc::channel();
        let awake = at_pc::keep_awake()
            .inspect_err(|error| tracing::warn!("the PC may sleep under the stream: {error}"))
            .ok();
        let datagram = net::datagram_to(address);
        if datagram < net::DATAGRAM {
            tracing::info!("datagrams to {address} carry {datagram} bytes, as the way there does");
        }
        self.active = Some(Active {
            address,
            shard_bytes: shards::shard_bytes(datagram),
            channel,
            control: talking.control,
            source,
            encoder: None,
            codecs,
            panel_turn: turn,
            turn,
            pictures_a_second: self.cli.rate.unwrap_or_else(|| pictures_of(&wanted)),
            millihertz: wanted.millihertz,
            sharper: talking.quality != Quality::Faster,
            hidden: None,
            sound_away,
            to_try: 0,
            last_trial: None,
            trial_key_sent: false,
            recovery: Recovery::default(),
            rate: RateControl::new(1, 1, Duration::from_secs(1), shards::SHARD_BYTES, now),
            told_bits: 0,
            refinement: Refinement::default(),
            kept_frame: None,
            dirty_while_hidden: false,
            accepted: false,
            ended: None,
            last_sent: None,
            good: None,
            looks_seen,
            _looks: looks,
            sink,
            levels,
            brightness: None,
            brightness_set,
            brightnesses,
            _awake: awake,
            looks_told: HashSet::new(),
            look: None,
            held: false,
        });
        Ok(())
    }

    fn source_for(
        &self,
        address: SocketAddr,
        wanted: &WantedDisplay,
        turn: Transform,
        codecs: u32,
    ) -> Result<FrameSource, SourceError> {
        let source = if let Some(named) = &self.cli.output {
            FrameSource::open(named)
        } else {
            let device = FrameSource::gpu_of_session().ok();
            let wanted = encodable(
                *wanted,
                device.and_then(|dev| Encoder::largest(dev, codecs)),
            );
            // Found out now: the monitors have gone dark once the session moves.
            if let Err(error) = can_encode(&wanted, turn, codecs) {
                tracing::warn!("cannot encode for {address}: {error}");
                return Err(SourceError::Encode(error));
            }
            FrameSource::take_session(&wanted)
        };
        source.map_err(|error| {
            tracing::warn!("no display for {address}: {error}");
            SourceError::Display(error)
        })
    }

    fn refuse(&mut self, address: SocketAddr, talking: Talking, why: String) {
        let mut control = talking.control;
        control.close(why);
        let refusing = Refusing {
            channel: Arc::new(talking.channel),
            control,
            heard: talking.heard,
        };
        self.pending
            .insert(address, Pending::Refusing(Box::new(refusing)));
    }
}

pub(super) fn handle_first_message(
    pending: &mut HashMap<SocketAddr, Pending>,
    greetings: &mut GreetingsLately,
    private_key: &[u8],
    socket: &UdpSocket,
    message: &[u8],
    from: SocketAddr,
    now: Instant,
) -> Result<(), ServeError> {
    if let Some(Pending::Greeting(_, second, _)) = pending.get(&from) {
        return send_datagram(socket, from, second, Carries::Urgent);
    }
    // No larger answer than what asked for it, so that nobody gets it sent
    // to someone else for less than it costs them.
    if message.len() < secure::MIN_GREETING {
        return Ok(());
    }
    // Anyone can greet, and nobody can push out a paired device still authenticating.
    if pending.len() >= MAX_PENDING && evictable_pending(pending).is_none() {
        return Ok(());
    }
    if !greetings.one_more(now) {
        return Ok(());
    }
    let mut noise = secure::handshake(SESSION, private_key, None, false)?;
    let mut read = vec![0; secure::NOISE_MESSAGE];
    if noise.read_message(message, &mut read).is_err() {
        return Ok(());
    }
    if pending.len() >= MAX_PENDING {
        match evictable_pending(pending) {
            Some(evicted) => {
                pending.remove(&evicted);
            }
            None => return Ok(()),
        }
    }
    let mut second = vec![wire::HANDSHAKE, 1];
    second.resize(2 + secure::NOISE_MESSAGE, 0);
    let written = noise.write_message(&[], &mut second[2..])?;
    second.truncate(2 + written);
    send_datagram(socket, from, &second, Carries::Urgent)?;
    pending.insert(from, Pending::Greeting(Box::new(noise), second, now));
    Ok(())
}

pub(super) fn prune_and_send_pending(
    pending: &mut HashMap<SocketAddr, Pending>,
    socket: &UdpSocket,
    now: Instant,
    out: &mut Vec<u8>,
) -> Result<(), ServeError> {
    let mut gone = Vec::new();
    for (address, entry) in pending.iter_mut() {
        let (channel, control, heard, closing) = match entry {
            Pending::Greeting(_, _, heard) => {
                if now.duration_since(*heard) > SILENCE {
                    gone.push(*address);
                }
                continue;
            }
            Pending::Talking(talking) => (
                &talking.channel,
                &mut talking.control,
                talking.heard,
                talking.tries_left == 0,
            ),
            Pending::Refusing(refusing) => (
                refusing.channel.as_ref(),
                &mut refusing.control,
                refusing.heard,
                true,
            ),
        };
        if let Some(word) = control.due(now) {
            send_sealed(socket, *address, channel, &word, out, Carries::Urgent)?;
        }
        let said_all = closing && control.is_settled();
        if said_all || now.duration_since(heard) > SILENCE {
            gone.push(*address);
        }
    }
    for address in gone {
        pending.remove(&address);
    }
    Ok(())
}
