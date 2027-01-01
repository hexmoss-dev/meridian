//! The session's ssh agent: a proxy on `$XDG_RUNTIME_DIR/meridian/keyring/ssh`
//! in front of a private OpenSSH agent, which does all the key crypto. It
//! offers every key in `~/.ssh` with a `.pub` beside it, read from the
//! `.pub`. The first time ssh signs with one, ssh-add loads it into the
//! agent, its passphrase asked through the prompter, or taken from the
//! login keyring when the user chose to keep it there.
//!
//! Each ssh client is served on a thread of its own, plain blocking reads
//! and writes; what needs the user or the keyrings goes to the main loop.

mod keys;
mod proxy;

pub use self::keys::{KEYRING, KEYRING_PATH, Key, SCHEMA, held, keys};

#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{
    cell::{Cell, RefCell},
    ffi::OsStr,
    io,
    os::{
        fd::{AsFd, OwnedFd},
        unix::{
            net::{UnixListener, UnixStream},
            process::CommandExt,
        },
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    rc::{Rc, Weak},
    sync::Arc,
    thread,
    time::Duration,
};

use futures_channel::mpsc::unbounded;
use futures_util::{StreamExt, lock::Mutex};
use meridian_locale::tr;

#[cfg(test)]
use self::keys::{MAX_CONCURRENT_SSH_CALLS, MAX_PUBLIC_KEY, SshCallGuard};
use self::keys::{export_keys, keep_passphrase, kept_passphrase, key_to_load};
#[cfg(test)]
use self::proxy::{MAX_CLIENTS, admit, read_client_message};
use self::proxy::{Need, Proxy};
#[cfg(test)]
use crate::agent::{self, Identity};
use crate::{
    askpass, control,
    keyring::Keyring,
    prompter::{Prompter, Reply, Stopper, Text},
    service::{Daemon, LOGIN_ID},
    sys::Locked,
};

pub fn socket_path(runtime: &Path) -> PathBuf {
    runtime.join("meridian").join("keyring").join("ssh")
}

struct Load {
    pid: i32,
    key: Key,
    tried_kept: bool,
    gave_kept: bool,
    typed: Option<Locked>,
    keep: bool,
    prompter: Option<Prompter>,
    asking: Option<Stopper>,
}

// Caps concurrent askpass socket workers so stalled peers cannot exhaust the pool.
const MAX_ASKPASS: usize = 8;

struct AskpassSlot(Rc<Ssh>);

impl AskpassSlot {
    fn acquire(ssh: &Rc<Ssh>) -> Option<Self> {
        let active = ssh.askpass_active.get();
        if active >= MAX_ASKPASS {
            return None;
        }
        ssh.askpass_active.set(active + 1);
        Some(Self(Rc::clone(ssh)))
    }
}

impl Drop for AskpassSlot {
    fn drop(&mut self) {
        self.0
            .askpass_active
            .set(self.0.askpass_active.get().saturating_sub(1));
    }
}

pub struct Ssh {
    daemon: Weak<Daemon>,
    agent_socket: PathBuf,
    askpass_socket: PathBuf,
    keys: PathBuf,
    agent: RefCell<Option<Child>>,
    starting_agent: Mutex<()>,
    load: RefCell<Option<Load>>,
    loading: Mutex<()>,
    askpass_active: Cell<usize>,
    _askpass: UnixListener,
}

