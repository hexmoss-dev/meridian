//! File types as the shared-mime-info database in the data folders
//! describes them: told by a file's name (`globs2`) and by what it holds
//! (`magic`), with their aliases, the types each is a kind of, and icons.

use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::OnceLock,
};

/// A file's name matched no type and its bytes look like text.
pub const TEXT: &str = "text/plain";
/// Nothing tells what it is.
pub const UNKNOWN: &str = "application/octet-stream";
pub const FOLDER: &str = "inode/directory";
pub const EMPTY: &str = "application/x-zerosize";
/// What is no file to read but a way to something else: a pipe, a device,
/// a socket.
pub const FIFO: &str = "inode/fifo";
pub const CHARACTER_DEVICE: &str = "inode/chardevice";
pub const BLOCK_DEVICE: &str = "inode/blockdevice";
pub const SOCKET: &str = "inode/socket";

/// How many bytes of a file its type is told by.
pub const SNIFFED: usize = 4096;
const TEXT_SNIFFED: usize = 128;
const SURE: u32 = 80;
// Bounds shared-mime-info table files read from user and system data directories.
const MAX_MIME_TABLE_BYTES: u64 = 2 * 1024 * 1024;

/// The database, read once from the data folders.
#[derive(Debug, Default)]
pub struct Database {
    literals: HashMap<String, Vec<Glob>>,
    literals_ci: HashMap<String, Vec<Glob>>,
    dot_suffixes: HashMap<String, Vec<Glob>>,
    dot_suffixes_ci: HashMap<String, Vec<Glob>>,
    other_suffixes: Vec<(Glob, String)>,
    patterns: Vec<(Glob, String)>,
    magic_paths: Vec<PathBuf>,
    magic: OnceLock<Vec<Magic>>,
    aliases: HashMap<String, String>,
    parents: HashMap<String, Vec<String>>,
    icons: HashMap<String, String>,
    generic_icons: HashMap<String, String>,
}

#[derive(Debug, Clone)]
struct Glob {
    weight: u32,
    kind: String,
    pattern: String,
    case_sensitive: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Literal,
    Suffix,
    Pattern,
}

impl Glob {
    fn stage(&self) -> Stage {
        let wild = |text: &str| text.contains(['*', '?', '[']);
        match self.pattern.strip_prefix('*') {
            _ if !wild(&self.pattern) => Stage::Literal,
            Some(suffix) if !wild(suffix) => Stage::Suffix,
            _ => Stage::Pattern,
        }
    }
}

#[derive(Debug, Clone)]
struct Magic {
    priority: u32,
    kind: String,
    rules: Vec<Rule>,
}

#[derive(Debug, Clone)]
struct Rule {
    start: usize,
    range: usize,
    value: Vec<u8>,
    mask: Option<Vec<u8>>,
    children: Vec<Rule>,
}

impl Database {
    /// The database of the data folders, the user's first.
    pub fn load() -> Self {
        Self::load_from(
            &meridian_dirs::data_folders()
                .into_iter()
                .map(|folder| folder.join("mime"))
                .collect::<Vec<_>>(),
        )
    }

    /// The database in `folders`, the first winning: a type with globs in
    /// one of them gets none from those after it that mark it
    /// `__NOGLOBS__`, and those after it add to it otherwise.
    pub fn load_from(folders: &[PathBuf]) -> Self {
        let mut database = Self::default();
        let mut cleared: HashSet<String> = HashSet::new();
        for folder in folders {
            let globs = read_globs(&folder.join("globs2"));
            let mut emptied = HashSet::new();
            for glob in globs {
                if glob.pattern == "__NOGLOBS__" {
                    emptied.insert(glob.kind);
                } else if !cleared.contains(&glob.kind) {
                    database.index_glob(glob);
                }
            }
            cleared.extend(emptied);
            database.magic_paths.push(folder.join("magic"));
            for (alias, kind) in read_pairs(&folder.join("aliases"), ' ') {
                database.aliases.entry(alias).or_insert(kind);
            }
            for (kind, parent) in read_pairs(&folder.join("subclasses"), ' ') {
                let parents = database.parents.entry(kind).or_default();
                if !parents.contains(&parent) {
                    parents.push(parent);
                }
            }
            for (kind, icon) in read_pairs(&folder.join("icons"), ':') {
                database.icons.entry(kind).or_insert(icon);
            }
            for (kind, icon) in read_pairs(&folder.join("generic-icons"), ':') {
                database.generic_icons.entry(kind).or_insert(icon);
            }
        }
        database
    }

