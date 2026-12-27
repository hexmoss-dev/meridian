//! The file format desktop entries, mimeapps.list and other freedesktop
//! files share: `[Group]` headers and `Key=Value` lines, a key in a
//! language as `Key[lang_COUNTRY@MODIFIER]`. Changes keep every other
//! line as it was written, comments and order with it.

use std::{
    fmt, fs,
    io::{self, Read as _},
    os::unix::fs::OpenOptionsExt as _,
    path::Path,
};

use meridian_files::{WriteOptions, write_whole};

// Desktop entries and mimeapps.list files are kilobytes; 4 MiB stops a
// huge or special file from exhausting memory on startup scans.
const MAX_KEYFILE_BYTES: u64 = 4 * 1024 * 1024;

/// A file read, with what it says by group and key.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeyFile {
    lines: Vec<Line>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Line {
    Other(String),
    Group(String),
    Entry {
        key: String,
        locale: Option<String>,
        value: String,
        read: Option<String>,
    },
}

impl KeyFile {
    pub fn new() -> Self {
        Self::default()
    }

    /// What `text` says. Lines that are neither a group, an entry nor a
    /// comment are kept and otherwise passed over.
    pub fn parse(text: &str) -> Self {
        let lines = text
            .lines()
            .map(|line| {
                let trimmed_start = line.trim_start();
                let trimmed = trimmed_start.trim_end();
                if let Some(name) = trimmed
                    .strip_prefix('[')
                    .and_then(|rest| rest.strip_suffix(']'))
                {
                    return Line::Group(name.to_owned());
                }
                if trimmed.starts_with('#') {
                    return Line::Other(line.to_owned());
                }
                match trimmed_start.split_once('=') {
                    Some((key, value)) if !key.trim().is_empty() => {
                        let (key, locale) = split_key(key.trim());
                        Line::Entry {
                            key: key.to_owned(),
                            locale: locale.map(str::to_owned),
                            value: value.trim_start().to_owned(),
                            read: Some(line.to_owned()),
                        }
                    }
                    _ => Line::Other(line.to_owned()),
                }
            })
            .collect();
        Self { lines }
    }

    /// Reads the file at `path`.
    ///
    /// # Errors
    /// When it cannot be read, is not a regular file, exceeds 4 MiB, or is not UTF-8.
    pub fn load(path: &Path) -> io::Result<Self> {
        Ok(Self::parse(&read_bounded_utf8(path, MAX_KEYFILE_BYTES)?))
    }

