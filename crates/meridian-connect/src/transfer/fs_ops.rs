use std::{
    collections::{HashMap, HashSet},
    ffi::{OsStr, OsString},
    fs::{self, File},
    io::{self, Write as _},
    os::fd::OwnedFd,
    path::{Component, Path, PathBuf},
};

use rustix::{
    fs::{
        AtFlags, FileType, Mode, OFlags, RenameFlags, fsync, mkdirat, open, openat, renameat_with,
        statat, unlinkat,
    },
    io::{Errno, fcntl_dupfd_cloexec},
};
use sha2::{Digest as _, Sha256};
use subtle::ConstantTimeEq as _;
use uuid::Uuid;

use super::{
    MAX_COLLISION_ATTEMPTS, MAX_COMPONENT_BYTES, MAX_PATH_DEPTH, MAX_TRANSFER_BYTES,
    MAX_TRANSFER_ENTRIES, PlannedReceive, SendEntry, SendPlan, TransferError, TransferKind,
    sanitize_relative_path,
};
use crate::protocol::{OfferEntry, TransferOffer};

/// Opens (creating missing tail directories without following symlinks)
/// `receive_dir` with `O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC`.
///
/// # Errors
/// When `receive_dir` or any created segment is a symlink, not a directory, or
/// cannot be created/opened.
pub fn open_receive_root(receive_dir: &Path) -> Result<OwnedFd, TransferError> {
    let dir_flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    match open(receive_dir, dir_flags, Mode::empty()) {
        Ok(fd) => return Ok(fd),
        Err(Errno::LOOP) => {
            return Err(TransferError::UnsafeSymlink(
                receive_dir.display().to_string(),
            ));
        }
        Err(Errno::NOTDIR) => {
            if fs::symlink_metadata(receive_dir).is_ok_and(|meta| meta.file_type().is_symlink()) {
                return Err(TransferError::UnsafeSymlink(
                    receive_dir.display().to_string(),
                ));
            }
            return Err(TransferError::Io(Errno::NOTDIR.into()));
        }
        Err(Errno::NOENT) => {}
        Err(error) => return Err(TransferError::Io(error.into())),
    }

    let (ancestor, tail) = split_existing_ancestor(receive_dir)?;
    let ancestor_fd = open(&ancestor, dir_flags, Mode::empty()).map_err(|errno| {
        if errno == Errno::LOOP || errno == Errno::NOTDIR {
            TransferError::UnsafeSymlink(ancestor.display().to_string())
        } else {
            TransferError::Io(errno.into())
        }
    })?;
    ensure_subdir_fd(&ancestor_fd, &tail)
}

fn split_existing_ancestor(path: &Path) -> Result<(PathBuf, PathBuf), TransferError> {
    let mut cursor = path.to_path_buf();
    let mut missing = Vec::new();
    while !cursor.as_os_str().is_empty() {
        match fs::symlink_metadata(&cursor) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(TransferError::UnsafeSymlink(cursor.display().to_string()));
            }
            Ok(_) => break,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                missing.push(pop_missing_component(&mut cursor, path)?);
            }
            Err(error) => return Err(TransferError::Io(error)),
        }
    }
    let tail: PathBuf = missing.into_iter().rev().collect();
    Ok((cursor, tail))
}

fn pop_missing_component(
    cursor: &mut PathBuf,
    full_path: &Path,
) -> Result<OsString, TransferError> {
    let Some(name) = cursor.file_name().map(OsStr::to_os_string) else {
        return Err(TransferError::InvalidPath(full_path.display().to_string()));
    };
    if !cursor.pop() {
        return Err(TransferError::InvalidPath(full_path.display().to_string()));
    }
    Ok(name)
}

/// Walks and creates every normal component of `relative` beneath the pinned
/// directory descriptor `root_fd` using `mkdirat` + `openat(..., O_NOFOLLOW)`.
///
/// # Errors
/// When any component is non-normal, a symlink, or not a directory.
pub fn ensure_subdir_fd(root_fd: &OwnedFd, relative: &Path) -> Result<OwnedFd, TransferError> {
    let mut current = fcntl_dupfd_cloexec(root_fd, 0).map_err(io::Error::from)?;
    let dir_flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    for component in relative.components() {
        let Component::Normal(segment) = component else {
            return Err(TransferError::InvalidPath(relative.display().to_string()));
        };
        match mkdirat(&current, segment, Mode::from_bits_truncate(0o755)) {
            Ok(()) | Err(Errno::EXIST) => {}
            Err(error) => return Err(TransferError::Io(error.into())),
        }
        current = open_child_dir_nofollow(&current, segment, dir_flags)?;
    }
    Ok(current)
}

