//! An `Exec` key's command line: split as the Desktop Entry spec quotes
//! it, its field codes filled in with the files or addresses handed over.

use std::{
    fmt::Write,
    path::{Path, PathBuf},
};

/// A file or an address handed to an app to open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Path(PathBuf),
    Uri(String),
}

impl Target {
    /// What `uri` names: a file's path for a `file:` address on this
    /// machine, else the address.
    pub fn of_uri(uri: &str) -> Self {
        path_of_uri(uri).map_or_else(|| Self::Uri(uri.to_owned()), Self::Path)
    }

    /// What a program's argument names: an absolute path, an address with
    /// a scheme, else a path from the working folder.
    pub fn of_argument(argument: &str) -> Self {
        Self::of_argument_in(argument, std::env::current_dir().ok().as_deref())
    }

    /// What a program's argument names relative to `cwd`: an absolute path,
    /// an address with a scheme, else a path joined onto `cwd` when given.
    pub fn of_argument_in(argument: &str, cwd: Option<&Path>) -> Self {
        if argument.starts_with('/') {
            Self::Path(PathBuf::from(argument))
        } else if has_scheme(argument) {
            Self::of_uri(argument)
        } else {
            Self::Path(cwd.map_or_else(|| PathBuf::from(argument), |folder| folder.join(argument)))
        }
    }

    /// What it is as a local file: a path, or a `file:` address of one.
    pub fn local_path(&self) -> Option<PathBuf> {
        match self {
            Self::Path(path) => Some(path.clone()),
            Self::Uri(uri) => path_of_uri(uri),
        }
    }

    /// What it is as an address: a path as a `file:` one.
    pub fn uri(&self) -> String {
        match self {
            Self::Uri(uri) => uri.clone(),
            Self::Path(path) => uri_of_path(path),
        }
    }
}

fn has_scheme(text: &str) -> bool {
    text.split_once(':').is_some_and(|(scheme, _)| {
        scheme.starts_with(|char: char| char.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|char| char.is_ascii_alphanumeric() || matches!(char, '+' | '-' | '.'))
    })
}

/// The path a `file:` address names, on this machine.
pub fn path_of_uri(uri: &str) -> Option<PathBuf> {
    let (prefix, rest) = uri.split_at_checked(7)?;
    if !prefix.eq_ignore_ascii_case("file://") {
        return None;
    }
    let path = rest
        .get(..9)
        .filter(|host| host.eq_ignore_ascii_case("localhost"))
        .map_or(rest, |_| &rest[9..]);
    if !path.starts_with('/') {
        return None;
    }
    meridian_files::percent_decode_path(path)
}

/// `path` as a `file:` address, made absolute from the working folder.
pub fn uri_of_path(path: &Path) -> String {
    let absolute = if path.is_absolute() {
        path.to_owned()
    } else {
        std::env::current_dir().map_or_else(|_| path.to_owned(), |folder| folder.join(path))
    };
    let mut uri = String::from("file://");
    for byte in std::os::unix::ffi::OsStrExt::as_bytes(absolute.as_os_str()) {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                uri.push(char::from(*byte));
            }
            b'!' | b'$' | b'&' | b'\'' | b'(' | b')' | b'*' | b'+' | b',' | b';' | b'=' | b':'
            | b'@' => uri.push(char::from(*byte)),
            byte => {
                let _ = write!(uri, "%{byte:02X}");
            }
        }
    }
    uri
}

/// The arguments of `exec`, as it quotes them: words apart at spaces, a
/// word in double quotes kept whole with `\"`, `` \` ``, `\$` and `\\`
/// standing for the character. None for a quote left open.
pub fn split(exec: &str) -> Option<Vec<String>> {
    Some(words(exec)?.into_iter().map(|word| word.0).collect())
}

/// A word of a command line, unquoted as [`split`] reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word(String);

impl Word {
    fn text(&self) -> &str {
        &self.0
    }
}

