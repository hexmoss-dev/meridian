use std::{fs, path::Path};

use meridian_desktop::KeyFile;

use super::*;

const REEL_MIME: &str = "video/mp4;video/x-matroska;video/webm;video/quicktime;\
    video/x-m4v;video/mp2t;application/vnd.apple.mpegurl;application/x-mpegurl;";
const PULSE_MIME: &str = "audio/mpeg;audio/flac;audio/x-flac;audio/ogg;\
    audio/x-vorbis+ogg;audio/opus;audio/mp4;audio/aac;audio/x-aac;\
    audio/wav;audio/x-wav;audio/x-matroska;audio/webm;";

fn app_entry(id: &str, name: &str, mime_types: &str) -> DesktopEntry {
    DesktopEntry::of(
        id,
        Path::new("/usr/share/applications").join(id).as_path(),
        KeyFile::parse(&format!(
            "[Desktop Entry]\nType=Application\nName={name}\nExec=true %U\n\
             MimeType={mime_types}\n"
        )),
    )
    .unwrap()
}

fn mime_database(root: &Path) -> Database {
    let mime = root.join("mime");
    fs::create_dir_all(&mime).unwrap();
    fs::write(
        mime.join("subclasses"),
        "text/calendar text/plain\n\
         audio/x-vorbis+ogg audio/ogg\n\
         audio/ogg application/ogg\n\
         video/x-ogm+ogg video/ogg\n\
         video/ogg application/ogg\n",
    )
    .unwrap();
    fs::write(
        mime.join("aliases"),
        "application/ics text/calendar\n\
         text/x-vcalendar text/calendar\n\
         audio/mp3 audio/mpeg\n\
         video/x-m4v video/mp4\n\
         video/x-matroska video/matroska\n",
    )
    .unwrap();
    Database::load_from(&[mime])
}

fn shipped_mimeapps_path() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/meridian-mimeapps.list")
}

fn shipped_associations() -> Associations {
    Associations::load_from(&[shipped_mimeapps_path()])
}

fn kind_by_title(title: &str) -> &'static Kind {
    KINDS
        .iter()
        .find(|kind| kind.title == title)
        .expect("known default-app kind")
}

fn listed_ids(listed: &Apps) -> Vec<&str> {
    listed.apps.iter().map(DesktopEntry::id).collect()
}

#[test]
fn apps_includes_current_default_absent_from_candidates() {
    let other = app_entry("org.example.Other.desktop", "Other Player", "video/mp4;");
    let reel = app_entry("org.hexmoss.Reel.desktop", "Reel", REEL_MIME);

    let listed = apps(&[&other], Some(&reel)).expect("row present");
    let chosen = listed.chosen.expect("row must have a selected app");
    assert_eq!(listed.apps[chosen].id(), reel.id());
    assert_eq!(listed_ids(&listed), [other.id(), reel.id()]);

    let only_current = apps(&[], Some(&reel)).expect("configured default shown");
    assert_eq!(only_current.chosen, Some(0));
    assert_eq!(listed_ids(&only_current), [reel.id()]);

    let fallback = apps(&[&other], None).expect("candidate row present");
    assert_eq!(fallback.chosen, Some(0));
    assert_eq!(listed_ids(&fallback), [other.id()]);

    assert!(apps(&[], None).is_none());
}

#[test]
fn video_kind_selects_reel_with_its_real_mime_types() {
    let root = tempfile::tempdir().unwrap();
    let types = mime_database(root.path());
    let associations = shipped_associations();
    let video = kind_by_title("video");

    let reel = app_entry("org.hexmoss.Reel.desktop", "Reel", REEL_MIME);
    let ogg_handler = app_entry("org.example.Ogg.desktop", "Ogg Handler", "video/ogg;");
    let other_player = app_entry(
        "org.example.Player.desktop",
        "Other Player",
        "video/mp4;video/x-matroska;",
    );

    let with_ogg = kind_apps(video, &[reel.clone(), ogg_handler], &types, &associations)
        .expect("video row present");
    assert_eq!(listed_ids(&with_ogg), [reel.id()]);
    assert_eq!(with_ogg.chosen, Some(0));

    let with_other = kind_apps(
        video,
        &[reel.clone(), other_player.clone()],
        &types,
        &associations,
    )
    .expect("video row present");
    assert_eq!(listed_ids(&with_other), [other_player.id(), reel.id()]);
    assert_eq!(with_other.chosen, Some(1));
}

