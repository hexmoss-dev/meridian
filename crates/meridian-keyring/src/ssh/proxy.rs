use std::{
    io,
    os::unix::net::{UnixListener, UnixStream},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

use futures_channel::mpsc::UnboundedSender;
use zeroize::Zeroizing;

use crate::agent;

use super::keys::keys;

pub(super) const MAX_CLIENTS: usize = 64;
const AGENT_WITHIN: Duration = Duration::from_mins(5);
// Bounds stalled or abandoned SSH clients so stuck peers cannot hold all
// proxy worker threads indefinitely.
const CLIENT_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
const CLIENT_FRAME_TIMEOUT: Duration = Duration::from_secs(2);
const CLIENT_WRITE_TIMEOUT: Duration = Duration::from_secs(5);

pub(super) fn read_client_message(
    client: &mut UnixStream,
    idle_timeout: Duration,
    frame_timeout: Duration,
) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    client.set_read_timeout(Some(idle_timeout))?;
    let mut length = [0u8; 4];
    loop {
        match io::Read::read(client, &mut length[..1]) {
            Ok(0) => return Ok(None),
            Ok(_) => break,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    client.set_read_timeout(Some(frame_timeout))?;
    io::Read::read_exact(client, &mut length[1..])?;
    let length = u32::from_be_bytes(length) as usize;
    if length == 0 || length > agent::MAX_MESSAGE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("an agent message of {length} bytes"),
        ));
    }
    let mut message = Zeroizing::new(vec![0; length]);
    io::Read::read_exact(client, &mut message)?;
    Ok(Some(message))
}

pub(super) fn exchange(agent: &mut UnixStream, message: &[u8]) -> io::Result<Zeroizing<Vec<u8>>> {
    agent::write_message(agent, message)?;
    agent::read_message(agent)?.ok_or_else(|| io::ErrorKind::UnexpectedEof.into())
}

fn allowed(stream: &UnixStream) -> bool {
    rustix::net::sockopt::socket_peercred(stream)
        .is_ok_and(|peer| peer.uid == rustix::process::getuid() || peer.uid.is_root())
}

pub(super) fn admit(clients: &AtomicUsize, allowed: bool) -> bool {
    if !allowed {
        tracing::warn!("an ssh client of another user refused");
        return false;
    }
    let mut count = clients.load(Ordering::SeqCst);
    loop {
        if count >= MAX_CLIENTS {
            return false;
        }
        match clients.compare_exchange_weak(count, count + 1, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) => return true,
            Err(current) => count = current,
        }
    }
}

pub(super) enum Need {
    Agent(mpsc::SyncSender<bool>),
    Load(Vec<u8>, mpsc::SyncSender<()>),
}

#[derive(Clone)]
pub(super) struct Proxy {
    pub(super) agent: PathBuf,
    pub(super) keys: PathBuf,
    pub(super) needs: UnboundedSender<Need>,
    pub(super) clients: Arc<AtomicUsize>,
}

impl Proxy {
    pub(super) fn accept(&self, listener: &UnixListener) {
        for stream in listener.incoming() {
            let Ok(stream) = stream else {
                thread::sleep(Duration::from_millis(100));
                continue;
            };
            if !admit(&self.clients, allowed(&stream)) {
                continue;
            }
            let proxy = self.clone();
            let spawned = thread::Builder::new()
                .name("ssh client".to_owned())
                .spawn(move || {
                    proxy.serve(stream);
                    proxy.clients.fetch_sub(1, Ordering::SeqCst);
                });
            if spawned.is_err() {
                self.clients.fetch_sub(1, Ordering::SeqCst);
            }
        }
    }

    fn serve(&self, mut client: UnixStream) {
        if client
            .set_write_timeout(Some(CLIENT_WRITE_TIMEOUT))
            .is_err()
        {
            return;
        }
        let Some(mut agent) = self.connect() else {
            return;
        };
        while let Ok(Some(message)) =
            read_client_message(&mut client, CLIENT_IDLE_TIMEOUT, CLIENT_FRAME_TIMEOUT)
        {
            let reply = match message[0] {
                agent::REQUEST_IDENTITIES => self.identities(&mut agent, &message),
                agent::SIGN_REQUEST => {
                    self.load_for(&mut agent, &message);
                    exchange(&mut agent, &message)
                }
                _ => exchange(&mut agent, &message),
            };
            let Ok(reply) = reply else {
                let _ = agent::write_message(&mut client, &[agent::FAILURE]);
                return;
            };
            if agent::write_message(&mut client, &reply).is_err() {
                return;
            }
        }
    }

    fn connect(&self) -> Option<UnixStream> {
        let agent = if let Ok(agent) = UnixStream::connect(&self.agent) {
            agent
        } else {
            let (done, started) = mpsc::sync_channel(1);
            self.needs.unbounded_send(Need::Agent(done)).ok()?;
            started.recv().ok().filter(|&started| started)?;
            UnixStream::connect(&self.agent).ok()?
        };
        agent.set_read_timeout(Some(AGENT_WITHIN)).ok()?;
        Some(agent)
    }

    fn identities(&self, agent: &mut UnixStream, message: &[u8]) -> io::Result<Zeroizing<Vec<u8>>> {
        let answer = exchange(agent, message)?;
        let Some(identities) = agent::parse_identities(&answer) else {
            return Ok(answer);
        };
        let merged = agent::merge_identities(
            identities,
            keys(&self.keys).into_iter().map(|key| key.identity),
        );
        Ok(Zeroizing::new(agent::identities_answer(&merged)))
    }

    fn load_for(&self, agent: &mut UnixStream, message: &[u8]) {
        let Some(blob) = agent::signing_key(message) else {
            return;
        };
        let held = exchange(agent, &[agent::REQUEST_IDENTITIES])
            .ok()
            .and_then(|answer| agent::parse_identities(&answer))
            .is_some_and(|identities| identities.iter().any(|identity| identity.blob == blob));
        if held || !keys(&self.keys).iter().any(|key| key.identity.blob == blob) {
            return;
        }
        let (done, loaded) = mpsc::sync_channel(1);
        if self
            .needs
            .unbounded_send(Need::Load(blob.to_vec(), done))
            .is_ok()
        {
            let _ = loaded.recv();
        }
    }
}
