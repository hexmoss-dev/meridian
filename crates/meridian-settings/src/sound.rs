//! Sound: the outputs and inputs, the default ones' profiles, volumes and
//! levels, the output's balance and a test of its speakers; the apps
//! playing and recording, each at its own volume and sent where it is, all
//! from meridian-daemon; whether alerts and apps' bells are heard, the theme
//! alerts come from and how loud they are; and how far the volume keys turn
//! the volume.

mod bus;
mod dialogs;

use meridian_locale::{tr, tr_noop};
use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use meridian_config::groups;
use meridian_desktop::{DesktopEntry, Icon};
use meridian_services::audio::{
    self, CallQueue, PaceAction, SliderHolds, SliderPace, Stream as Playing,
};
use meridian_themes::Theme;
use meridian_toolkit::{
    Align, Sender, Spring, Steps, Timer, View, Widget, WidgetInput, WidgetLayout, WidgetLook,
    WidgetMotion, balance_slider, column, combo_row, label, list_row, overlay, row, section,
    sections, slider, style::DIM, volume_slider,
};

pub(crate) use self::bus::{Initial, follow as follow_sound};
use self::dialogs::{SPEAKERS, mute_button};
use crate::{
    app_catalog::AppCatalog,
    bus::{Properties, get},
    config,
    rows::{SUFFIX_SPACING, group},
    window::{Message as Shown, Page, Preload, Ui},
};

/// How long after the alert volume or the theme last changed an alert is
/// played to hear them by: once the change is stored, for the daemon to
/// play it as changed.
const PREVIEW_AFTER: Duration = Duration::from_millis(300);
const PREVIEW_SOUND: &str = "message-new-instant";
const ALERT_VOLUME: &str = "alert-volume";

pub(super) struct Kind {
    pub(super) output: bool,
    pub(super) there: &'static str,
    pub(super) list: &'static str,
    pub(super) default: &'static str,
    pub(super) volume: &'static str,
    pub(super) muted: &'static str,
    pub(super) profiles: &'static str,
    pub(super) profile: &'static str,
    pub(super) streams: &'static str,
    pub(super) set_default: &'static str,
    pub(super) set_volume: &'static str,
    pub(super) set_muted: &'static str,
    pub(super) set_profile: &'static str,
    pub(super) title: &'static str,
    pub(super) device: &'static str,
    pub(super) mute_icon: &'static str,
}

pub(super) const OUTPUT: Kind = Kind {
    output: true,
    there: "Available",
    list: "Outputs",
    default: "DefaultOutput",
    volume: "Volume",
    muted: "Muted",
    profiles: "OutputProfiles",
    profile: "OutputProfile",
    streams: "Streams",
    set_default: "SetDefaultOutput",
    set_volume: "SetVolume",
    set_muted: "SetMuted",
    set_profile: "SetOutputProfile",
    title: meridian_locale::tr_noop!("output"),
    device: meridian_locale::tr_noop!("output-device"),
    mute_icon: "audio-volume-muted-symbolic",
};

pub(super) const INPUT: Kind = Kind {
    output: false,
    there: "HasInput",
    list: "Inputs",
    default: "DefaultInput",
    volume: "InputVolume",
    muted: "InputMuted",
    profiles: "InputProfiles",
    profile: "InputProfile",
    streams: "RecordingStreams",
    set_default: "SetDefaultInput",
    set_volume: "SetInputVolume",
    set_muted: "SetInputMuted",
    set_profile: "SetInputProfile",
    title: meridian_locale::tr_noop!("input"),
    device: meridian_locale::tr_noop!("input-device"),
    mute_icon: "microphone-disabled-symbolic",
};

/// What a slider the user moves stands for, to keep showing where they
/// moved it until the daemon catches up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Slid {
    Volume(bool),
    Balance,
    App(u32),
}

