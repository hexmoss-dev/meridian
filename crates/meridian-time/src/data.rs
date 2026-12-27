//! The locale data file: `MERIDIAN_LOCALE_DATA` when it is set, for a build
//! not installed, else `meridian/locale-data.postcard` in the data folders.

use std::{
    ffi::OsString,
    fs::File,
    io::{self, Read as _},
    path::{Path, PathBuf},
    sync::OnceLock,
};

use icu_datetime::{
    DateTimeFormatter, DateTimeFormatterLoadError, DateTimeFormatterPreferences,
    fieldsets::enums::CompositeDateTimeFieldSet,
};
use icu_locale::{Locale, fallback::LocaleFallbacker};
use icu_provider_adapters::fallback::LocaleFallbackProvider;
use icu_provider_blob::BlobDataProvider;

type Provider = LocaleFallbackProvider<BlobDataProvider>;

/// Upper bound on the ICU postcard locale blob loaded on first format call.
const MAX_LOCALE_DATA_BYTES: u64 = 16 * 1024 * 1024;

fn read_locale_data(path: &Path) -> io::Result<Vec<u8>> {
    use rustix::fs::{Mode, OFlags};

    let fd = rustix::fs::open(
        path,
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let file = File::from(fd);
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is not a regular file", path.display()),
        ));
    }
    if metadata.len() > MAX_LOCALE_DATA_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} exceeds {MAX_LOCALE_DATA_BYTES} bytes", path.display()),
        ));
    }
    let mut bytes = Vec::new();
    file.take(MAX_LOCALE_DATA_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_LOCALE_DATA_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} exceeds {MAX_LOCALE_DATA_BYTES} bytes", path.display()),
        ));
    }
    Ok(bytes)
}

fn load_provider(bytes: Vec<u8>) -> Result<Provider, icu_provider::DataError> {
    let blob = BlobDataProvider::try_new_from_blob(bytes.into_boxed_slice())?;
    let fallbacker = LocaleFallbacker::try_new_with_buffer_provider(&blob)?;
    Ok(LocaleFallbackProvider::new(blob, fallbacker))
}

fn provider() -> Option<&'static Provider> {
    static PROVIDER: OnceLock<Option<Provider>> = OnceLock::new();
    PROVIDER
        .get_or_init(|| {
            let path = file()?;
            let bytes = match read_locale_data(&path) {
                Ok(bytes) => bytes,
                Err(error) => {
                    tracing::warn!(
                        "the locale data in {} was not read: {error}",
                        path.display()
                    );
                    return None;
                }
            };
            load_provider(bytes)
                .inspect_err(|error| {
                    tracing::warn!(
                        "the locale data in {} was not read: {error}",
                        path.display()
                    );
                })
                .ok()
        })
        .as_ref()
}

fn file() -> Option<PathBuf> {
    file_from(std::env::var_os("MERIDIAN_LOCALE_DATA"))
}

fn file_from(override_path: Option<OsString>) -> Option<PathBuf> {
    if let Some(path) = override_path.filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(path));
    }
    let found = meridian_dirs::data_folders()
        .into_iter()
        .map(|folder| folder.join("meridian/locale-data.postcard"))
        .find(|path| path.is_file());
    if found.is_none() {
        tracing::warn!("no locale data: dates are written in English");
    }
    found
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum FormatError {
    #[error("no locale data")]
    NoLocaleData,
    #[error(transparent)]
    Load(#[from] DateTimeFormatterLoadError),
}

pub(crate) fn formatter(
    preferences: DateTimeFormatterPreferences,
    field_set: CompositeDateTimeFieldSet,
) -> Result<DateTimeFormatter<CompositeDateTimeFieldSet>, FormatError> {
    let provider = provider().ok_or(FormatError::NoLocaleData)?;
    Ok(DateTimeFormatter::try_new_with_buffer_provider(
        provider,
        preferences,
        field_set,
    )?)
}

pub(crate) fn first_weekday(locale: &Locale) -> jiff::civil::Weekday {
    use icu_calendar::types::Weekday as Day;
    use jiff::civil::Weekday;
    let first = provider().and_then(|provider| {
        icu_calendar::week::WeekInformation::try_new_with_buffer_provider(provider, locale.into())
            .ok()
    });
    match first.map(|week| week.first_weekday) {
        Some(Day::Sunday) => Weekday::Sunday,
        Some(Day::Tuesday) => Weekday::Tuesday,
        Some(Day::Wednesday) => Weekday::Wednesday,
        Some(Day::Thursday) => Weekday::Thursday,
        Some(Day::Friday) => Weekday::Friday,
        Some(Day::Saturday) => Weekday::Saturday,
        Some(Day::Monday) | None => Weekday::Monday,
    }
}

#[cfg(test)]
mod tests;
