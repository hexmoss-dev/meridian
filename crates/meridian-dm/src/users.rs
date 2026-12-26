//! The people who can log in: the accounts in the range `login.defs` gives
//! human accounts (excluding system accounts), with a login shell.

use std::{
    collections::HashSet,
    ffi::{CStr, CString},
    path::Path,
    sync::{Mutex, PoisonError},
};

use crate::protocol::User;

/// What `login.defs` says when it says nothing.
const UID_MIN: u32 = 1000;
const UID_MAX: u32 = 60000;
// Bounds NSS enumeration so a misbehaving directory backend cannot grow memory
// unboundedly while listing login users.
const MAX_NSS_ACCOUNTS: usize = 65_536;
const MAX_NSS_BUFFER: usize = 256 * 1024;

static PWENT_LOCK: Mutex<()> = Mutex::new(());

/// An account as `passwd` or NSS lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub name: String,
    pub uid: u32,
    pub gid: u32,
    pub real_name: Option<String>,
    pub home: String,
    pub shell: String,
}

fn real_name_from_gecos(gecos: &str) -> Option<String> {
    gecos
        .split(',')
        .next()
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
}

#[expect(unsafe_code, reason = "passwd fields come from libc NSS calls")]
unsafe fn account_from_passwd(entry: &libc::passwd) -> Option<Account> {
    if entry.pw_name.is_null() || entry.pw_dir.is_null() || entry.pw_shell.is_null() {
        return None;
    }
    // SAFETY: caller guarantees `entry` points to valid NUL-terminated NSS strings.
    let (name, gecos, home, shell) = unsafe {
        (
            CStr::from_ptr(entry.pw_name).to_string_lossy().into_owned(),
            if entry.pw_gecos.is_null() {
                String::new()
            } else {
                CStr::from_ptr(entry.pw_gecos)
                    .to_string_lossy()
                    .into_owned()
            },
            CStr::from_ptr(entry.pw_dir).to_string_lossy().into_owned(),
            CStr::from_ptr(entry.pw_shell)
                .to_string_lossy()
                .into_owned(),
        )
    };
    Some(Account {
        name,
        uid: entry.pw_uid,
        gid: entry.pw_gid,
        real_name: real_name_from_gecos(&gecos),
        home,
        shell,
    })
}

/// All accounts known to NSS (`getpwent`), including `systemd-homed`, SSSD,
/// and LDAP users in addition to `/etc/passwd`.
#[expect(unsafe_code, reason = "enumerating NSS accounts requires getpwent")]
pub fn system_accounts() -> Vec<Account> {
    let _guard = PWENT_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let mut found = Vec::new();
    // SAFETY: serialized by PWENT_LOCK; setpwent/getpwent/endpwent are paired.
    unsafe {
        libc::setpwent();
        while found.len() < MAX_NSS_ACCOUNTS {
            let entry = libc::getpwent();
            if entry.is_null() {
                break;
            }
            if let Some(account) = account_from_passwd(&*entry) {
                found.push(account);
            }
        }
        libc::endpwent();
    }
    found
}

/// Looks up one account by `uid` through NSS (`getpwuid_r`).
#[expect(unsafe_code, reason = "looking up an NSS account requires getpwuid_r")]
pub fn system_account_by_uid(uid: u32) -> Option<Account> {
    let mut size = 16 * 1024;
    loop {
        // SAFETY: zeroed libc::passwd is valid before getpwuid_r fills it.
        let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
        let mut found: *mut libc::passwd = std::ptr::null_mut();
        let mut buffer = vec![0 as libc::c_char; size];
        // SAFETY: entry strings point into `buffer` until `account_from_passwd` copies them.
        let result = unsafe {
            libc::getpwuid_r(
                uid,
                &raw mut entry,
                buffer.as_mut_ptr(),
                buffer.len(),
                &raw mut found,
            )
        };
        if result == 0 {
            if found.is_null() {
                return None;
            }
            // SAFETY: `entry` was populated by `getpwuid_r` with strings in `buffer`.
            return unsafe { account_from_passwd(&entry) };
        }
        if result != libc::ERANGE || size >= MAX_NSS_BUFFER {
            return None;
        }
        size = (size * 2).min(MAX_NSS_BUFFER);
    }
}

/// Looks up one account by `name` through NSS (`getpwnam_r`).
#[expect(unsafe_code, reason = "looking up an NSS account requires getpwnam_r")]
pub fn system_account_by_name(name: &str) -> Option<Account> {
    let name = CString::new(name).ok()?;
    let mut size = 16 * 1024;
    loop {
        // SAFETY: zeroed libc::passwd is valid before getpwnam_r fills it.
        let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
        let mut found: *mut libc::passwd = std::ptr::null_mut();
        let mut buffer = vec![0 as libc::c_char; size];
        // SAFETY: entry strings point into `buffer` until `account_from_passwd` copies them.
        let result = unsafe {
            libc::getpwnam_r(
                name.as_ptr(),
                &raw mut entry,
                buffer.as_mut_ptr(),
                buffer.len(),
                &raw mut found,
            )
        };
        if result == 0 {
            if found.is_null() {
                return None;
            }
            // SAFETY: `entry` was populated by `getpwnam_r` with strings in `buffer`.
            return unsafe { account_from_passwd(&entry) };
        }
        if result != libc::ERANGE || size >= MAX_NSS_BUFFER {
            return None;
        }
        size = (size * 2).min(MAX_NSS_BUFFER);
    }
}

/// Looks up the GID of the `tty` group through NSS (`getgrnam_r`).
#[expect(unsafe_code, reason = "looking up the tty group requires getgrnam_r")]
pub fn tty_gid() -> Option<u32> {
    let mut size = 4 * 1024;
    loop {
        // SAFETY: zeroed libc::group is valid before getgrnam_r fills it.
        let mut entry: libc::group = unsafe { std::mem::zeroed() };
        let mut found: *mut libc::group = std::ptr::null_mut();
        let mut buffer = vec![0 as libc::c_char; size];
        // SAFETY: group fields point into `buffer` while `entry` is read.
        let result = unsafe {
            libc::getgrnam_r(
                c"tty".as_ptr(),
                &raw mut entry,
                buffer.as_mut_ptr(),
                buffer.len(),
                &raw mut found,
            )
        };
        if result == 0 {
            return (!found.is_null()).then_some(entry.gr_gid);
        }
        if result != libc::ERANGE || size >= MAX_NSS_BUFFER {
            return None;
        }
        size = (size * 2).min(MAX_NSS_BUFFER);
    }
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
            Some(Account {
                name: name.to_owned(),
                uid: uid.parse().ok()?,
                gid: gid.parse().ok()?,
                real_name: real_name_from_gecos(gecos),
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

/// Filters `accounts` to login-capable users in `ids`, deduplicating by name.
pub fn people_from_accounts(
    accounts: Vec<Account>,
    ids: (u32, u32),
    icon: impl Fn(&str) -> Option<String>,
) -> Vec<User> {
    let mut seen = HashSet::new();
    accounts
        .into_iter()
        .filter(|account| can_log_in(account, ids) && seen.insert(account.name.clone()))
        .map(|account| User {
            icon: icon(&account.name),
            name: account.name,
            real_name: account.real_name,
            last_session: None,
        })
        .collect()
}

/// The people who can log in, with the picture `icon` finds for each.
pub fn people(passwd: &str, login_defs: &str, icon: impl Fn(&str) -> Option<String>) -> Vec<User> {
    people_from_accounts(accounts(passwd), people_ids(login_defs), icon)
}

#[cfg(test)]
mod tests;
