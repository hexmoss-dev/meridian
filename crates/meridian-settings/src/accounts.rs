//! Accounts as the account service keeps them, on the system bus, so that
//! those made elsewhere show too: each one's name, picture and type, and
//! changes to them. What takes an administrator is authorized through
//! polkit, which asks through Meridian's agent while the call waits.

use std::path::{Path, PathBuf};

use serde::{Serialize, de::DeserializeOwned};
use zbus::{
    Connection,
    zvariant::{DynamicType, OwnedObjectPath, Type},
};
use zeroize::Zeroizing;

use crate::{
    bus::{self, get},
    wallpapers::PictureError,
};

mod crypt;

pub const SERVICE: &str = "org.freedesktop.Accounts";
const PATH: &str = "/org/freedesktop/Accounts";
const ACCOUNTS: &str = "org.freedesktop.Accounts";
const USER: &str = "org.freedesktop.Accounts.User";
const ADMINISTRATOR: i32 = 1;
const PICTURE: u32 = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub path: String,
    pub uid: u64,
    pub login: String,
    /// The full name, or the login without one.
    pub name: String,
    pub picture: Option<PathBuf>,
    pub administrator: bool,
}

/// The accounts people use, the one in use first, or none while the
/// service is not there.
pub async fn read(connection: &Connection, own: &str) -> Vec<Account> {
    let (own_reply, listed_reply) = futures_util::future::join(
        ask::<(OwnedObjectPath,)>(connection, PATH, ACCOUNTS, "FindUserByName", &(own,)),
        ask::<(Vec<OwnedObjectPath>,)>(connection, PATH, ACCOUNTS, "ListCachedUsers", &()),
    )
    .await;
    let own_path = own_reply.ok().map(|(path,)| path.to_string());
    let listed = listed_reply
        .map(|(paths,)| paths.iter().map(ToString::to_string).collect::<Vec<_>>())
        .unwrap_or_default();
    let paths: Vec<String> = own_path
        .iter()
        .chain(
            listed
                .iter()
                .filter(|path| Some(*path) != own_path.as_ref()),
        )
        .cloned()
        .collect();
    let fetched = futures_util::future::join_all(paths.into_iter().map(|path| async move {
        let properties = bus::properties(connection, SERVICE, &path, USER).await;
        (path, properties)
    }))
    .await;
    let mut accounts = Vec::new();
    for (path, properties) in fetched {
        let Some(login) = get::<String>(&properties, "UserName") else {
            continue;
        };
        if get::<bool>(&properties, "SystemAccount").unwrap_or(false) {
            continue;
        }
        let name = get::<String>(&properties, "RealName")
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| login.clone());
        accounts.push(Account {
            path,
            uid: get::<u64>(&properties, "Uid").unwrap_or_default(),
            login,
            name,
            picture: get::<String>(&properties, "IconFile")
                .filter(|icon| !icon.is_empty())
                .map(PathBuf::from),
            administrator: get::<i32>(&properties, "AccountType") == Some(ADMINISTRATOR),
        });
    }
    if accounts.iter().any(|account| account.picture.is_some()) {
        let candidates: Vec<Option<PathBuf>> = accounts
            .iter()
            .map(|account| account.picture.clone())
            .collect();
        let existing = meridian_loop::off_thread(move || {
            candidates
                .into_iter()
                .map(|path| path.filter(|path| path.is_file()))
                .collect::<Vec<_>>()
        })
        .await
        .unwrap_or_default();
        for (account, picture) in accounts.iter_mut().zip(existing) {
            account.picture = picture;
        }
    }
    accounts
}

/// Why the account service did not do what was asked.
#[derive(Debug, Clone, thiserror::Error)]
pub enum AccountError {
    /// The service's own words, put for a person.
    #[error("{0}")]
    Refused(String),
    #[error("could not hash the password")]
    Unhashed,
    #[error("user ID {0} cannot be used")]
    Uid(u64),
}

async fn ask<R: DeserializeOwned + Type>(
    connection: &Connection,
    path: &str,
    interface: &str,
    method: &str,
    body: &(impl Serialize + DynamicType),
) -> Result<R, AccountError> {
    meridian_loop::bus::ask_authorized(connection, (SERVICE, path, interface), method, body)
        .await
        .map_err(refused)
}

fn refused(error: zbus::Error) -> AccountError {
    AccountError::Refused(match error {
        zbus::Error::MethodError(_, Some(words), _) => words,
        error => error.to_string(),
    })
}

pub async fn rename(connection: &Connection, path: &str, name: &str) -> Result<(), AccountError> {
    ask::<()>(connection, path, USER, "SetRealName", &(name,)).await
}

/// Gives the account the picture in `file`, or none.
pub async fn set_picture(
    connection: &Connection,
    path: &str,
    file: Option<&Path>,
) -> Result<(), AccountError> {
    let file = file
        .map(|file| file.to_string_lossy().into_owned())
        .unwrap_or_default();
    ask::<()>(connection, path, USER, "SetIconFile", &(file,)).await
}