/// The words of `exec`, as [`split`] reads them.
pub fn words(exec: &str) -> Option<Vec<Word>> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut started = false;
    let mut chars = exec.chars();
    while let Some(char) = chars.next() {
        match char {
            '"' => {
                started = true;
                loop {
                    match chars.next()? {
                        '"' => break,
                        '\\' => match chars.next()? {
                            escaped @ ('"' | '`' | '$' | '\\') => current.push(escaped),
                            other => {
                                current.push('\\');
                                current.push(other);
                            }
                        },
                        char => current.push(char),
                    }
                }
            }
            // A shell's quotes, not the specification's: entries written
            // for a shell use them.
            '\'' => {
                started = true;
                loop {
                    match chars.next()? {
                        '\'' => break,
                        char => current.push(char),
                    }
                }
            }
            ' ' | '\t' | '\n' => {
                if started {
                    words.push(Word(std::mem::take(&mut current)));
                    started = false;
                }
            }
            char => {
                started = true;
                current.push(char);
            }
        }
    }
    if started {
        words.push(Word(current));
    }
    Some(words)
}

/// What an entry's field codes stand for beside the targets.
#[derive(Debug, Clone, Copy)]
pub struct Fields<'a> {
    pub icon: Option<&'a str>,
    /// The entry's name, in the session's language.
    pub name: &'a str,
    /// Where the entry was read from.
    pub location: &'a Path,
}

/// The command lines `words`, read from an `Exec` key, run to open
/// `targets`: one, or one for each target when it takes a single one.
pub fn commands(words: &[Word], targets: &[Target], fields: Fields<'_>) -> Vec<Vec<String>> {
    let takes_many = words.iter().any(|word| matches!(word.text(), "%F" | "%U"));
    let takes_one = words
        .iter()
        .any(|word| word.text().contains("%f") || word.text().contains("%u"));
    if takes_one && !takes_many && targets.len() > 1 {
        return targets
            .iter()
            .map(|target| expand(words, std::slice::from_ref(target), fields))
            .collect();
    }
    vec![expand(words, targets, fields)]
}

fn program_name(program: &str) -> Option<&str> {
    Path::new(program)
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
}

#[derive(Clone, Copy)]
enum EnvScan {
    Program(usize),
    SplitString(usize),
}

fn scan_env(words: &[Word]) -> EnvScan {
    if words.first().and_then(|word| program_name(word.text())) != Some("env") {
        return EnvScan::Program(0);
    }
    let mut at = 1;
    while let Some(arg) = words.get(at).map(Word::text) {
        if matches!(
            arg,
            "-i" | "--ignore-environment" | "-v" | "--debug" | "-0" | "--null"
        ) || arg.starts_with("--unset=")
            || arg.starts_with("--chdir=")
            || (arg.starts_with("-u") && arg.len() > 2)
            || (arg.starts_with("-C") && arg.len() > 2)
            || (!arg.starts_with('-') && arg.contains('='))
        {
            at += 1;
        } else if matches!(arg, "-u" | "--unset" | "-C" | "--chdir") {
            at += 2;
        } else if matches!(arg, "-S" | "--split-string") {
            return EnvScan::SplitString(at + 1);
        } else if arg.starts_with("-S") || arg.starts_with("--split-string=") {
            return EnvScan::SplitString(at);
        } else {
            if arg == "--" {
                at += 1;
            }
            break;
        }
    }
    EnvScan::Program(at)
}

fn shell_script_index(words: &[Word], env_scan: EnvScan) -> Option<usize> {
    let EnvScan::Program(program) = env_scan else {
        return None;
    };
    if !matches!(
        words
            .get(program)
            .and_then(|word| program_name(word.text())),
        Some("sh" | "dash" | "bash" | "zsh" | "ksh" | "ash" | "mksh" | "fish")
    ) {
        return None;
    }
    let mut flag = program + 1;
    while let Some(arg) = words.get(flag).map(Word::text) {
        if arg == "--" || arg == "-" || arg == "+" {
            return None;
        }
        if matches!(arg, "-o" | "+o" | "-O" | "+O" | "--rcfile" | "--init-file") {
            flag += 2;
            continue;
        }
        if let Some(flags) = arg.strip_prefix('-') {
            if flags == "c"
                || (!flags.starts_with('-')
                    && flags.chars().all(|char| char.is_ascii_alphabetic())
                    && flags.contains('c'))
            {
                let mut script = flag + 1;
                if words.get(script).map(Word::text) == Some("--") {
                    script += 1;
                }
                return (script < words.len()).then_some(script);
            }
            flag += 1;
        } else if arg.starts_with('+') {
            flag += 1;
        } else {
            return None;
        }
    }
    None
}