impl Ssh {
    /// Serves ssh on the socket systemd `passed` in, or else at its place
    /// in `runtime`, with the keys in `keys`.
    pub fn start(
        daemon: &Rc<Daemon>,
        runtime: &Path,
        keys: PathBuf,
        passed: Option<OwnedFd>,
    ) -> io::Result<Rc<Self>> {
        let listener = match passed {
            Some(socket) => UnixListener::from(socket),
            None => control::bind(&socket_path(runtime))?,
        };
        let directory = runtime.join("meridian").join("keyring");
        let askpass_socket = directory.join("askpass");
        let askpass = control::bind(&askpass_socket)?;
        askpass.set_nonblocking(true)?;
        let accepting = askpass.try_clone()?;
        let agent_socket = directory.join("agent");
        export_keys(daemon, &keys, &agent_socket);
        let ssh = Rc::new(Self {
            daemon: Rc::downgrade(daemon),
            agent_socket: agent_socket.clone(),
            askpass_socket,
            keys: keys.clone(),
            agent: RefCell::default(),
            starting_agent: Mutex::new(()),
            load: RefCell::default(),
            loading: Mutex::new(()),
            askpass_active: Cell::new(0),
            _askpass: askpass,
        });
        let weak = Rc::downgrade(&ssh);
        meridian_loop::readable(accepting.as_fd().try_clone_to_owned()?, move || {
            let Some(ssh) = weak.upgrade() else {
                return false;
            };
            while let Ok((stream, _)) = accepting.accept() {
                ssh.take_askpass(stream);
            }
            true
        })?
        .keep();
        let (needs, mut heard) = unbounded();
        let weak = Rc::downgrade(&ssh);
        meridian_loop::spawn(async move {
            while let Some(need) = heard.next().await {
                let Some(ssh) = weak.upgrade() else {
                    break;
                };
                meridian_loop::spawn(async move { ssh.meet(need).await });
            }
        });
        let proxy = Proxy {
            agent: agent_socket,
            keys,
            needs,
            clients: Arc::default(),
        };
        thread::Builder::new()
            .name("ssh".to_owned())
            .spawn(move || proxy.accept(&listener))?;
        Ok(ssh)
    }

