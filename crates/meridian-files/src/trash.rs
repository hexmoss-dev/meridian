//! The trash, as the freedesktop trash specification has it: files on the
//! home folder's drive go to the home trash in the data folder; each other
//! drive keeps the user's part of the trash at its top, in a shared
//! `.Trash` the administrator made (sticky, no link) or in `.Trash-UID`.

use std::{
    ffi::{OsStr, OsString},
    fmt::Write as _,
    fs::{self, DirBuilder, OpenOptions},
    io::{self, Read as _, Write as _},
    os::{
        fd::OwnedFd,
        unix::{
            ffi::{OsStrExt, OsStringExt},
            fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
        },
    },
    path::{Component, Path, PathBuf},
};

/// Why a file could not be put in the trash.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{} is on a system drive, which has no trash", .0.display())]
    SystemDrive(PathBuf),
    #[error("cannot put {} in the trash: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("cannot put {} back from the trash: {source}", path.display())]
    PutBack {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

/// The home trash: `Trash` in the data folder.
pub fn home() -> PathBuf {
    meridian_dirs::data_home().join("Trash")
}

/// Puts the file or folder at `path` in the trash; where it went.
///
/// # Errors
/// When it is not there, is on a system drive, or cannot be moved into
/// the trash of its drive.
pub fn put(path: &Path) -> Result<PathBuf, Error> {
    put_in(path, &home())
}

fn put_in(path: &Path, home: &Path) -> Result<PathBuf, Error> {
    let failed = |source| Error::Io {
        path: path.to_owned(),
        source,
    };
    let path = absolute(path).map_err(failed)?;
    let device = path.symlink_metadata().map_err(failed)?.dev();
    let home_device = home
        .ancestors()
        .find_map(|folder| folder.metadata().ok())
        .map(|folder| folder.dev());
    let uid = rustix::process::getuid().as_raw();
    let (trash, top) = if home_device == Some(device) {
        make_folder(home).map_err(failed)?;
        (home.to_owned(), None)
    } else {
        let Some(top) = drive_top_of(&path, device) else {
            return Err(failed(io::Error::from(rustix::io::Errno::XDEV)));
        };
        if is_system_path(&top) {
            return Err(Error::SystemDrive(path));
        }
        (drive_trash(&top, uid).map_err(failed)?, Some(top))
    };
    for part in ["files", "info"] {
        let part = trash.join(part);
        make_folder(&part).map_err(failed)?;
        if !owned(&part, uid) {
            return Err(failed(not_own(&part)));
        }
    }
    let named = top
        .as_deref()
        .and_then(|top| path.strip_prefix(top).ok())
        .unwrap_or(&path);
    let info = format!(
        "[Trash Info]\nPath={}\nDeletionDate={}\n",
        escape(named),
        jiff::ZonedDateTime::now().strftime("%Y-%m-%dT%H:%M:%S")
    );
    move_into_trash(&trash, &path, &info).map_err(failed)
}

// A .trashinfo file holds only a header, an encoded path, and a timestamp;
// 64 KiB covers any valid path while blocking oversized or special files.
const MAX_TRASHINFO_BYTES: u64 = 64 * 1024;

/// Puts what is at `trashed` in a trash back where its info file says it
/// came from; where that is.
///
/// # Errors
/// When its info file cannot be read, or something else took its place.
pub fn put_back(trashed: &Path) -> Result<PathBuf, Error> {
    let failed = |source| Error::PutBack {
        path: trashed.to_owned(),
        source,
    };
    let (trash, info_file) = trashed_layout(trashed).map_err(failed)?;
    let info = read_trashinfo(&info_file).map_err(failed)?;
    let named = (info.lines())
        .find_map(|line| line.strip_prefix("Path="))
        .and_then(|named| crate::percent_decode_path(named.trim()))
        .ok_or_else(|| {
            failed(io::Error::new(
                io::ErrorKind::InvalidData,
                "an info file with no path",
            ))
        })?;
    let original = restore_target(trash, named).map_err(failed)?;
    move_unless_taken(trashed, &original).map_err(failed)?;
    if let Err(error) = fs::remove_file(&info_file) {
        tracing::warn!("cannot delete {}: {error}", info_file.display());
    }
    Ok(original)
}

fn read_trashinfo(path: &Path) -> io::Result<String> {
    // O_NONBLOCK prevents FIFOs from blocking a reader in open(2).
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
    if metadata.len() > MAX_TRASHINFO_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} exceeds {MAX_TRASHINFO_BYTES} bytes", path.display()),
        ));
    }
    let mut bytes = Vec::new();
    file.take(MAX_TRASHINFO_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_TRASHINFO_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} exceeds {MAX_TRASHINFO_BYTES} bytes", path.display()),
        ));
    }
    String::from_utf8(bytes).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

