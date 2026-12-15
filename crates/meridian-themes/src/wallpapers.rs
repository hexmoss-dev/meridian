//! The wallpapers to choose from, each a light picture and a dark one, which
//! may be the same: those installed for Meridian, listed in the XML files of
//! the meridian/wallpapers folders of the system's data, and the pictures
//! chosen by hand, copied into the backgrounds folder of the user's. Lists
//! other desktops install are not read: their pictures are added by hand.

use std::{
    fs::File,
    io::{self, Read as _},
    os::unix::fs::OpenOptionsExt as _,
    path::{Path, PathBuf},
};

use serde::Deserialize;

const LISTS: &str = "meridian/wallpapers";
/// Matches the sandboxed picture loader's 64 MiB encoded input budget while
/// leaving headroom for high-DPI wallpapers.
pub const MAX_WALLPAPER_BYTES: u64 = 64 * 1024 * 1024;
const SVG_HEADER_SCAN_BYTES: usize = 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wallpaper {
    pub name: String,
    /// URIs of the pictures.
    pub light: String,
    pub dark: String,
    /// A copy in the user's backgrounds folder, which Settings may delete.
    pub added: bool,
}

impl Wallpaper {
    pub fn single(uri: &str, added: bool) -> Self {
        let name = meridian_desktop::exec::path_of_uri(uri)
            .and_then(|path| path.file_name().map(|name| name.display().to_string()))
            .unwrap_or_default();
        Self {
            name,
            light: uri.to_owned(),
            dark: uri.to_owned(),
            added,
        }
    }
}

#[derive(Deserialize)]
struct List {
    #[serde(rename = "wallpaper", default)]
    wallpapers: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    #[serde(rename = "@deleted", default)]
    deleted: Option<String>,
    #[serde(default)]
    name: Vec<Name>,
    filename: Option<String>,
    #[serde(rename = "filename-dark")]
    filename_dark: Option<String>,
}

#[derive(Deserialize)]
struct Name {
    #[serde(rename = "@xml:lang")]
    lang: Option<String>,
    #[serde(rename = "$text", default)]
    text: String,
}

/// The wallpapers installed, in the order of the lists' names; those whose
/// pictures are missing, and slideshows, are left out.
pub fn installed() -> Vec<Wallpaper> {
    let mut wallpapers: Vec<Wallpaper> = Vec::new();
    for folder in meridian_dirs::data_dirs() {
        let Ok(entries) = std::fs::read_dir(folder.join(LISTS)) else {
            continue;
        };
        let mut lists: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "xml"))
            .collect();
        lists.sort();
        for list in lists {
            let Ok(text) = std::fs::read_to_string(&list) else {
                continue;
            };
            for wallpaper in parse(&text) {
                if !wallpapers.contains(&wallpaper) {
                    wallpapers.push(wallpaper);
                }
            }
        }
    }
    wallpapers
}

fn parse(text: &str) -> Vec<Wallpaper> {
    let Ok(list) = quick_xml::de::from_str::<List>(text) else {
        return Vec::new();
    };
    let picture = |path: Option<String>| {
        let path = PathBuf::from(path?.trim());
        let shown = path.extension().is_some_and(|extension| extension != "xml") && path.exists();
        shown.then(|| meridian_desktop::exec::uri_of_path(&path))
    };
    list.wallpapers
        .into_iter()
        .filter(|entry| entry.deleted.as_deref() != Some("true"))
        .filter_map(|entry| {
            let light = picture(entry.filename)?;
            let dark = picture(entry.filename_dark).unwrap_or_else(|| light.clone());
            let name = entry
                .name
                .into_iter()
                .find(|name| name.lang.is_none())
                .map(|name| name.text)
                .unwrap_or_default();
            Some(Wallpaper {
                name,
                light,
                dark,
                added: false,
            })
        })
        .collect()
}

/// Where pictures added from Settings are copied.
pub fn added_folder() -> PathBuf {
    meridian_dirs::data_home().join("backgrounds")
}

