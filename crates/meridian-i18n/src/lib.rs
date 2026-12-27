//! Fluent message catalogs with POSIX locale lookup and English fallback:
//! each catalog's English is built in, translations are read from
//! `locale/<language>/<catalog>.ftl` in the data folders for the
//! languages the session asks for, and each message is taken from the first
//! bundle that has it.
//!
//! Messages are looked up by id with [`tr!`]: `tr!(@ CATALOG, "quit")`, or
//! `tr!(@ CATALOG, "saved-name", name = file_name)` for one with
//! variables. A message kept as an id and translated later is marked with
//! [`tr_noop!`].

use std::{
    borrow::Cow,
    fs::File,
    io::{self, Read as _},
    path::{Path, PathBuf},
    sync::OnceLock,
};

use fluent_bundle::{FluentArgs, FluentResource, FluentValue, concurrent::FluentBundle};
use unic_langid::{CharacterDirection, LanguageIdentifier};

/// Upper bound on an installed `.ftl` catalog file read from disk.
const MAX_FTL_BYTES: u64 = 4 * 1024 * 1024;

/// Looks up `id` in `$catalog`, with optional variables:
/// `tr!(@ CATALOG, "saved-name", name = file_name)`.
/// `tr!(@ CATALOG, "id"; &pairs)` takes them as a slice of names and
/// texts.
#[macro_export]
macro_rules! tr {
    (@ $catalog:expr, $id:expr $(,)?) => {
        $crate::Catalog::text(&$catalog, $id, &[])
    };
    (@ $catalog:expr, $id:expr; $pairs:expr $(,)?) => {
        $crate::Catalog::text_with(&$catalog, $id, $pairs)
    };
    (@ $catalog:expr, $id:expr, $($name:ident = $value:expr),+ $(,)?) => {
        $crate::Catalog::text(
            &$catalog,
            $id,
            &[$((::core::stringify!($name), $crate::Arg::from($value))),+],
        )
    };
    ($($invalid:tt)*) => {
        ::core::compile_error!(
            "tr! requires a catalog: tr!(@ CATALOG, \"id\") or tr!(@ CATALOG, \"id\", key = value)"
        )
    };
}

/// Marks the id of a message kept to be translated where it is shown, as
/// in a constant.
#[macro_export]
macro_rules! tr_noop {
    ($id:literal) => {
        $id
    };
}

/// A variable's value: a text, or a number, which chooses among plural
/// forms and is written as the language writes numbers.
#[derive(Debug, Clone)]
pub enum Arg<'a> {
    Text(Cow<'a, str>),
    Number(f64),
}

impl<'a> From<&'a str> for Arg<'a> {
    fn from(text: &'a str) -> Self {
        Arg::Text(Cow::Borrowed(text))
    }
}

impl<'a> From<&'a String> for Arg<'a> {
    fn from(text: &'a String) -> Self {
        Arg::Text(Cow::Borrowed(text))
    }
}

impl From<String> for Arg<'_> {
    fn from(text: String) -> Self {
        Arg::Text(Cow::Owned(text))
    }
}

impl<'a> From<&'a &str> for Arg<'a> {
    fn from(text: &'a &str) -> Self {
        Arg::Text(Cow::Borrowed(text))
    }
}

impl<'a> From<&'a Cow<'_, str>> for Arg<'a> {
    fn from(text: &'a Cow<'_, str>) -> Self {
        Arg::Text(Cow::Borrowed(text))
    }
}

impl<'a> From<Cow<'a, str>> for Arg<'a> {
    fn from(text: Cow<'a, str>) -> Self {
        Arg::Text(text)
    }
}

macro_rules! numbers {
    ($($number:ty),+) => {
        $(
            impl From<$number> for Arg<'_> {
                fn from(number: $number) -> Self {
                    Arg::Number(f64::from(number))
                }
            }
            impl From<&$number> for Arg<'_> {
                fn from(number: &$number) -> Self {
                    Arg::Number(f64::from(*number))
                }
            }
        )+
    };
}

