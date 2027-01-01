//! Fonts clients draw text in: each file opened only from the session's
//! font directories and read away from the loop, one face kept for all who
//! ask for the same file, face and coordinates. Faces of the text Meridian
//! sets itself share the bytes its typesetter read.

use std::{
    collections::{HashMap, VecDeque},
    ffi::OsString,
    fs,
    io::Read as _,
    os::unix::fs::OpenOptionsExt as _,
    path::{Path, PathBuf},
    sync::{Arc, Weak},
    thread,
};

use calloop::{LoopHandle, channel};
use meridian_text::Blob;
use rustix::fs::OFlags;
use skrifa::{FontRef, MetadataProvider, raw::ReadError};

pub use crate::render::face::Face;
use crate::state::State;

/// The largest font file read: well past any font shipped, short of a file
/// that only takes memory.
const MAX_BYTES: u64 = 256 << 20;
/// Caps concurrent font-read worker threads so burst requests from clients
/// cannot exhaust OS threads.
const MAX_CONCURRENT_READS: usize = 8;

/// What a face is asked for by: its file, its index in it, and its
/// normalized coordinate on each axis from the first, as 2.14 fixed.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Asked {
    pub path: PathBuf,
    pub index: u32,
    pub coords: Vec<i16>,
}

/// A face opened, or why it could not be.
pub type Opened = Result<Arc<Face>, OpenError>;

/// Why a face was not opened.
#[derive(Debug, Clone, thiserror::Error)]
pub enum OpenError {
    #[error("{path}: {source}")]
    Unread {
        path: PathBuf,
        #[source]
        source: Arc<std::io::Error>,
    },
    #[error("{0} is not an absolute path")]
    NotAbsolute(PathBuf),
    #[error("{0} is in none of the font directories")]
    Outside(PathBuf),
    #[error("{0} is not a file")]
    NotFile(PathBuf),
    #[error("{0} is larger than {MAX_BYTES} bytes")]
    TooLarge(PathBuf),
    #[error("{path}: no face {index}: {source}")]
    NoFace {
        path: PathBuf,
        index: u32,
        #[source]
        source: ReadError,
    },
    #[error("{path}: {coords} coordinates for {axes} axes")]
    Axes {
        path: PathBuf,
        coords: usize,
        axes: usize,
    },
}

/// What is done once a face is open, on the loop.
pub type Then = Box<dyn FnOnce(&mut State, Opened)>;

struct Read {
    path: PathBuf,
    file: Result<(PathBuf, Arc<Vec<u8>>), OpenError>,
}

#[derive(Default)]
struct ReadQueue {
    in_flight: usize,
    pending: VecDeque<PathBuf>,
}

impl ReadQueue {
    fn submit(&mut self, path: PathBuf) -> Option<PathBuf> {
        if self.in_flight < MAX_CONCURRENT_READS {
            self.in_flight += 1;
            Some(path)
        } else {
            self.pending.push_back(path);
            None
        }
    }

    fn complete(&mut self) -> Option<PathBuf> {
        if let Some(next) = self.pending.pop_front() {
            Some(next)
        } else {
            self.in_flight = self.in_flight.saturating_sub(1);
            None
        }
    }

    fn rollback_unstarted(&mut self) {
        self.in_flight = self.in_flight.saturating_sub(1);
    }
}

/// The font files and faces open, and where they may be read from.
pub struct Fonts {
    directories: Arc<[PathBuf]>,
    files: HashMap<PathBuf, Weak<Vec<u8>>>,
    faces: HashMap<Asked, Weak<Face>>,
    waiting: HashMap<PathBuf, Vec<(Asked, Then)>>,
    queue: ReadQueue,
    reads: channel::Sender<Read>,
}

impl std::fmt::Debug for Fonts {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Fonts")
            .field("directories", &self.directories)
            .field("faces", &self.faces.len())
            .finish_non_exhaustive()
    }
}