/// The pictures added, the latest last.
pub fn added() -> Vec<Wallpaper> {
    let Ok(entries) = std::fs::read_dir(added_folder()) else {
        return Vec::new();
    };
    let types = meridian_desktop::mime::Database::load();
    let mut pictures: Vec<(std::time::SystemTime, PathBuf)> = entries
        .flatten()
        .filter(|entry| {
            let name = entry.file_name();
            types
                .guess(Some(&name.to_string_lossy()), None)
                .starts_with("image/")
        })
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .collect();
    pictures.sort();
    pictures
        .into_iter()
        .map(|(_, path)| Wallpaper::single(&meridian_desktop::exec::uri_of_path(&path), true))
        .collect()
}

/// Why a picture could not be set as the wallpaper.
#[derive(Debug, thiserror::Error)]
pub enum WallpaperError {
    #[error("cannot keep a copy of {}: {source}", path.display())]
    Copy {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("cannot write the wallpaper setting: {0}")]
    Setting(#[source] meridian_config::Error),
}

/// Shows the picture at `path` as the wallpaper with both styles, in the
/// settings of `store`, a copy of it kept among those added.
///
/// # Errors
/// When the copy cannot be made or the setting written.
pub fn set_wallpaper(path: &Path, store: &meridian_config::Store) -> Result<(), WallpaperError> {
    let copy = add(path).map_err(|source| WallpaperError::Copy {
        path: path.to_owned(),
        source,
    })?;
    let uri = meridian_desktop::exec::uri_of_path(&copy);
    store
        .update::<meridian_config::groups::Wallpaper>(|wallpaper| wallpaper.show(&uri, &uri))
        .map(drop)
        .map_err(WallpaperError::Setting)
}

/// Copies a picture among those added, unless it is one already, so that it
/// stays when the one chosen is moved or deleted; where the copy is.
///
/// # Errors
/// When `path` is not a regular supported image within [`MAX_WALLPAPER_BYTES`],
/// the folder cannot be made, or writing fails.
pub fn add(path: &Path) -> io::Result<PathBuf> {
    let bytes = read_wallpaper_bytes(path, MAX_WALLPAPER_BYTES)?;
    let folder = added_folder();
    if path.parent() == Some(folder.as_path()) {
        return Ok(path.to_owned());
    }
    let copy = copy_name(path);
    meridian_files::write_whole(&copy, &bytes, meridian_files::WriteOptions::PRIVATE_SYNCED)
        .map(|()| copy)
}

fn read_wallpaper_bytes(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    // O_NONBLOCK prevents FIFOs from blocking a worker thread in open(2).
    let file = File::options()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NONBLOCK.bits().cast_signed())
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "wallpaper source is not a regular file",
        ));
    }
    if metadata.len() > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "wallpaper file exceeds size limit",
        ));
    }
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "wallpaper file exceeds size limit",
        ));
    }
    if !is_supported_image(&bytes) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "wallpaper file is not a supported image",
        ));
    }
    Ok(bytes)
}

fn is_supported_image(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || bytes.starts_with(&[0xFF, 0xD8, 0xFF])
        || (bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP")
        || bytes.starts_with(b"GIF87a")
        || bytes.starts_with(b"GIF89a")
        || bytes.starts_with(b"BM")
        || bytes.starts_with(b"II*\0")
        || bytes.starts_with(b"MM\0*")
        || bytes.starts_with(&[0xFF, 0x0A])
        || bytes.starts_with(b"\x00\x00\x00\x0cJXL \r\n\x87\n")
        || is_iso_image(bytes)
        || is_svg(bytes)
}

fn is_iso_image(bytes: &[u8]) -> bool {
    let Some(brand) = bytes.get(8..12) else {
        return false;
    };
    bytes.get(4..8) == Some(b"ftyp".as_slice())
        && matches!(
            brand,
            b"avif" | b"avis" | b"heic" | b"heix" | b"hevc" | b"hevx" | b"mif1" | b"msf1"
        )
}

fn is_svg(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(SVG_HEADER_SCAN_BYTES)];
    let trimmed = String::from_utf8_lossy(head);
    let trimmed = trimmed.trim_start_matches('\u{feff}').trim_start();
    trimmed.starts_with("<svg") || (trimmed.starts_with("<?xml") && trimmed.contains("<svg"))
}