    fn magic(&self) -> &[Magic] {
        self.magic.get_or_init(|| {
            let mut rules = Vec::new();
            for path in &self.magic_paths {
                if let Ok(bytes) = meridian_files::read_bounded(path, MAX_MIME_TABLE_BYTES) {
                    rules.extend(parse_magic(&bytes));
                }
            }
            rules.sort_by_key(|magic| std::cmp::Reverse(magic.priority));
            rules
        })
    }

    fn index_glob(&mut self, glob: Glob) {
        match glob.stage() {
            Stage::Literal => {
                if !glob.case_sensitive {
                    self.literals_ci
                        .entry(glob.pattern.to_lowercase())
                        .or_default()
                        .push(glob.clone());
                }
                self.literals
                    .entry(glob.pattern.clone())
                    .or_default()
                    .push(glob);
            }
            Stage::Suffix => {
                let suffix = &glob.pattern[1..];
                if suffix.starts_with('.') {
                    if !glob.case_sensitive {
                        self.dot_suffixes_ci
                            .entry(suffix.to_lowercase())
                            .or_default()
                            .push(glob.clone());
                    }
                    self.dot_suffixes
                        .entry(suffix.to_owned())
                        .or_default()
                        .push(glob);
                } else {
                    let lower = suffix.to_lowercase();
                    self.other_suffixes.push((glob, lower));
                }
            }
            Stage::Pattern => {
                let lower = glob.pattern.to_lowercase();
                self.patterns.push((glob, lower));
            }
        }
    }

    /// `kind` as the database names it, an alias as what it stands for.
    pub fn canonical<'a>(&'a self, kind: &'a str) -> &'a str {
        self.aliases.get(kind).map_or(kind, String::as_str)
    }

    /// The types a file called `name` may be by its name alone, the
    /// heaviest glob's first and among those the longest's. Globs naming a
    /// whole file are tried first, then those of a `*.ext` ending, then
    /// the other patterns, each kind only when the ones before matched
    /// nothing; within a kind the name as it is written first, then in
    /// lower case by the globs that let case go.
    pub fn by_name(&self, name: &str) -> Vec<String> {
        // Stage::Literal
        if let Some(matched) = self.literals.get(name) {
            return collect_kinds(matched.iter().collect());
        }
        let mut lower: Option<String> = None;
        if let Some(matched) = self
            .literals_ci
            .get(lower.get_or_insert_with(|| name.to_lowercase()).as_str())
        {
            return collect_kinds(matched.iter().collect());
        }

        // Stage::Suffix (exact first, then case-insensitive)
        let mut matched: Vec<&Glob> = Vec::new();
        for (pos, _) in name.match_indices('.') {
            if let Some(globs) = self.dot_suffixes.get(&name[pos..]) {
                matched.extend(globs.iter());
            }
        }
        for (glob, _) in &self.other_suffixes {
            if name.ends_with(&glob.pattern[1..]) {
                matched.push(glob);
            }
        }
        if !matched.is_empty() {
            return collect_kinds(matched);
        }
        let low = lower.get_or_insert_with(|| name.to_lowercase());
        for (pos, _) in low.match_indices('.') {
            if let Some(globs) = self.dot_suffixes_ci.get(&low[pos..]) {
                matched.extend(globs.iter());
            }
        }
        for (glob, suffix_lower) in &self.other_suffixes {
            if !glob.case_sensitive && low.ends_with(suffix_lower.as_str()) {
                matched.push(glob);
            }
        }
        if !matched.is_empty() {
            return collect_kinds(matched);
        }

        // Stage::Pattern (exact first, then case-insensitive)
        for (glob, _) in &self.patterns {
            if glob_match(&glob.pattern, name) {
                matched.push(glob);
            }
        }
        if !matched.is_empty() {
            return collect_kinds(matched);
        }
        for (glob, pattern_lower) in &self.patterns {
            if !glob.case_sensitive && glob_match(pattern_lower, low) {
                matched.push(glob);
            }
        }
        if !matched.is_empty() {
            return collect_kinds(matched);
        }
        Vec::new()
    }