fn expand(words: &[Word], targets: &[Target], fields: Fields<'_>) -> Vec<String> {
    expand_inner(words, targets, fields, true)
}

fn expand_inner(
    words: &[Word],
    targets: &[Target],
    fields: Fields<'_>,
    allow_split: bool,
) -> Vec<String> {
    let env_scan = scan_env(words);
    let script_index = shell_script_index(words, env_scan);
    let split_index = match env_scan {
        EnvScan::SplitString(index) => Some(index),
        EnvScan::Program(_) => None,
    };
    let mut expanded = Vec::new();
    for (index, word) in words.iter().enumerate() {
        let argument = word.text();
        match argument {
            "%F" => expanded.extend(
                targets
                    .iter()
                    .filter_map(Target::local_path)
                    .map(|path| path.to_string_lossy().into_owned()),
            ),
            "%U" => expanded.extend(targets.iter().map(Target::uri)),
            "%i" => {
                if let Some(icon) = fields.icon.filter(|icon| !icon.is_empty()) {
                    expanded.push("--icon".to_owned());
                    expanded.push(icon.to_owned());
                }
            }
            _ => {
                let filled = if split_index == Some(index) {
                    fill_env_split(argument, targets, fields, allow_split)
                } else if script_index == Some(index) {
                    fill_shell(argument, targets.first(), fields)
                } else {
                    fill_plain(argument, targets.first(), fields)
                };
                // An argument that was only codes standing for nothing goes;
                // one written empty stays.
                if !filled.is_empty() || argument.is_empty() {
                    expanded.push(filled);
                }
            }
        }
    }
    expanded
}

fn fill_env_split(
    argument: &str,
    targets: &[Target],
    fields: Fields<'_>,
    allow_split: bool,
) -> String {
    let (prefix, inner) = if let Some(rest) = argument.strip_prefix("--split-string=") {
        ("--split-string=", rest)
    } else if let Some(rest) = argument.strip_prefix("-S") {
        ("-S", rest)
    } else {
        ("", argument)
    };
    let Some(parsed) = allow_split.then(|| words(inner)).flatten() else {
        return format!("{prefix}{}", fill_shell(inner, targets.first(), fields));
    };
    let expanded = expand_inner(&parsed, targets, fields, false);
    let mut joined = String::from(prefix);
    for (index, token) in expanded.iter().enumerate() {
        if index > 0 {
            joined.push(' ');
        }
        joined.push('\'');
        joined.push_str(&token.replace('\'', "'\"'\"'"));
        joined.push('\'');
    }
    joined
}

fn field_value(code: char, target: Option<&Target>, fields: Fields<'_>) -> Option<String> {
    match code {
        'f' => target
            .and_then(Target::local_path)
            .map(|path| path.to_string_lossy().into_owned()),
        'u' => target.map(Target::uri),
        'c' => Some(fields.name.to_owned()),
        'k' => Some(fields.location.to_string_lossy().into_owned()),
        // %F, %U and %i only stand alone; the deprecated codes are taken out.
        _ => None,
    }
}