#[derive(Clone)]
pub enum Message {
    /// Atomic initial snapshot combining daemon owner, audio properties, and sound themes.
    Ready(Rc<Initial>),
    /// What the daemon tells of the sound, none while it is not running.
    Audio(Properties),
    /// The daemon's unique name, while it runs.
    Owner(Option<String>),
    Levels(f64, f64),
    Device(bool, usize),
    Profile(bool, usize),
    Slide(Slid, f64, bool),
    SliderFlush,
    Mute(bool, bool),
    AppMute(u32, bool),
    AppTarget(u32, String),
    Testing(bool),
    TestChannel(&'static str),
    Apps(bool),
    InstalledApps(Arc<[DesktopEntry]>),
    /// The alert volume let go at.
    AlertVolume(f64),
    Preview,
}

pub(super) struct Sound {
    sender: Sender<Shown>,
    catalog: Rc<AppCatalog>,
    audio: Properties,
    owner: Option<String>,
    loaded: bool,
    themes: Vec<Theme>,
    theme: String,
    shown: bool,
    levels: (f64, f64),
    moved: SliderHolds<Slid>,
    slider_pace: SliderPace<Slid>,
    slider_flush: Option<Timer>,
    audio_queue: CallQueue,
    testing: bool,
    apps: bool,
    pub(super) installed: Option<Arc<[DesktopEntry]>>,
    preview: Option<Timer>,
    pub(super) icons: RefCell<HashMap<(String, String, String), Icon>>,
}

pub fn page(sender: &Sender<Shown>, preload: &Preload) -> Box<dyn Page> {
    let preloaded = preload.sound();
    let loaded = preloaded.is_some();
    let (owner, audio, themes) = match preloaded {
        Some(initial) => (
            initial.owner.clone(),
            initial.audio.clone(),
            initial.themes.clone(),
        ),
        None => (None, Properties::new(), Vec::new()),
    };
    let catalog = preload.apps();
    let installed = catalog.cached();
    let page = Sound {
        sender: sender.clone(),
        catalog,
        audio,
        owner,
        loaded,
        themes,
        theme: config::get::<groups::Sound>().theme,
        shown: false,
        levels: (0.0, 0.0),
        moved: SliderHolds::default(),
        slider_pace: SliderPace::default(),
        slider_flush: None,
        audio_queue: CallQueue::new(),
        testing: false,
        apps: false,
        installed,
        preview: None,
        icons: RefCell::default(),
    };
    if !loaded && !preload.sound_following() {
        follow_sound(sender, false, Shown::Sound, None);
    }
    Box::new(page)
}

impl Sound {
    pub(super) fn cached<T: TryFrom<zbus::zvariant::OwnedValue>>(&self, name: &str) -> Option<T> {
        get(&self.audio, name)
    }

    fn there(&self) -> bool {
        self.owner.is_some()
    }

    pub(super) fn slid(&self, slid: Slid, told: f64) -> f64 {
        self.moved.shown(&slid, told, Instant::now())
    }

    pub(super) fn top() -> f64 {
        audio::max_volume(config::get::<groups::Sound>().louder)
    }

    fn watch_levels(&mut self, watched: bool) {
        if watched {
            self.audio_queue.call("WatchLevels", ());
        } else {
            self.audio_queue.call("UnwatchLevels", ());
            self.levels = (0.0, 0.0);
        }
    }

    fn send_slider(&self, slid: Slid, value: f64) {
        match slid {
            Slid::Volume(output) => {
                let kind = if output { &OUTPUT } else { &INPUT };
                self.audio_queue.call(kind.set_volume, (value,));
            }
            Slid::Balance => self.audio_queue.call("SetBalance", (value,)),
            Slid::App(id) => self.audio_queue.call("SetStreamVolume", (id, value)),
        }
    }

    fn slide(&mut self, slid: Slid, value: f64, held: bool) {
        let now = Instant::now();
        self.moved.set(slid, value, held, now);
        match self.slider_pace.submit(slid, value, held, now) {
            PaceAction::SendNow(sent) => self.send_slider(slid, sent),
            PaceAction::Defer(after) => {
                if self.slider_flush.is_none() {
                    self.slider_flush =
                        Some(self.sender.after(after, Shown::Sound(Message::SliderFlush)));
                }
            }
            PaceAction::Skip => {}
        }
    }

    fn flush_sliders(&mut self) {
        self.slider_flush = None;
        let (ready, next) = self.slider_pace.flush_due(Instant::now());
        for (slid, value) in ready {
            self.send_slider(slid, value);
        }
        if let Some(after) = next {
            self.slider_flush = Some(self.sender.after(after, Shown::Sound(Message::SliderFlush)));
        }
    }

    fn preview(&mut self) {
        self.preview = Some(
            self.sender
                .after(PREVIEW_AFTER, Shown::Sound(Message::Preview)),
        );
    }

    pub(super) fn devices(&self, kind: &Kind) -> Vec<(String, String)> {
        self.cached(kind.list).unwrap_or_default()
    }

