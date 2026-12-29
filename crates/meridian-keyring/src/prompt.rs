//! Secret Service prompts: what a client asked for that needs the user,
//! done through the system prompter once the client calls Prompt, and
//! answered with Completed.

use meridian_locale::tr;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use zbus::OwnedVariant;

use crate::{
    keyring::{self, Keyring, KeyringError},
    prompter::{Prompter, Reply, Stopper, Text},
    service::{self, ChangeError, DEFAULT_ALIAS, Daemon, LOGIN_ID, PROMPT, ROOT},
    sessions::owned,
    sys::Locked,
    unlocking::LOGIN_LABEL,
};

const SECRET_SERVICE: &str = "org.freedesktop.Secret.Service";

pub enum Action {
    /// Unlock these keyrings; `objects` are the paths the client named.
    Unlock {
        ids: Vec<String>,
        objects: Vec<String>,
    },
    Create {
        label: String,
        alias: String,
    },
    ChangePassword {
        id: String,
    },
}

pub struct Prompt {
    pub path: String,
    pub sender: String,
    action: Action,
    started: Cell<bool>,
    done: Cell<bool>,
    stopper: RefCell<Option<Stopper>>,
}

impl Prompt {
    pub fn new(path: String, sender: String, action: Action) -> Rc<Self> {
        Rc::new(Self {
            path,
            sender,
            action,
            started: Cell::default(),
            done: Cell::default(),
            stopper: RefCell::default(),
        })
    }

    /// Starts asking the user, once. The client's window id is of no use
    /// to a prompt over everything.
    pub fn start(self: &Rc<Self>, daemon: &Rc<Daemon>) {
        if self.started.replace(true) {
            return;
        }
        let (prompt, daemon) = (Rc::clone(self), Rc::clone(daemon));
        meridian_loop::spawn(async move {
            let result = prompt.run(&daemon).await;
            prompt.complete(&daemon, result);
        });
    }

    async fn run(&self, daemon: &Rc<Daemon>) -> Option<OwnedVariant> {
        let mut prompter = match Prompter::begin_cancellable(
            daemon,
            daemon.fresh_number(),
            &self.stopper,
            &self.done,
        )
        .await
        {
            Ok(prompter) => prompter,
            Err(error) => {
                self.stopper.replace(None);
                tracing::warn!("cannot ask the user: {error}");
                return None;
            }
        };
        if self.done.get() {
            self.stopper.replace(None);
            return None;
        }
        let result = match &self.action {
            Action::Unlock { ids, objects } => unlock(daemon, &mut prompter, ids, objects).await,
            Action::Create { label, alias } => create(daemon, &mut prompter, label, alias).await,
            Action::ChangePassword { id } => change_password(daemon, &mut prompter, id).await,
        };
        prompter.stop();
        self.stopper.replace(None);
        result
    }

    pub fn dismiss(&self, daemon: &Daemon) {
        if let Some(stopper) = self.stopper.take() {
            stopper.stop();
        }
        self.complete(daemon, None);
    }

    /// Answers the client: `result` when done, dismissed without one.
    pub fn complete(&self, daemon: &Daemon, result: Option<OwnedVariant>) {
        if self.done.replace(true) {
            return;
        }
        let dismissed = result.is_none();
        // Clients check the result's type even when dismissed.
        let result = result.unwrap_or_else(|| match &self.action {
            Action::Unlock { .. } => owned(service::object_paths(Vec::new())),
            Action::Create { .. } => owned(service::object_path("/")),
            Action::ChangePassword { .. } => owned(""),
        });
        daemon.outbox.signal_to(
            Some(&self.sender),
            &self.path,
            PROMPT,
            "Completed",
            &(dismissed, result),
        );
        daemon.drop_prompt(&self.path);
    }
}

fn label_of(daemon: &Daemon, id: &str) -> String {
    daemon
        .with_keyring(id, |keyring| keyring.label().to_owned())
        .unwrap_or_default()
}