    /// Writes it to `path` in one step: a reader sees the old file or the
    /// new one.
    ///
    /// # Errors
    /// When it cannot be written there.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        write_whole(
            path,
            self.to_string().as_bytes(),
            WriteOptions::DEFAULT_SYNCED,
        )
    }

    /// The groups, in the order they come.
    pub fn groups(&self) -> impl Iterator<Item = &str> {
        self.lines.iter().filter_map(|line| match line {
            Line::Group(name) => Some(name.as_str()),
            _ => None,
        })
    }

    pub fn has_group(&self, group: &str) -> bool {
        self.groups().any(|name| name == group)
    }

    /// The keys of `group`, in a language or not, each once.
    pub fn keys(&self, group: &str) -> Vec<&str> {
        let mut keys: Vec<&str> = Vec::new();
        for (key, locale, _) in self.entries(group) {
            if locale.is_none() && !keys.contains(&key) {
                keys.push(key);
            }
        }
        keys
    }

    fn entries(&self, group: &str) -> impl Iterator<Item = (&str, Option<&str>, &str)> {
        let mut current: Option<&str> = None;
        self.lines.iter().filter_map(move |line| match line {
            Line::Group(name) => {
                current = Some(name.as_str());
                None
            }
            Line::Entry {
                key, locale, value, ..
            } if current == Some(group) => Some((key.as_str(), locale.as_deref(), value.as_str())),
            _ => None,
        })
    }

    /// The value of `key` in `locale`, or not in any for none, as written:
    /// the last when it is there twice.
    pub fn raw(&self, group: &str, key: &str, locale: Option<&str>) -> Option<&str> {
        self.entries(group)
            .filter_map(|(name, written, value)| {
                (name == key && written == locale).then_some(value)
            })
            .last()
    }

    pub fn string(&self, group: &str, key: &str) -> Option<String> {
        self.raw(group, key, None).map(unescape)
    }

    /// The value of `key` in the language the session reads, as near as
    /// the file has it.
    pub fn locale_string(&self, group: &str, key: &str) -> Option<String> {
        self.locale_string_in(group, key, &locales())
    }

    /// The value of `key` in the first of `locales`, each already spread
    /// into its fallbacks as [`locales`] gives them, it has; else the one
    /// in no language.
    pub fn locale_string_in(&self, group: &str, key: &str, locales: &[String]) -> Option<String> {
        self.localized(group, key, locales).map(unescape)
    }

    fn localized(&self, group: &str, key: &str, locales: &[String]) -> Option<&str> {
        locales
            .iter()
            .find_map(|locale| self.raw(group, key, Some(locale)))
            .or_else(|| self.raw(group, key, None))
    }

    pub fn strings(&self, group: &str, key: &str) -> Option<Vec<String>> {
        self.raw(group, key, None).map(split_list)
    }

    pub fn locale_strings(&self, group: &str, key: &str) -> Option<Vec<String>> {
        self.localized(group, key, &locales()).map(split_list)
    }

    /// `true` or `false`; anything else is no boolean.
    pub fn boolean(&self, group: &str, key: &str) -> Option<bool> {
        match self.raw(group, key, None)?.trim() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        }
    }

    pub fn integer(&self, group: &str, key: &str) -> Option<i32> {
        self.raw(group, key, None)?.trim().parse().ok()
    }

    pub fn uint64(&self, group: &str, key: &str) -> Option<u64> {
        self.raw(group, key, None)?.trim().parse().ok()
    }

    /// Sets `key` of `group` to `value`, written as it is: in place of the
    /// last line that had it, at the end of the group's lines, or in a
    /// group added at the end.
    pub fn set_raw(&mut self, group: &str, key: &str, value: &str) {
        let entry = Line::Entry {
            key: key.to_owned(),
            locale: None,
            value: value.to_owned(),
            read: None,
        };
        let mut current: Option<&str> = None;
        let mut found = None;
        let mut group_end = None;
        for (at, line) in self.lines.iter().enumerate() {
            match line {
                Line::Group(name) => current = Some(name),
                Line::Entry {
                    key: name, locale, ..
                } if current == Some(group) && name == key && locale.is_none() => {
                    found = Some(at);
                }
                _ => {}
            }
            if current == Some(group)
                && !matches!(line, Line::Other(text) if text.trim().is_empty())
            {
                group_end = Some(at + 1);
            }
        }
        match (found, group_end) {
            (Some(at), _) => self.lines[at] = entry,
            (None, Some(end)) => self.lines.insert(end, entry),
            (None, None) => {
                if self.lines.last().is_some() {
                    self.lines.push(Line::Other(String::new()));
                }
                self.lines.push(Line::Group(group.to_owned()));
                self.lines.push(entry);
            }
        }
    }

    pub fn set_string(&mut self, group: &str, key: &str, value: &str) {
        self.set_raw(group, key, &escape(value));
    }

    pub fn set_strings<S: AsRef<str>>(&mut self, group: &str, key: &str, values: &[S]) {
        let written: String = values
            .iter()
            .map(|value| escape(value.as_ref()).replace(';', "\\;") + ";")
            .collect();
        self.set_raw(group, key, &written);
    }

    pub fn set_boolean(&mut self, group: &str, key: &str, value: bool) {
        self.set_raw(group, key, if value { "true" } else { "false" });
    }

    pub fn set_integer(&mut self, group: &str, key: &str, value: i32) {
        self.set_raw(group, key, &value.to_string());
    }

    pub fn set_uint64(&mut self, group: &str, key: &str, value: u64) {
        self.set_raw(group, key, &value.to_string());
    }

    /// Takes `key` of `group` out, in every language.
    pub fn remove(&mut self, group: &str, key: &str) {
        let mut current: Option<String> = None;
        self.lines.retain(|line| match line {
            Line::Group(name) => {
                current = Some(name.clone());
                true
            }
            Line::Entry { key: name, .. } => !(current.as_deref() == Some(group) && name == key),
            Line::Other(_) => true,
        });
    }
}

