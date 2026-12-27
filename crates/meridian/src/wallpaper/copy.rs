//! Each wallpaper's picture kept ready to show: decoded once, scaled down to
//! just cover the displays, and written as its premultiplied pixels to the
//! user's cache.
//! Showing it is then a read: a large picture takes seconds to decode on a
//! slow machine, its copy at a display's size a few milliseconds to read.
//!
//! A copy names the file it was made from, that file's length, inode and
//! time of change, and the size it was made to cover, and is read only
//! while all of them hold. Copies of pictures not set are deleted.

use std::{
    fs::{self, File},
    hash::BuildHasher,
    io::{self, BufReader, Read, Write},
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
    sync::{
        Condvar, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

use super::Picture;

const MAGIC: &[u8; 16] = b"meridian-wallp1\n";
/// The longest side a copy is read with, past any display.
const MAX_SIDE: u32 = 1 << 15;
/// The longest file name a copy is read naming.
const MAX_PATH: u32 = 1 << 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Source {
    pub path: PathBuf,
    length: u64,
    inode: u64,
    modified: (i64, i64),
}

impl Source {
    pub fn of(path: &Path) -> io::Result<Self> {
        let metadata = fs::metadata(path)?;
        Ok(Self {
            path: path.to_owned(),
            length: metadata.len(),
            inode: metadata.ino(),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
        })
    }
}

fn copy_path(folder: &Path, path: &Path) -> PathBuf {
    // Fixed keys: the same file names the same copy each time.
    let hash = std::hash::BuildHasherDefault::<std::hash::DefaultHasher>::default()
        .hash_one(path.as_os_str().as_bytes());
    folder.join(format!("{hash:016x}.rgba"))
}

#[derive(Debug, PartialEq, Eq)]
struct Header {
    source: Source,
    cover: Option<(u32, u32)>,
    width: u32,
    height: u32,
}

impl Header {
    fn written(&self) -> Vec<u8> {
        let path = self.source.path.as_os_str().as_bytes();
        let (cover_width, cover_height) = self.cover.unwrap_or((0, 0));
        let mut bytes = MAGIC.to_vec();
        bytes.extend(self.source.length.to_le_bytes());
        bytes.extend(self.source.inode.to_le_bytes());
        bytes.extend(self.source.modified.0.to_le_bytes());
        bytes.extend(self.source.modified.1.to_le_bytes());
        for word in [cover_width, cover_height, self.width, self.height] {
            bytes.extend(word.to_le_bytes());
        }
        bytes.extend(u32::try_from(path.len()).unwrap_or(u32::MAX).to_le_bytes());
        bytes.extend(path);
        bytes
    }

    fn read(file: &mut impl Read) -> io::Result<Self> {
        let invalid = |what: &str| io::Error::new(io::ErrorKind::InvalidData, what.to_owned());
        let mut magic = [0; MAGIC.len()];
        file.read_exact(&mut magic)?;
        if &magic != MAGIC {
            return Err(invalid("not a wallpaper copy"));
        }
        let mut eight = || -> io::Result<[u8; 8]> {
            let mut bytes = [0; 8];
            file.read_exact(&mut bytes)?;
            Ok(bytes)
        };
        let length = u64::from_le_bytes(eight()?);
        let inode = u64::from_le_bytes(eight()?);
        let seconds = i64::from_le_bytes(eight()?);
        let nanoseconds = i64::from_le_bytes(eight()?);
        let mut word = || -> io::Result<u32> {
            let mut bytes = [0; 4];
            file.read_exact(&mut bytes)?;
            Ok(u32::from_le_bytes(bytes))
        };
        let (cover_width, cover_height) = (word()?, word()?);
        let (width, height) = (word()?, word()?);
        let path_length = word()?;
        if !(1..=MAX_SIDE).contains(&width)
            || !(1..=MAX_SIDE).contains(&height)
            || path_length > MAX_PATH
        {
            return Err(invalid("sizes out of range"));
        }
        let mut path = vec![0; path_length as usize];
        file.read_exact(&mut path)?;
        Ok(Self {
            source: Source {
                path: PathBuf::from(std::ffi::OsStr::from_bytes(&path)),
                length,
                inode,
                modified: (seconds, nanoseconds),
            },
            cover: (cover_width > 0 && cover_height > 0).then_some((cover_width, cover_height)),
            width,
            height,
        })
    }

    fn pixel_bytes(&self) -> usize {
        self.width as usize * self.height as usize * 4
    }
}

pub(super) fn read(folder: &Path, source: &Source, cover: Option<(u32, u32)>) -> Option<Picture> {
    let file = File::open(copy_path(folder, &source.path)).ok()?;
    let length = file.metadata().ok()?.len();
    let mut file = BufReader::new(file);
    let header = Header::read(&mut file).ok()?;
    if header.source != *source || header.cover != cover {
        return None;
    }
    let pixel_bytes = header.pixel_bytes();
    let written = u64::try_from(header.written().len() + pixel_bytes).ok()?;
    if length != written {
        return None;
    }
    let mut pixels = vec![0; pixel_bytes];
    file.read_exact(&mut pixels).ok()?;
    Some(Picture::new(
        i32::try_from(header.width).ok()?,
        i32::try_from(header.height).ok()?,
        pixels,
    ))
}

pub(super) fn kept(folder: &Path, source: &Source, cover: Option<(u32, u32)>) -> bool {
    let Ok(file) = File::open(copy_path(folder, &source.path)) else {
        return false;
    };
    let Ok(length) = file.metadata().map(|metadata| metadata.len()) else {
        return false;
    };
    Header::read(&mut BufReader::new(file)).is_ok_and(|header| {
        header.source == *source
            && header.cover == cover
            && u64::try_from(header.written().len() + header.pixel_bytes()).ok() == Some(length)
    })
}

pub(super) fn write(
    folder: &Path,
    source: &Source,
    cover: Option<(u32, u32)>,
    picture: &Picture,
) -> io::Result<()> {
    static WRITTEN: AtomicU64 = AtomicU64::new(0);
    fs::create_dir_all(folder)?;
    let header = Header {
        source: source.clone(),
        cover,
        width: u32::try_from(picture.width).map_err(io::Error::other)?,
        height: u32::try_from(picture.height).map_err(io::Error::other)?,
    };
    let copy = copy_path(folder, &source.path);
    // Written whole under a name of its own, then put in place: a copy
    // half written, or two written at once, is never read.
    let partial = folder.join(format!(
        ".{}.{}-{}",
        copy.file_name()
            .map_or_else(Default::default, |name| name.to_string_lossy()),
        std::process::id(),
        WRITTEN.fetch_add(1, Ordering::Relaxed),
    ));
    let written = (|| {
        let mut file = File::create_new(&partial)?;
        file.write_all(&header.written())?;
        picture.with_pixels(|pixels| file.write_all(pixels))?;
        file.sync_all()?;
        fs::rename(&partial, &copy)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&partial);
    }
    written
}

pub(super) fn prune(folder: &Path, kept: &[PathBuf]) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    let kept: Vec<PathBuf> = kept.iter().map(|path| copy_path(folder, path)).collect();
    let own = format!(".{}-", std::process::id());
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        // A partial copy this process writes is its writer's to put in place
        // or remove; another's was left by a writer that ended first.
        let stale = match name.as_bytes().strip_prefix(b".") {
            Some(partial) => !partial
                .windows(own.len())
                .any(|part| part == own.as_bytes()),
            None => {
                path.extension()
                    .is_some_and(|extension| extension == "rgba")
                    && !kept.contains(&path)
            }
        };
        if stale && let Err(error) = fs::remove_file(&path) {
            tracing::warn!("the wallpaper copy {} stays: {error}", path.display());
        }
    }
}

pub(super) struct Making(PathBuf);

static MAKING: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
static MADE: Condvar = Condvar::new();

impl Making {
    /// The copy of `source` being made here, once no other thread makes it.
    pub fn start(source: &Source) -> Self {
        let mut making = MAKING.lock().unwrap_or_else(PoisonError::into_inner);
        while making.contains(&source.path) {
            making = MADE.wait(making).unwrap_or_else(PoisonError::into_inner);
        }
        making.push(source.path.clone());
        Self(source.path.clone())
    }
}

impl Drop for Making {
    fn drop(&mut self) {
        MAKING
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|path| *path != self.0);
        MADE.notify_all();
    }
}

#[cfg(test)]
mod tests;
