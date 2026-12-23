//! Whole-file atomic replacement through a temporary file in the target's
//! folder, with optional durability syncing of both the file and its folder.

use std::{
    fs::{self, DirBuilder},
    io::{self, Write as _},
    os::unix::fs::{DirBuilderExt as _, PermissionsExt as _},
    path::Path,
};

/// Permissions for a file written with [`write_whole`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// As `fs::write` creates a file (0666 masked by umask, default folder mode).
    Default,
    /// Owner-only (0600 file in 0700 folders).
    Private,
}

/// Permissions and durability for [`write_whole`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WriteOptions {
    pub mode: Mode,
    /// Sync the temporary file before replacing and sync the parent folder
    /// afterwards so a crash cannot bring back the previous version.
    pub sync: bool,
}

impl WriteOptions {
    pub const DEFAULT: Self = Self {
        mode: Mode::Default,
        sync: false,
    };
    pub const DEFAULT_SYNCED: Self = Self {
        mode: Mode::Default,
        sync: true,
    };
    pub const PRIVATE: Self = Self {
        mode: Mode::Private,
        sync: false,
    };
    pub const PRIVATE_SYNCED: Self = Self {
        mode: Mode::Private,
        sync: true,
    };
}

/// Writes `bytes` to `path` in one step via a temporary file in `path`'s
/// folder, so a reader sees either the previous file or all of `bytes`.
///
/// # Errors
/// When `path` has no file name, its folder cannot be created, or writing,
/// syncing, or replacing fails.
pub fn write_whole(path: &Path, bytes: &[u8], how: WriteOptions) -> io::Result<()> {
    write_with(path, how, |file| file.write_all(bytes))
}

/// Copies `source` to `path` in one step via a temporary file in `path`'s
/// folder, so a reader sees either the previous file or the complete copy.
///
/// # Errors
/// When `source` cannot be opened or read, `path` has no file name, its
/// folder cannot be created, or writing, syncing, or replacing fails.
pub fn copy_whole(source: &Path, path: &Path, how: WriteOptions) -> io::Result<()> {
    let mut input = fs::File::open(source)?;
    write_with(path, how, |file| io::copy(&mut input, file).map(drop))
}

fn write_with(
    path: &Path,
    how: WriteOptions,
    fill: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> io::Result<()> {
    if path.file_name().is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path has no file name",
        ));
    }
    let folder = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    match how.mode {
        Mode::Default => fs::create_dir_all(folder)?,
        Mode::Private => DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(folder)?,
    }
    let mut written = match how.mode {
        Mode::Default => tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o666))
            .tempfile_in(folder)?,
        Mode::Private => tempfile::NamedTempFile::new_in(folder)?,
    };
    fill(written.as_file_mut())?;
    if how.sync {
        written.as_file().sync_all()?;
    }
    written.persist(path).map_err(|error| error.error)?;
    if how.sync {
        fs::File::open(folder)?.sync_all()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
