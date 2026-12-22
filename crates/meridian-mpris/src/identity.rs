//! Resolves MPRIS player names and desktop entry IDs from D-Bus properties,
//! bus names, peer process metadata, and installed desktop entries.

use std::{ffi::OsStr, fs, os::unix::ffi::OsStrExt, path::Path};

use meridian_desktop::DesktopEntry;

const MPRIS_PREFIX: &str = "org.mpris.MediaPlayer2.";

const INTERPRETERS: [&str; 12] = [
    "sh", "bash", "dash", "zsh", "fish", "python", "perl", "ruby", "node", "java", "flatpak",
    "bwrap",
];

const REVERSE_DNS_ROOTS: [&str; 44] = [
    "org", "com", "io", "net", "app", "dev", "de", "eu", "uk", "fr", "nl", "se", "no", "fi", "dk",
    "ch", "at", "be", "it", "es", "pt", "pl", "cz", "sk", "hu", "ro", "bg", "gr", "tr", "ru", "ua",
    "jp", "cn", "kr", "tw", "au", "ca", "br", "mx", "in", "me", "im", "sh", "xyz",
];

const GENERIC_LEAVES: [&str; 9] = [
    "client",
    "app",
    "application",
    "desktop",
    "browser",
    "player",
    "gui",
    "gtk",
    "qt",
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PeerInfo {
    pub pid: Option<u32>,
    pub flatpak_id: Option<String>,
    pub snap_id: Option<String>,
    pub scope_app_id: Option<String>,
    pub exe_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerHints<'a> {
    pub bus_name: &'a str,
    pub desktop_entry: &'a str,
    pub identity: &'a str,
    pub peer: &'a PeerInfo,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedPlayer {
    pub identity: String,
    pub desktop_entry: String,
}

pub fn inspect_pid(pid: u32) -> PeerInfo {
    inspect_proc(&Path::new("/proc").join(pid.to_string()), pid)
}

fn inspect_proc(process: &Path, pid: u32) -> PeerInfo {
    let sandboxed = meridian_desktop::access::sandboxed(pid);
    let flatpak_id = sandboxed
        .then(|| meridian_desktop::access::app_id(pid))
        .flatten();
    let cgroup = fs::read_to_string(process.join("cgroup")).ok();
    let snap_id = cgroup.as_deref().and_then(snap_app_id_in);
    let scope_app_id = cgroup.as_deref().and_then(scope_app_id_in);
    let exe_name = (!sandboxed).then(|| process_program(process)).flatten();
    PeerInfo {
        pid: Some(pid),
        flatpak_id,
        snap_id,
        scope_app_id,
        exe_name,
    }
}

fn process_program(process: &Path) -> Option<String> {
    let target = fs::read_link(process.join("exe")).ok()?;
    let name = target.file_name()?.to_str()?;
    if name == "xdg-dbus-proxy" {
        return None;
    }
    if !is_interpreter(name) {
        return Some(name.to_owned());
    }
    let cmdline = fs::read(process.join("cmdline")).ok()?;
    let script = cmdline
        .split(|&byte| byte == 0)
        .skip(1)
        .find(|arg| !arg.is_empty() && !arg.starts_with(b"-"))?;
    let basename = Path::new(OsStr::from_bytes(script)).file_name()?.to_str()?;
    (!is_interpreter(basename)).then(|| basename.to_owned())
}

fn is_interpreter(name: &str) -> bool {
    INTERPRETERS.iter().any(|&prefix| {
        name.strip_prefix(prefix).is_some_and(|rest| {
            rest.is_empty()
                || rest
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || byte == b'.')
        })
    })
}

pub fn scope_app_id_in(cgroup: &str) -> Option<String> {
    let unit = meridian_desktop::access::scope_unit_in(cgroup)?;
    let body = unit.strip_prefix("app-")?.strip_suffix(".scope")?;
    if body.starts_with("flatpak-") {
        return None;
    }
    let (without_suffix, tail) = body.rsplit_once('-')?;
    if tail.is_empty() || !tail.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let raw_id = without_suffix
        .split_once('-')
        .map_or(without_suffix, |(_, id)| id);
    let decoded = unescape_systemd_unit(raw_id);
    (!decoded.is_empty()).then_some(decoded)
}