impl fmt::Display for KeyFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for line in &self.lines {
            match line {
                Line::Other(text)
                | Line::Entry {
                    read: Some(text), ..
                } => writeln!(f, "{text}")?,
                Line::Group(name) => writeln!(f, "[{name}]")?,
                Line::Entry {
                    key,
                    locale: Some(locale),
                    value,
                    read: None,
                } => writeln!(f, "{key}[{locale}]={value}")?,
                Line::Entry {
                    key,
                    locale: None,
                    value,
                    read: None,
                } => writeln!(f, "{key}={value}")?,
            }
        }
        Ok(())
    }
}

fn read_bounded_utf8(path: &Path, max_bytes: u64) -> io::Result<String> {
    // O_NONBLOCK prevents opening a FIFO with no writer from blocking the caller.
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NONBLOCK.bits().cast_signed())
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is not a regular file", path.display()),
        ));
    }
    if metadata.len() > max_bytes {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} exceeds {max_bytes} bytes", path.display()),
        ));
    }
    let mut bytes = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max_bytes {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} exceeds {max_bytes} bytes", path.display()),
        ));
    }
    String::from_utf8(bytes).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

fn split_key(key: &str) -> (&str, Option<&str>) {
    match key.split_once('[') {
        Some((name, rest)) => match rest.strip_suffix(']') {
            Some(locale) => (name.trim(), Some(locale)),
            None => (key, None),
        },
        None => (key, None),
    }
}

fn unescape(value: &str) -> String {
    let mut read = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(char) = chars.next() {
        if char != '\\' {
            read.push(char);
            continue;
        }
        match chars.next() {
            Some('s') => read.push(' '),
            Some('n') => read.push('\n'),
            Some('t') => read.push('\t'),
            Some('r') => read.push('\r'),
            Some('\\') | None => read.push('\\'),
            Some(other) => {
                read.push('\\');
                read.push(other);
            }
        }
    }
    read
}

fn escape(value: &str) -> String {
    let mut written = String::with_capacity(value.len());
    for (at, char) in value.chars().enumerate() {
        match char {
            '\\' => written.push_str("\\\\"),
            '\n' => written.push_str("\\n"),
            '\t' => written.push_str("\\t"),
            '\r' => written.push_str("\\r"),
            ' ' if at == 0 => written.push_str("\\s"),
            char => written.push(char),
        }
    }
    written
}

fn split_list(value: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut current = String::new();
    let mut chars = value.chars();
    while let Some(char) = chars.next() {
        match char {
            '\\' => match chars.next() {
                Some(';') => current.push(';'),
                Some(next) => {
                    current.push('\\');
                    current.push(next);
                }
                None => current.push('\\'),
            },
            ';' => values.push(unescape(&std::mem::take(&mut current))),
            char => current.push(char),
        }
    }
    if !current.is_empty() {
        values.push(unescape(&current));
    }
    values
}

/// The locales a localized key is looked up in, most wanted first: each
/// language the session reads (`LANGUAGE`, else `LC_ALL`, `LC_MESSAGES`
/// or `LANG`) as `lang_COUNTRY@MODIFIER`, `lang_COUNTRY`, `lang@MODIFIER`
/// and `lang`; none for the C locale.
pub fn locales() -> Vec<String> {
    let variable = ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|value| !value.is_empty())
        .unwrap_or_default();
    locales_of(&variable)
}

fn locales_of(variable: &str) -> Vec<String> {
    let mut locales = Vec::new();
    for language in variable.split(':') {
        // The encoding plays no part in which entry is meant.
        let (rest, modifier) = match language.split_once('@') {
            Some((rest, modifier)) => (rest, Some(modifier)),
            None => (language, None),
        };
        let rest = rest.split('.').next().unwrap_or_default();
        if rest.is_empty() || rest == "C" || rest == "POSIX" {
            continue;
        }
        let (lang, country) = match rest.split_once('_') {
            Some((lang, country)) => (lang, Some(country)),
            None => (rest, None),
        };
        let mut candidates = Vec::new();
        if let (Some(country), Some(modifier)) = (country, modifier) {
            candidates.push(format!("{lang}_{country}@{modifier}"));
        }
        if let Some(country) = country {
            candidates.push(format!("{lang}_{country}"));
        }
        if let Some(modifier) = modifier {
            candidates.push(format!("{lang}@{modifier}"));
        }
        candidates.push(lang.to_owned());
        for candidate in candidates {
            if !locales.contains(&candidate) {
                locales.push(candidate);
            }
        }
    }
    locales
}

#[cfg(test)]
mod tests;