macro_rules! counts {
    ($($count:ty),+) => {
        $(
            impl From<$count> for Arg<'_> {
                fn from(count: $count) -> Self {
                    Arg::Number(count as f64)
                }
            }
            impl From<&$count> for Arg<'_> {
                fn from(count: &$count) -> Self {
                    Arg::Number(*count as f64)
                }
            }
        )+
    };
}

numbers!(u8, u16, u32, i8, i16, i32, f32, f64);
counts!(u64, usize, i64, isize);

/// A program's messages: its English, and the translations found for the
/// session's languages, read the first time a message is asked for.
pub struct Catalog {
    name: &'static str,
    english: &'static str,
    builtins: &'static [(&'static str, &'static str)],
    bundles: OnceLock<Vec<FluentBundle<FluentResource>>>,
}

impl Catalog {
    /// The catalog `name`, with `english` as its own messages, the
    /// contents of its `en-US/<name>.ftl`.
    pub const fn new(name: &'static str, english: &'static str) -> Self {
        Self::with_builtins(name, english, &[])
    }

    /// The catalog `name`, with `english` and embedded fallback translations
    /// `(language_tag, ftl_source)` used when no on-disk file exists for that
    /// language.
    pub const fn with_builtins(
        name: &'static str,
        english: &'static str,
        builtins: &'static [(&'static str, &'static str)],
    ) -> Self {
        Self {
            name,
            english,
            builtins,
            bundles: OnceLock::new(),
        }
    }

    /// The message `id` with `args`; the id itself, and a warning, for a
    /// message no catalog has.
    pub fn text(&self, id: &str, args: &[(&str, Arg)]) -> String {
        let mut fluent = FluentArgs::with_capacity(args.len());
        for (name, value) in args {
            let value = match value {
                Arg::Text(text) => FluentValue::from(text.as_ref()),
                Arg::Number(number) => FluentValue::from(*number),
            };
            fluent.set(*name, value);
        }
        for bundle in self.bundles() {
            let Some(pattern) = bundle.get_message(id).and_then(|message| message.value()) else {
                continue;
            };
            let mut errors = Vec::new();
            let text = bundle.format_pattern(pattern, Some(&fluent), &mut errors);
            if !errors.is_empty() {
                tracing::warn!("the message {id} of {} has errors: {errors:?}", self.name);
            }
            return text.into_owned();
        }
        tracing::warn!("{} has no message {id}", self.name);
        id.to_owned()
    }

    /// [`Catalog::text`] with variables that are all texts.
    pub fn text_with(&self, id: &str, pairs: &[(&str, &str)]) -> String {
        let args: Vec<(&str, Arg)> = pairs
            .iter()
            .map(|(name, value)| (*name, Arg::from(*value)))
            .collect();
        self.text(id, &args)
    }

    fn bundles(&self) -> &[FluentBundle<FluentResource>] {
        self.bundles.get_or_init(|| {
            let variable = |name| std::env::var(name).ok().filter(|value| !value.is_empty());
            let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
                .into_iter()
                .find_map(variable);
            self.load(
                &languages(locale.as_deref(), variable("LANGUAGE").as_deref()),
                &meridian_dirs::data_folders(),
            )
        })
    }

    fn load(
        &self,
        languages: &[LanguageIdentifier],
        folders: &[PathBuf],
    ) -> Vec<FluentBundle<FluentResource>> {
        let mut bundles: Vec<_> = languages
            .iter()
            .filter_map(|language| self.translation(language, folders))
            .collect();
        let english: LanguageIdentifier = "en-US".parse().expect("English");
        bundles.push(bundle(english, self.english.to_owned(), self.name));
        bundles
    }

