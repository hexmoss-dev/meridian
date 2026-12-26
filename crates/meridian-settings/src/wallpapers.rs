//! Thumbnails of the wallpapers, kept in the thumbnail cache, where other
//! programs find them too, and pictures made smaller.

use std::{
    fs::File,
    io::{BufReader, Cursor, Read as _},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

use rustix::fs::{Mode, OFlags, openat};

/// Thumbnails are made as the cache's x-large ones: 512 pixels at most
/// either way, enough for a tile on a display at 2x.
const THUMBNAIL: u32 = 512;
const CACHE: &str = "thumbnails/x-large";
// Far above 512 px thumbnail PNGs while bounding cached thumbnail reads.
const MAX_THUMBNAIL_BYTES: u64 = 8 * 1024 * 1024;

/// Why a picture was not made smaller and kept.
#[derive(Debug, thiserror::Error)]
pub enum PictureError {
    #[error("{0} is in no file")]
    NoFile(String),
    #[error("{0}")]
    Undecoded(#[from] meridian_picture::LoadError),
    #[error("{0}")]
    Unencoded(#[from] png::EncodingError),
    #[error("{0}")]
    Unsaved(#[from] std::io::Error),
    #[error("the cache has no folder")]
    NoFolder,
}

fn modified_seconds(path: &Path) -> String {
    std::fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|time| time.as_secs().to_string())
        .unwrap_or_default()
}

fn cache_path(uri: &str) -> PathBuf {
    meridian_dirs::cache_home()
        .join(CACHE)
        .join(meridian_files::thumbnail::name_of(uri))
}

/// Checks whether a valid cached thumbnail already exists for `uri`.
/// Must be called off the main loop because it reads file metadata and PNG headers.
pub fn cached_thumbnail_sync(uri: &str) -> Option<PathBuf> {
    let path = meridian_desktop::exec::path_of_uri(uri)?;
    let modified = modified_seconds(&path);
    let cached = cache_path(uri);
    is_thumbnail_of(&cached, &(uri.to_owned(), modified)).then_some(cached)
}

/// Checks cached thumbnail hits for every unique non-empty URI in `uris`.
/// Must be called off the main loop.
pub fn cached_thumbnails_sync(uris: &[String]) -> Vec<(String, PathBuf)> {
    let mut seen = std::collections::HashSet::new();
    let mut hits = Vec::new();
    for uri in uris {
        if uri.is_empty() || !seen.insert(uri.as_str()) {
            continue;
        }
        if let Some(cached) = cached_thumbnail_sync(uri) {
            hits.push((uri.clone(), cached));
        }
    }
    hits
}

/// The thumbnail of the picture at `uri`, from the cache when it is there
/// and as new as the picture, and otherwise decoded and put there: where
/// it is kept, or the picture itself when it is in no file.
pub async fn thumbnail(uri: &str) -> Result<PathBuf, PictureError> {
    let path = meridian_desktop::exec::path_of_uri(uri)
        .ok_or_else(|| PictureError::NoFile(uri.to_owned()))?;
    let cached = cache_path(uri);
    let (check_path, check_cached, check_uri) = (path.clone(), cached.clone(), uri.to_owned());
    let (kept, modified) = meridian_loop::off_thread(move || {
        let modified = modified_seconds(&check_path);
        let kept = is_thumbnail_of(&check_cached, &(check_uri, modified.clone()));
        (kept, modified)
    })
    .await
    .unwrap_or((false, String::new()));
    if kept {
        return Ok(cached);
    }
    let picture = meridian_picture::load(&path, Some(THUMBNAIL)).await?;
    let (width, height) = (picture.width, picture.height);
    let uri = uri.to_owned();
    meridian_loop::off_thread(move || {
        let (width, height, pixels) = meridian_picture::shrunk(
            width,
            height,
            width as usize * 4,
            4,
            &picture.pixels,
            THUMBNAIL,
        );
        keep(width, height, &pixels, &cached, &uri, &modified)?;
        Ok(cached)
    })
    .await
    .map_err(|_| PictureError::Unsaved(std::io::Error::other("thumbnail worker panicked")))?
}

fn is_thumbnail_of(cached: &Path, (uri, modified): &(String, String)) -> bool {
    let Ok(fd) = openat(
        rustix::fs::CWD,
        cached,
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) else {
        return false;
    };
    let file = File::from(fd);
    let Ok(metadata) = file.metadata() else {
        return false;
    };
    if !metadata.is_file() || metadata.len() > MAX_THUMBNAIL_BYTES {
        return false;
    }
    let Ok(reader) = png::Decoder::new(BufReader::new(file.take(MAX_THUMBNAIL_BYTES))).read_info()
    else {
        return false;
    };
    let text = |keyword: &str| {
        reader
            .info()
            .uncompressed_latin1_text
            .iter()
            .find(|chunk| chunk.keyword == keyword)
            .map(|chunk| chunk.text.clone())
    };
    text("Thumb::URI").as_deref() == Some(uri.as_str())
        && text("Thumb::MTime").as_deref() == Some(modified.as_str())
}

fn keep(
    width: u32,
    height: u32,
    pixels: &[u8],
    cached: &Path,
    uri: &str,
    modified: &str,
) -> Result<(), PictureError> {
    if cached.parent().is_none() {
        return Err(PictureError::NoFolder);
    }
    let mut png = Vec::new();
    {
        let mut encoder = png::Encoder::new(Cursor::new(&mut png), width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        for (keyword, text) in [("Thumb::URI", uri), ("Thumb::MTime", modified)] {
            encoder.add_text_chunk(keyword.to_owned(), text.to_owned())?;
        }
        encoder.write_header()?.write_image_data(pixels)?;
    }
    meridian_files::write_whole(cached, &png, meridian_files::WriteOptions::PRIVATE)?;
    Ok(())
}

#[cfg(test)]
mod tests;
