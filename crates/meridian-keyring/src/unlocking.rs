//! Unlocking, making and re-wrapping keyrings. The key derivation is slow
//! on purpose, so it runs on a thread of its own while the bus goes on.

use std::{rc::Rc, time::Duration};

use crate::{
    control::{self, Request},
    crypto::{Kdf, Key},
    format,
    keyring::{self, Keyring, KeyringError},
    service::{ChangeError, DEFAULT_ALIAS, Daemon, LOGIN_ID},
    sys::Locked,
};

// Each Argon2id KDF allocates significant RAM, so concurrent unlocks stay small.
const MAX_CONCURRENT_UNLOCKS: usize = 2;

struct UnlockSlot {
    daemon: Rc<Daemon>,
}

impl UnlockSlot {
    fn acquire(daemon: &Rc<Daemon>) -> Option<Self> {
        let active = daemon.unlocking.get();
        if active >= MAX_CONCURRENT_UNLOCKS {
            return None;
        }
        daemon.unlocking.set(active + 1);
        Some(Self {
            daemon: Rc::clone(daemon),
        })
    }
}

impl Drop for UnlockSlot {
    fn drop(&mut self) {
        self.daemon
            .unlocking
            .set(self.daemon.unlocking.get().saturating_sub(1));
    }
}

impl Daemon {
    /// Answers a request from the control socket.
    pub async fn control(self: &Rc<Self>, request: Request) -> u8 {
        let _turn = self.control_turn.lock().await;
        match request {
            Request::Start => control::DONE,
            Request::Login(password) => self.login(password, true).await,
            Request::Unlock(password) => self.login(password, false).await,
            Request::Change { old, new } => self.login_changed(old, new).await,
        }
    }

    async fn login(self: &Rc<Self>, password: Locked, at_login: bool) -> u8 {
        if password.is_empty() {
            return control::FAILED;
        }
        let Some(locked) = self.with_keyring(LOGIN_ID, Keyring::is_locked) else {
            if !at_login {
                return control::FAILED;
            }
            return match self
                .create_keyring(LOGIN_ID.to_owned(), LOGIN_LABEL.to_owned(), password)
                .await
            {
                Ok(()) => {
                    if self.alias(DEFAULT_ALIAS).is_none() {
                        let _ = self.set_alias(DEFAULT_ALIAS, Some(LOGIN_ID));
                    }
                    control::DONE
                }
                Err(error) => {
                    tracing::warn!("cannot make the login keyring: {error}");
                    control::FAILED
                }
            };
        };
        if !locked {
            return control::DONE;
        }
        if !at_login {
            let wait = self.backoff(LOGIN_ID);
            if !wait.is_zero() {
                meridian_loop::sleep(wait).await;
            }
            if !self
                .with_keyring(LOGIN_ID, Keyring::is_locked)
                .unwrap_or(false)
            {
                return control::DONE;
            }
        }
        let kept = at_login.then(|| Locked::from_slice(&password));
        match self.unlock_keyring(LOGIN_ID, password).await {
            Ok(()) => {
                self.login_password.replace(None);
                control::DONE
            }
            Err(KeyringError::WrongPassword) => {
                if kept.is_some() {
                    self.login_password.replace(kept);
                }
                control::WRONG_PASSWORD
            }
            Err(error) => {
                tracing::warn!("cannot unlock the login keyring: {error}");
                control::FAILED
            }
        }
    }

    async fn login_changed(self: &Rc<Self>, old: Locked, new: Locked) -> u8 {
        if new.is_empty() {
            return control::FAILED;
        }
        match self.with_keyring(LOGIN_ID, Keyring::is_locked) {
            None => return control::DONE,
            Some(true) => match self.unlock_keyring(LOGIN_ID, old).await {
                Ok(()) => {}
                Err(KeyringError::WrongPassword) => {
                    self.login_password.replace(Some(new));
                    return control::WRONG_PASSWORD;
                }
                Err(error) => {
                    tracing::warn!("cannot unlock the login keyring: {error}");
                    return control::FAILED;
                }
            },
            Some(false) => {
                if old.is_empty() {
                    return control::WRONG_PASSWORD;
                }
                match self.check_password(LOGIN_ID, old).await {
                    Ok(()) => {}
                    Err(KeyringError::WrongPassword) => return control::WRONG_PASSWORD,
                    Err(error) => {
                        tracing::warn!("cannot check the login keyring password: {error}");
                        return control::FAILED;
                    }
                }
            }
        }
        match self.rewrap(LOGIN_ID, new).await {
            Ok(()) => control::DONE,
            Err(error) => {
                tracing::warn!("cannot wrap the login keyring anew: {error}");
                control::FAILED
            }
        }
    }