pub fn snap_app_id_in(cgroup: &str) -> Option<String> {
    cgroup.lines().find_map(|line| {
        line.rsplit('/').find_map(|segment| {
            let body = segment.strip_prefix("snap.")?.strip_suffix(".scope")?;
            let mut parts = body.split('.');
            let snap = parts.next()?;
            let raw_app = parts.next()?;
            let app = if parts.next().is_some() {
                raw_app
            } else {
                raw_app
                    .rsplit_once('-')
                    .filter(|(_, tail)| {
                        !tail.is_empty()
                            && tail
                                .bytes()
                                .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
                    })
                    .map_or(raw_app, |(head, _)| head)
            };
            if snap.is_empty() || app.is_empty() {
                return None;
            }
            Some(format!("{snap}_{app}"))
        })
    })
}

fn unescape_systemd_unit(escaped: &str) -> String {
    let bytes = escaped.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\'
            && i + 3 < bytes.len()
            && bytes[i + 1] == b'x'
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 2..i + 4])
            && let Ok(value) = u8::from_str_radix(hex, 16)
        {
            out.push(value);
            i += 4;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| escaped.to_owned())
}

/// Extracts the player identifier from an MPRIS bus name, removing the
/// `org.mpris.MediaPlayer2.` prefix and any trailing `.instance<...>` suffix.
pub fn bus_player_id(bus_name: &str) -> Option<&str> {
    let rest = bus_name.strip_prefix(MPRIS_PREFIX)?;
    if rest.is_empty() {
        return None;
    }
    if let Some((prefix, last)) = rest.rsplit_once('.')
        && !prefix.is_empty()
        && last.starts_with("instance")
    {
        return Some(prefix);
    }
    Some(rest)
}

pub fn is_reverse_dns(token: &str) -> bool {
    let bare = strip_desktop(token);
    let mut parts = bare.split('.');
    let Some(first) = parts.next() else {
        return false;
    };
    if !REVERSE_DNS_ROOTS.contains(&first.to_ascii_lowercase().as_str()) {
        return false;
    }
    let rest: Vec<&str> = parts.collect();
    if rest.len() < 2 {
        return false;
    }
    let valid_segment = |seg: &str| {
        !seg.is_empty()
            && seg.as_bytes()[0].is_ascii_alphanumeric()
            && seg
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    };
    rest.iter().all(|seg| valid_segment(seg))
        && rest
            .last()
            .is_some_and(|last| last.bytes().any(|byte| byte.is_ascii_alphabetic()))
}

pub fn resolve(entries: &[DesktopEntry], hints: &PlayerHints<'_>) -> ResolvedPlayer {
    let candidates = collect_candidates(hints);
    if let Some(entry) = match_desktop_entry(entries, &candidates, hints) {
        let name = clean_text(&entry.name());
        return ResolvedPlayer {
            identity: if name.is_empty() {
                fallback_identity(hints)
            } else {
                name
            },
            desktop_entry: entry.app_id().to_owned(),
        };
    }
    ResolvedPlayer {
        identity: fallback_identity(hints),
        desktop_entry: fallback_desktop_entry(hints),
    }
}

fn collect_candidates(hints: &PlayerHints<'_>) -> Vec<String> {
    let mut list = Vec::new();
    let mut push = |value: &str| {
        let cleaned = strip_desktop(value.trim());
        if !cleaned.is_empty()
            && !list
                .iter()
                .any(|kept: &String| kept.eq_ignore_ascii_case(cleaned))
        {
            list.push(cleaned.to_owned());
        }
    };

    if let Some(flatpak) = hints.peer.flatpak_id.as_deref() {
        push(flatpak);
        let raw_entry = strip_desktop(hints.desktop_entry.trim());
        if raw_entry
            .strip_prefix(flatpak)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
        {
            push(raw_entry);
        }
    } else {
        push(hints.desktop_entry);
    }

    if let Some(snap) = hints.peer.snap_id.as_deref() {
        push(snap);
        if let Some((name, app)) = snap.split_once('_')
            && name == app
        {
            push(name);
        }
    }

    for token in reverse_dns_tokens(hints.identity) {
        push(token);
    }
    if let Some(bus_id) = bus_player_id(hints.bus_name) {
        push(bus_id);
    }
    if hints.peer.flatpak_id.is_none()
        && let Some(exe) = hints.peer.exe_name.as_deref()
    {
        push(exe);
    }
    list
}

fn match_desktop_entry<'a>(
    entries: &'a [DesktopEntry],
    candidates: &[String],
    hints: &PlayerHints<'_>,
) -> Option<&'a DesktopEntry> {
    if let Some(entry) = find_by_exact_id(entries, candidates) {
        return Some(entry);
    }
    if let Some(entry) = find_by_wm_class(entries, candidates) {
        return Some(entry);
    }
    if let Some(entry) = find_by_leaf_id(entries, candidates) {
        return Some(entry);
    }
    if let Some(entry) = find_by_program(entries, candidates) {
        return Some(entry);
    }
    if let Some(entry) = find_by_scope(entries, hints) {
        return Some(entry);
    }
    find_by_display_name(entries, hints.identity)
}