#[test]
fn music_kind_selects_pulse_without_ogg_container_handlers() {
    let root = tempfile::tempdir().unwrap();
    let types = mime_database(root.path());
    let associations = shipped_associations();
    let music = kind_by_title("music");

    let pulse = app_entry("org.hexmoss.Pulse.desktop", "Pulse", PULSE_MIME);
    let mp3_player = app_entry("org.example.Mp3.desktop", "MP3 Player", "audio/mpeg;");
    let ogg_tool = app_entry(
        "org.example.OggTool.desktop",
        "Ogg Tool",
        "application/ogg;",
    );

    let listed = kind_apps(
        music,
        &[pulse.clone(), mp3_player.clone(), ogg_tool],
        &types,
        &associations,
    )
    .expect("music row present");
    assert_eq!(listed_ids(&listed), [mp3_player.id(), pulse.id()]);
    assert_eq!(listed.chosen, Some(1));
}

#[test]
fn calendar_kind_ignores_plain_text_handlers() {
    let root = tempfile::tempdir().unwrap();
    let types = mime_database(root.path());
    let shipped = shipped_mimeapps_path();
    let associations = Associations::load_from(std::slice::from_ref(&shipped));
    let calendar = kind_by_title("calendar");

    let chord = app_entry("org.hexmoss.Chord.desktop", "Chord", "text/plain;");
    let calendar_app = app_entry("org.example.Calendar.desktop", "Alpha", "text/calendar;");
    let events_app = app_entry("org.example.Events.desktop", "Beta", "application/ics;");

    let only_chord = [chord.clone()];
    assert!(kind_apps(calendar, &only_chord, &types, &associations).is_none());

    let single_apps = [chord.clone(), calendar_app.clone()];
    let single = kind_apps(calendar, &single_apps, &types, &associations).expect("row present");
    assert_eq!(listed_ids(&single), [calendar_app.id()]);
    assert_eq!(single.chosen, Some(0));

    let user_list = root.path().join("mimeapps.list");
    fs::write(
        &user_list,
        "[Default Applications]\ntext/calendar=org.example.Events.desktop;\n",
    )
    .unwrap();
    let with_user = Associations::load_from(&[user_list, shipped]);
    let multi_apps = [chord, calendar_app.clone(), events_app.clone()];
    let multi = kind_apps(calendar, &multi_apps, &types, &with_user).expect("row present");
    assert_eq!(listed_ids(&multi), [calendar_app.id(), events_app.id()]);
    assert_eq!(multi.chosen, Some(1));
}

fn terminal_entry(id: &str, name: &str) -> DesktopEntry {
    DesktopEntry::of(
        id,
        Path::new("/usr/share/applications").join(id).as_path(),
        KeyFile::parse(&format!(
            "[Desktop Entry]\nType=Application\nName={name}\nExec=true\n\
             Categories=System;TerminalEmulator;\n"
        )),
    )
    .unwrap()
}

struct DefaultAppsHarness {
    page: DefaultApps,
    ui: Ui,
}

impl meridian_toolkit::App for DefaultAppsHarness {
    type Message = Shown;

    fn update(&mut self, message: Self::Message) {
        self.page.update(&self.ui, &message);
    }

    fn body(&self, _cx: &meridian_toolkit::Context) -> meridian_toolkit::Body<Self::Message> {
        meridian_toolkit::Body::page(meridian_toolkit::Page::new(self.page.view(&self.ui)))
    }
}

