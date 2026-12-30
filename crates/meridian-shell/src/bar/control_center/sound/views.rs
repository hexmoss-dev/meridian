//! Stateless view builders for Control Center brightness/volume rows, the
//! standalone volume applet popup, and per-app stream volume controls.

use meridian_locale::tr;
use meridian_services::audio::Stream as Playing;
use meridian_toolkit::{
    Align, Axis, Font, View, Widget, WidgetAccess, WidgetInput, WidgetLayout, WidgetLook, column,
    icon, label, overlay, row, scroll, style::Style, surface::WidgetMaterial, symbol,
    volume_slider,
};

use super::{
    APP_ICON, COMPACT_APP_ICON, COMPACT_APP_MUTE, COMPACT_APP_PADDING, COMPACT_SLIDER_SPACING,
    Displays, SLIDER_ICON, SLIDER_SYMBOL, Slider, VALUE_OPACITY, volume_icon,
};
use crate::{
    bar::{
        Bars, Message,
        control_center::{
            Event, Services,
            controls::Tiles,
            parts::{
                COMPACT_CHOICES_SPACING, COMPACT_HEADER, COMPACT_HEADER_PADDING,
                COMPACT_PAGE_SPACING, LIST_HEIGHT, PAGE_TITLE_FONT, SYMBOL, choice_sized,
                section_heading,
            },
        },
    },
    control_center::bus,
};

pub(super) fn brightness_rows(
    brightness: Option<&(f64, Displays)>,
    same_brightness: bool,
    slid: impl Fn(&Slider, f64) -> f64,
    display_title: impl Fn(&str) -> String,
) -> Vec<View<Message>> {
    let Some((level, displays)) = brightness else {
        return Vec::new();
    };
    let bright = || View::from(icon("display-brightness-symbolic", SLIDER_SYMBOL));
    if displays.len() > 1 && !same_brightness {
        displays
            .iter()
            .map(|(name, level, _)| {
                let slider = Slider::Display(name.clone());
                let value = slid(&slider, *level);
                let named = (bright(), display_title(name));
                Bars::level(slider, named, None, (value, 1.0))
            })
            .collect()
    } else {
        let value = slid(&Slider::Brightness, *level);
        let named = (bright(), tr!("brightness"));
        vec![Bars::level(Slider::Brightness, named, None, (value, 1.0))]
    }
}

fn audio_devices_of(audio: Option<&bus::Watched>, inputs: bool) -> (Vec<(String, String)>, String) {
    let (listed, chosen) = if inputs {
        ("Inputs", "DefaultInput")
    } else {
        ("Outputs", "DefaultOutput")
    };
    (
        bus::cached(audio, listed).unwrap_or_default(),
        bus::cached(audio, chosen).unwrap_or_default(),
    )
}

fn device_name_of(audio: Option<&bus::Watched>, inputs: bool, fallback: String) -> String {
    let (devices, chosen) = audio_devices_of(audio, inputs);
    devices
        .into_iter()
        .find(|(name, description)| *name == chosen && !description.is_empty())
        .map_or(fallback, |(_, description)| description)
}

pub(super) fn device_choices_of(
    audio: Option<&bus::Watched>,
    style: &Style,
    inputs: bool,
    compact: bool,
) -> Vec<View<Message>> {
    let icon = if inputs {
        "audio-input-microphone-symbolic"
    } else {
        "audio-speakers-symbolic"
    };
    let (devices, chosen) = audio_devices_of(audio, inputs);
    devices
        .into_iter()
        .map(|(name, description)| {
            let checked = name == chosen;
            let key = (if inputs { "input" } else { "output" }, name.clone());
            let event = if inputs {
                Event::Input(name)
            } else {
                Event::Output(name)
            };
            choice_sized(
                style,
                Some(icon),
                &description,
                checked,
                compact,
                Message::Center(event),
            )
            .key(key)
        })
        .collect()
}

pub(super) fn output_parts_of(
    audio: Option<&bus::Watched>,
    volume: f64,
    silent: bool,
    top_volume: f64,
    slid: &impl Fn(&Slider, f64) -> f64,
) -> (View<Message>, String, f64, f64) {
    let shown = slid(&Slider::Volume, if silent { 0.0 } else { volume });
    let top = top_volume.max(volume).max(shown);
    let mute = slider_button(
        volume_icon(shown, shown <= 0.0),
        if shown <= 0.0 {
            tr!("unmute")
        } else {
            tr!("mute")
        },
        Event::Mute,
    );
    (
        mute,
        device_name_of(audio, false, tr!("volume")),
        shown,
        top,
    )
}