    fn all_by_content<'a>(&'a self, bytes: &[u8]) -> impl Iterator<Item = &'a Magic> {
        self.magic()
            .iter()
            .filter(|magic| magic.rules.iter().any(|rule| rule.matches(bytes)))
    }

    /// The type of a file called `name` that begins with `bytes`, when
    /// they were read: by its name when that tells one type. Among several,
    /// what its content is when its magic is sure, else the first name
    /// that is what the content is or a kind of it, the content read as
    /// text when no magic matches; the first name when none is. With no
    /// name, the content alone, else text or unknown data.
    pub fn guess(&self, name: Option<&str>, bytes: Option<&[u8]>) -> String {
        let by_name = name.map(|name| self.by_name(name)).unwrap_or_default();
        self.guess_from(by_name, bytes)
    }

    fn guess_from(&self, by_name: Vec<String>, bytes: Option<&[u8]>) -> String {
        if by_name.len() == 1 {
            return by_name.into_iter().next().expect("length checked");
        }
        if let Some(bytes) = bytes {
            if bytes.is_empty() {
                return EMPTY.to_owned();
            }
            let mut found = self.all_by_content(bytes).peekable();
            if by_name.is_empty() {
                if let Some(magic) = found.next() {
                    return magic.kind.clone();
                }
            } else {
                if let Some(magic) = found.peek().filter(|magic| magic.priority >= SURE) {
                    return magic.kind.clone();
                }
                let mut sniffed: Vec<&str> = found.map(|magic| magic.kind.as_str()).collect();
                if sniffed.is_empty() && looks_like_text(bytes) {
                    sniffed.push(TEXT);
                }
                let agreed = sniffed
                    .into_iter()
                    .find_map(|sniffed| by_name.iter().find(|named| self.is_a(named, sniffed)));
                if let Some(named) = agreed {
                    return named.clone();
                }
            }
        }
        if let Some(first) = by_name.into_iter().next() {
            return first;
        }
        match bytes {
            Some(bytes) if looks_like_text(bytes) => TEXT.to_owned(),
            _ => UNKNOWN.to_owned(),
        }
    }

    /// The type of the file at `path`: a folder, a pipe, a device or a
    /// socket by what it is, else by its name and its first bytes. Only a
    /// regular file is read: opening a pipe waits for a writer for good, and
    /// a device may be one whose opening does something.
    pub fn guess_file(&self, path: &Path) -> String {
        let meta = fs::metadata(path).ok();
        self.guess_file_inner(path, meta.as_ref())
    }

    fn guess_file_inner(&self, path: &Path, meta: Option<&fs::Metadata>) -> String {
        use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
        if let Some(meta) = meta {
            let kind = meta.file_type();
            let special = if kind.is_dir() {
                Some(FOLDER)
            } else if kind.is_fifo() {
                Some(FIFO)
            } else if kind.is_char_device() {
                Some(CHARACTER_DEVICE)
            } else if kind.is_block_device() {
                Some(BLOCK_DEVICE)
            } else if kind.is_socket() {
                Some(SOCKET)
            } else {
                None
            };
            if let Some(special) = special {
                return special.to_owned();
            }
        }
        let name = path.file_name().map(|name| name.to_string_lossy());
        let by_name = name.as_deref().map(|n| self.by_name(n)).unwrap_or_default();
        if by_name.len() == 1 {
            return by_name.into_iter().next().expect("length checked");
        }
        let mut buf = [0u8; SNIFFED];
        let mut read = 0usize;
        let mut sniffed = false;
        // Without blocking, and read only when still a regular file: what was
        // looked at may have been put in place of since.
        let opened = fs::OpenOptions::new()
            .read(true)
            .custom_flags(rustix::fs::OFlags::NONBLOCK.bits().cast_signed())
            .open(path);
        if let Ok(mut file) = opened
            && file.metadata().is_ok_and(|meta| meta.is_file())
        {
            use std::io::Read;
            sniffed = true;
            while read < SNIFFED {
                match file.read(&mut buf[read..]) {
                    Ok(0) => break,
                    Ok(n) => read += n,
                    Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => {
                        sniffed = false;
                        break;
                    }
                }
            }
        }
        self.guess_from(by_name, sniffed.then_some(&buf[..read]))
    }

    /// The types the database says `kind` is a kind of, nearest first.
    pub fn parents(&self, kind: &str) -> Vec<String> {
        self.parents
            .get(self.canonical(kind))
            .cloned()
            .unwrap_or_default()
    }

    /// Whether `kind` is `of` or a kind of it, through any number of
    /// parents; `of` may be `media/*` for any type of a media. Every
    /// `text/` type is a kind of text, and every type but folders and
    /// other `inode/` types a kind of unknown data.
    pub fn is_a(&self, kind: &str, of: &str) -> bool {
        let kind = self.canonical(kind);
        let of = self.canonical(of);
        if of == UNKNOWN && !kind.starts_with("inode/") {
            return true;
        }
        let mut seen = HashSet::new();
        let mut waiting = vec![kind.to_owned()];
        while let Some(next) = waiting.pop() {
            let matches = match of.strip_suffix("/*") {
                Some(media) => next.split('/').next() == Some(media),
                None => next == of || (of == TEXT && next.starts_with("text/")),
            };
            if matches {
                return true;
            }
            if seen.insert(next.clone()) {
                waiting.extend(self.parents(&next));
            }
        }
        false
    }

    /// The icon's name for `kind`: the database's, else the type with its
    /// slash as a dash.
    pub fn icon(&self, kind: &str) -> String {
        let kind = self.canonical(kind);
        self.icons
            .get(kind)
            .cloned()
            .unwrap_or_else(|| kind.replace('/', "-"))
    }

    /// The icon of the kind of type `kind` is: the database's, else
    /// `media-x-generic`.
    pub fn generic_icon(&self, kind: &str) -> String {
        let kind = self.canonical(kind);
        self.generic_icons
            .get(kind)
            .cloned()
            .unwrap_or_else(|| format!("{}-x-generic", kind.split('/').next().unwrap_or(kind)))
    }
}