/// A name in the added folder for a copy of `path`, which is its own name
/// unless a picture has it already.
pub fn copy_name(path: &Path) -> PathBuf {
    let folder = added_folder();
    let name = path.file_name().unwrap_or(path.as_os_str());
    let (stem, extension) = (
        path.file_stem().unwrap_or(name).to_string_lossy(),
        path.extension()
            .map(|extension| extension.to_string_lossy()),
    );
    (1..=u16::MAX)
        .map(|count| {
            if count == 1 {
                folder.join(name)
            } else if let Some(extension) = &extension {
                folder.join(format!("{stem}-{count}.{extension}"))
            } else {
                folder.join(format!("{stem}-{count}"))
            }
        })
        .find(|copy| !copy.exists())
        .unwrap_or_else(|| folder.join(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_gives_its_pairs_and_single_pictures() {
        let folder = std::env::temp_dir().join(format!("wallpapers-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        for name in ["day.png", "night.png", "plain.png"] {
            std::fs::write(folder.join(name), "").unwrap();
        }
        let at = |name: &str| folder.join(name).display().to_string();
        let text = format!(
            r#"<?xml version="1.0"?>
<!DOCTYPE wallpapers SYSTEM "gnome-wp-list.dtd">
<wallpapers>
  <wallpaper deleted="false">
    <name xml:lang="de">Tag</name>
    <name>Day &amp; Night</name>
    <filename>{day}</filename>
    <filename-dark>{night}</filename-dark>
    <options>zoom</options>
  </wallpaper>
  <wallpaper>
    <name>Plain</name>
    <filename>{plain}</filename>
  </wallpaper>
  <wallpaper deleted="true">
    <name>Gone</name>
    <filename>{plain}</filename>
  </wallpaper>
  <wallpaper>
    <name>Missing</name>
    <filename>{missing}</filename>
  </wallpaper>
  <wallpaper>
    <name>Slideshow</name>
    <filename>{slides}</filename>
  </wallpaper>
</wallpapers>"#,
            day = at("day.png"),
            night = at("night.png"),
            plain = at("plain.png"),
            missing = at("missing.png"),
            slides = at("slides.xml"),
        );
        let uri = |name: &str| meridian_desktop::exec::uri_of_path(&folder.join(name));
        let listed = parse(&text);
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(
            listed,
            [
                Wallpaper {
                    name: "Day & Night".to_owned(),
                    light: uri("day.png"),
                    dark: uri("night.png"),
                    added: false,
                },
                Wallpaper {
                    name: "Plain".to_owned(),
                    light: uri("plain.png"),
                    dark: uri("plain.png"),
                    added: false,
                },
            ]
        );
    }

    #[test]
    fn read_wallpaper_bytes_rejects_special_oversized_and_non_image_files() {
        let dir = tempfile::tempdir().unwrap();

        let dev_zero = read_wallpaper_bytes(Path::new("/dev/zero"), 1024).unwrap_err();
        assert_eq!(dev_zero.kind(), io::ErrorKind::InvalidInput);

        let fifo = dir.path().join("pipe.png");
        rustix::fs::mknodat(
            rustix::fs::CWD,
            &fifo,
            rustix::fs::FileType::Fifo,
            rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
            0,
        )
        .unwrap();
        let fifo_err = read_wallpaper_bytes(&fifo, 1024).unwrap_err();
        assert_eq!(fifo_err.kind(), io::ErrorKind::InvalidInput);

        let text = dir.path().join("secret.txt");
        std::fs::write(&text, b"not an image").unwrap();
        let text_err = read_wallpaper_bytes(&text, 1024).unwrap_err();
        assert_eq!(text_err.kind(), io::ErrorKind::InvalidData);

        let oversized = dir.path().join("big.png");
        let mut big_png = b"\x89PNG\r\n\x1a\n".to_vec();
        big_png.resize(2048, 0);
        std::fs::write(&oversized, &big_png).unwrap();
        let size_err = read_wallpaper_bytes(&oversized, 1024).unwrap_err();
        assert_eq!(size_err.kind(), io::ErrorKind::InvalidInput);

        let valid = dir.path().join("ok.png");
        std::fs::write(&valid, b"\x89PNG\r\n\x1a\nrest").unwrap();
        assert_eq!(read_wallpaper_bytes(&valid, 1024).unwrap().len(), 12);
    }
}
