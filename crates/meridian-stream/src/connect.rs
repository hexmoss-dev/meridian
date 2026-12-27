//! The client's end: proves itself to a paired PC, gives the password, then
//! shows pictures as they arrive, whole or not at all.

mod handshake;
mod metrics;
mod player;
mod session;

use std::{
    io::{self, Write},
    sync::Arc,
    time::Duration,
};

use meridian_media::{decode::DecodeError, nal};
use rustix::event::{EventfdFlags, eventfd};
use wayland_client::protocol::wl_output::Transform;

pub use self::handshake::{address_of, wait_for_knock};
pub use self::session::ToPc;

use self::{
    handshake::Reaching,
    player::Player,
    session::{FromNetwork, start_listening},
};
use crate::{
    ConnectArgs,
    hands::{FromPc, Link},
    lines,
    net::{
        self,
        identity::{Identity, IdentityError},
        shards::ShardError,
        wire::{self, Message},
    },
    panel,
    play::PlayError,
    turn_from_degrees,
    window::WindowError,
};

const SILENCE: Duration = Duration::from_secs(5);
/// How long the PC has to hear that this end left, before it goes anyway.
const GOODBYE_PATIENCE: Duration = Duration::from_millis(250);

#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    #[error("cannot talk on the network: {0}")]
    Socket(#[from] io::Error),
    #[error(transparent)]
    Identity(#[from] IdentityError),
    #[error(transparent)]
    Secure(#[from] snow::Error),
    #[error("{0} is no address")]
    Address(String),
    #[error("the PC did not answer")]
    NoAnswer,
    #[error("this PC is not one this device is paired with")]
    NotPaired,
    #[error("the PC ended it: {0}")]
    Bye(String),
    #[error("the PC cannot be heard any more")]
    Lost,
    #[error("this end left")]
    Left,
    #[error("no password was given")]
    NoPassword,
    #[error("unsupported picture size {0}x{1}")]
    InvalidSize(u32, u32),
    #[error(transparent)]
    Window(#[from] WindowError),
    #[error(transparent)]
    Play(#[from] PlayError),
    #[error(transparent)]
    Decode(#[from] DecodeError),
    #[error(transparent)]
    Shards(#[from] ShardError),
}

impl ConnectError {
    fn status(&self) -> String {
        match self {
            Self::NoAnswer => "ended no-answer".to_owned(),
            Self::NotPaired => "ended not-paired".to_owned(),
            Self::Lost => "ended lost".to_owned(),
            Self::Bye(why) => format!("ended bye {why}"),
            other => format!("ended failed {other}"),
        }
    }
}

fn say(status: bool, what: &str) {
    if status {
        let mut out = io::stdout().lock();
        let _ = writeln!(out, "{what}");
        let _ = out.flush();
    }
}

fn codec_from_wire(codec: u32) -> nal::Codec {
    if codec == wire::CODEC_H264 {
        nal::Codec::H264
    } else {
        nal::Codec::H265
    }
}

/// Connects and shows pictures until this end leaves, or the PC cannot be
/// reached again.
///
/// # Errors
/// When the PC cannot be reached or refuses, or the pictures cannot be shown.
pub fn run(cli: &ConnectArgs) -> Result<(), ConnectError> {
    match connect(cli) {
        Ok(()) | Err(ConnectError::Left | ConnectError::Window(WindowError::Closed)) => Ok(()),
        Err(error) => {
            say(cli.status, &error.status());
            Err(error)
        }
    }
}

fn connect(cli: &ConnectArgs) -> Result<(), ConnectError> {
    let initial_peer = cli
        .address
        .as_deref()
        .map(|named| address_of(named, net::PORT))
        .transpose()?;
    let socket = net::bind_udp(cli.port, initial_peer)?;
    net::tune(&socket, net::Carries::Urgent);
    net::stamp_arrivals(&socket);
    let socket = Arc::new(socket);
    let identity = Identity::load()?;
    let panel = panel::read(cli.on.as_deref())?;
    let wake =
        eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK).map_err(io::Error::from)?;
    let lines = if cli.status {
        Some(lines::hear(wake.try_clone()?)?)
    } else {
        None
    };
    let reaching = Reaching {
        cli,
        socket: &socket,
        identity: &identity,
        panel: &panel,
        lines: lines.as_ref(),
    };
    let mut reached = reaching.reach(&mut || Ok(()))?;
    let link = Link::new(Arc::clone(&socket), reached.way.clone())?;
    let (mut player, mut kept) = Player::open(cli, &reached, link)?;
    // Pictures go from the network to the decoder and the screen on this
    // thread and the one listening, input on the hands' thread: behind
    // whatever else runs here, each picture would wait for it.
    // Priority 1 stays below the compositor (2) and audio (20).
    meridian_realtime::start(None, 1);
    loop {
        player.begin(cli, &reached, &panel);
        let from_network = start_listening(
            player.link.clone(),
            reached.way.clone(),
            reached.control,
            kept,
            wake.try_clone()?,
            Arc::clone(&player.need_keyframe),
        );
        let over = player.play_until_over(&from_network, &wake, lines.as_ref());
        player.playing = false;
        player.tell_counts();
        let lost_reason = match over {
            // Nothing is lost on the PC: it is there to connect to again.
            Ok((ConnectError::Lost, back)) => {
                kept = back;
                None
            }
            Ok((ConnectError::Bye(why), back)) => {
                kept = back;
                Some(why)
            }
            Ok((over, _)) | Err(over) => {
                let _ = player.asks.send(Message::Bye("the client left".to_owned()));
                while from_network
                    .recv_timeout(GOODBYE_PATIENCE)
                    .is_ok_and(|told| !matches!(told, FromNetwork::Ended(..)))
                {}
                return Err(over);
            }
        };
        kept.told.tell(FromPc::Reset);
        reached = player.connect_again(&reaching, &wake, lost_reason.as_deref())?;
        player.link.renew(reached.way.clone());
        let turn = turn_from_degrees(reached.accepted.turn).unwrap_or(Transform::Normal);
        let display = match turn {
            Transform::_90 | Transform::_270 => (reached.accepted.height, reached.accepted.width),
            _ => (reached.accepted.width, reached.accepted.height),
        };
        kept.told.tell(FromPc::Display(display.0, display.1));
        if let Some(rumbles) = &kept.rumbles {
            rumbles.resend();
        }
        if let Some(levels) = &kept.levels {
            levels.resend();
        }
    }
}