    fn endpoint(&self, kind: &'static Kind) -> Option<View<Shown>> {
        if !self.there() || !self.cached::<bool>(kind.there).unwrap_or(false) {
            return None;
        }
        let output = kind.output;
        let devices = self.devices(kind);
        let default: String = self.cached(kind.default).unwrap_or_default();
        let chosen = devices.iter().position(|(name, _)| *name == default);
        let labels: Vec<String> = devices
            .iter()
            .map(|(_, description)| description.clone())
            .collect();
        let mut rows = vec![
            combo_row(
                tr!(kind.device),
                &labels,
                chosen.unwrap_or(labels.len()),
                move |at| Shown::Sound(Message::Device(output, at)),
            )
            .key(kind.list)
            .into(),
        ];
        let profiles: Vec<(i32, String)> = self.cached(kind.profiles).unwrap_or_default();
        if profiles.len() > 1 {
            let current: i32 = self.cached(kind.profile).unwrap_or(-1);
            let chosen = profiles.iter().position(|(index, _)| *index == current);
            let labels: Vec<String> = profiles
                .iter()
                .map(|(_, description)| description.clone())
                .collect();
            rows.push(
                combo_row(
                    tr!("profile"),
                    &labels,
                    chosen.unwrap_or(labels.len()),
                    move |at| Shown::Sound(Message::Profile(output, at)),
                )
                .key(kind.profiles)
                .into(),
            );
        }
        let top = if output { Self::top() } else { 1.0 };
        let volume = self.slid(
            Slid::Volume(output),
            self.cached(kind.volume).unwrap_or(0.0),
        );
        let muted = self.cached::<bool>(kind.muted).unwrap_or(false);
        let heard = if output { self.levels.0 } else { self.levels.1 };
        // A sink's monitor carries what it plays before its volume, a
        // source what it hears after.
        let level = if muted {
            0.0
        } else if output {
            heard * volume
        } else {
            heard.min(volume)
        };
        let slider = volume_slider(
            volume as f32,
            top as f32,
            level as f32,
            move |value, held| {
                Shown::Sound(Message::Slide(Slid::Volume(output), f64::from(value), held))
            },
        )
        .align(Align::Fill, Align::Center);
        rows.push(
            list_row(tr!("volume"))
                .in_form()
                .suffix(
                    row![
                        mute_button(
                            kind.mute_icon,
                            muted,
                            Shown::Sound(Message::Mute(output, !muted)),
                        ),
                        slider,
                    ]
                    .spacing(SUFFIX_SPACING),
                )
                .key(kind.volume)
                .into(),
        );
        if output {
            rows.extend(self.balance_and_test());
            rows.push(config::switch::<groups::Sound>(
                |sound| &mut sound.louder,
                "louder",
                tr!("louder-than-100"),
                tr!("the-volume-goes-up-to-150"),
            ));
        }
        Some(
            section(tr!(kind.title))
                .rows(rows)
                .fade_transition(Spring::QUICK)
                .key(kind.title)
                .into(),
        )
    }

    fn balance_and_test(&self) -> Vec<View<Shown>> {
        let channels: Vec<String> = self.cached("Channels").unwrap_or_default();
        let sided = |sides: [&str; 3]| channels.iter().any(|channel| sides.contains(&&**channel));
        let mut rows: Vec<View<Shown>> = Vec::new();
        if sided(["FL", "SL", "RL"]) && sided(["FR", "SR", "RR"]) {
            let balance = self.slid(Slid::Balance, self.cached("Balance").unwrap_or(0.0));
            let side = |text: String, end: Align| {
                label(text)
                    .font(meridian_toolkit::Font::SMALL)
                    .opacity(DIM)
                    .align(end, Align::Center)
            };
            let share = f64::midpoint(balance, 1.0) as f32;
            rows.push(
                list_row(tr!("balance"))
                    .in_form()
                    .suffix(column![
                        balance_slider(share, |share, held| {
                            Shown::Sound(Message::Slide(
                                Slid::Balance,
                                f64::from(share) * 2.0 - 1.0,
                                held,
                            ))
                        }),
                        overlay![
                            side(tr!("left"), Align::Start),
                            side(tr!("right"), Align::End),
                        ],
                    ])
                    .key("balance")
                    .into(),
            );
        }
        if channels
            .iter()
            .any(|channel| SPEAKERS.iter().any(|(speaker, ..)| speaker == channel))
        {
            rows.push(
                list_row(tr!("test-speakers"))
                    .subtitle(tr!("hear-each-speaker-say-where-it"))
                    .suffix(
                        meridian_toolkit::button(tr!("test"))
                            .on_press(Shown::Sound(Message::Testing(true))),
                    )
                    .on_press(Shown::Sound(Message::Testing(true)))
                    .key("test")
                    .into(),
            );
        }
        rows
    }

