use std::{collections::HashSet, ops::Range};

use meridian_loop::bus;

const MAX_LINKS: usize = 2;
const TAGS: [&str; 11] = [
    "markup", "span", "b", "big", "i", "s", "sub", "sup", "small", "tt", "u",
];

pub(super) fn markup_of(text: &str) -> (String, Vec<String>) {
    if readable(&unlinked(text)) {
        linked(text)
    } else {
        linked(&bus::markup_escaped(text))
    }
}

pub(super) fn linked(markup: &str) -> (String, Vec<String>) {
    let mut out = String::with_capacity(markup.len());
    let mut links = Vec::new();
    // Inside a link kept, and inside one whose tags are taken out.
    let (mut within, mut dropped) = (false, false);
    let mut rest = markup;
    while !rest.is_empty() {
        let (text, tail) = rest.split_at(rest.find('<').unwrap_or(rest.len()));
        if within || dropped {
            out.push_str(text);
        } else {
            link_addresses(text, &mut out, &mut links);
        }
        if tail.is_empty() {
            break;
        }
        let end = tail.find('>').map_or(tail.len(), |at| at + 1);
        let tag = &tail[..end];
        rest = &tail[end..];
        if let Some(href) = link_of(tag) {
            match text_read(href).filter(|target| openable(target)) {
                Some(target) => {
                    within = true;
                    out.push_str(tag);
                    links.push(target);
                }
                None => dropped = true,
            }
        } else if tag == "</a>" {
            if within {
                out.push_str(tag);
            }
            (within, dropped) = (false, false);
        } else {
            out.push_str(tag);
        }
    }
    let mut seen = HashSet::new();
    links.retain(|link| seen.insert(link.clone()));
    (out, links)
}

pub(super) fn code_of(summary: &str, body: &str) -> Option<String> {
    const SPEAKING_OF_A_CODE: [&str; 10] = [
        "code",
        "codes",
        "otp",
        "passcode",
        "pin",
        "verification",
        "2fa",
        "token",
        "\u{43a}\u{43e}\u{434}",
        "c\u{f3}digo",
    ];
    let unlinked = unlinked(body);
    let body = if readable(&unlinked) {
        plain(&unlinked).0
    } else {
        body.to_owned()
    };
    let text: String = format!("{summary}\n{body}")
        .split_whitespace()
        .filter(|word| !word.contains("://"))
        .collect::<Vec<_>>()
        .join(" ");
    let speaks_of_a_code = text
        .split(|character: char| !character.is_alphanumeric())
        .any(|word| SPEAKING_OF_A_CODE.contains(&word.to_lowercase().as_str()));
    if !speaks_of_a_code {
        return None;
    }
    let characters: Vec<char> = text.chars().collect();
    let mut at = 0;
    while at < characters.len() {
        if !characters[at].is_ascii_digit() || (at > 0 && characters[at - 1].is_alphanumeric()) {
            at += 1;
            continue;
        }
        // The groups of digits from here split by a space or a dash each.
        let mut groups: Vec<&[char]> = Vec::new();
        let mut end = at;
        loop {
            let digits = characters[end..]
                .iter()
                .take_while(|character| character.is_ascii_digit())
                .count();
            groups.push(&characters[end..end + digits]);
            end += digits;
            let split = characters
                .get(end)
                .is_some_and(|&split| split == ' ' || split == '-');
            if !(split && characters.get(end + 1).is_some_and(char::is_ascii_digit)) {
                break;
            }
            end += 1;
        }
        let ends = end == characters.len() || !characters[end].is_alphanumeric();
        let code = match groups[..] {
            [one] if (4..=8).contains(&one.len()) => Some(one.iter().collect()),
            [first, second] if (3..=4).contains(&first.len()) && first.len() == second.len() => {
                Some(first.iter().chain(second).collect())
            }
            _ => None,
        };
        if let Some(code) = code.filter(|_| ends) {
            return Some(code);
        }
        at = end;
    }
    None
}

pub(super) fn places_of(links: &[String]) -> Vec<(String, String)> {
    let mut places: Vec<(String, String)> = Vec::new();
    for link in links {
        let place = url::Url::parse(link)
            .ok()
            .and_then(|uri| {
                uri.host_str()
                    .map(|host| host.trim_start_matches("www.").to_owned())
                    .or_else(|| (uri.scheme() == "mailto").then(|| uri.path().to_owned()))
            })
            .unwrap_or_else(|| link.clone());
        if places.len() < MAX_LINKS && !places.iter().any(|(_, known)| *known == place) {
            places.push((link.clone(), place));
        }
    }
    places
}

pub(super) fn plain(markup: &str) -> (String, Vec<(Range<usize>, String)>) {
    let mut text = String::with_capacity(markup.len());
    let mut links = Vec::new();
    let mut open = None;
    let mut rest = markup;
    while let Some(start) = rest.find('<') {
        unescape(&rest[..start], &mut text);
        let Some(end) = rest[start..].find('>') else {
            return (text, links);
        };
        let tag = &rest[start..=start + end];
        if let Some(target) = link_of(tag) {
            let mut unescaped = String::with_capacity(target.len());
            unescape(target, &mut unescaped);
            open = Some((text.len(), unescaped));
        } else if tag == "</a>"
            && let Some((from, target)) = open.take()
            && !target.is_empty()
        {
            links.push((from..text.len(), target));
        }
        rest = &rest[start + end + 1..];
    }
    unescape(rest, &mut text);
    (text, links)
}