    async fn meet(self: Rc<Self>, need: Need) {
        match need {
            Need::Agent(done) => {
                let _ = done.send(self.run_agent().await);
            }
            Need::Load(blob, done) => {
                self.load(&blob).await;
                let _ = done.send(());
            }
        }
    }

    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        meridian_loop::unblock_signals(&mut command);
        die_with_parent(&mut command);
        for name in ["LISTEN_PID", "LISTEN_FDS", "LISTEN_FDNAMES"]
            .into_iter()
            .chain(meridian_watchdog::VARIABLES)
        {
            command.env_remove(name);
        }
        command
            .env("SSH_AUTH_SOCK", &self.agent_socket)
            .env("SSH_ASKPASS", askpass_program())
            .env("SSH_ASKPASS_REQUIRE", "force")
            .env(askpass::VARIABLE, &self.askpass_socket)
            .stdin(Stdio::null())
            .stdout(Stdio::null());
        command
    }

    async fn run_agent(&self) -> bool {
        let _turn = self.starting_agent.lock().await;
        if UnixStream::connect(&self.agent_socket).is_ok() {
            return true;
        }
        if let Some(mut agent) = self.agent.take() {
            end(&mut agent);
        }
        let _ = std::fs::remove_file(&self.agent_socket);
        let spawned = self
            .command("ssh-agent")
            .stderr(Stdio::null())
            .args([
                OsStr::new("-D"),
                OsStr::new("-a"),
                self.agent_socket.as_os_str(),
            ])
            .spawn();
        match spawned {
            Ok(agent) => {
                self.agent.replace(Some(agent));
            }
            Err(error) => {
                tracing::warn!("cannot start ssh-agent: {error}");
                return false;
            }
        }
        for _ in 0..100 {
            if UnixStream::connect(&self.agent_socket).is_ok() {
                return true;
            }
            meridian_loop::sleep(Duration::from_millis(20)).await;
        }
        tracing::warn!(
            "ssh-agent did not listen at {}",
            self.agent_socket.display()
        );
        false
    }

    async fn load(self: &Rc<Self>, blob: &[u8]) {
        let _turn = self.loading.lock().await;
        let (agent_socket, keys_dir, blob) =
            (self.agent_socket.clone(), self.keys.clone(), blob.to_vec());
        let Some(key) =
            meridian_loop::off_thread(move || key_to_load(&agent_socket, &keys_dir, &blob))
                .await
                .ok()
                .flatten()
        else {
            return;
        };
        let spawned = self
            .command("ssh-add")
            .stderr(Stdio::piped())
            .arg(&key.path)
            .spawn();
        let mut process = match spawned {
            Ok(process) => process,
            Err(error) => {
                tracing::warn!("cannot run ssh-add: {error}");
                return;
            }
        };
        let Ok(pid) = i32::try_from(process.id()) else {
            end(&mut process);
            return;
        };
        self.load.replace(Some(Load {
            pid,
            key,
            tried_kept: false,
            gave_kept: false,
            typed: None,
            keep: false,
            prompter: None,
            asking: None,
        }));
        let output = meridian_loop::off_thread(move || process.wait_with_output()).await;
        let Some(load) = self.load.take() else {
            return;
        };
        // Ended with a prompt still up, its askpass tired of waiting for
        // the user: the card must not stay, holding the screen.
        if let Some(asking) = &load.asking {
            asking.stop();
        }
        let output = match output {
            Ok(Ok(output)) => output,
            Ok(Err(error)) => {
                tracing::warn!("ssh-add did not end: {error}");
                return;
            }
            Err(_) => return,
        };
        if !output.status.success() {
            let errors = String::from_utf8_lossy(&output.stderr);
            tracing::info!("{} not loaded: {}", load.key.path.display(), errors.trim());
            return;
        }
        if let Some(daemon) = self.daemon.upgrade() {
            daemon
                .outbox
                .signal(KEYRING_PATH, KEYRING, "SshKeysChanged", &());
        }
        if load.keep
            && let Some(passphrase) = &load.typed
            && let Some(daemon) = self.daemon.upgrade()
        {
            keep_passphrase(&daemon, &load.key, passphrase);
        }
    }

    fn take_askpass(self: &Rc<Self>, mut stream: UnixStream) {
        let Ok(peer) = rustix::net::sockopt::socket_peercred(&stream) else {
            return;
        };
        let parent = parent_of(rustix::process::Pid::as_raw(Some(peer.pid)));
        let for_load = self
            .load
            .borrow()
            .as_ref()
            .is_some_and(|load| Some(load.pid) == parent);
        let for_agent = self
            .agent
            .borrow()
            .as_ref()
            .and_then(|agent| i32::try_from(agent.id()).ok())
            .is_some_and(|pid| Some(pid) == parent);
        if peer.uid != rustix::process::getuid() || !(for_load || for_agent) {
            tracing::warn!("an askpass not run by the daemon's ssh-add or agent");
            let _ = stream.set_nonblocking(true);
            let _ = io::Write::write_all(&mut stream, &askpass::encode_answer(None));
            return;
        }
        let Some(slot) = AskpassSlot::acquire(self) else {
            tracing::warn!("too many concurrent askpass requests");
            return;
        };
        let ssh = Rc::clone(self);
        meridian_loop::spawn(async move {
            let _slot = slot;
            let read = meridian_loop::off_thread(move || {
                let question = stream
                    .set_nonblocking(false)
                    .and_then(|()| stream.set_read_timeout(Some(Duration::from_secs(2))))
                    .and_then(|()| stream.set_write_timeout(Some(Duration::from_secs(2))))
                    .map_err(askpass::QuestionError::Read)
                    .and_then(|()| askpass::read_question(&mut stream));
                (question, stream)
            })
            .await;
            let Ok((question, mut stream)) = read else {
                return;
            };
            let question = match question {
                Ok(question) => question,
                Err(error) => {
                    tracing::warn!("an askpass request did not read: {error}");
                    return;
                }
            };
            let answer = if for_load {
                ssh.passphrase(&question).await
            } else {
                confirm(&ssh.daemon, &question).await
            };
            let answer = askpass::encode_answer(answer.as_deref());
            let _ =
                meridian_loop::off_thread(move || io::Write::write_all(&mut stream, &answer)).await;
        });
    }

    async fn passphrase(&self, question: &askpass::Question) -> Option<Locked> {
        let daemon = self.daemon.upgrade()?;
        let again = question.prompt.starts_with("Bad passphrase");
        let (pid, key, try_kept, gave_kept, prompter) = {
            let mut load = self.load.borrow_mut();
            let load = load.as_mut()?;
            let try_kept = !load.tried_kept;
            load.tried_kept = true;
            (
                load.pid,
                load.key.clone(),
                try_kept,
                load.gave_kept,
                load.prompter.take(),
            )
        };
        if try_kept && let Some(kept) = kept_passphrase(&daemon, &key) {
            if let Some(load) = self.load.borrow_mut().as_mut() {
                load.gave_kept = true;
            }
            return Some(kept);
        }
        let mut prompter = match prompter {
            Some(prompter) => prompter,
            None => match Prompter::begin(&daemon, daemon.fresh_number()).await {
                Ok(prompter) => prompter,
                Err(error) => {
                    tracing::warn!("cannot ask for the passphrase: {error}");
                    return None;
                }
            },
        };
        // The load may have ended, and another begun, while the prompter
        // was busy.
        self.load
            .borrow_mut()
            .as_mut()
            .filter(|load| load.pid == pid)?
            .asking = Some(prompter.stopper());
        let keepable = daemon.with_keyring(LOGIN_ID, Keyring::is_locked) == Some(false);
        let warning = match (again, gave_kept) {
            (true, true) => tr!("the-passphrase-kept-for-this-key"),
            (true, false) => tr!("that-passphrase-did-not-unlock-it"),
            (false, _) => String::new(),
        };
        let text = Text {
            title: tr!("unlock-ssh-key"),
            message: tr!("unlock-the-ssh-key-name", name = &key.name()),
            description: tr!("ssh-wants-to-use-this-key"),
            warning,
            continue_label: tr!("unlock"),
            choice_label: if keepable {
                tr!("remember-the-passphrase")
            } else {
                String::new()
            },
            ..Text::default()
        };
        let answer = match prompter.password(&text).await {
            Ok(Reply::Yes {
                password: Some(password),
                choice,
            }) => Some((password, choice && keepable)),
            _ => None,
        };
        let mut load = self.load.borrow_mut();
        let load = load.as_mut().filter(|load| load.pid == pid)?;
        load.asking = None;
        load.gave_kept = false;
        load.prompter = Some(prompter);
        if let Some((password, keep)) = &answer {
            load.typed = Some(Locked::from_slice(password));
            load.keep = *keep;
        }
        answer.map(|(password, _)| password)
    }
}