fn trashed_layout(trashed: &Path) -> io::Result<(&Path, PathBuf)> {
    let not_trashed = || io::Error::new(io::ErrorKind::InvalidInput, "not in a trash");
    let name = trashed.file_name().ok_or_else(not_trashed)?;
    let files = trashed
        .parent()
        .filter(|parent| parent.file_name() == Some(OsStr::new("files")))
        .ok_or_else(not_trashed)?;
    let trash = files.parent().ok_or_else(not_trashed)?;
    if trash.parent().is_some_and(|parent| {
        parent.file_name() == Some(OsStr::new(".Trash"))
            && !parent.symlink_metadata().is_ok_and(|meta| meta.is_dir())
    }) {
        return Err(not_trashed());
    }
    let info_dir = trash.join("info");
    let uid = rustix::process::getuid().as_raw();
    for folder in [trash, files, info_dir.as_path()] {
        if !owned(folder, uid) {
            return Err(not_own(folder));
        }
    }
    let mut info_name = name.to_owned();
    info_name.push(".trashinfo");
    Ok((trash, info_dir.join(info_name)))
}

fn is_drive_trash(trash: &Path) -> bool {
    trash
        .file_name()
        .and_then(OsStr::to_str)
        .is_some_and(|name| name.starts_with(".Trash-"))
        || trash
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|name| name == ".Trash")
}

fn restore_target(trash: &Path, named: PathBuf) -> io::Result<PathBuf> {
    let invalid = |message| io::Error::new(io::ErrorKind::InvalidData, message);
    let raw = named.as_os_str().as_bytes();
    if raw.is_empty()
        || raw.contains(&0)
        || named
            .components()
            .any(|component| matches!(component, Component::ParentDir))
        || !matches!(named.components().next_back(), Some(Component::Normal(_)))
    {
        return Err(invalid("invalid restore path"));
    }
    if !is_drive_trash(trash) {
        return Ok(if named.is_absolute() {
            named
        } else {
            top_of(trash).join(named)
        });
    }
    let top = top_of(trash);
    let top_canon = top.canonicalize()?;
    let original = if named.is_absolute() {
        if (!named.starts_with(top) && !named.starts_with(&top_canon))
            || named == top
            || named == top_canon
        {
            return Err(invalid("restore path outside drive"));
        }
        named
    } else {
        top.join(named)
    };
    let parent = original
        .parent()
        .ok_or_else(|| invalid("invalid restore path"))?;
    if !parent.canonicalize()?.starts_with(&top_canon) {
        return Err(invalid("restore path outside drive"));
    }
    Ok(original)
}

fn top_of(trash: &Path) -> &Path {
    let above = trash.parent().unwrap_or(trash);
    if above.file_name().is_some_and(|name| name == ".Trash") {
        above.parent().unwrap_or(above)
    } else {
        above
    }
}

fn move_unless_taken(from: &Path, to: &Path) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
        // Some file systems cannot be asked not to replace.
        Err(rustix::io::Errno::INVAL | rustix::io::Errno::NOSYS | rustix::io::Errno::OPNOTSUPP) => {
            if to.symlink_metadata().is_ok() {
                Err(io::Error::from(io::ErrorKind::AlreadyExists))
            } else {
                fs::rename(from, to)
            }
        }
        moved => moved.map_err(io::Error::from),
    }
}

fn absolute(path: &Path) -> io::Result<PathBuf> {
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "a path with no name"))?;
    let folder = match path.parent() {
        Some(folder) if !folder.as_os_str().is_empty() => folder,
        _ => Path::new("."),
    };
    Ok(folder.canonicalize()?.join(name))
}

fn drive_top_of(path: &Path, device: u64) -> Option<PathBuf> {
    let mut top = path.parent()?;
    if top.metadata().map(|meta| meta.dev()).ok() != Some(device) {
        return None;
    }
    while let Some(above) = top.parent() {
        if above.metadata().map(|above| above.dev()).ok() != Some(device) {
            break;
        }
        top = above;
    }
    Some(top.to_owned())
}

fn drive_trash(top: &Path, uid: u32) -> io::Result<PathBuf> {
    if let Some(shared) = shared_trash(top) {
        let own = shared.join(uid.to_string());
        if make_folder(&own).is_ok() && owned(&own, uid) {
            return Ok(own);
        }
    }
    let own = top.join(format!(".Trash-{uid}"));
    make_folder(&own)?;
    if owned(&own, uid) {
        Ok(own)
    } else {
        Err(not_own(&own))
    }
}

fn not_own(folder: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!("{} is not the user's own folder", folder.display()),
    )
}

