use std::{
    io::{self, BufRead},
    net::{SocketAddr, ToSocketAddrs, UdpSocket},
    os::fd::AsFd,
    sync::{
        Arc,
        mpsc::{self, Receiver, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};

use meridian_paired::{List, Machine};
use rustix::termios::{LocalModes, OptionalActions, tcgetattr, tcsetattr};
use wayland_client::protocol::wl_output::Transform;
use zeroize::{Zeroize, Zeroizing};

use super::{ConnectError, SILENCE, say};
use crate::{
    ConnectArgs, degrees,
    hands::Way,
    lines::Command,
    net::{
        self,
        control::Control,
        identity::Identity,
        secure::{self, Channel, SESSION},
        wire::{self, Message, Quality, WantedDisplay},
    },
    panel::Panel,
    play, turn_from_degrees,
};

const AGAIN_AFTER: Duration = Duration::from_millis(250);
const CONNECT_PATIENCE: Duration = Duration::from_secs(10);
const STILL_HERE_EVERY: Duration = Duration::from_secs(1);
const ASKING_AT_PC: Duration = Duration::from_secs(40);

/// The address `named`, on the usual port if it says none.
pub fn address_of(named: &str, port: u16) -> Result<SocketAddr, ConnectError> {
    let failed = || ConnectError::Address(named.to_owned());
    if let Ok(ip) = named.parse::<std::net::IpAddr>() {
        return Ok(SocketAddr::new(ip, port));
    }
    if let Ok(mut addrs) = named.to_socket_addrs()
        && let Some(addr) = addrs.next()
    {
        return Ok(addr);
    }
    (named, port)
        .to_socket_addrs()
        .map_err(|_| failed())?
        .next()
        .ok_or_else(failed)
}

/// Waits for a PC to knock: where it is.
///
/// # Errors
/// When nobody does in time.
pub fn wait_for_knock(socket: &UdpSocket, patience: Duration) -> Result<SocketAddr, ConnectError> {
    let mut datagram = [0; 16];
    let started = Instant::now();
    loop {
        let remaining = patience.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            return Err(ConnectError::NoAnswer);
        }
        socket.set_read_timeout(Some(remaining))?;
        match socket.recv_from(&mut datagram) {
            Ok((1, from)) if datagram[0] == wire::KNOCK => return Ok(from),
            Ok(_) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::ConnectionRefused
                ) => {}
            Err(error) => return Err(error.into()),
        }
    }
}

pub(super) type Meanwhile<'a> = &'a mut dyn FnMut() -> Result<(), ConnectError>;

fn shake_hands(
    socket: &UdpSocket,
    pc: SocketAddr,
    identity: &Identity,
    lines: Option<&Receiver<Command>>,
    early_password: &mut Option<Zeroizing<Vec<u8>>>,
    meanwhile: Meanwhile,
) -> Result<(Channel, Machine), ConnectError> {
    let mut noise = secure::handshake(SESSION, &identity.private, None, true)?;
    let mut first = vec![wire::HANDSHAKE, 0];
    first.resize(2 + secure::NOISE_MESSAGE, 0);
    let padding = [0; secure::MIN_GREETING];
    let written = noise.write_message(&padding, &mut first[2..])?;
    first.truncate(2 + written);
    let started = Instant::now();
    let mut last_sent: Option<Instant> = None;
    let mut datagram = vec![0; 4096];
    let mut read = vec![0; secure::NOISE_MESSAGE];
    let second = loop {
        let now = Instant::now();
        let Some(remaining_total) = CONNECT_PATIENCE.checked_sub(now.duration_since(started))
        else {
            return Err(ConnectError::NoAnswer);
        };
        for command in lines.into_iter().flat_map(Receiver::try_iter) {
            match command {
                Command::Bye => return Err(ConnectError::Left),
                Command::Password(said) => *early_password = Some(said),
                _ => {}
            }
        }
        meanwhile()?;
        let remaining_resend = match last_sent {
            None => Duration::ZERO,
            Some(sent) => AGAIN_AFTER.saturating_sub(now.duration_since(sent)),
        };
        let wait = if remaining_resend.is_zero() {
            socket.send_to(&first, pc)?;
            last_sent = Some(now);
            AGAIN_AFTER
        } else {
            remaining_resend
        };
        socket.set_read_timeout(Some(
            wait.min(remaining_total).max(Duration::from_millis(1)),
        ))?;
        match socket.recv_from(&mut datagram) {
            Ok((length, from)) if from == pc => {
                if let [wire::HANDSHAKE, 1, message @ ..] = &datagram[..length] {
                    break message.to_vec();
                }
            }
            Ok(_) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::ConnectionRefused
                ) => {}
            Err(error) => return Err(error.into()),
        }
    };
    noise
        .read_message(&second, &mut read)
        .map_err(|_| ConnectError::NoAnswer)?;
    // Nothing is said to a PC this device does not know, the password least of
    // all: that is what guards against a fake one.
    let known = noise
        .get_remote_static()
        .and_then(|key| identity.machine(List::Pcs, key));
    let Some(known) = known else {
        return Err(ConnectError::NotPaired);
    };
    let mut third = vec![wire::HANDSHAKE, 2];
    third.resize(2 + secure::NOISE_MESSAGE, 0);
    let written = noise.write_message(&[], &mut third[2..])?;
    third.truncate(2 + written);
    socket.send_to(&third, pc)?;
    // Said a few times, as nothing answers it directly.
    for _ in 0..2 {
        thread::sleep(Duration::from_millis(5));
        socket.send_to(&third, pc)?;
    }
    Ok((Channel::new(noise)?, known))
}