async fn unlock(
    daemon: &Rc<Daemon>,
    prompter: &mut Prompter,
    ids: &[String],
    objects: &[String],
) -> Option<OwnedVariant> {
    for id in ids {
        let mut warning = String::new();
        while daemon.with_keyring(id, keyring::Keyring::is_locked)? {
            let previous = id == LOGIN_ID && daemon.login_password.borrow().is_some();
            let text = unlock_text(&label_of(daemon, id), id == LOGIN_ID, previous, warning);
            let password = match prompter.password(&text).await.ok()? {
                Reply::Yes {
                    password: Some(password),
                    ..
                } => password,
                Reply::Other if previous => {
                    warning = match start_over(daemon).await {
                        Ok(()) => break,
                        Err(ChangeError::NoLoginPassword) => {
                            tr!("there-is-no-login-password-to")
                        }
                        Err(error) => error.to_string(),
                    };
                    continue;
                }
                _ => return None,
            };
            meridian_loop::sleep(daemon.backoff(id)).await;
            warning = match daemon.unlock_keyring(id, password).await {
                Ok(()) => {
                    if previous {
                        let current = daemon
                            .login_password
                            .borrow()
                            .as_deref()
                            .and_then(|bytes| Locked::try_from_slice(bytes).ok());
                        if let Some(current) = current {
                            match daemon.rewrap(LOGIN_ID, current).await {
                                Ok(()) => {
                                    daemon.login_password.take();
                                }
                                Err(error) => {
                                    tracing::warn!("cannot wrap the login keyring anew: {error}");
                                }
                            }
                        }
                    }
                    break;
                }
                Err(KeyringError::WrongPassword) => tr!("that-password-did-not-unlock-it"),
                Err(error) => error.to_string(),
            };
        }
    }
    let unlocked: Vec<String> = objects
        .iter()
        .filter(|path| {
            daemon.resolve(path).and_then(|target| match target {
                service::Target::Collection(id) | service::Target::Item(id, _) => {
                    daemon.with_keyring(&id, keyring::Keyring::is_locked)
                }
            }) == Some(false)
        })
        .cloned()
        .collect();
    Some(owned(service::object_paths(unlocked)))
}

fn unlock_text(label: &str, login: bool, previous: bool, warning: String) -> Text {
    let (message, description) = match (login, previous) {
        (true, true) => (
            tr!("unlock-your-login-keyring"),
            tr!("it-is-still-locked-with-your"),
        ),
        (true, false) => (
            tr!("unlock-your-login-keyring"),
            tr!("an-app-wants-to-use-your"),
        ),
        (false, _) => (
            tr!("unlock-the-keyring-label", label = label),
            tr!("an-app-wants-to-use-this"),
        ),
    };
    Text {
        title: tr!("unlock-keyring"),
        message,
        description,
        warning,
        continue_label: tr!("unlock"),
        other_label: if previous {
            tr!("start-over")
        } else {
            String::new()
        },
        ..Text::default()
    }
}

async fn start_over(daemon: &Rc<Daemon>) -> Result<(), ChangeError> {
    start_over_with(daemon, async |replacement| {
        daemon.store.save_off_thread(replacement).await
    })
    .await
}

async fn start_over_with(
    daemon: &Rc<Daemon>,
    save: impl AsyncFnOnce(&Keyring) -> std::io::Result<()>,
) -> Result<(), ChangeError> {
    let password = {
        let kept = daemon.login_password.borrow();
        let Some(kept) = kept.as_deref() else {
            return Err(ChangeError::NoLoginPassword);
        };
        Locked::try_from_slice(kept).map_err(|_| ChangeError::Derivation)?
    };
    let path = daemon.store.path(LOGIN_ID);
    let replacement = meridian_loop::off_thread(move || {
        Keyring::create(LOGIN_ID.to_owned(), path, LOGIN_LABEL.to_owned(), &password)
    })
    .await
    .map_err(|_| ChangeError::Derivation)??;
    let removed = {
        let mut keyrings = daemon.keyrings.borrow_mut();
        let at = keyrings.iter().position(|keyring| keyring.id() == LOGIN_ID);
        at.map(|at| keyrings.remove(at))
    };
    let Some(reserved) = daemon.reserve_keyring(LOGIN_ID) else {
        daemon.keyrings.borrow_mut().extend(removed);
        return Err(ChangeError::Exists(LOGIN_ID.to_owned()));
    };
    let aside = match &removed {
        Some(old) => match daemon.store.set_aside(old) {
            Ok(aside) => {
                tracing::info!("the old login keyring is kept as {}", aside.display());
                old.file().map(|original| (aside, original.to_path_buf()))
            }
            Err(error) => {
                drop(reserved);
                daemon.keyrings.borrow_mut().extend(removed);
                return Err(ChangeError::SetAside(error));
            }
        },
        None => None,
    };
    if let Err(error) = save(&replacement).await {
        drop(reserved);
        if let Some((aside, original)) = aside
            && let Err(restore_error) = daemon.store.restore_aside(&aside, &original)
        {
            tracing::warn!("cannot restore old login keyring: {restore_error}");
        }
        daemon.keyrings.borrow_mut().extend(removed);
        daemon.sync_objects();
        return Err(ChangeError::Save(error));
    }
    drop(reserved);
    daemon.login_password.take();
    if removed.is_some() {
        daemon.emit(
            ROOT,
            SECRET_SERVICE,
            "CollectionDeleted",
            &(service::object_path(&service::collection_path(LOGIN_ID)),),
        );
    }
    daemon.add_keyring(replacement);
    daemon.set_alias(DEFAULT_ALIAS, Some(LOGIN_ID))
}