fn open_child_dir_nofollow(
    parent: &OwnedFd,
    segment: &OsStr,
    flags: OFlags,
) -> Result<OwnedFd, TransferError> {
    match openat(parent, segment, flags, Mode::empty()) {
        Ok(fd) => Ok(fd),
        Err(Errno::LOOP) => Err(TransferError::UnsafeSymlink(
            segment.to_string_lossy().into_owned(),
        )),
        Err(Errno::NOTDIR) => {
            let is_symlink = statat(parent, segment, AtFlags::SYMLINK_NOFOLLOW)
                .is_ok_and(|st| FileType::from_raw_mode(st.st_mode) == FileType::Symlink);
            if is_symlink {
                Err(TransferError::UnsafeSymlink(
                    segment.to_string_lossy().into_owned(),
                ))
            } else {
                Err(TransferError::Io(Errno::NOTDIR.into()))
            }
        }
        Err(error) => Err(TransferError::Io(error.into())),
    }
}

/// Creates all planned subdirectories relative to the pinned `root_fd`.
///
/// # Errors
/// When any directory component is a symlink or cannot be created.
pub fn create_pinned_dirs(
    root_fd: &OwnedFd,
    entries: &[(PathBuf, OfferEntry)],
) -> Result<(), TransferError> {
    for (rel_path, entry) in entries {
        if entry.is_dir {
            let _ = ensure_subdir_fd(root_fd, rel_path)?;
        }
    }
    Ok(())
}

/// Computes a non-colliding entry name inside pinned directory `dir_fd` using
/// ` (2)`, ` (3)`, ... suffixes, respecting `MAX_COMPONENT_BYTES` on UTF-8
/// boundaries and treating only `ENOENT` as available.
///
/// # Errors
/// When `statat` fails unexpectedly or `MAX_COLLISION_ATTEMPTS` are occupied.
pub fn unique_name_in_dir(dir_fd: &OwnedFd, name: &str) -> Result<String, TransferError> {
    if is_entry_absent(dir_fd, name)? {
        return Ok(name.to_owned());
    }
    for index in 2..=(MAX_COLLISION_ATTEMPTS + 1) {
        let candidate = format_suffixed_name(name, index);
        if is_entry_absent(dir_fd, &candidate)? {
            return Ok(candidate);
        }
    }
    Err(TransferError::CollisionExhausted(name.to_owned()))
}

fn is_entry_absent(dir_fd: &OwnedFd, name: &str) -> Result<bool, TransferError> {
    match statat(dir_fd, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(_) => Ok(false),
        Err(Errno::NOENT) => Ok(true),
        Err(error) => Err(TransferError::Io(error.into())),
    }
}

/// Computes a non-colliding path inside `parent` using ` (2)`, ` (3)`, ...
/// suffixes when `name` already exists.
///
/// # Errors
/// When `parent` cannot be opened safely or collision suffixes are exhausted.
pub fn unique_destination_path(parent: &Path, name: &str) -> Result<PathBuf, TransferError> {
    let dir_fd = open_receive_root(parent)?;
    let chosen = unique_name_in_dir(&dir_fd, name)?;
    Ok(parent.join(chosen))
}

fn format_suffixed_name(name: &str, index: u32) -> String {
    let (stem, ext) = split_stem_ext(name);
    let suffix = match ext {
        Some(ext) => format!(" ({index}).{ext}"),
        None => format!(" ({index})"),
    };
    if suffix.len() < MAX_COMPONENT_BYTES {
        let stem_budget = MAX_COMPONENT_BYTES - suffix.len();
        let trimmed_stem = truncate_utf8(stem, stem_budget);
        return format!("{trimmed_stem}{suffix}");
    }
    let plain_suffix = format!(" ({index})");
    let budget = MAX_COMPONENT_BYTES.saturating_sub(plain_suffix.len());
    format!("{}{plain_suffix}", truncate_utf8(name, budget))
}

fn truncate_utf8(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn split_stem_ext(name: &str) -> (&str, Option<&str>) {
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() => (stem, Some(ext)),
        _ => (name, None),
    }
}