type Typed = io::Result<Option<Zeroizing<Vec<u8>>>>;

fn read_password() -> Typed {
    let stdin = io::stdin();
    let terminal = tcgetattr(stdin.as_fd()).ok();
    if let Some(mut quiet) = terminal.clone() {
        quiet.local_modes.remove(LocalModes::ECHO);
        let _ = tcsetattr(stdin.as_fd(), OptionalActions::Now, &quiet);
        eprint!("Password: ");
    }
    let mut line = Zeroizing::new(String::new());
    let read = stdin.lock().read_line(&mut line);
    if let Some(before) = terminal {
        let _ = tcsetattr(stdin.as_fd(), OptionalActions::Now, &before);
        eprintln!();
    }
    Ok(
        (read? > 0)
            .then(|| Zeroizing::new(line.trim_end_matches(['\r', '\n']).as_bytes().to_vec())),
    )
}

fn password_coming() -> Receiver<Typed> {
    let (typed, coming) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let _ = typed.send(read_password());
    });
    coming
}

#[derive(Clone, Copy)]
struct Asking {
    turn: Transform,
    wanted: WantedDisplay,
    quality: Quality,
}

#[derive(Clone, Copy)]
enum Passwords<'a> {
    Terminal,
    Lines(&'a Receiver<Command>),
}

#[derive(Default)]
struct Awaited {
    asked: bool,
    typed: Option<Receiver<Typed>>,
    said: Option<Zeroizing<Vec<u8>>>,
}

impl Awaited {
    fn ask(&mut self, passwords: Passwords) {
        self.asked = true;
        if let Passwords::Terminal = passwords {
            self.typed = Some(password_coming());
        }
    }