pub async fn make_administrator(
    connection: &Connection,
    path: &str,
    administrator: bool,
) -> Result<(), AccountError> {
    let kind = if administrator { ADMINISTRATOR } else { 0 };
    ask::<()>(connection, path, USER, "SetAccountType", &(kind,)).await
}

/// Makes an account and gives it `password`.
pub async fn add(
    connection: &Connection,
    login: &str,
    name: &str,
    administrator: bool,
    password: Zeroizing<String>,
) -> Result<(), AccountError> {
    let crypted = Zeroizing::new(
        meridian_loop::off_thread(move || crypted(&password))
            .await
            .ok()
            .flatten()
            .ok_or(AccountError::Unhashed)?,
    );
    let kind = if administrator { ADMINISTRATOR } else { 0 };
    let (made,) = ask::<(OwnedObjectPath,)>(
        connection,
        PATH,
        ACCOUNTS,
        "CreateUser",
        &(login, name, kind),
    )
    .await?;
    let set = ask::<()>(
        connection,
        made.as_str(),
        USER,
        "SetPassword",
        &(crypted.as_str(), ""),
    )
    .await;
    if let Err(error) = set {
        rollback(connection, made.as_str()).await;
        return Err(error);
    }
    Ok(())
}

async fn rollback(connection: &Connection, path: &str) {
    let properties = bus::properties(connection, SERVICE, path, USER).await;
    let Some(uid) = get::<u64>(&properties, "Uid") else {
        tracing::warn!("could not read uid of {path} to roll back created account");
        return;
    };
    if let Err(error) = remove(connection, uid, true).await {
        tracing::warn!("could not roll back created account {path} (uid {uid}): {error}");
    }
}

/// Removes an account, its files too or not.
pub async fn remove(
    connection: &Connection,
    uid: u64,
    files_too: bool,
) -> Result<(), AccountError> {
    let uid = i64::try_from(uid).map_err(|_| AccountError::Uid(uid))?;
    ask::<()>(connection, PATH, ACCOUNTS, "DeleteUser", &(uid, files_too)).await
}

/// Whether `login` is a name an account can be made with: what the
/// system's tools take, lower case.
pub fn valid_login(login: &str) -> bool {
    let mut bytes = login.bytes();
    login.len() <= 32
        && bytes
            .next()
            .is_some_and(|first| first.is_ascii_lowercase() || first == b'_')
        && bytes.all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'-')
        })
}

/// A login made from a full name: its first word, lower case, kept to the
/// letters and digits a login takes.
pub fn login_for(name: &str) -> String {
    let word = name
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_lowercase();
    let login: String = word
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        .take(32)
        .collect();
    if login.starts_with(|c: char| c.is_ascii_digit()) {
        format!("_{login}")
    } else {
        login
    }
}

/// The picture in `chosen`, its middle cut square and made small enough
/// to keep, written to a file of its own for the account service to take.
pub async fn shaped_picture(chosen: PathBuf) -> Result<PathBuf, PictureError> {
    let picture = meridian_picture::load(&chosen, None).await?;
    let (width, height) = (picture.width, picture.height);
    let pixels = picture.pixels;
    let directory = meridian_dirs::runtime_dir()
        .unwrap_or_else(meridian_dirs::cache_home)
        .join("meridian-settings");
    meridian_loop::off_thread(move || write_shaped_picture_in(&directory, width, height, &pixels))
        .await
        .map_err(|_| PictureError::Unsaved(std::io::Error::other("picture worker panicked")))?
}

fn write_shaped_picture_in(
    directory: &Path,
    width: u32,
    height: u32,
    pixels: &[u8],
) -> Result<PathBuf, PictureError> {
    let stride = width as usize * 4;
    let side = width.min(height);
    let (left, top) = ((width - side) / 2, (height - side) / 2);
    let start = top as usize * stride + left as usize * 4;
    let (shown, _, square) =
        meridian_picture::shrunk(side, side, stride, 4, &pixels[start..], PICTURE);
    let mut png = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png, shown, shown);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header()?.write_image_data(&square)?;
    }
    let file = directory.join(format!(
        "meridian-settings-picture-{}.png",
        uuid::Uuid::new_v4()
    ));
    meridian_files::write_whole(&file, &png, meridian_files::WriteOptions::PRIVATE)?;
    Ok(file)
}

fn crypted(password: &str) -> Option<String> {
    if password.contains('\0') {
        return None;
    }
    let mut phrase = Zeroizing::new(password.as_bytes().to_vec());
    phrase.push(0);
    let hashed = crypt::hash(&phrase)?;
    // A failed hash starts with '*'.
    hashed.starts_with('$').then_some(hashed)
}

#[cfg(test)]
mod tests;