#[test]
fn terminal_picker_shows_without_xdg_terminal_exec() {
    use meridian_toolkit::testing::AppDriver;

    let root = tempfile::tempdir().unwrap();
    let types = mime_database(root.path());
    let associations = Associations::load_from(&[]);
    let list = root.path().join("xdg-terminals.list");
    fs::write(&list, "second-term.desktop\n").unwrap();

    let first = terminal_entry("first-term.desktop", "Alpha Terminal");
    let second = terminal_entry("second-term.desktop", "Beta Terminal");
    let loaded = read_all_in(
        &[first.clone(), second.clone()],
        &types,
        &associations,
        &[list],
        &["Meridian".to_owned()],
    );
    let terminals = loaded
        .terminals
        .as_ref()
        .expect("terminal picker populated without xdg-terminal-exec");
    assert_eq!(listed_ids(terminals), [first.id(), second.id()]);
    assert_eq!(terminals.chosen, Some(1));

    let mut driver = AppDriver::new(|sender| DefaultAppsHarness {
        page: DefaultApps {
            sender,
            catalog: AppCatalog::new(),
            generation: 1,
            loaded: false,
            kinds: Vec::new(),
            terminals: None,
        },
        ui: Ui::default(),
    });
    driver.send(Shown::DefaultApps(Message::Read(1, Rc::new(loaded))));
    assert!(driver.shows("Terminal"));
    assert_eq!(
        driver.value_of("Terminal").as_deref(),
        Some("Beta Terminal")
    );

    let without_terminals = read_all_in(&[], &types, &associations, &[], &[]);
    assert!(without_terminals.terminals.is_none());
}

#[test]
fn shared_value_width_clamps_short_and_long_chosen_names_and_ignores_unchosen() {
    let short = apps(&[&app_entry("reel.desktop", "Reel", "video/mp4;")], None).expect("short");
    let medium_chosen = app_entry("code-editor.desktop", "Source Code Editor", "text/plain;");
    let unchosen_huge = app_entry(
        "huge.desktop",
        "An Unselected Candidate With A Very Long Application Name",
        "text/plain;",
    );
    let medium = apps(&[&unchosen_huge], Some(&medium_chosen)).expect("medium");
    let huge = apps(&[&unchosen_huge], Some(&unchosen_huge)).expect("huge");

    assert!((shared_value_width([]) - VALUE_COLUMN_MIN).abs() < 0.01);
    assert!((shared_value_width([&short]) - VALUE_COLUMN_MIN).abs() < 0.01);

    let medium_width = shared_value_width([&short, &medium]);
    assert!(
        medium_width > VALUE_COLUMN_MIN && medium_width < VALUE_COLUMN_MAX,
        "expected width between {VALUE_COLUMN_MIN} and {VALUE_COLUMN_MAX}, got {medium_width}"
    );
    let only_short_with_unchosen_huge = apps(
        &[
            &app_entry("reel.desktop", "Reel", "video/mp4;"),
            &unchosen_huge,
        ],
        Some(&app_entry("reel.desktop", "Reel", "video/mp4;")),
    )
    .expect("short chosen");
    assert!(
        (shared_value_width([&only_short_with_unchosen_huge]) - VALUE_COLUMN_MIN).abs() < 0.01,
        "unchosen long candidate must not widen the shared column"
    );
    assert!((shared_value_width([&short, &huge]) - VALUE_COLUMN_MAX).abs() < 0.01);
}

#[test]
fn default_apps_page_renders_aligned_single_and_multi_choice_rows() {
    use meridian_toolkit::testing::AppDriver;

    let root = tempfile::tempdir().unwrap();
    let types = mime_database(root.path());
    let associations = Associations::load_from(&[]);
    let browser_a = app_entry("navigator.desktop", "Navigator", "x-scheme-handler/http;");
    let browser_b = app_entry("browser.desktop", "Browser", "x-scheme-handler/http;");
    let single_video = app_entry("reel.desktop", "Reel", REEL_MIME);
    let long_editor = app_entry(
        "long-editor.desktop",
        "Extremely Long Text Editor Application Name",
        "text/plain;",
    );
    let term = terminal_entry("spiral.desktop", "Spiral");
    let loaded = read_all_in(
        &[browser_a, browser_b, single_video, long_editor, term],
        &types,
        &associations,
        &[],
        &["Meridian".to_owned()],
    );

    let mut driver = AppDriver::new(|sender| DefaultAppsHarness {
        page: DefaultApps {
            sender,
            catalog: AppCatalog::new(),
            generation: 1,
            loaded: false,
            kinds: Vec::new(),
            terminals: None,
        },
        ui: Ui::default(),
    });
    driver.send(Shown::DefaultApps(Message::Read(1, Rc::new(loaded))));

    assert_eq!(driver.value_of("Web").as_deref(), Some("Navigator"));
    assert_eq!(driver.value_of("Video").as_deref(), Some("Reel"));
    assert_eq!(driver.value_of("Terminal").as_deref(), Some("Spiral"));
    assert_eq!(
        driver.value_of("Text Editor").as_deref(),
        Some("Extremely Long Text Editor Application Name")
    );
}