pub(super) fn input_parts_of(
    audio: Option<&bus::Watched>,
    slid: &impl Fn(&Slider, f64) -> f64,
) -> (View<Message>, String, f64, f64) {
    let muted = bus::flag(audio, "InputMuted");
    let level: f64 = bus::cached(audio, "InputVolume").unwrap_or_default();
    let silent = muted || level <= 0.0;
    let shown = slid(&Slider::Input, if silent { 0.0 } else { level });
    let mute = slider_button(
        if shown <= 0.0 {
            "microphone-disabled-symbolic"
        } else {
            "audio-input-microphone-symbolic"
        },
        if shown <= 0.0 {
            tr!("unmute")
        } else {
            tr!("mute")
        },
        Event::InputMute,
    );
    (mute, device_name_of(audio, true, tr!("input")), shown, 1.0)
}

pub(super) fn volume_card_content(
    services: &Services,
    style: &Style,
    (level, silent, top_volume): (f64, bool, f64),
    slid: impl Fn(&Slider, f64) -> f64,
    apps: Vec<View<Message>>,
) -> View<Message> {
    let title = label(tr!("volume"))
        .font(PAGE_TITLE_FONT)
        .ellipsize()
        .expand_width()
        .align(Align::Start, Align::Center)
        .margin(COMPACT_HEADER_PADDING)
        .min_size(0.0, COMPACT_HEADER);
    let audio = services.audio.as_ref();
    let (mute, name, shown, top) = output_parts_of(audio, level, silent, top_volume, &slid);
    let mut sliders = vec![Bars::knob_level(Slider::Volume, mute, name, (shown, top))];
    let has_input = bus::flag(audio, "HasInput");
    if has_input {
        let (mute, name, shown, top) = input_parts_of(audio, &slid);
        sliders.push(Bars::knob_level(Slider::Input, mute, name, (shown, top)));
    }
    let mut list = Vec::new();
    let outputs = device_choices_of(audio, style, false, true);
    if !outputs.is_empty() {
        list.push(section_heading(&tr!("sound-output"), None, true).key(("section", "outputs")));
        list.extend(outputs);
    }
    if has_input {
        let inputs = device_choices_of(audio, style, true, true);
        if !inputs.is_empty() {
            list.push(section_heading(&tr!("sound-input"), None, true).key(("section", "inputs")));
            list.extend(inputs);
        }
    }
    list.extend(apps);
    let mut parts: Vec<View<Message>> = vec![
        title.into(),
        column(sliders).spacing(COMPACT_PAGE_SPACING).into(),
    ];
    if !list.is_empty() {
        parts.push(
            scroll(Axis::Down, column(list).spacing(COMPACT_CHOICES_SPACING))
                .max_content_size(LIST_HEIGHT)
                .into(),
        );
    }
    column(parts).spacing(COMPACT_PAGE_SPACING).into()
}

fn app_face_of(
    entry: Option<&meridian_desktop::DesktopEntry>,
    icon_name: &str,
    size: f32,
) -> View<Message> {
    match entry.and_then(crate::apps::Face::of_app) {
        Some(app_face) => app_face.view(size),
        None if !icon_name.is_empty() => icon(icon_name, size).into(),
        None => icon("audio-x-generic-symbolic", size).into(),
    }
}

pub(super) fn compact_app_level_view(
    slider: Slider,
    face: View<Message>,
    name: String,
    (value, top): (f64, f64),
    muted: bool,
) -> View<Message> {
    let stream_id = match slider {
        Slider::App(id) => Some(id),
        _ => None,
    };
    let turned = slider.clone();
    let silent = muted || value <= 0.0;
    let dim = if muted { VALUE_OPACITY } else { 1.0 };
    let mut header_items: Vec<View<Message>> = vec![
        face.opacity(dim).align(Align::Start, Align::Center),
        label(name.clone())
            .font(Font::SMALL.bold())
            .opacity(dim)
            .ellipsize()
            .expand_width()
            .align(Align::Start, Align::Center)
            .hidden_from_access()
            .into(),
    ];
    if let Some(id) = stream_id {
        header_items.push(compact_app_mute_button(id, value, silent, muted));
    }
    header_items.push(
        label(percent_text(value))
            .font(Font::SMALL.tabular())
            .opacity(VALUE_OPACITY)
            .align(Align::End, Align::Center)
            .hidden_from_access()
            .into(),
    );
    let header = row(header_items).spacing(COMPACT_SLIDER_SPACING);
    column![header, knob_slider(slider, name, (value, top))]
        .margin(COMPACT_APP_PADDING)
        .on_wheel(move |_, dy| Message::Center(Event::Wheel(turned.clone(), dy)))
        .into()
}