    fn apps_group(&self) -> Option<View<Shown>> {
        if !self.there() {
            return None;
        }
        let count = |kind: &Kind| {
            self.cached::<Vec<Playing>>(kind.streams)
                .map_or(0, |playing| playing.len())
        };
        let (playing, recording) = (count(&OUTPUT), count(&INPUT));
        let counted = |count: usize, id: &str| (count > 0).then(|| tr!(id, count = count));
        let parts: Vec<String> = [
            counted(playing, tr_noop!("count-playing")),
            counted(recording, tr_noop!("count-recording")),
        ]
        .into_iter()
        .flatten()
        .collect();
        let subtitle = if parts.is_empty() {
            tr!("nothing-playing-or-recording")
        } else {
            parts.join(", ")
        };
        Some(
            group(
                "",
                "",
                [list_row(tr!("apps"))
                    .subtitle(subtitle)
                    .on_press(Shown::Sound(Message::Apps(true)))
                    .key("apps")],
            )
            .fade_transition(Spring::QUICK)
            .key("apps"),
        )
    }

    fn vibration_group(ui: &Ui) -> Option<View<Shown>> {
        if !ui.motor() {
            return None;
        }
        let rows = [
            config::scale::<groups::Sound, _>(
                ui,
                |sound| &mut sound.vibration_strength,
                "vibration-strength",
                tr!("strength"),
                "",
                (groups::Sound::MIN_VIBRATION, 1.0),
            ),
            config::switch::<groups::Sound>(
                |sound| &mut sound.vibrate_long_press,
                "vibrate-long-press",
                tr!("long-press"),
                tr!("a-tick-as-a-held-icon"),
            ),
            config::switch::<groups::Sound>(
                |sound| &mut sound.vibrate_edges,
                "vibrate-edges",
                tr!("gestures"),
                tr!("a-tick-as-a-swipe-from"),
            ),
            config::switch::<groups::Sound>(
                |sound| &mut sound.vibrate_keys,
                "vibrate-keys",
                tr!("keyboard"),
                tr!("a-short-tick-for-every-on"),
            ),
            config::switch::<groups::Sound>(
                |sound| &mut sound.vibrate_controls,
                "vibrate-controls",
                tr!("switches-and-sliders"),
                tr!("a-tick-as-a-switch-or"),
            ),
        ];
        Some(group(tr!("vibration"), "", rows).key("vibration"))
    }

    fn alerts_group(&self, ui: &Ui) -> View<Shown> {
        let mut rows = Vec::new();
        let sound = config::get::<groups::Sound>();
        let on = sound.event_sounds;
        let dimmed = |row: View<Shown>| {
            if on { row } else { row.enabled(false) }
        };
        rows.push(config::switch::<groups::Sound>(
            |sound| &mut sound.event_sounds,
            "event-sounds",
            tr!("alert-sounds"),
            tr!("for-events-such-as-a-screenshot"),
        ));
        let mut themes: Vec<(String, String)> = (self.themes.iter())
            .map(|Theme { id, name, .. }| (id.clone(), name.clone()))
            .collect();
        // A theme set elsewhere and not found shows as it is named.
        if !themes.iter().any(|(id, _)| *id == sound.theme) {
            themes.push((sound.theme.clone(), sound.theme.clone()));
        }
        rows.push(dimmed(config::choices::<groups::Sound, _>(
            |sound| &mut sound.theme,
            "theme-name",
            tr!("sound-theme"),
            "",
            themes,
        )));
        let alert_volume = config::get::<groups::Sound>().alert_volume;
        let volume_locked = config::locked::<groups::Sound>(ALERT_VOLUME, |sound| {
            sound.alert_volume = if alert_volume < 0.5 { 1.0 } else { 0.0 };
        });
        let volume = ui.sliding(ALERT_VOLUME).unwrap_or(alert_volume);
        rows.push(
            list_row(tr!("alert-volume"))
                .in_form()
                .subtitle(config::subtitle_of(volume_locked, ""))
                .suffix(slider(volume as f32, |share, held| {
                    let volume = f64::from(share);
                    if held {
                        Shown::Sliding(ALERT_VOLUME, Some(volume))
                    } else {
                        Shown::Both(Rc::from([
                            Shown::Sliding(ALERT_VOLUME, None),
                            Shown::Sound(Message::AlertVolume(volume)),
                        ]))
                    }
                }))
                .key(ALERT_VOLUME)
                .enabled(sound.event_sounds && !volume_locked)
                .into(),
        );
        rows.push(config::switch::<groups::Sound>(
            |sound| &mut sound.audible_bell,
            "audible-bell",
            tr!("app-bells"),
            tr!("heard-when-an-app-rings-a"),
        ));
        section(tr!("alerts")).rows(rows).key("alerts").into()
    }

