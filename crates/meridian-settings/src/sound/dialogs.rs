//! Sound page dialogs (per-app audio streams and speaker channel test) and
//! mute/icon helpers.

use std::rc::Rc;

use meridian_config::groups;
use meridian_desktop::{DesktopEntry, Icon};
use meridian_locale::tr;
use meridian_services::audio::Stream as Playing;
use meridian_toolkit::{
    Align, Insets, MenuItem, Paint, Role, Side, View, Widget, WidgetAccess, WidgetInput,
    WidgetLayout, WidgetLook, column, desktop_icon, dialog, empty, icon, label, list_row, menu,
    overlay, responsive, row, section, sections, volume_slider,
};

use super::{INPUT, Kind, Message, OUTPUT, Slid, Sound};
use crate::{
    config,
    rows::SUFFIX_SPACING,
    window::{Message as Shown, Ui},
};

const APP_VOLUME: f32 = 180.0;
const APP_DEVICE: f32 = 160.0;
const APP_DEVICE_NARROW: f32 = 136.0;
const APP_ROW_NARROW: f32 = 540.0;
const APPS_WIDTH: f32 = 640.0;
const APPS_HEIGHT: f32 = 473.0;
const TEST_WIDTH: f32 = 476.0;
const UNMUTED: f32 = 0.4;

pub(super) const SPEAKERS: [(&str, usize, usize); 9] = [
    ("FL", 0, 0),
    ("FC", 1, 0),
    ("FR", 2, 0),
    ("SL", 0, 1),
    ("LFE", 1, 1),
    ("SR", 2, 1),
    ("RL", 0, 2),
    ("RC", 1, 2),
    ("RR", 2, 2),
];

fn speaker_name(speaker: &str) -> String {
    match speaker {
        "FL" => tr!("front-left"),
        "FC" => tr!("front-centre"),
        "FR" => tr!("front-right"),
        "SL" => tr!("side-left"),
        "LFE" => tr!("subwoofer"),
        "SR" => tr!("side-right"),
        "RL" => tr!("rear-left"),
        "RC" => tr!("rear-centre"),
        _ => tr!("rear-right"),
    }
}

pub(super) fn mute_button(name: &str, muted: bool, pressed: Shown) -> View<Shown> {
    let metrics = meridian_toolkit::density_metrics();
    overlay![
        icon(name, 16.0)
            .opacity(if muted { 1.0 } else { UNMUTED })
            .align(Align::Center, Align::Center)
    ]
    .min_size(metrics.regular_button, metrics.regular_button)
    .radius(metrics.regular_button_radius)
    .hover_background(Paint::Foreground(0.07))
    .pressed_background(Paint::Foreground(0.16))
    .tooltip(if muted { tr!("unmute") } else { tr!("mute") })
    .on_press(pressed)
    .key("mute")
    .into()
}

pub(super) fn find_app_icon(
    icon: &str,
    app_id: &str,
    name: &str,
    entries: &[DesktopEntry],
) -> Icon {
    let theme = config::get::<groups::Themes>().icons;
    if !icon.is_empty()
        && meridian_icons::IconTheme::cached(&theme)
            .find(icon, 32, 1)
            .is_some()
    {
        return Icon::Named(icon.to_owned());
    }
    let app_id = app_id.to_lowercase();
    let named = |matches: &dyn Fn(&DesktopEntry) -> bool| {
        entries
            .iter()
            .filter(|entry| matches(entry))
            .find_map(DesktopEntry::icon)
    };
    let by_app_id = (!app_id.is_empty())
        .then(|| {
            named(&|entry| {
                let id = entry.app_id().to_lowercase();
                id == app_id || id.ends_with(&format!(".{app_id}"))
            })
            .or_else(|| {
                named(&|entry| {
                    entry
                        .program()
                        .as_deref()
                        .and_then(|program| program.rsplit('/').next())
                        .is_some_and(|program| program.eq_ignore_ascii_case(&app_id))
                })
            })
        })
        .flatten();
    by_app_id
        .or_else(|| named(&|entry| entry.name().eq_ignore_ascii_case(name)))
        .unwrap_or_else(|| Icon::Named("audio-x-generic-symbolic".to_owned()))
}

