use std::{
    collections::HashSet,
    ffi::OsString,
    fs::{self, DirBuilder, File, OpenOptions, Permissions},
    io::{Read, Write},
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    },
    path::{Path, PathBuf},
    sync::{
        OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use super::{
    Directory, Folder, IconTheme, Kind, MAX_WATCHED_PATHS, Spec, Theme, is_relative_subpath,
    is_single_filename, modified,
};

const MAGIC: &[u8; 8] = b"MRICNIDX";
const SCHEMA_VERSION: u32 = 1;
/// Bounds cache reads before allocating so corrupted files never exhaust memory.
const MAX_CACHE_BYTES: u64 = 16 * 1024 * 1024;
/// XDG data folders plus `~/.icons` and `/usr/share/pixmaps`.
const MAX_BASE_PATHS: usize = 64;
/// Maximum inheritance depth serialized into one theme cache.
const MAX_THEMES: usize = 64;
/// Covers large icon theme index files while rejecting corrupt counts.
const MAX_SPECS_PER_THEME: usize = 2048;
/// Upper bound on existing directories within a single theme.
const MAX_DIRS_PER_THEME: usize = 2048;
/// Maximum base roots contributing the same icon subdirectory.
const MAX_FOLDERS_PER_DIR: usize = 64;
/// Upper bound on `.png`/`.svg` filenames cached for one icon directory.
const MAX_ENTRIES_PER_FOLDER: usize = 65_536;
/// Upper bound on any serialized path or filename in bytes.
const MAX_STRING_BYTES: usize = 4096;
const MAX_TEMP_ATTEMPTS: usize = 64;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

pub(super) fn default_dir() -> PathBuf {
    meridian_dirs::cache_home().join("meridian")
}

pub(super) fn file_path(cache_dir: &Path, name: &str) -> PathBuf {
    cache_dir.join(format!("icon-theme-{:016x}.cache", name_hash(name)))
}

pub(super) fn read(
    cache_dir: &Path,
    name: &str,
    base_paths: &[PathBuf],
    revision: u64,
) -> Option<IconTheme> {
    use rustix::fs::{Mode, OFlags};

    let fd = rustix::fs::open(
        file_path(cache_dir, name),
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    let file = File::from(fd);
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_CACHE_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_CACHE_BYTES {
        return None;
    }
    decode(&bytes, name, base_paths, revision)
}

pub(super) fn write(cache_dir: &Path, name: &str, theme: &IconTheme) {
    let mut bytes = Vec::new();
    if !encode(&mut bytes, name, theme) || bytes.len() as u64 > MAX_CACHE_BYTES {
        return;
    }
    let _ = write_atomic(cache_dir, &file_path(cache_dir, name), &bytes);
}

fn name_hash(name: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for &byte in name.as_bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn ensure_cache_dir(cache_dir: &Path) -> std::io::Result<()> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(cache_dir)?;
    if let Err(error) = fs::set_permissions(cache_dir, Permissions::from_mode(0o700)) {
        tracing::warn!(
            "cannot set 0700 permissions on icon cache {}: {error}",
            cache_dir.display()
        );
    }
    Ok(())
}

struct TempGuard(Option<PathBuf>);

impl Drop for TempGuard {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = fs::remove_file(path);
        }
    }
}

fn write_atomic(cache_dir: &Path, target: &Path, bytes: &[u8]) -> std::io::Result<()> {
    ensure_cache_dir(cache_dir)?;
    let pid = std::process::id();
    let (temp_path, mut file) = create_unique_temp(cache_dir, pid)?;
    let mut guard = TempGuard(Some(temp_path.clone()));
    file.write_all(bytes)?;
    drop(file);
    fs::rename(&temp_path, target)?;
    guard.0 = None;
    Ok(())
}

