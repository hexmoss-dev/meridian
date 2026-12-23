//! Files and folders followed as they change, through inotify: a loop
//! polls the watch's file descriptor and reads the paths that changed
//! once it turns readable, or a task awaits them.

use std::{
    ffi::OsStr,
    ffi::OsString,
    io,
    mem::MaybeUninit,
    os::{
        fd::{AsFd, BorrowedFd, OwnedFd},
        unix::ffi::OsStrExt,
    },
    path::{Path, PathBuf},
};

use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};

const CHANGES: WatchFlags = WatchFlags::CLOSE_WRITE
    .union(WatchFlags::CREATE)
    .union(WatchFlags::DELETE)
    .union(WatchFlags::MOVED_FROM)
    .union(WatchFlags::MOVED_TO)
    .union(WatchFlags::DELETE_SELF)
    .union(WatchFlags::MOVE_SELF);

/// Files and folders followed together.
pub struct Watch {
    fd: async_io::Async<OwnedFd>,
    watched: Vec<Watched>,
}

struct Watched {
    descriptor: i32,
    folder: PathBuf,
    names: Option<Vec<OsString>>,
}

impl Watch {
    /// A watch following nothing yet.
    ///
    /// # Errors
    /// When inotify cannot be had.
    pub fn new() -> io::Result<Self> {
        let fd = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK)?;
        Ok(Self {
            fd: async_io::Async::new(fd)?,
            watched: Vec::new(),
        })
    }

    /// Follows the file at `path`, through its folder: a file replaced by
    /// another moved over it is followed on.
    ///
    /// # Errors
    /// When its folder cannot be watched, as when it is not there.
    pub fn file(&mut self, path: &Path) -> io::Result<()> {
        let (folder, name) = folder_and_name(path)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "a path with no name"))?;
        let watched = self.watch(folder)?;
        if let Some(names) = &mut watched.names
            && !names.iter().any(|known| known == name)
        {
            names.push(name.to_owned());
        }
        Ok(())
    }

    /// Follows what is in the folder at `path`, not what is in the folders
    /// in it.
    ///
    /// # Errors
    /// When it cannot be watched, as when it is not there.
    pub fn folder(&mut self, path: &Path) -> io::Result<()> {
        self.watch(path)?.names = None;
        Ok(())
    }

    /// Stops following the file or the folder at `path`.
    pub fn forget(&mut self, path: &Path) {
        let file = folder_and_name(path);
        let Some(at) = self
            .watched
            .iter()
            .position(|watched| match &watched.names {
                None => watched.folder == path,
                Some(names) => file.is_some_and(|(folder, name)| {
                    watched.folder == folder && names.iter().any(|known| known == name)
                }),
            })
        else {
            return;
        };
        let watched = &mut self.watched[at];
        if let (Some(names), Some((_, name))) = (&mut watched.names, file) {
            names.retain(|known| known != name);
            if !names.is_empty() {
                return;
            }
        }
        let _ = inotify::remove_watch(self.fd.get_ref(), watched.descriptor);
        self.watched.remove(at);
    }

    /// The paths followed that changed, waiting for a change when none
    /// did since this was last asked.
    ///
    /// # Errors
    /// When the watch cannot be waited on.
    pub async fn next(&mut self) -> io::Result<Vec<PathBuf>> {
        loop {
            let changes = self.changes();
            if !changes.is_empty() {
                return Ok(changes);
            }
            self.fd.readable().await?;
        }
    }

    fn watch(&mut self, folder: &Path) -> io::Result<&mut Watched> {
        let descriptor = inotify::add_watch(self.fd.get_ref(), folder, CHANGES)?;
        let at = self
            .watched
            .iter()
            .position(|watched| watched.descriptor == descriptor)
            .unwrap_or_else(|| {
                self.watched.push(Watched {
                    descriptor,
                    folder: folder.to_owned(),
                    names: Some(Vec::new()),
                });
                self.watched.len() - 1
            });
        Ok(&mut self.watched[at])
    }

    /// The paths followed that changed since this was last asked, each
    /// once: a file, a folder's entry, or a folder followed itself taken
    /// away, which ends following it.
    pub fn changes(&mut self) -> Vec<PathBuf> {
        let mut buffer = [MaybeUninit::<u8>::uninit(); 4096];
        let mut reader = inotify::Reader::new(self.fd.get_ref(), &mut buffer);
        let mut changed: Vec<PathBuf> = Vec::new();
        let mut gone = Vec::new();
        let mut push_unique = |path: PathBuf| {
            if !changed.contains(&path) {
                changed.push(path);
            }
        };
        loop {
            let event = match reader.next() {
                Ok(event) => event,
                Err(rustix::io::Errno::INTR) => continue,
                Err(_) => break,
            };
            if event.events().contains(ReadFlags::QUEUE_OVERFLOW) {
                for watched in &self.watched {
                    match &watched.names {
                        Some(names) => {
                            for name in names {
                                push_unique(watched.folder.join(name));
                            }
                        }
                        None => push_unique(watched.folder.clone()),
                    }
                }
                continue;
            }
            let Some(watched) = self
                .watched
                .iter()
                .find(|watched| watched.descriptor == event.wd())
            else {
                continue;
            };
            if event.events().contains(ReadFlags::IGNORED) {
                gone.push(event.wd());
            }
            match event.file_name() {
                Some(name) => {
                    let name = std::ffi::OsStr::from_bytes(name.to_bytes());
                    if watched
                        .names
                        .as_ref()
                        .is_some_and(|names| !names.iter().any(|known| known == name))
                    {
                        continue;
                    }
                    push_unique(watched.folder.join(name));
                }
                None if watched.names.is_none() => push_unique(watched.folder.clone()),
                None if event.events().intersects(
                    ReadFlags::DELETE_SELF | ReadFlags::MOVE_SELF | ReadFlags::IGNORED,
                ) =>
                {
                    if let Some(names) = &watched.names {
                        for name in names {
                            push_unique(watched.folder.join(name));
                        }
                    }
                }
                None => {}
            }
        }
        self.watched
            .retain(|watched| !gone.contains(&watched.descriptor));
        changed
    }
}

fn folder_and_name(path: &Path) -> Option<(&Path, &OsStr)> {
    let name = path.file_name()?;
    let folder = match path.parent() {
        Some(folder) if !folder.as_os_str().is_empty() => folder,
        _ => Path::new("."),
    };
    Some((folder, name))
}

impl AsFd for Watch {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.fd.get_ref().as_fd()
    }
}

#[cfg(test)]
mod tests;