fn compact_app_mute_button(id: u32, value: f64, silent: bool, muted: bool) -> View<Message> {
    let tooltip = if muted { tr!("unmute") } else { tr!("mute") };
    overlay![
        symbol(volume_icon(value, silent), 14.0)
            .opacity(if muted { 1.0 } else { VALUE_OPACITY })
            .align(Align::Center, Align::Center)
    ]
    .min_size(COMPACT_APP_MUTE, COMPACT_APP_MUTE)
    .radius(meridian_toolkit::style::control_radius(COMPACT_APP_MUTE))
    .item_control(true)
    .tooltip(tooltip)
    .on_press(Message::Center(Event::AppMute(id, !muted)))
    .align(Align::End, Align::Center)
    .into()
}

pub(super) fn app_level_rows(
    playing: Vec<Playing>,
    installed: &[meridian_desktop::DesktopEntry],
    compact: bool,
    top: f64,
    slid: impl Fn(&Slider, f64) -> f64,
) -> Vec<View<Message>> {
    if playing.is_empty() {
        return Vec::new();
    }
    let icon_size = if compact { COMPACT_APP_ICON } else { APP_ICON };
    let rows = playing
        .into_iter()
        .map(|(id, name, icon_name, app_id, volume, muted, _)| {
            let entry = meridian_desktop::apps::match_stream(installed, &app_id, &name);
            let display_name = meridian_desktop::apps::stream_label(entry, &name);
            let face = app_face_of(entry, &icon_name, icon_size);
            let slider = Slider::App(id);
            let shown = slid(&slider, if muted { 0.0 } else { volume });
            let ceiling = top.max(volume).max(shown);
            if compact {
                Bars::compact_app_level(slider, face, display_name, (shown, ceiling), muted)
            } else {
                let face = overlay![face.align(Align::Center, Align::Center)];
                let mute = slider_button(
                    volume_icon(shown, muted || shown <= 0.0),
                    if muted { tr!("unmute") } else { tr!("mute") },
                    Event::AppMute(id, !muted),
                );
                Bars::level(
                    slider,
                    (face.into(), display_name),
                    Some(mute),
                    (shown, ceiling),
                )
            }
            .key(("app", id))
        });
    std::iter::once(section_heading(&tr!("apps"), None, compact).key(("section", "apps")))
        .chain(rows)
        .collect()
}

pub(in crate::bar::control_center) fn slider_tile(
    tiles: Tiles,
    levels: Vec<View<Message>>,
) -> View<Message> {
    if levels.is_empty() {
        return overlay![]
            .min_size(0.0, tiles.height)
            .radius_within(
                crate::bar::control_center::CARD_RADIUS,
                crate::bar::control_center::CARD_PADDING.left,
            )
            .control(true)
            .into();
    }
    column(levels).spacing(tiles.spacing).into()
}

pub(super) fn knob_slider(slider: Slider, name: String, (value, top): (f64, f64)) -> View<Message> {
    volume_slider(value as f32, top as f32, 0.0, move |value, held| {
        Message::Center(Event::Slide(slider.clone(), f64::from(value), held))
    })
    .accessible_name(name)
    .align(Align::Fill, Align::Center)
}

pub(super) fn percent_text(value: f64) -> String {
    let shown = if value.is_finite() { value } else { 0.0 };
    crate::bar::control_center::percent(shown * 100.0)
}

pub(in crate::bar::control_center) fn slider_button(
    name: &str,
    tooltip: String,
    pressed: Event,
) -> View<Message> {
    let size = if name == "go-next-symbolic" {
        SYMBOL
    } else {
        SLIDER_SYMBOL
    };
    overlay![symbol(name, size).align(Align::Center, Align::Center)]
        .min_size(SLIDER_ICON, SLIDER_ICON)
        .radius(meridian_toolkit::style::control_radius(SLIDER_ICON))
        .item_control(true)
        .tooltip(tooltip)
        .on_press(Message::Center(pressed))
        .align(Align::Start, Align::Center)
        .into()
}