fn find_by_exact_id<'a>(
    entries: &'a [DesktopEntry],
    candidates: &[String],
) -> Option<&'a DesktopEntry> {
    candidates.iter().find_map(|candidate| {
        entries
            .iter()
            .find(|entry| entry.app_id() == candidate)
            .or_else(|| {
                entries
                    .iter()
                    .find(|entry| entry.app_id().eq_ignore_ascii_case(candidate))
            })
    })
}

fn find_by_wm_class<'a>(
    entries: &'a [DesktopEntry],
    candidates: &[String],
) -> Option<&'a DesktopEntry> {
    candidates.iter().find_map(|candidate| {
        find_preferring_shown(entries, |entry| {
            entry
                .startup_wm_class()
                .is_some_and(|class| class.eq_ignore_ascii_case(candidate))
        })
    })
}

fn find_by_leaf_id<'a>(
    entries: &'a [DesktopEntry],
    candidates: &[String],
) -> Option<&'a DesktopEntry> {
    candidates.iter().find_map(|candidate| {
        let wanted = candidate.rsplit('.').next().unwrap_or(candidate);
        if GENERIC_LEAVES.contains(&wanted.to_ascii_lowercase().as_str()) {
            return None;
        }
        find_preferring_shown(entries, |entry| {
            entry
                .app_id()
                .rsplit('.')
                .next()
                .is_some_and(|leaf| leaf.eq_ignore_ascii_case(wanted))
        })
    })
}

fn find_by_program<'a>(
    entries: &'a [DesktopEntry],
    candidates: &[String],
) -> Option<&'a DesktopEntry> {
    candidates.iter().find_map(|candidate| {
        if candidate.contains('.') || candidate.eq_ignore_ascii_case("flatpak") {
            return None;
        }
        find_preferring_shown(entries, |entry| {
            entry.program().is_some_and(|program| {
                !program.eq_ignore_ascii_case("flatpak") && program.eq_ignore_ascii_case(candidate)
            })
        })
    })
}

fn find_by_scope<'a>(
    entries: &'a [DesktopEntry],
    hints: &PlayerHints<'_>,
) -> Option<&'a DesktopEntry> {
    let scope = hints.peer.scope_app_id.as_deref()?;
    let entry = find_by_exact_id(entries, &[scope.to_owned()])?;
    if is_terminal_entry(entry) {
        return None;
    }
    let scope_matches_player = hints.identity.trim().is_empty()
        || hints.desktop_entry.trim().is_empty()
        || scope.eq_ignore_ascii_case(strip_desktop(hints.desktop_entry.trim()))
        || bus_player_id(hints.bus_name).is_some_and(|bus_id| {
            scope
                .rsplit('.')
                .next()
                .is_some_and(|leaf| leaf.eq_ignore_ascii_case(bus_id))
        });
    scope_matches_player.then_some(entry)
}

fn find_by_display_name<'a>(
    entries: &'a [DesktopEntry],
    identity: &str,
) -> Option<&'a DesktopEntry> {
    let trimmed = identity.trim();
    if trimmed.is_empty() || reverse_dns_tokens(trimmed).next().is_some() {
        return None;
    }
    entries
        .iter()
        .find(|entry| entry.shows() && entry.name().eq_ignore_ascii_case(trimmed))
}

fn find_preferring_shown(
    entries: &[DesktopEntry],
    matches: impl Fn(&DesktopEntry) -> bool,
) -> Option<&DesktopEntry> {
    entries
        .iter()
        .find(|entry| entry.shows() && matches(entry))
        .or_else(|| entries.iter().find(|entry| matches(entry)))
}

fn is_terminal_entry(entry: &DesktopEntry) -> bool {
    entry.terminal()
        || entry
            .categories()
            .iter()
            .any(|category| category == "TerminalEmulator")
}

fn fallback_desktop_entry(hints: &PlayerHints<'_>) -> String {
    if let Some(flatpak) = hints.peer.flatpak_id.as_deref() {
        return flatpak.to_owned();
    }
    let entry = strip_desktop(hints.desktop_entry.trim());
    if !entry.is_empty() {
        return entry.to_owned();
    }
    if let Some(token) = reverse_dns_tokens(hints.identity).next() {
        return strip_desktop(token).to_owned();
    }
    if let Some(snap) = hints.peer.snap_id.as_deref() {
        return snap.to_owned();
    }
    String::new()
}