fn unescape(text: &str, out: &mut String) {
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let entity = &rest[at..];
        let read = entity
            .find(';')
            .and_then(|end| Some((character(&entity[1..end])?, end + 1)));
        let (character, length) = read.unwrap_or(('&', 1));
        out.push(character);
        rest = &entity[length..];
    }
    out.push_str(rest);
}

fn character(name: &str) -> Option<char> {
    let code = match name {
        "lt" => return Some('<'),
        "gt" => return Some('>'),
        "amp" => return Some('&'),
        "quot" => return Some('"'),
        "apos" => return Some('\''),
        _ => match name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => name.strip_prefix('#')?.parse().ok()?,
        },
    };
    char::from_u32(code)
}

fn readable(markup: &str) -> bool {
    let mut open: Vec<&str> = Vec::new();
    let mut rest = markup;
    loop {
        let start = rest.find('<').unwrap_or(rest.len());
        if text_read(&rest[..start]).is_none() {
            return false;
        }
        if start == rest.len() {
            return open.is_empty();
        }
        let Some(end) = rest[start..].find('>') else {
            return false;
        };
        let tag = &rest[start + 1..start + end];
        rest = &rest[start + end + 1..];
        if let Some(name) = tag.strip_prefix('/') {
            if open.pop() != Some(name.trim_end()) {
                return false;
            }
            continue;
        }
        let (tag, closed) = tag
            .strip_suffix('/')
            .map_or((tag, false), |tag| (tag, true));
        let name = tag.split(char::is_whitespace).next().unwrap_or_default();
        if !TAGS.contains(&name) || !attributes_read(&tag[name.len()..]) {
            return false;
        }
        if !closed {
            open.push(name);
        }
    }
}

fn attributes_read(attributes: &str) -> bool {
    let mut rest = attributes.trim_start();
    while !rest.is_empty() {
        let Some((name, value)) = rest.split_once('=') else {
            return false;
        };
        let value = value.trim_start();
        let Some(quote) = value
            .chars()
            .next()
            .filter(|&quote| quote == '"' || quote == '\'')
        else {
            return false;
        };
        let Some(end) = value[1..].find(quote) else {
            return false;
        };
        if name.trim_end().is_empty()
            || name.trim_end().contains(char::is_whitespace)
            || text_read(&value[1..=end]).is_none()
        {
            return false;
        }
        rest = value[end + 2..].trim_start();
    }
    true
}

fn text_read(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(['&', '<']) {
        out.push_str(&rest[..at]);
        let entity = rest[at..].strip_prefix('&')?;
        let end = entity.find(';')?;
        out.push(character(&entity[..end])?);
        rest = &entity[end + 1..];
    }
    out.push_str(rest);
    Some(out)
}

fn unlinked(markup: &str) -> String {
    let mut out = String::with_capacity(markup.len());
    let mut rest = markup;
    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        let end = rest[start..]
            .find('>')
            .map_or(rest.len(), |at| start + at + 1);
        let tag = &rest[start..end];
        if link_of(tag).is_none() && tag != "</a>" {
            out.push_str(tag);
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

fn link_of(tag: &str) -> Option<&str> {
    let attributes = tag
        .strip_prefix("<a")
        .filter(|rest| rest.starts_with(char::is_whitespace) || rest.starts_with('>'))?;
    let Some(at) = attributes.find("href=") else {
        return Some("");
    };
    let value = &attributes[at + 5..];
    let quote = value
        .chars()
        .next()
        .filter(|&quote| quote == '"' || quote == '\'')?;
    let value = &value[1..];
    Some(value.find(quote).map_or("", |end| &value[..end]))
}

fn openable(target: &str) -> bool {
    let target = target.to_ascii_lowercase();
    ["http://", "https://", "mailto:"]
        .iter()
        .any(|scheme| target.starts_with(scheme) && target.len() > scheme.len())
}

fn link_addresses(text: &str, out: &mut String, links: &mut Vec<String>) {
    let mut rest = text;
    while let Some(start) = next_address(rest) {
        out.push_str(&rest[..start]);
        let address = &rest[start..];
        // Up to a space, a quote, or a character escaped other than &.
        let mut end = address
            .char_indices()
            .find(|&(at, character)| {
                character.is_whitespace()
                    || matches!(character, '"' | '\'' | '<' | '>')
                    || (character == '&' && !address[at..].starts_with("&amp;"))
            })
            .map_or(address.len(), |(at, _)| at);
        // Not the stop or bracket closing the sentence around it. The
        // brackets are counted once: only closing ones are stripped.
        let opened = address[..end].matches('(').count();
        let mut closed = address[..end].matches(')').count();
        while let Some(last) = address[..end].chars().next_back() {
            let unopened = last == ')' && opened < closed;
            if ".,;:!?'".contains(last) || unopened {
                end -= last.len_utf8();
                closed -= usize::from(last == ')');
            } else {
                break;
            }
        }
        let (address, after) = address.split_at(end);
        match text_read(address) {
            Some(target) if openable(&target) => {
                for part in ["<a href=\"", address, "\">", address, "</a>"] {
                    out.push_str(part);
                }
                links.push(target);
            }
            _ => out.push_str(address),
        }
        rest = after;
    }
    out.push_str(rest);
}

/// Where the first web address in `text` starts. Each `http` is looked at
/// once, so text of many is read through once.
fn next_address(text: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(found) = text[from..].find("http") {
        let at = from + found;
        let after = &text[at + "http".len()..];
        if after.starts_with("://") || after.starts_with("s://") {
            return Some(at);
        }
        from = at + "http".len();
    }
    None
}
