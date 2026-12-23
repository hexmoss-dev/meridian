//! The people who can log in: the accounts in the range `login.defs` gives
//! human accounts (excluding system accounts), with a login shell.

use std::path::Path;

use crate::protocol::User;

/// What `login.defs` says when it says nothing.
const UID_MIN: u32 = 1000;
const UID_MAX: u32 = 60000;

/// An account as `passwd` lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub name: String,
    pub uid: u32,
    pub gid: u32,
    pub real_name: Option<String>,
    pub home: String,
    pub shell: String,
}

/// The range of ids `login_defs` gives people.
pub fn people_ids(login_defs: &str) -> (u32, u32) {
    let value = |key: &str| {
        login_defs.lines().find_map(|line| {
            let mut words = line.split_whitespace();
            (words.next() == Some(key))
                .then(|| words.next()?.parse().ok())
                .flatten()
        })
    };
    (
        value("UID_MIN").unwrap_or(UID_MIN),
        value("UID_MAX").unwrap_or(UID_MAX),
    )
}

/// The accounts in `passwd`, in its order.
pub fn accounts(passwd: &str) -> Vec<Account> {
    passwd
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| {
            let fields: Vec<&str> = line.split(':').collect();
            let [name, _, uid, gid, gecos, home, shell] = fields[..] else {
                return None;
            };
            let real_name = gecos
                .split(',')
                .next()
                .filter(|name| !name.is_empty())
                .map(str::to_owned);
            Some(Account {
                name: name.to_owned(),
                uid: uid.parse().ok()?,
                gid: gid.parse().ok()?,
                real_name,
                home: home.to_owned(),
                shell: shell.to_owned(),
            })
        })
        .collect()
}

/// Whether `account` is a person's who can log in.
pub fn can_log_in(account: &Account, (least, most): (u32, u32)) -> bool {
    (least..=most).contains(&account.uid) && is_login_shell(&account.shell)
}

/// Whether `shell` permits interactive login.
pub fn is_login_shell(shell: &str) -> bool {
    let name = Path::new(shell)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    !matches!(name, "" | "nologin" | "false")
}

/// The people who can log in, with the picture `icon` finds for each.
pub fn people(passwd: &str, login_defs: &str, icon: impl Fn(&str) -> Option<String>) -> Vec<User> {
    let ids = people_ids(login_defs);
    accounts(passwd)
        .into_iter()
        .filter(|account| can_log_in(account, ids))
        .map(|account| User {
            icon: icon(&account.name),
            name: account.name,
            real_name: account.real_name,
            last_session: None,
        })
        .collect()
}

#[cfg(test)]
mod tests;
