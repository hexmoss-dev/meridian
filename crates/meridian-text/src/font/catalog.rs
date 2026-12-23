use std::{
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock, PoisonError},
};

use parley::{
    FontContext, FontData,
    fontique::{Blob, FamilyInfo, SourceKind},
};
use skrifa::{
    FontRef, MetadataProvider,
    instance::{LocationRef, Size},
    raw::TableProvider,
    string::StringId,
};

static REGISTERED: Mutex<Vec<(PathBuf, Blob<u8>)>> = Mutex::new(Vec::new());
static SYSTEM_FAMILIES: OnceLock<Vec<FontFamilyInfo>> = OnceLock::new();

/// Metadata for an installed font family discovered from the system catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontFamilyInfo {
    /// Family name as reported by the system font catalog.
    pub name: String,
    /// Whether the family's default face is fixed-width (monospace).
    pub monospace: bool,
}

/// Has every typesetter made from now on in this process set text in the
/// fonts of the file at `path`, ahead of installed fonts of their families:
/// how tests set text in a font of their own, the same on every machine.
///
/// # Errors
/// When the file cannot be read.
pub fn register_font_file(path: &Path) -> std::io::Result<()> {
    let mut registered = REGISTERED.lock().unwrap_or_else(PoisonError::into_inner);
    if !registered.iter().any(|(file, _)| file == path) {
        let data = std::fs::read(path)?;
        registered.push((path.to_owned(), Blob::from(data)));
    }
    Ok(())
}

/// The font files registered with [`register_font_file`].
pub fn registered_font_files() -> Vec<PathBuf> {
    REGISTERED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .map(|(file, _)| file.clone())
        .collect()
}

/// Installed font families discovered from the system catalog, deduplicated and
/// sorted case-insensitively.
///
/// The system catalog scan is cached after the first call so repeated queries
/// avoid re-reading font files. Safe to call in headless or minimal
/// environments (returns an empty list when no fonts are installed).
pub fn system_font_families() -> Vec<FontFamilyInfo> {
    let cached = SYSTEM_FAMILIES.get_or_init(scan_system_families);
    let extra = registered_family_infos();
    if extra.is_empty() {
        return cached.clone();
    }
    normalize_font_families(cached.iter().cloned().chain(extra))
}

/// Monospace font family names from the system catalog, deduplicated and sorted
/// case-insensitively.
pub fn monospace_font_families() -> Vec<String> {
    system_font_families()
        .into_iter()
        .filter(|family| family.monospace)
        .map(|family| family.name)
        .collect()
}

/// The names of the font families the session has, in order, each once.
pub fn families() -> Vec<String> {
    system_font_families()
        .into_iter()
        .map(|family| family.name)
        .collect()
}

fn scan_system_families() -> Vec<FontFamilyInfo> {
    let mut fonts = FontContext::new();
    let family_ids: Vec<_> = fonts.collection.family_ids().collect();
    let entries = family_ids.into_iter().filter_map(|id| {
        let family = fonts.collection.family(id)?;
        let name = family.name().to_owned();
        if name.trim().is_empty() {
            return None;
        }
        let monospace = is_family_monospace(&family);
        Some(FontFamilyInfo { name, monospace })
    });
    normalize_font_families(entries)
}

fn registered_family_infos() -> Vec<FontFamilyInfo> {
    let blobs: Vec<Blob<u8>> = REGISTERED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .map(|(_, blob)| blob.clone())
        .collect();
    let mut entries = Vec::new();
    for blob in blobs {
        let mut index = 0_u32;
        while let Ok(face) = FontRef::from_index(blob.data(), index) {
            if let Some(name) = face_family_name(&face) {
                entries.push(FontFamilyInfo {
                    name,
                    monospace: is_face_monospace(&face),
                });
            }
            index += 1;
        }
    }
    entries
}

fn face_family_name(face: &FontRef<'_>) -> Option<String> {
    [StringId::TYPOGRAPHIC_FAMILY_NAME, StringId::FAMILY_NAME]
        .into_iter()
        .find_map(|id| {
            face.localized_strings(id)
                .english_or_first()
                .map(|string| string.chars().collect::<String>())
                .filter(|name| !name.trim().is_empty())
        })
}