/// Validates every entry in `offer`, rejects duplicate or conflicting relative
/// paths, pins `receive_dir` with `O_DIRECTORY | O_NOFOLLOW`, and assigns
/// collision-free relative paths beneath it.
///
/// # Errors
/// When the offer violates count, size, uniqueness, path, or symlink checks.
pub fn plan_receive_destinations(
    receive_dir: &Path,
    offer: &TransferOffer,
) -> Result<PlannedReceive, TransferError> {
    let sanitized = validate_offer_entries(offer)?;
    let root_fd = open_receive_root(receive_dir)?;
    let mut root_map: HashMap<String, String> = HashMap::new();
    let mut entries = Vec::with_capacity(sanitized.len());

    for (rel, entry) in sanitized {
        let remapped = remap_entry_root(&root_fd, &mut root_map, &rel, &entry.relative_path)?;
        entries.push((remapped, entry));
    }
    Ok(PlannedReceive {
        root_fd,
        receive_dir: receive_dir.to_path_buf(),
        entries,
    })
}

fn validate_offer_entries(
    offer: &TransferOffer,
) -> Result<Vec<(PathBuf, OfferEntry)>, TransferError> {
    if offer.entries.is_empty() || offer.entries.len() > MAX_TRANSFER_ENTRIES {
        return Err(TransferError::LimitExceeded(
            "transfer entry count out of bounds",
        ));
    }
    let mut sanitized = Vec::with_capacity(offer.entries.len());
    let mut seen_paths = HashSet::with_capacity(offer.entries.len());
    let mut file_paths = HashSet::new();
    let mut declared_sum = 0_u64;

    for entry in &offer.entries {
        let rel = sanitize_relative_path(&entry.relative_path)?;
        if !seen_paths.insert(rel.clone()) {
            return Err(TransferError::InvalidPath(format!(
                "duplicate transfer path: {}",
                entry.relative_path
            )));
        }
        if !entry.is_dir {
            file_paths.insert(rel.clone());
            declared_sum = declared_sum
                .checked_add(entry.size)
                .filter(|&sum| sum <= MAX_TRANSFER_BYTES)
                .ok_or(TransferError::LimitExceeded("transfer size exceeded"))?;
        }
        sanitized.push((rel, entry.clone()));
    }
    for (rel, _) in &sanitized {
        for ancestor in rel.ancestors().skip(1) {
            if !ancestor.as_os_str().is_empty() && file_paths.contains(ancestor) {
                return Err(TransferError::InvalidPath(format!(
                    "conflicting file/directory path: {}",
                    rel.display()
                )));
            }
        }
    }
    if declared_sum != offer.total_bytes || offer.total_bytes > MAX_TRANSFER_BYTES {
        return Err(TransferError::LimitExceeded(
            "declared total bytes did not match entries",
        ));
    }
    Ok(sanitized)
}

fn remap_entry_root(
    root_fd: &OwnedFd,
    root_map: &mut HashMap<String, String>,
    rel: &Path,
    raw_path: &str,
) -> Result<PathBuf, TransferError> {
    let mut components = rel.components();
    let Some(Component::Normal(first)) = components.next() else {
        return Err(TransferError::InvalidPath(raw_path.to_owned()));
    };
    let first_str = first
        .to_str()
        .ok_or_else(|| TransferError::InvalidPath(raw_path.to_owned()))?;
    let mapped_first = if let Some(existing) = root_map.get(first_str) {
        existing.clone()
    } else {
        let name = unique_name_in_dir(root_fd, first_str)?;
        root_map.insert(first_str.to_owned(), name.clone());
        name
    };
    let mut remapped = PathBuf::from(&mapped_first);
    for rest in components {
        remapped.push(rest);
    }
    Ok(remapped)
}

struct SendPlanBuilder {
    entries: Vec<SendEntry>,
    total_bytes: u64,
    files_total: u32,
    has_dir: bool,
    used_roots: HashMap<String, u32>,
}

/// Walks user-selected files and directories to construct a bounded outgoing
/// transfer plan, blocking symlinks and non-regular special files.
///
/// # Errors
/// When paths are empty, missing, contain unsafe symlinks, or exceed limits.
pub fn collect_send_plan(paths: &[PathBuf]) -> Result<SendPlan, TransferError> {
    if paths.is_empty() || paths.len() > MAX_TRANSFER_ENTRIES {
        return Err(TransferError::LimitExceeded(
            "invalid number of paths to send",
        ));
    }
    let mut builder = SendPlanBuilder {
        entries: Vec::new(),
        total_bytes: 0,
        files_total: 0,
        has_dir: false,
        used_roots: HashMap::new(),
    };
    for path in paths {
        builder.add_root(path)?;
    }
    Ok(builder.finish(paths))
}

