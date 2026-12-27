//! A language's words, each with how common it is, and the user's own:
//! the words a typed beginning goes on to, the word a mistyped one most
//! likely was, and the word a finger's glide across the keys traced.

mod glide;
mod keys;
mod typed;

use std::{
    cmp::Ordering,
    collections::HashMap,
    fs::File,
    io::{self, Read as _},
    path::{Path, PathBuf},
};

use unicode_normalization::UnicodeNormalization;

pub use keys::Keys;

const OWN_RANK: usize = 2000;
/// Upper bound on a word-frequency `.tsv` lexicon file.
const MAX_LEXICON_BYTES: u64 = 16 * 1024 * 1024;
/// Upper bound on an XKB `evdev.xml` layout registry file.
const MAX_REGISTRY_BYTES: u64 = 4 * 1024 * 1024;

/// The words of a language and the user's.
#[derive(Debug, Clone, Default)]
pub struct Lexicon {
    words: Vec<Word>,
    folded: Vec<usize>,
    contractions: HashMap<String, usize>,
    max_word_len: usize,
}

#[derive(Debug, Clone)]
struct Word {
    text: String,
    folded: String,
    length: usize,
    weight: f32,
    own: bool,
}

impl Word {
    fn new(text: &str, weight: f32, own: bool) -> Self {
        let folded = fold(text);
        Self {
            text: text.to_owned(),
            length: folded.chars().count(),
            folded,
            weight,
            own,
        }
    }
}

impl Lexicon {
    /// The words of `listed`, a line each: a word, a tab and how many
    /// times it was counted. Lines that are not so are passed over.
    pub fn parse(listed: &str) -> Self {
        let counted: Vec<(&str, f32)> = listed
            .lines()
            .filter_map(|line| {
                let (word, count) = line.split_once('\t')?;
                let count: f32 = count.trim().parse().ok()?;
                (!word.is_empty() && count.is_finite() && count > 0.0).then_some((word, count))
            })
            .collect();
        let most = counted.iter().map(|&(_, count)| count).fold(1.0, f32::max);
        let words = counted
            .into_iter()
            .map(|(word, count)| Word::new(word, weight(count, most), false))
            .collect();
        let mut lexicon = Self {
            words,
            folded: Vec::new(),
            contractions: HashMap::new(),
            max_word_len: 0,
        };
        lexicon.sort();
        lexicon
    }

    fn load(path: &Path) -> io::Result<Self> {
        Ok(Self::parse(&read_bounded_text(path, MAX_LEXICON_BYTES)?))
    }

    /// The words of the language of the XKB layout described as
    /// `description`, as the session's keymap names its layouts.
    pub fn of_layout(description: &str) -> Option<Self> {
        let registry = xkb_root().join("rules/evdev.xml");
        let registry = read_bounded_text(&registry, MAX_REGISTRY_BYTES).ok()?;
        Self::of_language(&language(&registry, description)?)
    }

    /// The words of the language of an ISO 639-2 code, from the first data
    /// folder that has them.
    pub fn of_language(language: &str) -> Option<Self> {
        if !is_safe_language_code(language) {
            return None;
        }
        let path = meridian_dirs::data_folders()
            .into_iter()
            .map(|dir| dir.join("meridian/words").join(format!("{language}.tsv")))
            .find(|path| path.is_file())?;
        Self::load(&path).ok()
    }

    /// Adds `word` as one of the user's, as common as words some way down
    /// the list.
    pub fn add(&mut self, word: &str) {
        if word.is_empty() || self.words.iter().any(|known| known.text == word) {
            return;
        }
        let mut weights: Vec<f32> = self.words.iter().map(|known| known.weight).collect();
        weights.sort_by(|one, other| other.total_cmp(one));
        let weight = weights
            .get(OWN_RANK.min(weights.len().saturating_sub(1)))
            .copied()
            .unwrap_or(1.0);
        self.words.push(Word::new(word, weight, true));
        self.sort();
    }

    /// Takes `word` out of the user's words.
    pub fn remove(&mut self, word: &str) {
        self.words
            .retain(|known| !(known.own && known.text == word));
        self.sort();
    }

    /// The user's words.
    pub fn own(&self) -> impl Iterator<Item = &str> {
        self.words
            .iter()
            .filter(|word| word.own)
            .map(|word| word.text.as_str())
    }

    /// Whether `word` is one, whatever its case.
    pub fn knows(&self, word: &str) -> bool {
        let lower = word.to_lowercase();
        self.matching(&fold(word))
            .any(|index| self.words[index].text.to_lowercase() == lower)
    }