pub(super) fn is_family_monospace(family: &FamilyInfo) -> bool {
    let Some(font_info) = family.default_font().or_else(|| family.fonts().first()) else {
        return false;
    };
    let Some(blob) = font_info.load(None) else {
        return false;
    };
    FontRef::from_index(blob.data(), font_info.index()).is_ok_and(|face| is_face_monospace(&face))
}

fn is_face_monospace(face: &FontRef<'_>) -> bool {
    if face.post().is_ok_and(|post| post.is_fixed_pitch() != 0) {
        return true;
    }
    if face.os2().is_ok_and(|os2| {
        let panose = os2.panose_10();
        (panose[0] == 2 || panose[0] == 3) && panose[3] == 9
    }) {
        return true;
    }
    has_uniform_ascii_advances(face)
}

fn has_uniform_ascii_advances(face: &FontRef<'_>) -> bool {
    const SAMPLES: [char; 5] = ['i', 'l', 'm', 'W', '0'];
    let charmap = face.charmap();
    let metrics = face.glyph_metrics(Size::unscaled(), LocationRef::default());
    let mut expected: Option<f32> = None;
    for ch in SAMPLES {
        let Some(gid) = charmap.map(ch) else {
            return false;
        };
        let Some(advance) = metrics.advance_width(gid) else {
            return false;
        };
        if advance <= 0.0 {
            return false;
        }
        match expected {
            Some(first) if (advance - first).abs() > 0.5 => return false,
            None => expected = Some(advance),
            _ => {}
        }
    }
    expected.is_some()
}

pub(super) fn normalize_font_families(
    entries: impl IntoIterator<Item = FontFamilyInfo>,
) -> Vec<FontFamilyInfo> {
    let mut normalized: Vec<(String, FontFamilyInfo)> = entries
        .into_iter()
        .filter_map(|mut entry| {
            let trimmed = entry.name.trim();
            if trimmed.is_empty() {
                return None;
            }
            if trimmed.len() != entry.name.len() {
                entry.name = trimmed.to_owned();
            }
            let sort_key = entry.name.to_lowercase();
            Some((sort_key, entry))
        })
        .collect();
    normalized.sort_by(|(a_key, a), (b_key, b)| a_key.cmp(b_key).then_with(|| a.name.cmp(&b.name)));
    let mut deduped: Vec<FontFamilyInfo> = Vec::with_capacity(normalized.len());
    let mut last_key: Option<String> = None;
    for (key, entry) in normalized {
        if last_key.as_deref() == Some(key.as_str()) {
            if let Some(prev) = deduped.last_mut() {
                prev.monospace |= entry.monospace;
            }
            continue;
        }
        last_key = Some(key);
        deduped.push(entry);
    }
    deduped
}

pub(crate) fn register_all_into(fonts: &mut FontContext) {
    for (_, data) in REGISTERED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
    {
        fonts.collection.register_fonts(data.clone(), None);
    }
}

pub(crate) fn find_source(fonts: &mut FontContext, font: &FontData) -> Option<(PathBuf, u32)> {
    if let Some((path, _)) = REGISTERED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .find(|(_, data)| data.id() == font.data.id())
    {
        return Some((path.clone(), font.index));
    }
    let face = FontRef::from_index(font.data.data(), font.index).ok()?;
    let names: Vec<String> = [StringId::TYPOGRAPHIC_FAMILY_NAME, StringId::FAMILY_NAME]
        .into_iter()
        .filter_map(|id| face.localized_strings(id).english_or_first())
        .map(|name| name.chars().collect())
        .collect();
    let mut sized = Vec::new();
    for name in names {
        let Some(family) = fonts.collection.family_by_name(&name) else {
            continue;
        };
        for info in family.fonts() {
            let SourceKind::Path(path) = info.source().kind() else {
                continue;
            };
            if info.index() != font.index {
                continue;
            }
            // Held by the cache since it was laid out with, as the same
            // bytes.
            if fonts
                .source_cache
                .get(info.source())
                .is_some_and(|data| data.id() == font.data.id())
            {
                return Some((path.to_path_buf(), font.index));
            }
            if file_size(path) == Some(font.data.len() as u64) {
                sized.push(path.to_path_buf());
            }
        }
    }
    // Fallback when the cache evicted the bytes: match the unique family file
    // with the same size.
    sized.dedup();
    match sized.as_slice() {
        [path] => Some((path.clone(), font.index)),
        _ => None,
    }
}

fn file_size(path: &Path) -> Option<u64> {
    std::fs::metadata(path).ok().map(|metadata| metadata.len())
}
