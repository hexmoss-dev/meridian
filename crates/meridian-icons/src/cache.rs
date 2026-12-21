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

use super::{Directory, Folder, IconTheme, Kind, MAX_WATCHED_PATHS, Spec, Theme, modified};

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
    let file = File::open(file_path(cache_dir, name)).ok()?;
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
    let _ = fs::set_permissions(cache_dir, Permissions::from_mode(0o700));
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
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let temp_path = cache_dir.join(format!(".icon-theme-{pid}-{seq}.tmp"));
    let mut guard = TempGuard(Some(temp_path.clone()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temp_path)?;
    file.write_all(bytes)?;
    drop(file);
    fs::rename(&temp_path, target)?;
    guard.0 = None;
    Ok(())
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
        themes.push(decode_theme(&mut reader)?);
    }
    let root_folder_count = reader.count(MAX_BASE_PATHS, 8)?;
    let mut bases = Vec::with_capacity(root_folder_count);
    for _ in 0..root_folder_count {
        bases.push(decode_folder(&mut reader)?);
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

fn decode_theme(reader: &mut Reader<'_>) -> Option<Theme> {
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
            folders.push(decode_folder(reader)?);
        }
        directories.push(Directory { spec, folders });
    }
    Some(Theme { specs, directories })
}

fn decode_spec(reader: &mut Reader<'_>) -> Option<Spec> {
    let path = reader.string()?;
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

fn decode_folder(reader: &mut Reader<'_>) -> Option<Folder> {
    let path = reader.path()?;
    let entry_count = reader.count(MAX_ENTRIES_PER_FOLDER, 4)?;
    let mut entries = HashSet::with_capacity(entry_count);
    for _ in 0..entry_count {
        entries.insert(OsString::from_vec(reader.bytes()?.to_vec()));
    }
    Some(Folder {
        path,
        entries: OnceLock::from(entries),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_theme_tree(base: &Path) {
        let write_file = |rel: &str, text: &str| {
            let path = base.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        write_file(
            "Sample/index.theme",
            "[Icon Theme]\nDirectories=16x16/apps,scalable/apps\n\
             [16x16/apps]\nSize=16\nType=Fixed\n\
             [scalable/apps]\nSize=48\nType=Scalable\nMinSize=8\nMaxSize=512\n",
        );
        write_file("Sample/16x16/apps/alpha.png", "");
        write_file("Sample/scalable/apps/beta.svg", "<svg/>");
        write_file("Sample/scalable/apps/ignored.xpm", "");
    }

    #[test]
    fn disk_cache_hits_on_reload_with_restricted_permissions() {
        let root = tempfile::tempdir().unwrap();
        let icons = root.path().join("icons");
        let cache_dir = root.path().join("cache/meridian");
        make_theme_tree(&icons);

        let bases = vec![icons.clone()];
        assert!(read(&cache_dir, "Sample", &bases, 0).is_none());

        let first = IconTheme::load_in_cached(bases.clone(), "Sample", &cache_dir);
        assert_eq!(
            first.find("alpha", 16, 1),
            Some(icons.join("Sample/16x16/apps/alpha.png"))
        );
        assert_eq!(
            first.find("beta", 48, 1),
            Some(icons.join("Sample/scalable/apps/beta.svg"))
        );

        let cached_file = file_path(&cache_dir, "Sample");
        assert!(cached_file.is_file());
        assert_eq!(
            fs::metadata(&cache_dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(&cached_file).unwrap().permissions().mode() & 0o777,
            0o600
        );

        let hit = read(&cache_dir, "Sample", &bases, 7).expect("warm cache hit");
        assert_eq!(hit.loaded_revision(), 7);
        assert!(
            hit.themes[0].directories[0].folders[0]
                .entries
                .get()
                .is_some(),
            "cache hit pre-populates folder filename sets without read_dir"
        );
        assert_eq!(
            hit.find("alpha", 16, 1),
            Some(icons.join("Sample/16x16/apps/alpha.png"))
        );
        assert_eq!(
            hit.find("beta", 48, 1),
            Some(icons.join("Sample/scalable/apps/beta.svg"))
        );
        assert_eq!(hit.find("ignored", 48, 1), None);
    }

    #[test]
    fn disk_cache_invalidates_on_mtime_and_base_paths_mismatch() {
        let root = tempfile::tempdir().unwrap();
        let icons = root.path().join("icons");
        let cache_dir = root.path().join("cache/meridian");
        make_theme_tree(&icons);

        let bases = vec![icons.clone()];
        let _ = IconTheme::load_in_cached(bases.clone(), "Sample", &cache_dir);
        assert!(read(&cache_dir, "Sample", &bases, 0).is_some());

        let other_bases = vec![icons.clone(), root.path().join("extra")];
        assert!(read(&cache_dir, "Sample", &other_bases, 0).is_none());

        let scalable = icons.join("Sample/scalable/apps");
        let prev_mtime = modified(&scalable);
        fs::write(scalable.join("gamma.svg"), "<svg/>").unwrap();
        if modified(&scalable) == prev_mtime {
            let later = SystemTime::now() + Duration::from_secs(2);
            File::open(&scalable).unwrap().set_modified(later).unwrap();
        }
        assert!(
            read(&cache_dir, "Sample", &bases, 0).is_none(),
            "modified folder mtime must invalidate cached index"
        );

        let reloaded = IconTheme::load_in_cached(bases.clone(), "Sample", &cache_dir);
        assert_eq!(
            reloaded.find("gamma", 48, 1),
            Some(scalable.join("gamma.svg"))
        );
        let rewritten = read(&cache_dir, "Sample", &bases, 0).expect("rewritten cache hit");
        assert_eq!(
            rewritten.find("gamma", 48, 1),
            Some(scalable.join("gamma.svg"))
        );
    }

    #[test]
    fn disk_cache_falls_back_on_corrupt_truncated_wrong_version_and_oversized() {
        let root = tempfile::tempdir().unwrap();
        let icons = root.path().join("icons");
        let cache_dir = root.path().join("cache/meridian");
        make_theme_tree(&icons);
        let bases = vec![icons.clone()];

        let _ = IconTheme::load_in_cached(bases.clone(), "Sample", &cache_dir);
        let path = file_path(&cache_dir, "Sample");
        let valid = fs::read(&path).unwrap();

        let mut wrong_version = valid.clone();
        wrong_version[8..12].copy_from_slice(&(SCHEMA_VERSION + 1).to_le_bytes());

        let mut huge_count = Vec::new();
        huge_count.extend_from_slice(MAGIC);
        push_u32(&mut huge_count, SCHEMA_VERSION);
        push_bytes(&mut huge_count, b"Sample");
        push_u32(&mut huge_count, u32::MAX);

        let truncated = valid[..valid.len() / 2].to_vec();
        let mut with_trailing = valid;
        with_trailing.push(0xAA);

        for bad in [
            b"not-a-cache".to_vec(),
            wrong_version,
            huge_count,
            truncated,
            with_trailing,
        ] {
            fs::write(&path, &bad).unwrap();
            assert!(read(&cache_dir, "Sample", &bases, 0).is_none());
            let fallback = IconTheme::load_in_cached(bases.clone(), "Sample", &cache_dir);
            assert_eq!(
                fallback.find("alpha", 16, 1),
                Some(icons.join("Sample/16x16/apps/alpha.png"))
            );
            assert!(
                read(&cache_dir, "Sample", &bases, 0).is_some(),
                "fallback must rewrite a valid cache"
            );
        }
    }
}
