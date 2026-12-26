//! Non-blocking bounded reads for regular files.

use std::{
    fs::File,
    io::{self, Read as _},
    path::Path,
};

use rustix::fs::{Mode, OFlags, openat};

/// Reads a regular file at `path` without blocking on FIFOs or device nodes,
/// rejecting non-regular files and files larger than `max_bytes`.
///
/// # Errors
/// Returns `NotFound` when `path` is missing, `InvalidInput` when `path` is
/// not a regular file, `InvalidData` when the file exceeds `max_bytes`, or
/// any underlying I/O error.
pub fn read_bounded(path: &Path, max_bytes: u64) -> io::Result<Vec<u8>> {
    let fd = openat(
        rustix::fs::CWD,
        path,
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(io::Error::from)?;
    let file = File::from(fd);
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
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

/// Reads a UTF-8 regular file at `path` without blocking on FIFOs or device
/// nodes, rejecting non-regular files, files larger than `max_bytes`, and
/// non-UTF-8 content.
///
/// # Errors
/// Returns the errors of [`read_bounded`], plus `InvalidData` when the file
/// is not valid UTF-8.
pub fn read_text_bounded(path: &Path, max_bytes: u64) -> io::Result<String> {
    let bytes = read_bounded(path, max_bytes)?;
    String::from_utf8(bytes).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

#[cfg(test)]
mod tests;