    fn translation(
        &self,
        language: &LanguageIdentifier,
        folders: &[PathBuf],
    ) -> Option<FluentBundle<FluentResource>> {
        let file = format!("locale/{language}/{}.ftl", self.name);
        if let Some(path) = folders
            .iter()
            .map(|folder| folder.join(&file))
            .find(|path| path.is_file())
        {
            let text = read_ftl_file(&path)
                .inspect_err(|error| tracing::warn!("{} is not read: {error}", path.display()))
                .ok()?;
            return Some(bundle(language.clone(), text, &path.display().to_string()));
        }
        let exact = language.to_string();
        let base = language.language.as_str();
        let (_, text) = self
            .builtins
            .iter()
            .find(|(tag, _)| tag.eq_ignore_ascii_case(&exact))
            .or_else(|| {
                self.builtins
                    .iter()
                    .find(|(tag, _)| tag.eq_ignore_ascii_case(base))
            })?;
        Some(bundle(language.clone(), (*text).to_owned(), self.name))
    }
}

fn read_ftl_file(path: &Path) -> io::Result<String> {
    use rustix::fs::{Mode, OFlags};

    let fd = rustix::fs::open(
        path,
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let file = File::from(fd);
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is not a regular file", path.display()),
        ));
    }
    let mut bytes = Vec::new();
    file.take(MAX_FTL_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FTL_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} exceeds {MAX_FTL_BYTES} bytes", path.display()),
        ));
    }
    String::from_utf8(bytes).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

fn bundle(language: LanguageIdentifier, text: String, from: &str) -> FluentBundle<FluentResource> {
    let resource = FluentResource::try_new(text).unwrap_or_else(|(resource, errors)| {
        tracing::warn!("{from} is read in part: {errors:?}");
        resource
    });
    // Variables are set apart from the text around them only where the
    // language is written right to left, so that a name in another
    // direction does not reorder it.
    let isolating = language.character_direction() == CharacterDirection::RTL;
    let mut bundle = FluentBundle::new_concurrent(vec![language]);
    bundle.set_use_isolating(isolating);
    if let Err(errors) = bundle.add_resource(resource) {
        tracing::warn!("{from} repeats messages: {errors:?}");
    }
    bundle
}

fn languages(locale: Option<&str>, listed: Option<&str>) -> Vec<LanguageIdentifier> {
    // As gettext does, LANGUAGE is followed only beside a locale that is
    // not C.
    let Some(locale) = locale.filter(|locale| posix_language(locale).is_some()) else {
        return Vec::new();
    };
    let mut languages = Vec::new();
    for name in listed.unwrap_or_default().split(':').chain([locale]) {
        let Some(language) = posix_language(name) else {
            continue;
        };
        let with_script = language.script.map(|script| {
            LanguageIdentifier::from_parts(language.language, Some(script), None, &[])
        });
        let alone = LanguageIdentifier::from_parts(language.language, None, None, &[]);
        for candidate in std::iter::once(language)
            .chain(with_script)
            .chain(std::iter::once(alone))
        {
            if !languages.contains(&candidate) {
                languages.push(candidate);
            }
        }
    }
    languages
}

/// The language of a POSIX locale, as in `pt_BR.UTF-8@euro` or
/// `sr_RS.UTF-8@latin`; none for the C locale.
fn posix_language(posix: &str) -> Option<LanguageIdentifier> {
    let (before_mod, modifier) = posix
        .split_once('@')
        .map_or((posix, None), |(head, tail)| (head, Some(tail)));
    let base = before_mod.split('.').next().unwrap_or_default();
    if matches!(base, "C" | "POSIX" | "") {
        return None;
    }
    let script = modifier.and_then(posix_script);
    let tag = match (base.split_once('_'), script) {
        (Some((lang, region)), Some(script)) => format!("{lang}-{script}-{region}"),
        (None, Some(script)) => format!("{base}-{script}"),
        _ => base.replace('_', "-"),
    };
    tag.parse().ok()
}

fn posix_script(modifier: &str) -> Option<&'static str> {
    match modifier.to_ascii_lowercase().as_str() {
        "latin" | "latn" => Some("Latn"),
        "cyrillic" | "cyrl" => Some("Cyrl"),
        "arabic" | "arab" => Some("Arab"),
        "devanagari" | "deva" => Some("Deva"),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
