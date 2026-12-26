//! Pictures of a cursor theme's cursors, read from its Xcursor files, for
//! the themes to be told apart before one is picked.

use std::{
    fs::File,
    io::Read as _,
    path::{Path, PathBuf},
};

use rustix::fs::{Mode, OFlags, openat};

const SHOWN: [&[&str]; 3] = [
    &["default", "left_ptr"],
    &["pointer", "hand2", "hand1"],
    &["text", "xterm"],
];

const MAGIC: &[u8; 4] = b"Xcur";
const IMAGE: u32 = 0xfffd_0002;
const ENTRY: usize = 12;
const IMAGE_HEADER: usize = 36;
// Covers large HiDPI animated Xcursor files while bounding user-writable cursor reads.
const MAX_CURSOR_FILE_BYTES: u64 = 16 * 1024 * 1024;

/// A cursor's picture: its size, and its pixels as the file keeps them,
/// four bytes each, blue first, with the color premultiplied.
#[derive(Debug, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// The folder of the cursor theme `id` in the first of `bases` that has
/// one.
pub fn folder(bases: &[PathBuf], id: &str) -> Option<PathBuf> {
    bases
        .iter()
        .map(|base| base.join(id).join("cursors"))
        .find(|folder| folder.is_dir())
}

/// The pointer, the hand and the text cursor in `folder`, those it has, at
/// the size nearest `size`.
pub fn pictures(folder: &Path, size: u32) -> Vec<Picture> {
    SHOWN
        .iter()
        .filter_map(|names| {
            let bytes = names
                .iter()
                .find_map(|name| read_cursor_file(&folder.join(name)))?;
            picture(&bytes, size)
        })
        .collect()
}

fn read_cursor_file(path: &Path) -> Option<Vec<u8>> {
    let fd = openat(
        rustix::fs::CWD,
        path,
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    let file = File::from(fd);
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > MAX_CURSOR_FILE_BYTES {
        return None;
    }
    let capacity = usize::try_from(metadata.len()).unwrap_or(0).min(64 * 1024);
    let mut bytes = Vec::with_capacity(capacity);
    file.take(MAX_CURSOR_FILE_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= MAX_CURSOR_FILE_BYTES).then_some(bytes)
}

fn picture(bytes: &[u8], size: u32) -> Option<Picture> {
    if bytes.get(..4)? != MAGIC {
        return None;
    }
    let header = word(bytes, 4)? as usize;
    let entries = word(bytes, 12)? as usize;
    let images = (0..entries.min(bytes.len() / ENTRY))
        .filter_map(|index| {
            let at = header.checked_add(index * ENTRY)?;
            (word(bytes, at)? == IMAGE).then_some((word(bytes, at + 4)?, word(bytes, at + 8)?))
        })
        .collect::<Vec<_>>();
    let &(_, position) = images
        .iter()
        .min_by_key(|(nominal, _)| nominal.abs_diff(size))?;
    let at = position as usize;
    let (width, height) = (
        word(bytes, at.checked_add(16)?)?,
        word(bytes, at.checked_add(20)?)?,
    );
    if width == 0 || height == 0 {
        return None;
    }
    let _ = width.checked_mul(4)?;
    let start = at.checked_add(IMAGE_HEADER)?;
    let length = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    let pixels = bytes.get(start..start.checked_add(length)?)?.to_vec();
    Some(Picture {
        width,
        height,
        pixels,
    })
}

fn word(bytes: &[u8], at: usize) -> Option<u32> {
    let word = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(word.try_into().ok()?))
}

#[cfg(test)]
mod tests;