impl Fonts {
    /// Reads fonts from `directories`, telling what it read on `handle`'s
    /// loop.
    ///
    /// # Errors
    /// When the loop takes no channel.
    pub fn new(
        handle: &LoopHandle<'static, State>,
        directories: &[PathBuf],
    ) -> Result<Self, calloop::error::Error> {
        let (reads, read) = channel::channel::<Read>();
        handle
            .insert_source(read, |event, (), state| {
                if let channel::Event::Msg(read) = event {
                    state.runtime.fonts.finish_read();
                    for (asked, then) in state
                        .runtime
                        .fonts
                        .waiting
                        .remove(&read.path)
                        .unwrap_or_default()
                    {
                        let opened = state.runtime.fonts.face(asked, read.file.clone());
                        then(state, opened);
                    }
                }
            })
            .map_err(|error| error.error)?;
        Ok(Self {
            // As named, and as they resolve, for a client may name a file
            // either way.
            directories: directories
                .iter()
                .cloned()
                .chain(
                    directories
                        .iter()
                        .filter_map(|directory| fs::canonicalize(directory).ok()),
                )
                .collect(),
            files: HashMap::new(),
            faces: HashMap::new(),
            waiting: HashMap::new(),
            queue: ReadQueue::default(),
            reads,
        })
    }

    /// The face asked for, when it is open already.
    pub fn open(&self, asked: &Asked) -> Option<Arc<Face>> {
        self.faces.get(asked).and_then(Weak::upgrade)
    }

    /// Reads the face asked for, on a bounded worker pool, and gives it to
    /// `then` on the loop once read.
    ///
    /// # Errors
    /// When no thread can be started to read it.
    pub fn read(&mut self, asked: Asked, then: Then) -> std::io::Result<()> {
        let path = asked.path.clone();
        if let Some(waiting) = self.waiting.get_mut(&path) {
            waiting.push((asked, then));
            return Ok(());
        }
        if let Some(reading) = self.queue.submit(path.clone())
            && let Err(error) = self.spawn_read(reading)
        {
            self.queue.rollback_unstarted();
            return Err(error);
        }
        self.waiting.insert(path, vec![(asked, then)]);
        Ok(())
    }

    fn spawn_read(&self, reading: PathBuf) -> std::io::Result<()> {
        let directories = Arc::clone(&self.directories);
        let reads = self.reads.clone();
        thread::Builder::new()
            .name("font".to_owned())
            .spawn(move || {
                let file = read(&reading, &directories);
                let _ = reads.send(Read {
                    path: reading,
                    file,
                });
            })?;
        Ok(())
    }

    fn finish_read(&mut self) {
        if let Some(next) = self.queue.complete()
            && let Err(error) = self.spawn_read(next.clone())
        {
            let _ = self.reads.send(Read {
                path: next.clone(),
                file: Err(OpenError::Unread {
                    path: next,
                    source: Arc::new(error),
                }),
            });
        }
    }

    fn face(&mut self, asked: Asked, file: Result<(PathBuf, Arc<Vec<u8>>), OpenError>) -> Opened {
        let (path, data) = file?;
        self.faces.retain(|_, face| face.strong_count() > 0);
        self.files.retain(|_, file| file.strong_count() > 0);
        let canonical = Asked {
            path: path.clone(),
            ..asked.clone()
        };
        if let Some(face) = self.open(&canonical) {
            self.faces.insert(asked, Arc::downgrade(&face));
            return Ok(face);
        }
        let data = if let Some(kept) = self.files.get(&path).and_then(Weak::upgrade) {
            kept
        } else {
            self.files.insert(path, Arc::downgrade(&data));
            data
        };
        let font = FontRef::from_index(&data, asked.index).map_err(|source| OpenError::NoFace {
            path: asked.path.clone(),
            index: asked.index,
            source,
        })?;
        let axes = font.axes().len();
        if asked.coords.len() > axes {
            return Err(OpenError::Axes {
                path: asked.path.clone(),
                coords: asked.coords.len(),
                axes,
            });
        }
        let face = Arc::new(Face::checked(Blob::new(data), asked.index, &asked.coords));
        self.faces.insert(canonical, Arc::downgrade(&face));
        self.faces.insert(asked, Arc::downgrade(&face));
        Ok(face)
    }
}

fn read(path: &Path, directories: &[PathBuf]) -> Result<(PathBuf, Arc<Vec<u8>>), OpenError> {
    read_bounded(path, directories, MAX_BYTES)
}

