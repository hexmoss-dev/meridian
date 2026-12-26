//! Where keyrings are kept: `$XDG_DATA_HOME/meridian/keyrings`, a file each,
//! with the aliases beside them. One daemon at a time holds the directory.

use std::{
    fmt::Write as _,
    fs::{self, File},
    io::{self, Read as _, Write},
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use rustix::fs::{FlockOperation, Mode, OFlags, fchmod, flock, openat};

use crate::{crypto::Key, format, keyring::Keyring};

const EXTENSION: &str = "keyring";
const ALIASES: &str = "aliases";
// Covers hundreds of alias=id entries while bounding malformed or tampered files.
const MAX_ALIASES_FILE_BYTES: u64 = 64 * 1024;
const TEMP_ATTEMPTS: u32 = 16;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("cannot make {}: {source}", path.display())]
    Directory {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("another keyring daemon holds {}", .0.display())]
    Held(PathBuf),
}

pub struct Store {
    directory: PathBuf,
    lock: File,
}

impl Store {
    pub fn default_directory() -> PathBuf {
        meridian_dirs::data_home().join("meridian").join("keyrings")
    }

    /// Takes `directory` for this process, making it if need be.
    pub fn open(directory: &Path) -> Result<Self, StoreError> {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(directory)
            .map_err(|source| StoreError::Directory {
                path: directory.to_owned(),
                source,
            })?;
        let fd = openat(
            rustix::fs::CWD,
            directory,
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::DIRECTORY | OFlags::NOFOLLOW,
            Mode::empty(),
        )
        .map_err(|error| StoreError::Directory {
            path: directory.to_owned(),
            source: io::Error::from(error),
        })?;
        let lock = File::from(fd);
        // A directory made by someone else keeps the mode they gave it.
        fchmod(&lock, Mode::from_raw_mode(0o700)).map_err(|error| StoreError::Directory {
            path: directory.to_owned(),
            source: io::Error::from(error),
        })?;
        flock(&lock, FlockOperation::NonBlockingLockExclusive)
            .map_err(|_| StoreError::Held(directory.to_owned()))?;
        Ok(Self {
            directory: directory.to_owned(),
            lock,
        })
    }

    pub fn path(&self, id: &str) -> PathBuf {
        self.directory.join(format!("{id}.{EXTENSION}"))
    }

    /// Every keyring file there, locked.
    pub fn load(&self) -> Vec<Keyring> {
        let Ok(listing) = fs::read_dir(&self.directory) else {
            return Vec::new();
        };
        let mut keyrings: Vec<Keyring> = listing
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let path = entry.path();
                let id = path
                    .file_name()?
                    .to_str()?
                    .strip_suffix(&format!(".{EXTENSION}"))?
                    .to_owned();
                is_id(&id).then(|| Keyring::load(id, path))
            })
            .collect();
        keyrings.sort_by(|one, other| one.id().cmp(other.id()));
        keyrings
    }

    /// An id for a keyring labeled `label` that no file has.
    pub fn fresh_id(&self, label: &str, taken: impl Fn(&str) -> bool) -> String {
        let mut base: String = label
            .chars()
            .map(|character| {
                if character.is_ascii_alphanumeric() {
                    character.to_ascii_lowercase()
                } else {
                    '_'
                }
            })
            .take(32)
            .collect();
        if base.is_empty() || base == "session" {
            "keyring".clone_into(&mut base);
        }
        let free = |id: &str| !taken(id) && !self.path(id).exists() && id != "session";
        if free(&base) {
            return base;
        }
        (2..u32::MAX)
            .map(|number| format!("{base}_{number}"))
            .find(|id| free(id))
            .expect("some number is free")
    }

    /// Writes `keyring`'s file so that a crash at any point leaves the old
    /// one or the new one whole: a temporary file, synced, verified, then
    /// renamed over. A broken keyring is never written.
    pub fn save(&self, keyring: &Keyring) -> io::Result<()> {
        let Some((bytes, master, path)) = prepare_save(keyring)? else {
            return Ok(());
        };
        save_encoded(
            &self.directory,
            &self.lock,
            keyring.id(),
            &path,
            &bytes,
            &master,
        )
    }

    /// Saves `keyring` on a background worker thread without blocking the main
    /// loop on file verification or `fsync`.
    pub async fn save_off_thread(&self, keyring: &Keyring) -> io::Result<()> {
        let Some((bytes, master, path)) = prepare_save(keyring)? else {
            return Ok(());
        };
        let directory = self.directory.clone();
        let lock = self.lock.try_clone()?;
        let id = keyring.id().to_owned();
        meridian_loop::off_thread(move || {
            save_encoded(&directory, &lock, &id, &path, &bytes, &master)
        })
        .await
        .map_err(|_| io::Error::other("keyring save worker panicked"))?
    }

    /// Moves `keyring`'s file aside, out of the store, keeping it:
    /// `<id>.keyring.old-<date>`.
    pub fn set_aside(&self, keyring: &Keyring) -> io::Result<PathBuf> {
        let Some(path) = keyring.file() else {
            return Err(io::Error::other("the session keyring has no file"));
        };
        let date = jiff::ZonedDateTime::now().strftime("%Y-%m-%d").to_string();
        let aside = (1..u32::MAX)
            .map(|number| {
                let suffix = if number == 1 {
                    format!("old-{date}")
                } else {
                    format!("old-{date}-{number}")
                };
                path.with_extension(format!("{EXTENSION}.{suffix}"))
            })
            .find(|aside| !aside.exists())
            .expect("some number is free");
        fs::rename(path, &aside)?;
        self.lock.sync_all()?;
        Ok(aside)
    }

    /// Restores a keyring file moved aside by [`Store::set_aside`].
    pub fn restore_aside(&self, aside: &Path, original: &Path) -> io::Result<()> {
        fs::rename(aside, original)?;
        self.lock.sync_all()
    }

    /// The aliases, as `name=id` lines say.
    pub fn aliases(&self) -> Vec<(String, String)> {
        let Ok(bytes) = read_regular_bounded(&self.directory.join(ALIASES), MAX_ALIASES_FILE_BYTES)
        else {
            return Vec::new();
        };
        let Ok(text) = String::from_utf8(bytes) else {
            return Vec::new();
        };
        text.lines()
            .filter_map(|line| {
                let (name, id) = line.split_once('=')?;
                (is_alias(name) && is_id(id)).then(|| (name.to_owned(), id.to_owned()))
            })
            .collect()
    }

    pub fn save_aliases(&self, aliases: &[(String, String)]) -> io::Result<()> {
        let text = aliases.iter().fold(String::new(), |mut text, (name, id)| {
            let _ = writeln!(text, "{name}={id}");
            text
        });
        let path = self.directory.join(ALIASES);
        let temporary = write_temp_synced(&self.directory, ALIASES, text.as_bytes())?;
        if let Err(error) = fs::rename(&temporary, path) {
            let _ = fs::remove_file(&temporary);
            return Err(error);
        }
        self.lock.sync_all()
    }
}