fn create_unique_temp(cache_dir: &Path, pid: u32) -> std::io::Result<(PathBuf, File)> {
    for _ in 0..MAX_TEMP_ATTEMPTS {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let temp_path = cache_dir.join(format!(".icon-theme-{pid}-{seq}.tmp"));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temp_path)
        {
            Ok(file) => return Ok((temp_path, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "exhausted temporary cache file names",
    ))
}

fn encode(out: &mut Vec<u8>, name: &str, theme: &IconTheme) -> bool {
    if theme.base_paths.len() > MAX_BASE_PATHS
        || theme.watched.len() > MAX_WATCHED_PATHS
        || theme.themes.len() > MAX_THEMES
        || theme.bases.len() > MAX_BASE_PATHS
    {
        return false;
    }
    out.extend_from_slice(MAGIC);
    push_u32(out, SCHEMA_VERSION);
    if !push_bytes(out, name.as_bytes()) {
        return false;
    }
    push_len(out, theme.base_paths.len());
    for path in &theme.base_paths {
        if !push_bytes(out, path.as_os_str().as_bytes()) {
            return false;
        }
    }
    push_len(out, theme.watched.len());
    for (path, mtime) in &theme.watched {
        if !push_bytes(out, path.as_os_str().as_bytes()) {
            return false;
        }
        push_mtime(out, *mtime);
    }
    push_len(out, theme.themes.len());
    for item in &theme.themes {
        if !encode_theme(out, item) {
            return false;
        }
    }
    push_len(out, theme.bases.len());
    theme.bases.iter().all(|folder| encode_folder(out, folder))
}

fn encode_theme(out: &mut Vec<u8>, theme: &Theme) -> bool {
    if theme.specs.len() > MAX_SPECS_PER_THEME || theme.directories.len() > MAX_DIRS_PER_THEME {
        return false;
    }
    push_len(out, theme.specs.len());
    for spec in &theme.specs {
        if !encode_spec(out, spec) {
            return false;
        }
    }
    push_len(out, theme.directories.len());
    for directory in &theme.directories {
        if directory.folders.len() > MAX_FOLDERS_PER_DIR || !encode_spec(out, &directory.spec) {
            return false;
        }
        push_len(out, directory.folders.len());
        if !directory
            .folders
            .iter()
            .all(|folder| encode_folder(out, folder))
        {
            return false;
        }
    }
    true
}

fn encode_spec(out: &mut Vec<u8>, spec: &Spec) -> bool {
    if !push_bytes(out, spec.path.as_bytes()) {
        return false;
    }
    push_u32(out, spec.size);
    push_u32(out, spec.scale);
    out.push(match spec.kind {
        Kind::Fixed => 0,
        Kind::Scalable => 1,
        Kind::Threshold => 2,
    });
    push_u32(out, spec.min);
    push_u32(out, spec.max);
    push_u32(out, spec.threshold);
    true
}

fn encode_folder(out: &mut Vec<u8>, folder: &Folder) -> bool {
    let entries = folder.populate_entries();
    if entries.len() > MAX_ENTRIES_PER_FOLDER
        || !push_bytes(out, folder.path.as_os_str().as_bytes())
    {
        return false;
    }
    push_len(out, entries.len());
    entries
        .iter()
        .all(|entry| push_bytes(out, entry.as_bytes()))
}

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_len(out: &mut Vec<u8>, value: usize) {
    push_u32(out, u32::try_from(value).unwrap_or(u32::MAX));
}

fn push_bytes(out: &mut Vec<u8>, bytes: &[u8]) -> bool {
    if bytes.len() > MAX_STRING_BYTES {
        return false;
    }
    push_len(out, bytes.len());
    out.extend_from_slice(bytes);
    true
}

fn push_mtime(out: &mut Vec<u8>, mtime: Option<SystemTime>) {
    let Some(time) = mtime else {
        out.push(0);
        return;
    };
    let (sign, duration) = match time.duration_since(UNIX_EPOCH) {
        Ok(after) => (1_u8, after),
        Err(before) => (2_u8, before.duration()),
    };
    out.push(sign);
    out.extend_from_slice(&duration.as_secs().to_le_bytes());
    push_u32(out, duration.subsec_nanos());
}

enum DecodedTime {
    Absent,
    Present(SystemTime),
}

impl DecodedTime {
    fn into_option(self) -> Option<SystemTime> {
        match self {
            Self::Absent => None,
            Self::Present(time) => Some(time),
        }
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        if self.0.len() < len {
            return None;
        }
        let (head, tail) = self.0.split_at(len);
        self.0 = tail;
        Some(head)
    }

    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    fn count(&mut self, max: usize, min_elem_bytes: usize) -> Option<usize> {
        let count = usize::try_from(self.u32()?).ok()?;
        let min_bytes = count.checked_mul(min_elem_bytes)?;
        (count <= max && min_bytes <= self.0.len()).then_some(count)
    }

    fn bytes(&mut self) -> Option<&'a [u8]> {
        let len = self.count(MAX_STRING_BYTES, 1)?;
        self.take(len)
    }

    fn path(&mut self) -> Option<PathBuf> {
        Some(PathBuf::from(OsString::from_vec(self.bytes()?.to_vec())))
    }

    fn string(&mut self) -> Option<String> {
        std::str::from_utf8(self.bytes()?).ok().map(str::to_owned)
    }

    fn mtime(&mut self) -> Option<DecodedTime> {
        let tag = self.u8()?;
        if tag == 0 {
            return Some(DecodedTime::Absent);
        }
        let secs = self.u64()?;
        let nanos = self.u32()?;
        if nanos >= 1_000_000_000 {
            return None;
        }
        let delta = Duration::new(secs, nanos);
        match tag {
            1 => Some(DecodedTime::Present(UNIX_EPOCH.checked_add(delta)?)),
            2 => Some(DecodedTime::Present(UNIX_EPOCH.checked_sub(delta)?)),
            _ => None,
        }
    }
}