fn fallback_identity(hints: &PlayerHints<'_>) -> String {
    if let Some(sanitized) = sanitize_identity(hints.identity) {
        return sanitized;
    }
    let entry = strip_desktop(hints.desktop_entry.trim());
    if !entry.is_empty() {
        return humanize_identifier(entry);
    }
    if let Some(flatpak) = hints.peer.flatpak_id.as_deref() {
        return humanize_identifier(flatpak);
    }
    if let Some(bus_id) = bus_player_id(hints.bus_name) {
        return humanize_identifier(bus_id);
    }
    clean_text(hints.bus_name)
}

fn sanitize_identity(raw: &str) -> Option<String> {
    let cleaned = clean_text(raw);
    if cleaned.is_empty() {
        return None;
    }
    let Some(rdns) = reverse_dns_tokens(&cleaned).next() else {
        return Some(cleaned);
    };
    let bare = strip_desktop(rdns);
    let human = humanize_reverse_dns(bare);
    let others: Vec<&str> = cleaned
        .split_whitespace()
        .filter(|word| *word != rdns)
        .collect();
    if others.is_empty() {
        return Some(human);
    }
    let vendor = reverse_dns_vendor(bare);
    let matches_vendor =
        others.len() == 1 && vendor.is_some_and(|v| others[0].eq_ignore_ascii_case(v));
    if matches_vendor {
        return Some(human);
    }
    let mut combined = Vec::with_capacity(others.len() + 1);
    for word in cleaned.split_whitespace() {
        if word == rdns {
            combined.push(human.as_str());
        } else {
            combined.push(word);
        }
    }
    Some(combined.join(" "))
}

fn reverse_dns_tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split_whitespace()
        .map(|word| word.trim_matches(|ch: char| matches!(ch, '(' | ')' | '[' | ']' | ',' | ';')))
        .filter(|token| is_reverse_dns(token))
}

fn reverse_dns_vendor(bare: &str) -> Option<&str> {
    let mut parts = bare.split('.');
    let _root = parts.next()?;
    parts.next().filter(|vendor| !vendor.is_empty())
}

fn humanize_identifier(id: &str) -> String {
    let bare = strip_desktop(id.trim());
    if is_reverse_dns(bare) {
        return humanize_reverse_dns(bare);
    }
    humanize_segment(bare)
}

fn humanize_reverse_dns(bare: &str) -> String {
    let parts: Vec<&str> = bare.split('.').collect();
    let leaf = parts.last().copied().unwrap_or(bare);
    let chosen = if parts.len() >= 3 && GENERIC_LEAVES.contains(&leaf.to_ascii_lowercase().as_str())
    {
        parts[parts.len() - 2]
    } else {
        leaf
    };
    humanize_segment(chosen)
}

fn humanize_segment(segment: &str) -> String {
    let words: Vec<String> = segment
        .split(['-', '_'])
        .filter(|word| !word.is_empty())
        .map(|word| {
            if word.chars().any(char::is_uppercase) {
                word.to_owned()
            } else {
                let mut chars = word.chars();
                match chars.next() {
                    Some(first) => {
                        let mut out = first.to_uppercase().to_string();
                        out.push_str(chars.as_str());
                        out
                    }
                    None => String::new(),
                }
            }
        })
        .collect();
    if words.is_empty() {
        segment.to_owned()
    } else {
        words.join(" ")
    }
}

fn strip_desktop(value: &str) -> &str {
    value.strip_suffix(".desktop").unwrap_or(value)
}