    fn take(&mut self, passwords: Passwords) -> Result<Option<Zeroizing<Vec<u8>>>, ConnectError> {
        if let Some(coming) = &self.typed {
            match coming.try_recv() {
                Ok(typed) => {
                    self.typed = None;
                    self.said = Some(typed?.ok_or(ConnectError::NoPassword)?);
                }
                Err(TryRecvError::Disconnected) => return Err(ConnectError::NoPassword),
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Passwords::Lines(lines) = passwords {
            for command in lines.try_iter() {
                match command {
                    Command::Password(said) => self.said = Some(said),
                    Command::Bye => return Err(ConnectError::Left),
                    _ => {}
                }
            }
        }
        if !self.asked {
            return Ok(None);
        }
        let given = self.said.take();
        self.asked = given.is_none();
        Ok(given)
    }
}

/// Talks to the PC until it says pictures follow. It waits for a person on
/// either side for as long as they take, saying it is still there so that the
/// PC keeps the connection.
fn get_accepted(
    (socket, pc, channel): (&UdpSocket, SocketAddr, &Channel),
    control: &mut Control,
    asking: Asking,
    (status, passwords): (bool, Passwords),
    early_password: Option<Zeroizing<Vec<u8>>>,
    meanwhile: Meanwhile,
) -> Result<wire::Accepted, ConnectError> {
    control.send(&Message::Hello {
        version: wire::VERSION,
        codecs: play::available_codecs(),
        turn: degrees(asking.turn),
        wanted: asking.wanted,
        quality: asking.quality,
    });
    socket.set_read_timeout(Some(Duration::from_millis(20)))?;
    let mut datagram = [0; 2048];
    let mut plain = [0; net::DATAGRAM];
    let mut heard = Instant::now();
    let mut said_here = Instant::now();
    let mut password = Awaited {
        said: early_password,
        ..Awaited::default()
    };
    let mut asked_at_pc = false;
    loop {
        meanwhile()?;
        if let Some(typed) = password.take(passwords)? {
            control.send(&Message::Password(typed));
            heard = Instant::now();
        }
        let now = Instant::now();
        if let Some(mut word) = control.due(now) {
            let mut out = vec![wire::SEALED];
            channel.seal(&word, &mut out)?;
            word.zeroize();
            socket.send_to(&out, pc)?;
            said_here = now;
        } else if now.duration_since(said_here) > STILL_HERE_EVERY {
            let mut out = vec![wire::SEALED];
            channel.seal(&[wire::PING], &mut out)?;
            socket.send_to(&out, pc)?;
            said_here = now;
        }
        let patience = if asked_at_pc {
            SILENCE + ASKING_AT_PC
        } else {
            SILENCE + CONNECT_PATIENCE
        };
        if !password.asked && heard.elapsed() > patience {
            return Err(ConnectError::NoAnswer);
        }
        let length = match socket.recv_from(&mut datagram) {
            Ok((length, from)) if from == pc => length,
            Ok(_) => continue,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::ConnectionRefused
                ) =>
            {
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        let [wire::SEALED, sealed @ ..] = &datagram[..length] else {
            continue;
        };
        let Some(read) = channel.open(sealed, &mut plain) else {
            continue;
        };
        heard = Instant::now();
        match control.heard(&plain[..read]) {
            Some(Message::AskPassword) => {
                say(status, "password");
                password.ask(passwords);
            }
            Some(Message::WrongPassword { left }) => {
                if status {
                    say(status, &format!("wrong {left}"));
                } else {
                    eprintln!("Wrong password, {left} tries left.");
                }
                password.ask(passwords);
            }
            Some(Message::AskingAtPc) => {
                say(status, "asking");
                asked_at_pc = true;
            }
            Some(Message::Accepted(accepted)) => return Ok(accepted),
            Some(Message::Bye(why)) => return Err(ConnectError::Bye(why)),
            _ => {}
        }
    }
}

pub(super) struct Reaching<'a> {
    pub(super) cli: &'a ConnectArgs,
    pub(super) socket: &'a UdpSocket,
    pub(super) identity: &'a Identity,
    pub(super) panel: &'a Panel,
    pub(super) lines: Option<&'a Receiver<Command>>,
}

pub(super) struct Reached {
    pub(super) way: Way,
    pub(super) machine: Machine,
    pub(super) accepted: wire::Accepted,
    pub(super) control: Control,
    pub(super) millihertz: u32,
    pub(super) parts: &'static [(u32, u32)],
}

impl Reaching<'_> {
    pub(super) fn reach(&self, meanwhile: Meanwhile) -> Result<Reached, ConnectError> {
        let cli = self.cli;
        let pc = match &cli.address {
            Some(named) => net::peer_addr(self.socket, address_of(named, net::PORT)?),
            None => wait_for_knock(self.socket, CONNECT_PATIENCE)?,
        };
        tracing::info!("connecting to {pc}");
        let mut early_password = None;
        let (channel, mut machine) = shake_hands(
            self.socket,
            pc,
            self.identity,
            self.lines,
            &mut early_password,
            meanwhile,
        )?;
        let mut control = Control::default();
        let millihertz = cli
            .millihertz
            .unwrap_or(self.panel.millihertz)
            .clamp(1000, self.panel.millihertz.max(1000));
        let parts = cli.size.parts();
        let asking = Asking {
            turn: cli.turn.unwrap_or(self.panel.turn),
            wanted: self.panel.wanted(parts[0], millihertz),
            quality: cli.quality,
        };
        let passwords = self.lines.map_or(Passwords::Terminal, Passwords::Lines);
        let accepted = get_accepted(
            (self.socket, pc, &channel),
            &mut control,
            asking,
            (cli.status, passwords),
            early_password,
            meanwhile,
        )?;
        say(
            cli.status,
            if accepted.qualities {
                "qualities 2"
            } else {
                "qualities 1"
            },
        );
        if machine.qualities != Some(accepted.qualities) {
            machine.qualities = Some(accepted.qualities);
            if let Err(error) = machine.keep() {
                tracing::warn!("what {} offers is not kept: {error}", machine.name);
            }
        }
        if turn_from_degrees(accepted.turn) != Some(asking.turn) {
            tracing::info!("the PC codes pictures in its display's rows: they are turned here");
        }
        tracing::info!(
            "pictures of {}x{}, {} a second",
            accepted.width,
            accepted.height,
            accepted.rate
        );
        say(cli.status, "playing");
        Ok(Reached {
            way: Way {
                pc,
                channel: Arc::new(channel),
            },
            machine,
            accepted,
            control,
            millihertz,
            parts,
        })
    }
}

#[cfg(test)]
mod tests;