impl SendPlanBuilder {
    fn add_root(&mut self, path: &Path) -> Result<(), TransferError> {
        let meta = fs::symlink_metadata(path)?;
        if meta.file_type().is_symlink() {
            return Err(TransferError::UnsafeSymlink(path.display().to_string()));
        }
        let base_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| TransferError::InvalidPath(path.display().to_string()))?;
        let root_name = deduplicate_root_name(&mut self.used_roots, base_name);
        if meta.is_dir() {
            self.has_dir = true;
            self.walk_dir(path, &root_name, 1)
        } else if meta.is_file() {
            self.push_file(path.to_path_buf(), root_name, meta.len())
        } else {
            Err(TransferError::InvalidPath(format!(
                "{} is neither a regular file nor a directory",
                path.display()
            )))
        }
    }

    fn push_file(
        &mut self,
        source_path: PathBuf,
        relative_path: String,
        size: u64,
    ) -> Result<(), TransferError> {
        if self.entries.len() >= MAX_TRANSFER_ENTRIES {
            return Err(TransferError::LimitExceeded("too many transfer entries"));
        }
        sanitize_relative_path(&relative_path)?;
        self.total_bytes = self
            .total_bytes
            .checked_add(size)
            .filter(|&sum| sum <= MAX_TRANSFER_BYTES)
            .ok_or(TransferError::LimitExceeded("transfer size exceeded"))?;
        self.files_total = self.files_total.saturating_add(1);
        self.entries.push(SendEntry {
            source_path,
            relative_path,
            size,
            is_dir: false,
        });
        Ok(())
    }

    fn walk_dir(
        &mut self,
        dir: &Path,
        rel_prefix: &str,
        depth: usize,
    ) -> Result<(), TransferError> {
        if depth > MAX_PATH_DEPTH {
            return Err(TransferError::LimitExceeded("directory depth exceeded"));
        }
        if self.entries.len() >= MAX_TRANSFER_ENTRIES {
            return Err(TransferError::LimitExceeded("too many transfer entries"));
        }
        sanitize_relative_path(rel_prefix)?;
        self.entries.push(SendEntry {
            source_path: dir.to_path_buf(),
            relative_path: rel_prefix.to_owned(),
            size: 0,
            is_dir: true,
        });

        let mut children: Vec<_> = fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
        children.sort_by_key(fs::DirEntry::file_name);
        for child in children {
            self.walk_child(&child, rel_prefix, depth)?;
        }
        Ok(())
    }

    fn walk_child(
        &mut self,
        child: &fs::DirEntry,
        rel_prefix: &str,
        depth: usize,
    ) -> Result<(), TransferError> {
        let child_path = child.path();
        let meta = fs::symlink_metadata(&child_path)?;
        if meta.file_type().is_symlink() {
            return Err(TransferError::UnsafeSymlink(
                child_path.display().to_string(),
            ));
        }
        let name = child
            .file_name()
            .into_string()
            .map_err(|_| TransferError::InvalidPath(child_path.display().to_string()))?;
        let child_rel = format!("{rel_prefix}/{name}");
        if meta.is_dir() {
            self.walk_dir(&child_path, &child_rel, depth + 1)
        } else if meta.is_file() {
            self.push_file(child_path, child_rel, meta.len())
        } else {
            Err(TransferError::InvalidPath(format!(
                "{} is not a regular file or directory",
                child_path.display()
            )))
        }
    }

    fn finish(self, paths: &[PathBuf]) -> SendPlan {
        let kind = if self.has_dir && paths.len() == 1 {
            TransferKind::Folder
        } else {
            TransferKind::Files
        };
        let title = if paths.len() == 1 {
            paths[0]
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("Transfer")
                .to_owned()
        } else {
            format!("{} items", paths.len())
        };
        SendPlan {
            kind,
            title,
            total_bytes: self.total_bytes,
            files_total: self.files_total,
            entries: self.entries,
        }
    }
}

fn deduplicate_root_name(used: &mut HashMap<String, u32>, base: &str) -> String {
    let count = used.entry(base.to_owned()).or_insert(0);
    *count += 1;
    if *count == 1 {
        base.to_owned()
    } else {
        format_suffixed_name(base, *count)
    }
}

/// Streams one incoming file into a `.part` file opened directly beneath a
/// pinned `O_DIRECTORY | O_NOFOLLOW` parent FD, verifying size and constant-time
/// SHA-256 before `sync_all` + `renameat_with(RENAME_NOREPLACE)` + dir `fsync`.
pub struct IncomingFileWriter {
    parent_fd: OwnedFd,
    part_name: String,
    target_name: String,
    display_dir: PathBuf,
    expected_size: u64,
    written: u64,
    hasher: Sha256,
    file: Option<File>,
    persisted: bool,
}