impl Sound {
    fn app_icon(&self, icon: &str, app_id: &str, name: &str) -> Icon {
        let entries = self.installed.as_deref().unwrap_or(&[]);
        self.icons
            .borrow_mut()
            .entry((icon.to_owned(), app_id.to_owned(), name.to_owned()))
            .or_insert_with(|| find_app_icon(icon, app_id, name, entries))
            .clone()
    }

    pub(super) fn app_row(
        &self,
        ui: &Ui,
        kind: &'static Kind,
        playing: &Playing,
        app_icon: &Icon,
        devices: &[(String, String)],
    ) -> View<Shown> {
        let (id, name, _, _, volume, muted, target) = playing;
        let id = *id;
        let top = if kind.output { Self::top() } else { 1.0 };
        let volume = self.slid(Slid::App(id), *volume);
        let device = devices
            .iter()
            .find(|(name, _)| name == target)
            .map_or_else(|| tr!("default"), |(_, description)| description.clone());
        let metrics = meridian_toolkit::density_metrics();
        let make_slider = || {
            volume_slider(volume as f32, top as f32, 0.0, move |value, held| {
                Shown::Sound(Message::Slide(Slid::App(id), f64::from(value), held))
            })
        };
        let make_mute = || {
            mute_button(
                kind.mute_icon,
                *muted,
                Shown::Sound(Message::AppMute(id, !muted)),
            )
        };
        let wide = list_row(name.clone())
            .prefix(desktop_icon(app_icon, 32.0))
            .suffix(
                row![
                    make_mute(),
                    make_slider()
                        .min_size(APP_VOLUME, 0.0)
                        .align(Align::Fill, Align::Center),
                    app_device_chooser(ui, kind, id, &device, devices, (APP_DEVICE, APP_DEVICE)),
                ]
                .spacing(SUFFIX_SPACING),
            );
        let narrow = overlay![
            column![
                row![
                    desktop_icon(app_icon, 32.0).align(Align::Center, Align::Center),
                    label(name.clone())
                        .ellipsize()
                        .align(Align::Start, Align::Center)
                        .expand_width(),
                    make_mute(),
                ]
                .spacing(12.0),
                row![
                    make_slider()
                        .min_size(80.0, 0.0)
                        .expand_width()
                        .align(Align::Fill, Align::Center),
                    app_device_chooser(ui, kind, id, &device, devices, (0.0, APP_DEVICE_NARROW)),
                ]
                .spacing(SUFFIX_SPACING),
            ]
            .spacing(8.0)
            .margin(Insets {
                top: metrics.row_ends,
                right: 14.0,
                bottom: metrics.row_ends,
                left: 14.0,
            })
        ]
        .role(Role::Group)
        .accessible_name(name.clone());
        responsive(APP_ROW_NARROW, narrow, wide).key(("app", id))
    }

    pub(super) fn apps_dialog(&self, ui: &Ui) -> View<Shown> {
        let mut groups = Vec::new();
        for (kind, title) in [(&OUTPUT, tr!("playing")), (&INPUT, tr!("recording"))] {
            let playing: Vec<Playing> = self.cached(kind.streams).unwrap_or_default();
            if playing.is_empty() {
                continue;
            }
            let devices = self.devices(kind);
            let icons: Vec<Icon> = playing
                .iter()
                .map(|(_, name, icon, app_id, ..)| self.app_icon(icon, app_id, name))
                .collect();
            let rows: Vec<View<Shown>> = playing
                .iter()
                .zip(&icons)
                .map(|(playing, icon)| self.app_row(ui, kind, playing, icon, &devices))
                .collect();
            groups.push(section(title).rows(rows).key(kind.streams));
        }
        let content: View<Shown> = if groups.is_empty() {
            overlay![
                column![
                    icon("audio-x-generic-symbolic", 128.0)
                        .opacity(0.5)
                        .align(Align::Center, Align::Center),
                    label(tr!("no-apps-playing-or-recording"))
                        .font(meridian_toolkit::Font::TITLE)
                        .wrap()
                        .centered(),
                ]
                .spacing(24.0)
                .align(Align::Center, Align::Center)
            ]
            .min_size(0.0, APPS_HEIGHT)
            .into()
        } else {
            sections(groups)
                .scrolled()
                .min_size(0.0, APPS_HEIGHT)
                .max_content_size(APPS_HEIGHT)
                .into()
        };
        dialog(tr!("apps"), Shown::Sound(Message::Apps(false)), content)
            .width(APPS_WIDTH)
            .into()
    }