fn shared_trash(top: &Path) -> Option<PathBuf> {
    let shared = top.join(".Trash");
    shared
        .symlink_metadata()
        .is_ok_and(|shared| shared.is_dir() && shared.permissions().mode() & 0o1000 != 0)
        .then_some(shared)
}

fn owned(folder: &Path, uid: u32) -> bool {
    folder
        .symlink_metadata()
        .is_ok_and(|folder| folder.is_dir() && folder.uid() == uid)
}

fn usable(trash: &Path, uid: u32) -> bool {
    owned(trash, uid)
        && ["files", "info"].into_iter().all(|part| {
            let part = trash.join(part);
            match part.symlink_metadata() {
                Ok(_) => owned(&part, uid),
                Err(error) => error.kind() == io::ErrorKind::NotFound,
            }
        })
}

fn make_folder(folder: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(folder)
}

// Linux NAME_MAX (255) minus ".trashinfo" (10 bytes).
const MAX_TRASH_NAME_BYTES: usize = 255 - ".trashinfo".len();

fn truncate_bytes(bytes: &[u8], limit: usize) -> &[u8] {
    if bytes.len() <= limit {
        return bytes;
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        &bytes[..text.floor_char_boundary(limit)]
    } else {
        &bytes[..limit]
    }
}

fn trash_candidate_name(stem: &[u8], extension: &[u8], number: u32) -> OsString {
    let suffix = if number == 1 {
        String::new()
    } else {
        format!(".{number}")
    };
    let suffix_bytes = suffix.as_bytes();
    let max_ext = MAX_TRASH_NAME_BYTES.saturating_sub(suffix_bytes.len() + 1);
    let kept_ext = if extension.len() <= max_ext {
        extension
    } else {
        &[]
    };
    let max_stem = MAX_TRASH_NAME_BYTES.saturating_sub(suffix_bytes.len() + kept_ext.len());
    let kept_stem = truncate_bytes(stem, max_stem);
    let mut name = Vec::with_capacity(kept_stem.len() + suffix_bytes.len() + kept_ext.len());
    name.extend_from_slice(kept_stem);
    name.extend_from_slice(suffix_bytes);
    name.extend_from_slice(kept_ext);
    OsString::from_vec(name)
}

fn move_into_trash(trash: &Path, path: &Path, info: &str) -> io::Result<PathBuf> {
    let name = path.file_name().unwrap_or_default();
    let (stem, extension) = match name.as_bytes().iter().rposition(|byte| *byte == b'.') {
        Some(dot) if dot > 0 => name.as_bytes().split_at(dot),
        _ => (name.as_bytes(), &[][..]),
    };
    for number in 1_u32.. {
        let name = trash_candidate_name(stem, extension, number);
        let mut info_name = name.clone();
        info_name.push(".trashinfo");
        let info_file = trash.join("info").join(info_name);
        let mut file = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&info_file)
        {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        };
        if let Err(error) = file.write_all(info.as_bytes()) {
            let _ = fs::remove_file(&info_file);
            return Err(error);
        }
        drop(file);
        let to = trash.join("files").join(&name);
        match move_unless_taken(path, &to) {
            Ok(()) => return Ok(to),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                let _ = fs::remove_file(&info_file);
            }
            Err(error) => {
                let _ = fs::remove_file(&info_file);
                return Err(error);
            }
        }
    }
    unreachable!("a name is found before the numbers run out")
}

fn escape(path: &Path) -> String {
    let mut escaped = String::new();
    for byte in path.as_os_str().as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                escaped.push(char::from(*byte));
            }
            byte => {
                let _ = write!(escaped, "%{byte:02X}");
            }
        }
    }
    escaped
}

/// The mount table: its descriptor is flagged with priority data and an
/// error each time a drive is mounted or unmounted, for a loop to poll.
pub struct MountTable(fs::File);

impl MountTable {
    /// # Errors
    /// When the process's mount table cannot be read.
    pub fn open() -> io::Result<Self> {
        fs::File::open("/proc/self/mounts").map(Self)
    }
}

impl From<MountTable> for OwnedFd {
    fn from(table: MountTable) -> Self {
        table.0.into()
    }
}

/// The tops of the drives a part of the trash can be on: those mounted
/// for the user to write to, not the system's own.
pub fn drive_tops() -> Vec<PathBuf> {
    fs::read_to_string("/proc/self/mounts")
        .map(|mounts| mounts.lines().filter_map(drive_top).collect())
        .unwrap_or_default()
}

fn drive_top(line: &str) -> Option<PathBuf> {
    let mut fields = line.split(' ');
    let (device, top, kind, options) = (
        fields.next()?,
        unescape(fields.next()?),
        fields.next()?,
        fields.next()?,
    );
    let usable = !options.split(',').any(|option| option == "ro")
        && !SYSTEM_KINDS.contains(&kind)
        && !SYSTEM_DEVICES.contains(&device)
        && !is_system_path(&top);
    usable.then_some(top)
}

