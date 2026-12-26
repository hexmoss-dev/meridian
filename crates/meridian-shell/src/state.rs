//! What the shell keeps of how it was last used, in
//! `$XDG_STATE_HOME/meridian`: history, and how a tool was last left. It
//! changes too often to be settings, whose every write keeps the version
//! before it.

use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    fs::{self, OpenOptions},
    io::{self, Read},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

use meridian_files::{WriteOptions, write_whole};
use serde::{Serialize, de::DeserializeOwned};

// Shell JSON state files stay small; 1 MiB bounds off-thread worker memory.
const MAX_STATE_BYTES: u64 = 1024 * 1024;

fn path(name: &str) -> PathBuf {
    meridian_dirs::state_home().join("meridian").join(name)
}

pub(crate) fn read_regular_bytes(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    // O_NONBLOCK prevents FIFOs from blocking an off-thread worker in open(2).
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NONBLOCK.bits().cast_signed())
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is not a regular file", path.display()),
        ));
    }
    if metadata.len() > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} exceeds {limit} bytes", path.display()),
        ));
    }
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} exceeds {limit} bytes", path.display()),
        ));
    }
    Ok(bytes)
}

fn read_from_path<T: DeserializeOwned + Default>(path: &Path) -> T {
    let bytes = match read_regular_bytes(path, MAX_STATE_BYTES) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return T::default(),
        Err(error) => {
            tracing::warn!("{} could not be read: {error}", path.display());
            return T::default();
        }
    };
    match serde_json::from_slice(&bytes) {
        Ok(value) => value,
        Err(error) => {
            tracing::warn!("{} could not be parsed: {error}", path.display());
            T::default()
        }
    }
}

/// Reads and deserializes `name` off the UI main loop. Missing files return
/// `T::default()`; I/O and JSON parse failures are logged and return
/// `T::default()`.
pub async fn read<T>(name: &'static str) -> T
where
    T: DeserializeOwned + Default + Send + 'static,
{
    let path = path(name);
    let fallback_path = path.clone();
    if let Ok(value) = meridian_loop::off_thread(move || read_from_path::<T>(&path)).await {
        value
    } else {
        tracing::warn!("reading {} panicked", fallback_path.display());
        T::default()
    }
}

thread_local! {
    static PENDING_WRITES: RefCell<VecDeque<(PathBuf, Option<Vec<u8>>)>> =
        const { RefCell::new(VecDeque::new()) };
    static WRITING: Cell<bool> = const { Cell::new(false) };
}

fn enqueue_write(path: PathBuf, content: Option<Vec<u8>>) {
    PENDING_WRITES.with(|queue| queue.borrow_mut().push_back((path, content)));
    if WRITING.with(|writing| writing.replace(true)) {
        return;
    }
    meridian_loop::spawn(async {
        loop {
            let next = PENDING_WRITES.with(|queue| queue.borrow_mut().pop_front());
            let Some((path, content)) = next else {
                break;
            };
            let target = path.clone();
            let result = meridian_loop::off_thread(move || match content {
                Some(bytes) => write_whole(&path, &bytes, WriteOptions::PRIVATE),
                None => remove_from_path(&path),
            })
            .await;
            match result {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    tracing::warn!("{} was not updated: {error}", target.display());
                }
                Err(_) => {
                    tracing::warn!("updating {} panicked", target.display());
                }
            }
        }
        WRITING.with(|writing| writing.set(false));
    });
}

fn remove_from_path(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// Replaces what is kept in `name` off the UI main loop, preserving write order.
pub fn write<T: Serialize>(name: &str, kept: &T) {
    let path = path(name);
    let bytes = match serde_json::to_vec(kept) {
        Ok(bytes) => bytes,
        Err(error) => {
            tracing::warn!("{} could not be serialized: {error}", path.display());
            return;
        }
    };
    enqueue_write(path, Some(bytes));
}

/// Removes `name` off the UI main loop in order with queued writes.
pub fn remove(name: &str) {
    enqueue_write(path(name), None);
}

#[cfg(test)]
pub(crate) mod tests;