    pub(super) fn test_dialog(&self) -> View<Shown> {
        let channels: Vec<String> = self.cached("Channels").unwrap_or_default();
        let present: Vec<(&'static str, usize, usize)> = SPEAKERS
            .iter()
            .copied()
            .filter(|(speaker, ..)| channels.iter().any(|channel| channel == speaker))
            .collect();
        let used = |along: fn(&(&'static str, usize, usize)) -> usize| {
            let mut used: Vec<usize> = present.iter().map(along).collect();
            used.sort_unstable();
            used.dedup();
            used
        };
        let (columns, rows) = (used(|speaker| speaker.1), used(|speaker| speaker.2));
        let lines = rows.iter().map(|&at_row| {
            row(columns.iter().map(|&at_column| {
                present
                    .iter()
                    .find(|(_, column, row)| (*column, *row) == (at_column, at_row))
                    .map_or_else(empty, |&(speaker, ..)| {
                        View::from(meridian_toolkit::button(speaker_name(speaker)).large())
                            .on_press(Shown::Sound(Message::TestChannel(speaker)))
                            .key(speaker)
                    })
            }))
            .homogeneous()
            .spacing(12.0)
            .key(at_row)
        });
        let content = column(lines).spacing(12.0).margin(Insets {
            top: 12.0,
            right: 24.0,
            bottom: 24.0,
            left: 24.0,
        });
        dialog(
            tr!("test-speakers"),
            Shown::Sound(Message::Testing(false)),
            content,
        )
        .width(TEST_WIDTH)
        .into()
    }
}

fn app_device_chooser(
    ui: &Ui,
    kind: &'static Kind,
    id: u32,
    device: &str,
    devices: &[(String, String)],
    (min_width, max_width): (f32, f32),
) -> View<Shown> {
    let menu_id = format!("app-target:{id}");
    let metrics = meridian_toolkit::density_metrics();
    let mut chooser = overlay![
        row![
            label(device.to_owned())
                .ellipsize()
                .align(Align::Start, Align::Center)
                .expand_width(),
            icon("pan-down-symbolic", 16.0).align(Align::Center, Align::Center),
        ]
        .spacing(6.0)
        .margin(Insets {
            left: 10.0,
            right: 10.0,
            ..Insets::default()
        })
    ]
    .min_size(min_width, metrics.regular_button)
    .max_width(max_width)
    .radius(metrics.regular_button_radius)
    .hover_background(Paint::Foreground(0.07))
    .pressed_background(Paint::Foreground(0.16))
    .tooltip(if kind.output {
        tr!("output")
    } else {
        tr!("input")
    })
    .on_press(Shown::Open(menu_id.clone()));
    if ui.is_open(&menu_id) {
        let items = std::iter::once((tr!("default"), String::new()))
            .chain(
                devices
                    .iter()
                    .map(|(name, description)| (description.clone(), name.clone())),
            )
            .map(|(text, name)| {
                MenuItem::new(
                    text,
                    Shown::Both(Rc::from([
                        Shown::Dismiss,
                        Shown::Sound(Message::AppTarget(id, name)),
                    ])),
                )
            });
        chooser = chooser
            .popover(Side::Bottom, menu([items]))
            .on_popover_dismissed(Shown::Dismiss);
    }
    chooser.key("device").into()
}