const SYSTEM_KINDS: &[&str] = &[
    "autofs",
    "binfmt_misc",
    "bpf",
    "cgroup",
    "cgroup2",
    "configfs",
    "debugfs",
    "devpts",
    "devtmpfs",
    "efivarfs",
    "fusectl",
    "hugetlbfs",
    "mqueue",
    "nfsd",
    "nsfs",
    "overlay",
    "proc",
    "pstore",
    "rootfs",
    "rpc_pipefs",
    "securityfs",
    "selinuxfs",
    "squashfs",
    "sysfs",
    "tmpfs",
    "tracefs",
];

const SYSTEM_DEVICES: &[&str] = &[
    "devpts", "devtmpfs", "none", "proc", "rootfs", "sysfs", "tmpfs",
];

const SYSTEM_PATHS: &[&str] = &[
    "/",
    "/bin",
    "/boot",
    "/boot/efi",
    "/dev",
    "/efi",
    "/etc",
    "/home",
    "/lib",
    "/lib64",
    "/media",
    "/mnt",
    "/opt",
    "/proc",
    "/root",
    "/run",
    "/sbin",
    "/srv",
    "/sys",
    "/sysroot",
    "/tmp",
    "/usr",
    "/usr/local",
    "/var",
    "/var/log",
    "/var/tmp",
];

fn is_system_path(top: &Path) -> bool {
    let Some(text) = top.to_str() else {
        return false;
    };
    SYSTEM_PATHS.contains(&text)
        || [
            "/dev/",
            "/proc/",
            "/sys/",
            "/var/lib/",
            "/var/run/",
            "/snap/",
        ]
        .iter()
        .any(|prefix| text.starts_with(prefix))
        || (text.starts_with("/run/") && !text.starts_with("/run/media/"))
}

fn unescape(field: &str) -> PathBuf {
    let mut path = Vec::with_capacity(field.len());
    let mut rest = field.as_bytes();
    while let Some((&first, after)) = rest.split_first() {
        let octal = after.get(..3).filter(|digits| {
            first == b'\\' && digits.iter().all(|digit| (b'0'..=b'7').contains(digit))
        });
        if let Some(digits) = octal {
            path.push(digits.iter().fold(0_u8, |byte, digit| {
                byte.wrapping_mul(8).wrapping_add(digit - b'0')
            }));
            rest = &after[3..];
        } else {
            path.push(first);
            rest = after;
        }
    }
    PathBuf::from(OsString::from_vec(path))
}

/// The parts of the trash there are, the home trash first, among those on
/// the drives at `tops`. It reads the drives, so it is run off a loop.
pub fn folders(tops: &[PathBuf]) -> Vec<PathBuf> {
    let uid = rustix::process::getuid().as_raw();
    std::iter::once(home())
        .chain(tops.iter().flat_map(|top| {
            shared_trash(top)
                .map(|shared| shared.join(uid.to_string()))
                .into_iter()
                .chain([top.join(format!(".Trash-{uid}"))])
        }))
        .filter(|trash| usable(trash, uid))
        .collect()
}

/// Whether any of the parts of the trash `trashes` holds anything.
pub fn full(trashes: &[PathBuf]) -> bool {
    trashes.iter().any(|trash| {
        fs::read_dir(trash.join("files")).is_ok_and(|mut entries| entries.next().is_some())
    })
}

/// Deletes what is in the parts of the trash `trashes` for good.
pub fn empty(trashes: &[PathBuf]) {
    let uid = rustix::process::getuid().as_raw();
    for trash in trashes {
        for part in ["files", "info"] {
            delete_inside(&trash.join(part), uid);
        }
        let _ = fs::remove_file(trash.join("directorysizes"));
    }
}

fn make_owned_dirs_writable(folder: &Path, uid: u32) {
    let mut stack = vec![folder.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(meta) = dir.symlink_metadata() else {
            continue;
        };
        if !meta.is_dir() || meta.uid() != uid {
            continue;
        }
        let mode = meta.permissions().mode();
        if mode & 0o700 != 0o700 {
            let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(mode | 0o700));
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                stack.push(entry.path());
            }
        }
    }
}

fn delete_inside(folder: &Path, uid: u32) {
    if !owned(folder, uid) {
        return;
    }
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let removed = if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            match fs::remove_dir_all(&path) {
                Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                    make_owned_dirs_writable(&path, uid);
                    fs::remove_dir_all(&path)
                }
                other => other,
            }
        } else {
            fs::remove_file(&path)
        };
        if let Err(error) = removed {
            tracing::warn!("cannot delete {}: {error}", path.display());
        }
    }
}

#[cfg(test)]
mod tests;