fn fill_plain(part: &str, target: Option<&Target>, fields: Fields<'_>) -> String {
    let mut filled = String::with_capacity(part.len());
    let mut chars = part.chars();
    while let Some(char) = chars.next() {
        if char != '%' {
            filled.push(char);
            continue;
        }
        match chars.next() {
            Some('%') => filled.push('%'),
            Some(code) => {
                if let Some(value) = field_value(code, target, fields) {
                    filled.push_str(&value);
                }
            }
            None => {}
        }
    }
    filled
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ShellContext {
    Unquoted,
    Single,
    AnsiC,
    Double,
    Subshell,
    Backtick,
}

fn push_shell_value(filled: &mut String, value: &str, context: ShellContext) {
    match context {
        ShellContext::Unquoted | ShellContext::Subshell | ShellContext::Backtick => {
            filled.push('\'');
            filled.push_str(&value.replace('\'', r"'\''"));
            filled.push('\'');
        }
        ShellContext::Single => filled.push_str(&value.replace('\'', r"'\''")),
        ShellContext::AnsiC => {
            for char in value.chars() {
                match char {
                    '\\' => filled.push_str(r"\\"),
                    '\'' => filled.push_str(r"\'"),
                    '\n' => filled.push_str(r"\n"),
                    '\r' => filled.push_str(r"\r"),
                    '\0' => filled.push_str(r"\0"),
                    _ => filled.push(char),
                }
            }
        }
        ShellContext::Double => {
            for char in value.chars() {
                if matches!(char, '\\' | '"' | '$' | '`') {
                    filled.push('\\');
                }
                filled.push(char);
            }
        }
    }
}

fn advance_shell_context(
    stack: &mut Vec<ShellContext>,
    char: char,
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
    filled: &mut String,
) {
    let current = stack.last().copied().unwrap_or(ShellContext::Unquoted);
    match (current, char) {
        (
            ShellContext::Unquoted
            | ShellContext::Subshell
            | ShellContext::Backtick
            | ShellContext::Double
            | ShellContext::AnsiC,
            '\\',
        ) => {
            filled.push('\\');
            if let Some(escaped) = chars.next() {
                filled.push(escaped);
            }
        }
        (ShellContext::Unquoted | ShellContext::Subshell | ShellContext::Backtick, '\'') => {
            stack.push(ShellContext::Single);
            filled.push('\'');
        }
        (ShellContext::Single | ShellContext::AnsiC, '\'') => {
            stack.pop();
            filled.push('\'');
        }
        (ShellContext::Unquoted | ShellContext::Subshell | ShellContext::Backtick, '"') => {
            stack.push(ShellContext::Double);
            filled.push('"');
        }
        (ShellContext::Double, '"') => {
            stack.pop();
            filled.push('"');
        }
        (
            ShellContext::Unquoted
            | ShellContext::Subshell
            | ShellContext::Backtick
            | ShellContext::Double,
            '$',
        ) if chars.peek() == Some(&'(') => {
            chars.next();
            stack.push(ShellContext::Subshell);
            filled.push_str("$(");
        }
        (ShellContext::Unquoted | ShellContext::Subshell | ShellContext::Backtick, '$')
            if chars.peek() == Some(&'\'') =>
        {
            chars.next();
            stack.push(ShellContext::AnsiC);
            filled.push_str("$'");
        }
        (ShellContext::Subshell, ')') => {
            stack.pop();
            filled.push(')');
        }
        (ShellContext::Backtick, '`') => {
            stack.pop();
            filled.push('`');
        }
        (ShellContext::Unquoted | ShellContext::Subshell | ShellContext::Double, '`') => {
            stack.push(ShellContext::Backtick);
            filled.push('`');
        }
        (_, other) => filled.push(other),
    }
}

fn fill_shell(script: &str, target: Option<&Target>, fields: Fields<'_>) -> String {
    let mut filled = String::with_capacity(script.len());
    let mut stack = Vec::new();
    let mut chars = script.chars().peekable();
    while let Some(char) = chars.next() {
        if char == '%' {
            match chars.next() {
                Some('%') => filled.push('%'),
                Some(code) => {
                    if let Some(value) = field_value(code, target, fields) {
                        let current = stack.last().copied().unwrap_or(ShellContext::Unquoted);
                        push_shell_value(&mut filled, &value, current);
                    }
                }
                None => {}
            }
            continue;
        }
        advance_shell_context(&mut stack, char, &mut chars, &mut filled);
    }
    filled
}

#[cfg(test)]
mod tests;