    fn apply_levels(&mut self, output: f64, input: f64) -> bool {
        if !self.shown {
            return false;
        }
        let next = (output.clamp(0.0, 1.0), input.clamp(0.0, 1.0));
        if self.levels == next {
            return false;
        }
        self.levels = next;
        true
    }
}

impl Page for Sound {
    fn update_changed(&mut self, ui: &Ui, message: &Shown) -> bool {
        if let &Shown::Sound(Message::Levels(output, input)) = message {
            return self.apply_levels(output, input);
        }
        self.update(ui, message);
        true
    }

    fn update(&mut self, _: &Ui, message: &Shown) {
        let message = match message {
            Shown::Sound(message) => message,
            Shown::Refresh => {
                let theme = config::get::<groups::Sound>().theme;
                if theme != self.theme {
                    self.theme = theme;
                    self.preview();
                }
                return;
            }
            Shown::Escape if self.testing => &Message::Testing(false),
            Shown::Escape if self.apps => &Message::Apps(false),
            _ => return,
        };
        match message {
            Message::Ready(initial) => {
                self.loaded = true;
                self.audio.clone_from(&initial.audio);
                self.themes.clone_from(&initial.themes);
                let owner_changed = initial.owner != self.owner;
                self.owner.clone_from(&initial.owner);
                if owner_changed && self.owner.is_some() && self.shown {
                    self.watch_levels(true);
                }
            }
            Message::Audio(audio) => self.audio.clone_from(audio),
            Message::Owner(owner) => {
                self.loaded = true;
                // A daemon started again has forgotten who watched.
                if *owner != self.owner {
                    self.owner.clone_from(owner);
                    if self.owner.is_some() && self.shown {
                        self.watch_levels(true);
                    }
                }
            }
            &Message::Levels(output, input) => {
                let _ = self.apply_levels(output, input);
            }
            &Message::Device(output, at) => {
                let kind = if output { &OUTPUT } else { &INPUT };
                if let Some((name, _)) = self.devices(kind).get(at) {
                    self.slider_pace.clear(&Slid::Volume(output));
                    self.audio_queue.call(kind.set_default, (name.clone(),));
                }
            }
            &Message::Profile(output, at) => {
                let kind = if output { &OUTPUT } else { &INPUT };
                let profiles: Vec<(i32, String)> = self.cached(kind.profiles).unwrap_or_default();
                if let Some((index, _)) = profiles.get(at) {
                    self.slider_pace.clear(&Slid::Volume(output));
                    self.audio_queue.call(kind.set_profile, (*index,));
                }
            }
            &Message::Slide(slid, value, held) => self.slide(slid, value, held),
            Message::SliderFlush => self.flush_sliders(),
            &Message::Mute(output, muted) => {
                let kind = if output { &OUTPUT } else { &INPUT };
                self.slider_pace.clear(&Slid::Volume(output));
                self.audio_queue.call(kind.set_muted, (muted,));
            }
            &Message::AppMute(id, muted) => {
                self.slider_pace.clear(&Slid::App(id));
                self.audio_queue.call("SetStreamMuted", (id, muted));
            }
            Message::AppTarget(id, name) => {
                self.audio_queue
                    .call("SetStreamTarget", (*id, name.clone()));
            }
            &Message::Testing(testing) => self.testing = testing,
            Message::TestChannel(speaker) => self.audio_queue.call("TestChannel", (*speaker,)),
            &Message::Apps(apps) => {
                self.apps = apps;
                if apps && self.installed.is_none() {
                    let reply = self.sender.clone();
                    self.catalog.get(move |entries| {
                        reply.send(Shown::Sound(Message::InstalledApps(entries)));
                    });
                }
            }
            Message::InstalledApps(entries) => {
                self.installed = Some(Arc::clone(entries));
                self.icons.borrow_mut().clear();
            }
            &Message::AlertVolume(volume) => {
                config::change::<groups::Sound>(move |sound| sound.alert_volume = volume);
                self.preview();
            }
            Message::Preview => {
                self.preview = None;
                self.audio_queue.call("Play", (PREVIEW_SOUND,));
            }
        }
    }