    /// Opens keyring `id` with `password`. Nothing changes if it was
    /// unlocked meanwhile.
    pub async fn unlock_keyring(
        self: &Rc<Self>,
        id: &str,
        password: Locked,
    ) -> Result<(), KeyringError> {
        let _slot = UnlockSlot::acquire(self).ok_or(KeyringError::Locked)?;
        let file = self
            .with_keyring(id, |keyring| keyring.file().map(ToOwned::to_owned))
            .flatten()
            .ok_or(KeyringError::Locked)?;
        let opened = meridian_loop::off_thread(move || keyring::open(&file, &password))
            .await
            .map_err(|_| KeyringError::Locked)?;
        let (opened, rewrapped) = match opened {
            Ok(opened) => opened,
            Err(error) => {
                if matches!(error, KeyringError::WrongPassword) {
                    *self.failures.borrow_mut().entry(id.to_owned()).or_default() += 1;
                }
                return Err(error);
            }
        };
        self.failures.borrow_mut().remove(id);
        let applied = self
            .with_keyring_mut(id, |keyring| {
                if keyring.is_locked() {
                    keyring.unlocked(opened);
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
        if applied {
            if rewrapped {
                let _ = self.save(id);
            }
            self.sync_objects();
            self.collection_changed(id);
        }
        Ok(())
    }

    /// Whether `password` is keyring `id`'s, unlocking it if it was locked.
    pub async fn check_password(
        self: &Rc<Self>,
        id: &str,
        password: Locked,
    ) -> Result<(), KeyringError> {
        if self.with_keyring(id, Keyring::is_locked).unwrap_or(true) {
            return self.unlock_keyring(id, password).await;
        }
        let _slot = UnlockSlot::acquire(self).ok_or(KeyringError::Locked)?;
        let file = self
            .with_keyring(id, |keyring| keyring.file().map(ToOwned::to_owned))
            .flatten()
            .ok_or(KeyringError::Locked)?;
        let checked =
            meridian_loop::off_thread(move || keyring::open(&file, &password).map(|_| ()))
                .await
                .map_err(|_| KeyringError::Locked)?;
        match checked {
            Err(KeyringError::WrongPassword) => {
                *self.failures.borrow_mut().entry(id.to_owned()).or_default() += 1;
                Err(KeyringError::WrongPassword)
            }
            Err(error) => Err(error),
            Ok(()) => {
                self.failures.borrow_mut().remove(id);
                Ok(())
            }
        }
    }

    /// Makes keyring `id`, sealed under `password`, unlocked.
    pub async fn create_keyring(
        self: &Rc<Self>,
        id: String,
        label: String,
        password: Locked,
    ) -> Result<(), ChangeError> {
        let _slot = UnlockSlot::acquire(self).ok_or(ChangeError::Busy)?;
        let _reserved = self
            .reserve_keyring(&id)
            .ok_or_else(|| ChangeError::Exists(id.clone()))?;
        let path = self.store.path(&id);
        let keyring =
            meridian_loop::off_thread(move || Keyring::create(id, path, label, &password))
                .await
                .map_err(|_| ChangeError::Derivation)??;
        self.store.save(&keyring).map_err(ChangeError::Save)?;
        self.add_keyring(keyring);
        Ok(())
    }

    /// Wraps unlocked keyring `id`'s master key under `password` and saves
    /// it.
    pub async fn rewrap(self: &Rc<Self>, id: &str, password: Locked) -> Result<(), ChangeError> {
        let _slot = UnlockSlot::acquire(self).ok_or(ChangeError::Busy)?;
        let master = self
            .with_keyring(id, |keyring| keyring.master().map(Key::duplicate))
            .flatten()
            .ok_or_else(|| ChangeError::Locked(id.to_owned()))?;
        let (salt, wrapped) =
            meridian_loop::off_thread(move || format::wrap(&master, &password, Kdf::DEFAULT))
                .await
                .map_err(|_| ChangeError::Derivation)??;
        self.mutate_and_save(id, |keyring| {
            keyring.set_wrapping(Kdf::DEFAULT, salt, wrapped)
        })
    }

    /// How long to wait before trying keyring `id` again after wrong
    /// passwords: nothing for the first two, then doubling up to half a
    /// minute.
    pub fn backoff(&self, id: &str) -> Duration {
        backoff(self.failures.borrow().get(id).copied().unwrap_or(0))
    }
}

fn backoff(failures: u32) -> Duration {
    match failures {
        0..=2 => Duration::ZERO,
        _ => Duration::from_secs((1u64 << (failures - 3).min(5)).min(30)),
    }
}

/// The login keyring's label, as it is stored.
pub const LOGIN_LABEL: &str = "Login";

#[cfg(test)]
mod tests;