fn collect_kinds(mut matched: Vec<&Glob>) -> Vec<String> {
    if matched.len() == 1 {
        return vec![matched[0].kind.clone()];
    }
    matched.sort_by_key(|glob| std::cmp::Reverse((glob.weight, glob.pattern.len())));
    let mut kinds: Vec<String> = Vec::with_capacity(matched.len());
    for glob in matched {
        if !kinds.contains(&glob.kind) {
            kinds.push(glob.kind.clone());
        }
    }
    kinds
}

fn looks_like_text(bytes: &[u8]) -> bool {
    !bytes[..bytes.len().min(TEXT_SNIFFED)].iter().any(|&byte| {
        byte.is_ascii_control() && !matches!(byte, b'\t' | b'\n' | 0x0b | 0x0c | b'\r' | 0x08)
    })
}

fn read_globs(path: &Path) -> Vec<Glob> {
    let Ok(text) = meridian_files::read_text_bounded(path, MAX_MIME_TABLE_BYTES) else {
        return Vec::new();
    };
    text.lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| {
            let mut fields = line.splitn(4, ':');
            let weight = fields.next()?.parse().ok()?;
            let kind = fields.next()?.to_owned();
            let pattern = fields.next()?.to_owned();
            let case_sensitive = fields
                .next()
                .is_some_and(|flags| flags.split(',').any(|flag| flag == "cs"));
            Some(Glob {
                weight,
                kind,
                pattern,
                case_sensitive,
            })
        })
        .collect()
}