    fn view(&self, ui: &Ui) -> View<Shown> {
        let mut groups: Vec<View<Shown>> = [&OUTPUT, &INPUT]
            .into_iter()
            .filter_map(|kind| self.endpoint(kind))
            .collect();
        if groups.is_empty() && self.loaded {
            let description = if self.there() {
                tr!("no-audio-devices")
            } else {
                tr!("sound-service-unavailable")
            };
            groups.push(
                section(tr!("sound"))
                    .description(description)
                    .key("status")
                    .into(),
            );
        }
        groups.extend(self.apps_group());
        groups.push(self.alerts_group(ui));
        groups.extend(Self::vibration_group(ui));
        let steps = groups::Sound::VOLUME_STEPS;
        let rows = vec![config::spin::<groups::Sound>(
            |sound| &mut sound.volume_step,
            "volume-step",
            tr!("volume-step"),
            tr!("percent-for-each-press-of-a"),
            Steps::new(f64::from(*steps.start()), f64::from(*steps.end()), 1.0),
        )];
        groups.push(group(tr!("volume-keys"), "", rows).key("keys"));
        sections(groups).into()
    }

    fn dialog(&self, ui: &Ui) -> Option<View<Shown>> {
        if self.testing {
            return Some(self.test_dialog());
        }
        self.apps.then(|| self.apps_dialog(ui))
    }

    fn showing(&mut self, shown: bool) {
        if self.shown != shown {
            self.shown = shown;
            if shown {
                if self.owner.is_some() {
                    self.watch_levels(true);
                }
            } else {
                self.watch_levels(false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use meridian_toolkit::{App, Body, Context, Page as ToolkitPage, testing::AppDriver};

    use super::*;
    use crate::bus::owned;

    struct SoundHarness {
        page: Sound,
        ui: Ui,
    }

    impl App for SoundHarness {
        type Message = Shown;

        fn update(&mut self, message: Self::Message) {
            self.page.update(&self.ui, &message);
        }

        fn body(&self, _cx: &Context) -> Body<Self::Message> {
            Body::page(ToolkitPage::new(self.page.view(&self.ui)))
        }
    }

    #[test]
    fn sound_ready_applies_owner_audio_and_themes_atomically() {
        let mut app = AppDriver::new(|sender| SoundHarness {
            page: Sound {
                sender,
                catalog: AppCatalog::new(),
                audio: Properties::new(),
                owner: None,
                loaded: false,
                themes: Vec::new(),
                theme: String::new(),
                shown: false,
                levels: (0.0, 0.0),
                moved: SliderHolds::default(),
                slider_pace: SliderPace::default(),
                slider_flush: None,
                audio_queue: CallQueue::new(),
                testing: false,
                apps: false,
                installed: None,
                preview: None,
                icons: RefCell::default(),
            },
            ui: Ui::default(),
        });
        assert!(!app.shows(&tr!("no-audio-devices")));
        assert!(!app.shows(&tr!("sound-service-unavailable")));

        let mut audio = Properties::new();
        audio.insert("Available".to_owned(), owned(true));
        audio.insert(
            "Outputs".to_owned(),
            owned(vec![("desk".to_owned(), "Desk Speakers".to_owned())]),
        );
        audio.insert("DefaultOutput".to_owned(), owned("desk"));
        audio.insert("Volume".to_owned(), owned(0.5_f64));
        audio.insert("Muted".to_owned(), owned(false));
        app.send(Shown::Sound(Message::Ready(Rc::new(Initial {
            owner: Some(":1.42".to_owned()),
            audio,
            themes: vec![Theme {
                id: "ocean".to_owned(),
                name: "Ocean".to_owned(),
            }],
        }))));

        assert!(app.with(|h| h.page.loaded && h.page.themes.len() == 1));
        assert!(app.shows("Output"));
        assert!(app.shows("Desk Speakers"));
        assert!(app.shows("Apps"));
    }
}