fn create_copy(login: bool, label: &str) -> (String, String) {
    if login {
        (
            tr!("choose-a-password-for-your-login"),
            tr!("use-your-login-password-and-it"),
        )
    } else {
        (
            tr!("choose-a-password-for-label", label = label),
            tr!("an-app-wants-to-keep-passwords"),
        )
    }
}

fn next_create_id(daemon: &Daemon, login: bool, label: &str) -> Option<String> {
    if login {
        return (!daemon.has_or_creating_keyring(LOGIN_ID)).then(|| LOGIN_ID.to_owned());
    }
    Some(
        daemon
            .store
            .fresh_id(label, |id| daemon.has_or_creating_keyring(id)),
    )
}

async fn create(
    daemon: &Rc<Daemon>,
    prompter: &mut Prompter,
    label: &str,
    alias: &str,
) -> Option<OwnedVariant> {
    let login = alias == DEFAULT_ALIAS && !daemon.has_or_creating_keyring(LOGIN_ID);
    let label = match (login, label.is_empty()) {
        (true, _) => LOGIN_LABEL.to_owned(),
        (false, true) => tr!("keyring"),
        (false, false) => label.to_owned(),
    };
    let (message, description) = create_copy(login, &label);
    let mut warning = String::new();
    loop {
        let text = Text {
            title: tr!("new-keyring"),
            message: message.clone(),
            description: description.clone(),
            warning,
            continue_label: tr!("create"),
            new_password: true,
            ..Text::default()
        };
        let Reply::Yes {
            password: Some(password),
            ..
        } = prompter.password(&text).await.ok()?
        else {
            return None;
        };
        if password.is_empty() {
            warning = tr!("a-keyring-needs-a-password");
            continue;
        }
        let id = next_create_id(daemon, login, &label)?;
        match daemon
            .create_keyring(id.clone(), label.clone(), password)
            .await
        {
            Ok(()) => {
                if !alias.is_empty()
                    && let Err(error) = daemon.set_alias(alias, Some(&id))
                {
                    tracing::warn!("{error}");
                }
                return Some(owned(service::object_path(&service::collection_path(&id))));
            }
            Err(ChangeError::Exists(_)) if login => return None,
            Err(error) => warning = error.to_string(),
        }
    }
}

async fn change_password(
    daemon: &Rc<Daemon>,
    prompter: &mut Prompter,
    id: &str,
) -> Option<OwnedVariant> {
    let label = label_of(daemon, id);
    let message = tr!("change-the-password-of-label", label = &label);
    let mut warning = String::new();
    loop {
        let text = Text {
            title: tr!("change-keyring-password"),
            message: message.clone(),
            description: tr!("enter-its-password-as-it-is"),
            warning,
            continue_label: tr!("continue"),
            ..Text::default()
        };
        let Reply::Yes {
            password: Some(password),
            ..
        } = prompter.password(&text).await.ok()?
        else {
            return None;
        };
        meridian_loop::sleep(daemon.backoff(id)).await;
        warning = match daemon.check_password(id, password).await {
            Ok(()) => break,
            Err(KeyringError::WrongPassword) => tr!("that-is-not-its-password"),
            Err(error) => error.to_string(),
        };
    }
    let description = if id == LOGIN_ID {
        tr!("your-login-keyring-opens-by-itself")
    } else {
        String::new()
    };
    let mut warning = String::new();
    loop {
        let text = Text {
            title: tr!("change-keyring-password"),
            message: message.clone(),
            description: description.clone(),
            warning,
            continue_label: tr!("change"),
            new_password: true,
            ..Text::default()
        };
        let Reply::Yes {
            password: Some(password),
            ..
        } = prompter.password(&text).await.ok()?
        else {
            return None;
        };
        if password.is_empty() {
            warning = tr!("a-keyring-needs-a-password");
            continue;
        }
        match daemon.rewrap(id, password).await {
            Ok(()) => return Some(owned("")),
            Err(error) => warning = error.to_string(),
        }
    }
}

#[cfg(test)]
mod tests;