fn read_pairs(path: &Path, separator: char) -> Vec<(String, String)> {
    let Ok(text) = meridian_files::read_text_bounded(path, MAX_MIME_TABLE_BYTES) else {
        return Vec::new();
    };
    text.lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| {
            let (first, second) = line.split_once(separator)?;
            Some((first.trim().to_owned(), second.trim().to_owned()))
        })
        .collect()
}

fn match_char_class(rest: &[char], target: char) -> Option<(bool, usize)> {
    let close = rest
        .iter()
        .skip(1)
        .position(|&ch| ch == ']')
        .map(|at| at + 1)?;
    let set = &rest[..close];
    let (negated, set) = match set.split_first() {
        Some(('!' | '^', set)) => (true, set),
        _ => (false, set),
    };
    let mut found = false;
    let mut at = 0;
    while at < set.len() {
        if at + 2 < set.len() && set[at + 1] == '-' {
            found |= (set[at]..=set[at + 2]).contains(&target);
            at += 3;
        } else {
            found |= set[at] == target;
            at += 1;
        }
    }
    Some((found != negated, close + 1))
}

fn glob_match(pattern: &str, name: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let name: Vec<char> = name.chars().collect();
    // The usual pattern, `*.ext`, without trying every place a star can end.
    if let Some(suffix) = pattern.strip_prefix(&['*'])
        && !suffix.iter().any(|ch| matches!(ch, '*' | '?' | '['))
    {
        return name.ends_with(suffix);
    }

    let (mut pat_idx, mut name_idx) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while name_idx < name.len() {
        if let Some(&token) = pattern.get(pat_idx) {
            if token == '*' {
                pat_idx += 1;
                star = Some((pat_idx, name_idx));
                continue;
            }
            let matched = match token {
                '?' => Some(1),
                '[' => match match_char_class(&pattern[pat_idx + 1..], name[name_idx]) {
                    Some((true, consumed)) => Some(1 + consumed),
                    Some((false, _)) => None,
                    None => (name[name_idx] == '[').then_some(1),
                },
                literal => (name[name_idx] == literal).then_some(1),
            };
            if let Some(step) = matched {
                pat_idx += step;
                name_idx += 1;
                continue;
            }
        }
        if let Some((star_pat, star_name)) = star {
            let next_name = star_name + 1;
            star = Some((star_pat, next_name));
            pat_idx = star_pat;
            name_idx = next_name;
        } else {
            return false;
        }
    }
    while pattern.get(pat_idx) == Some(&'*') {
        pat_idx += 1;
    }
    pat_idx == pattern.len()
}

impl Rule {
    fn matches(&self, bytes: &[u8]) -> bool {
        let Some(max_start) = bytes.len().checked_sub(self.value.len()) else {
            return false;
        };
        if self.start > max_start {
            return false;
        }
        let end = self
            .start
            .saturating_add(self.range)
            .min(max_start.saturating_add(1));
        let found = (self.start..end).any(|at| {
            let Some(read) = at
                .checked_add(self.value.len())
                .and_then(|stop| bytes.get(at..stop))
            else {
                return false;
            };
            match &self.mask {
                Some(mask) => read
                    .iter()
                    .zip(mask)
                    .zip(&self.value)
                    .all(|((byte, mask), value)| byte & mask == value & mask),
                None => read == self.value.as_slice(),
            }
        });
        found
            && (self.children.is_empty() || self.children.iter().any(|child| child.matches(bytes)))
    }
}