fn clean_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev_space = true;
    for ch in text.chars() {
        if ch.is_control() || ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

#[cfg(test)]
mod tests {
    use meridian_desktop::KeyFile;

    use super::*;

    fn entry(id: &str, body: &str) -> DesktopEntry {
        DesktopEntry::of(
            format!("{id}.desktop"),
            Path::new("/tmp"),
            KeyFile::parse(body),
        )
        .expect("valid desktop entry")
    }

    fn firefox_entry() -> DesktopEntry {
        entry(
            "org.mozilla.firefox",
            "[Desktop Entry]\nType=Application\nName=Firefox\nExec=firefox %u\nStartupWMClass=firefox\n",
        )
    }

    fn terminal_entry() -> DesktopEntry {
        entry(
            "foot",
            "[Desktop Entry]\nType=Application\nName=Foot\nExec=foot\nCategories=System;TerminalEmulator;\n",
        )
    }

    #[test]
    fn resolves_mozilla_reverse_dns_identity_via_desktop_entry() {
        let entries = [firefox_entry()];
        let resolved = resolve(
            &entries,
            &PlayerHints {
                bus_name: "org.mpris.MediaPlayer2.firefox.instance_1_42",
                desktop_entry: "firefox",
                identity: "Mozilla org.mozilla.firefox",
                peer: &PeerInfo::default(),
            },
        );
        assert_eq!(resolved.identity, "Firefox");
        assert_eq!(resolved.desktop_entry, "org.mozilla.firefox");
    }

    #[test]
    fn sanitizes_mozilla_reverse_dns_identity_without_desktop_entry() {
        let resolved = resolve(
            &[],
            &PlayerHints {
                bus_name: "org.mpris.MediaPlayer2.firefox.instance_1_42",
                desktop_entry: "",
                identity: "Mozilla org.mozilla.firefox",
                peer: &PeerInfo::default(),
            },
        );
        assert_eq!(resolved.identity, "Firefox");
        assert_eq!(resolved.desktop_entry, "org.mozilla.firefox");
    }

    #[test]
    fn resolves_flatpak_app_id_over_generic_identity() {
        let spotify = entry(
            "com.spotify.Client",
            "[Desktop Entry]\nType=Application\nName=Spotify\nExec=/usr/bin/flatpak run com.spotify.Client\nX-Flatpak=com.spotify.Client\n",
        );
        let peer = PeerInfo {
            flatpak_id: Some("com.spotify.Client".to_owned()),
            ..PeerInfo::default()
        };
        let resolved = resolve(
            &[spotify],
            &PlayerHints {
                bus_name: "org.mpris.MediaPlayer2.spotify.instance1234",
                desktop_entry: "spotify",
                identity: "com.spotify.Client",
                peer: &peer,
            },
        );
        assert_eq!(resolved.identity, "Spotify");
        assert_eq!(resolved.desktop_entry, "com.spotify.Client");
    }

    #[test]
    fn strips_instance_suffixes_and_humanizes_bus_name_fallback() {
        assert_eq!(
            bus_player_id("org.mpris.MediaPlayer2.vlc.instance9876"),
            Some("vlc")
        );
        assert_eq!(
            bus_player_id("org.mpris.MediaPlayer2.firefox.instance_1_42"),
            Some("firefox")
        );
        assert_eq!(
            bus_player_id("org.mpris.MediaPlayer2.io.bassi.Amberol.instance9"),
            Some("io.bassi.Amberol")
        );
        let resolved = resolve(
            &[],
            &PlayerHints {
                bus_name: "org.mpris.MediaPlayer2.io.bassi.Amberol.instance9",
                desktop_entry: "",
                identity: "",
                peer: &PeerInfo::default(),
            },
        );
        assert_eq!(resolved.identity, "Amberol");

        let spotify = resolve(
            &[],
            &PlayerHints {
                bus_name: "org.mpris.MediaPlayer2.com.spotify.Client.instance4",
                desktop_entry: "",
                identity: "",
                peer: &PeerInfo::default(),
            },
        );
        assert_eq!(spotify.identity, "Spotify");
    }

    #[test]
    fn parses_systemd_and_snap_scopes_and_ignores_terminal_scopes() {
        assert_eq!(
            scope_app_id_in("0::/user.slice/app-meridian-org.mozilla.firefox\\x2desr-1234.scope\n"),
            Some("org.mozilla.firefox-esr".to_owned())
        );
        assert_eq!(
            snap_app_id_in("0::/user.slice/snap.firefox.firefox-1234.scope\n"),
            Some("firefox_firefox".to_owned())
        );
        let entries = [terminal_entry()];
        let peer = PeerInfo {
            scope_app_id: Some("foot".to_owned()),
            ..PeerInfo::default()
        };
        let resolved = resolve(
            &entries,
            &PlayerHints {
                bus_name: "org.mpris.MediaPlayer2.mpv",
                desktop_entry: "",
                identity: "mpv",
                peer: &peer,
            },
        );
        assert_eq!(resolved.identity, "mpv");
    }

    #[test]
    fn rejects_web_hostnames_as_reverse_dns_ids() {
        assert!(is_reverse_dns("org.mozilla.firefox"));
        assert!(is_reverse_dns("com.spotify.Client"));
        assert!(is_reverse_dns("io.bassi.Amberol"));
        assert!(!is_reverse_dns("music.youtube.com"));
        assert!(!is_reverse_dns("v1.2.3"));
        let resolved = resolve(
            &[],
            &PlayerHints {
                bus_name: "org.mpris.MediaPlayer2.web",
                desktop_entry: "",
                identity: "music.youtube.com",
                peer: &PeerInfo::default(),
            },
        );
        assert_eq!(resolved.identity, "music.youtube.com");
    }
}