impl IncomingFileWriter {
    /// Creates an exclusive `0600` `.part` file inside `relative_target`'s
    /// parent directory relative to pinned `root_fd`.
    ///
    /// # Errors
    /// When parent creation, `O_NOFOLLOW` checks, or `.part` creation fail.
    pub fn create(
        root_fd: &OwnedFd,
        receive_dir: &Path,
        relative_target: &Path,
        expected_size: u64,
    ) -> Result<Self, TransferError> {
        let target_name = relative_target
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| TransferError::InvalidPath(relative_target.display().to_string()))?
            .to_owned();
        let parent_rel = relative_target.parent().unwrap_or(Path::new(""));
        let parent_fd = ensure_subdir_fd(root_fd, parent_rel)?;
        let part_name = format!(".{}.part", Uuid::new_v4().simple());
        let fd = openat(
            &parent_fd,
            &part_name,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_bits_truncate(0o600),
        )
        .map_err(|errno| TransferError::Io(errno.into()))?;
        let display_dir = if parent_rel.as_os_str().is_empty() {
            receive_dir.to_path_buf()
        } else {
            receive_dir.join(parent_rel)
        };
        Ok(Self {
            parent_fd,
            part_name,
            target_name,
            display_dir,
            expected_size,
            written: 0,
            hasher: Sha256::new(),
            file: Some(File::from(fd)),
            persisted: false,
        })
    }

    /// Appends `data` at `offset`, enforcing strict sequential offsets and size bounds.
    ///
    /// # Errors
    /// When the offset is out of order, declared size is exceeded, or writing fails.
    pub fn write_chunk(&mut self, offset: u64, data: &[u8]) -> Result<(), TransferError> {
        if offset != self.written {
            return Err(TransferError::SizeMismatch {
                path: self.target_name.clone(),
                expected: self.written,
                actual: offset,
            });
        }
        let next = self
            .written
            .checked_add(data.len() as u64)
            .ok_or(TransferError::LimitExceeded("file size overflow"))?;
        if next > self.expected_size {
            return Err(TransferError::SizeMismatch {
                path: self.target_name.clone(),
                expected: self.expected_size,
                actual: next,
            });
        }
        let file = self
            .file
            .as_mut()
            .ok_or_else(|| TransferError::Io(io::Error::other("writer already closed")))?;
        file.write_all(data)?;
        self.hasher.update(data);
        self.written = next;
        Ok(())
    }

    /// Verifies exact size and constant-time SHA-256 digest, calls `sync_all`,
    /// and atomically renames the `.part` file into `parent_fd` with
    /// `RenameFlags::NOREPLACE` followed by directory `fsync`.
    ///
    /// # Errors
    /// When size or digest mismatches, syncing fails, or atomic rename fails.
    pub fn finish(mut self, expected_sha256_hex: &str) -> Result<PathBuf, TransferError> {
        if self.written != self.expected_size {
            return Err(TransferError::SizeMismatch {
                path: self.target_name.clone(),
                expected: self.expected_size,
                actual: self.written,
            });
        }
        let mut expected = [0_u8; 32];
        if hex::decode_to_slice(expected_sha256_hex, &mut expected).is_err() {
            return Err(TransferError::ChecksumMismatch(self.target_name.clone()));
        }
        let actual: [u8; 32] = self.hasher.clone().finalize().into();
        if !bool::from(actual.ct_eq(&expected)) {
            return Err(TransferError::ChecksumMismatch(self.target_name.clone()));
        }
        if let Some(file) = self.file.take() {
            file.sync_all()?;
        }
        let final_name = persist_pinned(&self.parent_fd, &self.part_name, &self.target_name)?;
        self.persisted = true;
        Ok(self.display_dir.join(final_name))
    }
}

impl Drop for IncomingFileWriter {
    fn drop(&mut self) {
        self.file.take();
        if !self.persisted {
            let _ = unlinkat(&self.parent_fd, &self.part_name, AtFlags::empty());
        }
    }
}

fn persist_pinned(
    parent_fd: &OwnedFd,
    part_name: &str,
    target_name: &str,
) -> Result<String, TransferError> {
    let mut candidate = target_name.to_owned();
    for _ in 0..MAX_COLLISION_ATTEMPTS {
        match renameat_with(
            parent_fd,
            part_name,
            parent_fd,
            &candidate,
            RenameFlags::NOREPLACE,
        ) {
            Ok(()) => {
                fsync(parent_fd).map_err(|errno| TransferError::Io(errno.into()))?;
                return Ok(candidate);
            }
            Err(Errno::EXIST) => {
                candidate = unique_name_in_dir(parent_fd, target_name)?;
            }
            Err(error) => return Err(TransferError::Io(error.into())),
        }
    }
    Err(TransferError::CollisionExhausted(target_name.to_owned()))
}