fn read_bounded(
    path: &Path,
    directories: &[PathBuf],
    max_bytes: u64,
) -> Result<(PathBuf, Arc<Vec<u8>>), OpenError> {
    let failed = |source| OpenError::Unread {
        path: path.to_owned(),
        source: Arc::new(source),
    };
    if !path.is_absolute() {
        return Err(OpenError::NotAbsolute(path.to_owned()));
    }
    let climbs = path
        .components()
        .any(|component| component == std::path::Component::ParentDir);
    let within = directories
        .iter()
        .any(|directory| path.starts_with(directory));
    let registered = meridian_text::registered_font_files()
        .iter()
        .any(|file| file == path);
    if climbs || !(within || registered) {
        return Err(OpenError::Outside(path.to_owned()));
    }
    let canonical = fs::canonicalize(path).map_err(failed)?;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(OFlags::NONBLOCK.bits().cast_signed())
        .open(&canonical)
        .map_err(failed)?;
    let metadata = file.metadata().map_err(failed)?;
    if !metadata.is_file() {
        return Err(OpenError::NotFile(path.to_owned()));
    }
    if metadata.len() > max_bytes {
        return Err(OpenError::TooLarge(path.to_owned()));
    }
    let mut data = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut data)
        .map_err(failed)?;
    if data.len() as u64 > max_bytes {
        return Err(OpenError::TooLarge(path.to_owned()));
    }
    Ok((canonical, Arc::new(data)))
}

/// Where the session's fonts are: `~/.fonts`, `fonts` in each of the XDG
/// data directories, as `environment` sets them over the process', and the
/// folders fontconfig is configured with.
pub fn session_directories(environment: &[(OsString, OsString)]) -> Vec<PathBuf> {
    let mut found = directories(environment);
    found.extend(configured_directories());
    found
}

fn configured_directories() -> Vec<PathBuf> {
    #[expect(unsafe_code, reason = "fontconfig is read through its C library")]
    // SAFETY: FcInitLoadConfig takes nothing and returns a configuration of
    // its caller's or null, which `directories_in` takes over.
    let config = unsafe { fontconfig_sys::FcInitLoadConfig() };
    directories_in(config)
}

#[expect(unsafe_code, reason = "fontconfig is read through its C library")]
fn directories_in(config: *mut fontconfig_sys::FcConfig) -> Vec<PathBuf> {
    use std::os::unix::ffi::OsStrExt;

    let mut found = Vec::new();
    if config.is_null() {
        return found;
    }
    // SAFETY: `config` is a live configuration this function owns. The list
    // and the strings it gives live until FcStrListDone, and each string is
    // copied before then; the configuration is destroyed last, once.
    unsafe {
        let list = fontconfig_sys::FcConfigGetFontDirs(config);
        if !list.is_null() {
            loop {
                let directory = fontconfig_sys::FcStrListNext(list);
                if directory.is_null() {
                    break;
                }
                let bytes = std::ffi::CStr::from_ptr(directory.cast()).to_bytes();
                found.push(PathBuf::from(std::ffi::OsStr::from_bytes(bytes)));
            }
            fontconfig_sys::FcStrListDone(list);
        }
        fontconfig_sys::FcConfigDestroy(config);
    }
    found
}

/// Where the session's fonts are as its environment names them: `~/.fonts`,
/// and `fonts` in each of the XDG data directories, as `environment` sets
/// them over the process'.
pub fn directories(environment: &[(OsString, OsString)]) -> Vec<PathBuf> {
    let variable = |name: &str| {
        environment
            .iter()
            .rev()
            .find(|(set, _)| set == name)
            .map(|(_, value)| value.clone())
            .or_else(|| std::env::var_os(name))
            .filter(|value| !value.is_empty())
    };
    let home = variable("HOME")
        .map(PathBuf::from)
        .filter(|home| home.is_absolute());
    home.map(|home| home.join(".fonts"))
        .into_iter()
        .chain(
            meridian_dirs::data_folders_in(variable)
                .into_iter()
                .map(|folder| folder.join("fonts")),
        )
        .collect()
}

#[cfg(test)]
mod tests;