fn parse_magic(bytes: &[u8]) -> Vec<Magic> {
    let Some(mut rest) = bytes.strip_prefix(b"MIME-Magic\0\n") else {
        return Vec::new();
    };
    let mut sections = Vec::new();
    while let Some(after) = rest.strip_prefix(b"[") {
        let Some(end) = after.iter().position(|&byte| byte == b'\n') else {
            break;
        };
        let header = String::from_utf8_lossy(&after[..end]);
        rest = &after[end + 1..];
        let Some((priority, kind)) = header
            .trim_end_matches(']')
            .split_once(':')
            .and_then(|(priority, kind)| Some((priority.parse::<u32>().ok()?, kind.to_owned())))
        else {
            break;
        };
        let mut lines: Vec<(usize, Rule)> = Vec::new();
        while !rest.is_empty() && rest[0] != b'[' {
            let Some((indent, rule, after)) = parse_rule(rest) else {
                return sections;
            };
            lines.push((indent, rule));
            rest = after;
        }
        sections.push(Magic {
            priority,
            kind,
            rules: nest(lines),
        });
    }
    sections
}

// Shared-mime-info rules nest a few levels deep; 64 bounds tree construction and matching.
const MAX_MAGIC_DEPTH: usize = 64;

fn nest(lines: Vec<(usize, Rule)>) -> Vec<Rule> {
    let mut roots: Vec<Rule> = Vec::new();
    for (indent, rule) in lines {
        if indent >= MAX_MAGIC_DEPTH {
            continue;
        }
        let mut level = &mut roots;
        for _ in 0..indent {
            let Some(last) = level.len().checked_sub(1) else {
                break;
            };
            level = &mut level[last].children;
        }
        level.push(rule);
    }
    roots
}

fn parse_digits(from: &[u8]) -> Option<(usize, usize)> {
    let count = from.iter().take_while(|byte| byte.is_ascii_digit()).count();
    if count == 0 {
        return Some((0, 0));
    }
    let value = std::str::from_utf8(&from[..count]).ok()?.parse().ok()?;
    Some((value, count))
}

fn parse_rule(line: &[u8]) -> Option<(usize, Rule, &[u8])> {
    let (indent, used) = parse_digits(line)?;
    let mut at = used;
    if line.get(at) != Some(&b'>') {
        return None;
    }
    at += 1;
    let (start, used) = parse_digits(&line[at..])?;
    at += used;
    if line.get(at) != Some(&b'=') {
        return None;
    }
    at += 1;
    let length = usize::from(u16::from_be_bytes([*line.get(at)?, *line.get(at + 1)?]));
    at += 2;
    let value_end = at.checked_add(length)?;
    let mut value = line.get(at..value_end)?.to_vec();
    at = value_end;
    let mut mask = None;
    if line.get(at) == Some(&b'&') {
        let mask_start = at + 1;
        let mask_end = mask_start.checked_add(length)?;
        mask = Some(line.get(mask_start..mask_end)?.to_vec());
        at = mask_end;
    }
    let mut word = 1;
    if line.get(at) == Some(&b'~') {
        let (size, used) = parse_digits(&line[at + 1..])?;
        word = size;
        at += 1 + used;
    }
    let mut range = 1;
    if line.get(at) == Some(&b'+') {
        let (length, used) = parse_digits(&line[at + 1..])?;
        range = length.max(1);
        at += 1 + used;
    }
    // Anything else up to the end of the line is for later versions.
    let end = at + line[at..].iter().position(|&byte| byte == b'\n')?;
    // Words are written big-endian, and read as this machine orders them.
    if cfg!(target_endian = "little") && matches!(word, 2 | 4) && length % word == 0 {
        for chunk in value.chunks_mut(word) {
            chunk.reverse();
        }
        if let Some(mask) = &mut mask {
            for chunk in mask.chunks_mut(word) {
                chunk.reverse();
            }
        }
    }
    Some((
        indent,
        Rule {
            start,
            range,
            value,
            mask,
            children: Vec::new(),
        },
        &line[end + 1..],
    ))
}

#[cfg(test)]
mod tests;