/// Ids are what object paths and file names can both hold.
pub fn is_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

pub fn is_alias(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

pub(crate) fn read_regular_bounded(path: &Path, max_bytes: u64) -> io::Result<Vec<u8>> {
    let fd = openat(
        rustix::fs::CWD,
        path,
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(io::Error::from)?;
    let file = File::from(fd);
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "path is not a regular file",
        ));
    }
    if metadata.len() > max_bytes {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("file exceeds {max_bytes} byte limit"),
        ));
    }
    let capacity = usize::try_from(metadata.len()).unwrap_or(0).min(64 * 1024);
    let mut bytes = Vec::with_capacity(capacity);
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max_bytes {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("file exceeds {max_bytes} byte limit"),
        ));
    }
    Ok(bytes)
}

fn prepare_save(keyring: &Keyring) -> io::Result<Option<(Vec<u8>, Key, PathBuf)>> {
    if keyring.is_broken() {
        return Err(io::Error::other(format!(
            "{} does not read, so it is left as it is",
            keyring.id()
        )));
    }
    let (Some(bytes), Some(master), Some(path)) =
        (keyring.encode(), keyring.master(), keyring.file())
    else {
        return Ok(None);
    };
    Ok(Some((bytes, master.duplicate(), path.to_path_buf())))
}

fn save_encoded(
    directory: &Path,
    lock: &File,
    id: &str,
    path: &Path,
    bytes: &[u8],
    master: &Key,
) -> io::Result<()> {
    let temporary = write_temp_synced(directory, id, bytes)?;
    let old = path.with_extension(format!("{EXTENSION}.old"));
    let check = |file: &Path| -> io::Result<()> {
        let read = read_regular_bounded(file, format::MAX_FILE as u64)?;
        if read != bytes || format::read_contents(&read, master).is_err() {
            return Err(io::Error::other(format!(
                "{} did not read back as written",
                file.display()
            )));
        }
        Ok(())
    };
    if let Err(error) = check(&temporary) {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    if path.exists() {
        let _ = fs::remove_file(&old);
        if let Err(error) = fs::hard_link(path, &old) {
            let _ = fs::remove_file(&temporary);
            return Err(error);
        }
    }
    if let Err(error) = fs::rename(&temporary, path) {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    lock.sync_all()?;
    check(path)?;
    if old.exists() {
        fs::remove_file(&old)?;
        lock.sync_all()?;
    }
    Ok(())
}

fn write_temp_synced(directory: &Path, stem: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
    let pid = std::process::id();
    let mut attempt = 0_u32;
    let (candidate, mut file) = loop {
        let seq = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let candidate = directory.join(format!(".{stem}.{pid}.{seq}.new"));
        match openat(
            rustix::fs::CWD,
            &candidate,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o600),
        ) {
            Ok(fd) => break (candidate, File::from(fd)),
            Err(rustix::io::Errno::EXIST) if attempt < TEMP_ATTEMPTS => attempt += 1,
            Err(error) => return Err(io::Error::from(error)),
        }
    };
    if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        let _ = fs::remove_file(&candidate);
        return Err(error);
    }
    Ok(candidate)
}

#[cfg(test)]
mod tests;