    /// Up to `count` words `typed` goes on to, the commonest first, in the
    /// case it was typed in.
    pub fn complete(&self, typed: &str, count: usize) -> Vec<String> {
        let folded = fold(typed);
        if folded.is_empty() {
            return Vec::new();
        }
        let start = self
            .folded
            .partition_point(|&index| self.words[index].folded.as_str() < folded.as_str());
        let mut found: Vec<&Word> = self.folded[start..]
            .iter()
            .map(|&index| &self.words[index])
            .take_while(|word| word.folded.starts_with(&folded))
            .filter(|word| word.folded != folded)
            .collect();
        found.sort_by(|one, other| other.weight.total_cmp(&one.weight));
        found
            .into_iter()
            .take(count)
            .map(|word| cased_as(typed, &word.text))
            .collect()
    }

    fn matching<'a>(&'a self, folded: &'a str) -> impl Iterator<Item = usize> + 'a {
        let start = self
            .folded
            .partition_point(|&index| self.words[index].folded.as_str() < folded);
        self.folded[start..]
            .iter()
            .copied()
            .take_while(move |&index| self.words[index].folded == folded)
    }

    fn sort(&mut self) {
        self.folded = (0..self.words.len()).collect();
        let words = &self.words;
        self.folded.sort_by(
            |&one, &other| match words[one].folded.cmp(&words[other].folded) {
                Ordering::Equal => words[other].weight.total_cmp(&words[one].weight),
                order => order,
            },
        );
        self.contractions.clear();
        self.max_word_len = 0;
        for (index, word) in self.words.iter().enumerate() {
            self.max_word_len = self.max_word_len.max(word.length);
            if !word.folded.contains('\'') {
                continue;
            }
            let stripped = word.folded.replace('\'', "");
            match self.contractions.get_mut(&stripped) {
                Some(best) if self.words[*best].weight > word.weight => {}
                Some(best) => *best = index,
                None => {
                    self.contractions.insert(stripped, index);
                }
            }
        }
    }
}

fn is_safe_language_code(language: &str) -> bool {
    !language.is_empty()
        && language != "."
        && language != ".."
        && !language.contains(['/', '\\', '\0'])
}

fn read_bounded_text(path: &Path, limit: u64) -> io::Result<String> {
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
    file.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} exceeds {limit} bytes", path.display()),
        ));
    }
    String::from_utf8(bytes).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

fn xkb_root() -> PathBuf {
    std::env::var_os("XKB_CONFIG_ROOT")
        .map_or_else(|| PathBuf::from("/usr/share/X11/xkb"), PathBuf::from)
}

fn language(registry: &str, description: &str) -> Option<String> {
    let described = format!("<description>{description}</description>");
    let at = registry.find(&described)?;
    let first_code = |from: &str| {
        let start = from.find("<iso639Id>")? + "<iso639Id>".len();
        let end = from[start..].find('<')? + start;
        Some(from[start..end].trim().to_owned())
    };
    let item = &registry[at..];
    let item_end = item.find("</configItem>").unwrap_or(item.len());
    if let Some(code) = first_code(&item[..item_end]) {
        return Some(code);
    }
    let layout = registry[..at].rfind("<layout>")?;
    let layout_slice = &registry[layout..];
    let layout_end = layout_slice.find("</layout>").unwrap_or(layout_slice.len());
    first_code(&layout_slice[..layout_end])
}

fn weight(count: f32, most: f32) -> f32 {
    (count.ln_1p() / most.ln_1p()).clamp(0.0, 1.0)
}

pub(crate) fn fold(word: &str) -> String {
    word.nfd()
        .filter(|character| !unicode_normalization::char::is_combining_mark(*character))
        .flat_map(char::to_lowercase)
        .collect()
}

/// `word` with the first letter of `typed` capitalized as it was, or all
/// of it when `typed` is all capitals and longer than a letter.
pub fn cased_as(typed: &str, word: &str) -> String {
    let letters: Vec<char> = typed.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.len() > 1 && letters.iter().all(|c| c.is_uppercase()) {
        return word.to_uppercase();
    }
    if letters.first().is_some_and(|c| c.is_uppercase()) {
        return capitalized(word);
    }
    word.to_owned()
}

/// `word` with its first letter a capital.
pub fn capitalized(word: &str) -> String {
    let mut characters = word.chars();
    characters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(characters).collect()
    })
}

#[cfg(test)]
mod tests;