impl Drop for Ssh {
    fn drop(&mut self) {
        if let Some(mut agent) = self.agent.take() {
            end(&mut agent);
        }
        if let Some(daemon) = self.daemon.upgrade() {
            daemon.take_object(KEYRING_PATH);
        }
    }
}

#[expect(unsafe_code, reason = "pre_exec runs between fork and exec")]
fn die_with_parent(command: &mut Command) {
    // SAFETY: the closure makes one system call, which allocates nothing and
    // takes no lock, as is all a child may do before exec.
    unsafe {
        command.pre_exec(|| {
            let _ = rustix::process::set_parent_process_death_signal(Some(
                rustix::process::Signal::TERM,
            ));
            Ok(())
        });
    }
}

fn end(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

async fn confirm(daemon: &Weak<Daemon>, question: &askpass::Question) -> Option<Locked> {
    if question.kind == "none" {
        return Some(Locked::new(0));
    }
    let daemon = daemon.upgrade()?;
    let mut prompter = Prompter::begin(&daemon, daemon.fresh_number()).await.ok()?;
    let text = Text {
        title: tr!("use-ssh-key"),
        message: tr!("allow-use-of-an-ssh-key"),
        description: question.prompt.clone(),
        continue_label: tr!("allow"),
        cancel_label: tr!("deny"),
        ..Text::default()
    };
    let reply = prompter.confirm(&text).await;
    prompter.stop();
    matches!(reply, Ok(Reply::Yes { .. })).then(|| Locked::new(0))
}

fn askpass_program() -> PathBuf {
    let program = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("meridian-keyring"));
    // An upgrade replaces the file under a running daemon.
    match program
        .to_str()
        .and_then(|path| path.strip_suffix(" (deleted)"))
    {
        Some(path) => PathBuf::from(path),
        None => program,
    }
}

fn parent_of(pid: i32) -> Option<i32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The command name, in parentheses, may hold anything.
    let (_, rest) = stat.rsplit_once(')')?;
    rest.split_whitespace().nth(1)?.parse().ok()
}

#[cfg(test)]
mod tests;