fn decode(
    bytes: &[u8],
    expected_name: &str,
    expected_bases: &[PathBuf],
    revision: u64,
) -> Option<IconTheme> {
    let mut reader = Reader(bytes);
    if reader.take(MAGIC.len())? != MAGIC || reader.u32()? != SCHEMA_VERSION {
        return None;
    }
    if reader.bytes()? != expected_name.as_bytes() {
        return None;
    }
    let base_count = reader.count(MAX_BASE_PATHS, 4)?;
    let mut base_paths = Vec::with_capacity(base_count);
    for _ in 0..base_count {
        base_paths.push(reader.path()?);
    }
    if base_paths != expected_bases {
        return None;
    }
    let watched_count = reader.count(MAX_WATCHED_PATHS, 5)?;
    let mut watched = Vec::with_capacity(watched_count);
    for _ in 0..watched_count {
        let path = reader.path()?;
        let kept = reader.mtime()?.into_option();
        if modified(&path) != kept {
            return None;
        }
        watched.push((path, kept));
    }
    let theme_count = reader.count(MAX_THEMES, 8)?;
    let mut themes = Vec::with_capacity(theme_count);
    for _ in 0..theme_count {
        themes.push(decode_theme(&mut reader, &base_paths)?);
    }
    let root_folder_count = reader.count(MAX_BASE_PATHS, 8)?;
    let mut bases = Vec::with_capacity(root_folder_count);
    for _ in 0..root_folder_count {
        bases.push(decode_folder(&mut reader, &base_paths)?);
    }
    if !reader.0.is_empty() {
        return None;
    }
    Some(IconTheme {
        themes,
        bases,
        base_paths,
        watched,
        revision,
    })
}

fn decode_theme(reader: &mut Reader<'_>, expected_bases: &[PathBuf]) -> Option<Theme> {
    let spec_count = reader.count(MAX_SPECS_PER_THEME, 25)?;
    let mut specs = Vec::with_capacity(spec_count);
    for _ in 0..spec_count {
        specs.push(decode_spec(reader)?);
    }
    let dir_count = reader.count(MAX_DIRS_PER_THEME, 29)?;
    let mut directories = Vec::with_capacity(dir_count);
    for _ in 0..dir_count {
        let spec = decode_spec(reader)?;
        let folder_count = reader.count(MAX_FOLDERS_PER_DIR, 8)?;
        let mut folders = Vec::with_capacity(folder_count);
        for _ in 0..folder_count {
            folders.push(decode_folder(reader, expected_bases)?);
        }
        directories.push(Directory { spec, folders });
    }
    Some(Theme { specs, directories })
}

fn decode_spec(reader: &mut Reader<'_>) -> Option<Spec> {
    let path = reader.string()?;
    if !is_relative_subpath(Path::new(&path)) {
        return None;
    }
    let size = reader.u32()?;
    let scale = reader.u32()?;
    let kind = match reader.u8()? {
        0 => Kind::Fixed,
        1 => Kind::Scalable,
        2 => Kind::Threshold,
        _ => return None,
    };
    let min = reader.u32()?;
    let max = reader.u32()?;
    let threshold = reader.u32()?;
    Some(Spec {
        path,
        size,
        scale,
        kind,
        min,
        max,
        threshold,
    })
}

fn is_under_bases(path: &Path, expected_bases: &[PathBuf]) -> bool {
    if path.as_os_str().as_bytes().contains(&0) {
        return false;
    }
    expected_bases.iter().any(|base| {
        path.strip_prefix(base).is_ok_and(|rel| {
            rel.components()
                .all(|component| matches!(component, std::path::Component::Normal(_)))
        })
    })
}

fn decode_folder(reader: &mut Reader<'_>, expected_bases: &[PathBuf]) -> Option<Folder> {
    let path = reader.path()?;
    if !is_under_bases(&path, expected_bases) {
        return None;
    }
    let entry_count = reader.count(MAX_ENTRIES_PER_FOLDER, 4)?;
    let mut entries = HashSet::with_capacity(entry_count);
    for _ in 0..entry_count {
        let entry = reader.bytes()?;
        if !is_single_filename(entry) {
            return None;
        }
        entries.insert(OsString::from_vec(entry.to_vec()));
    }
    Some(Folder {
        path,
        entries: OnceLock::from(entries),
    })
}

#[cfg(test)]
mod tests;
