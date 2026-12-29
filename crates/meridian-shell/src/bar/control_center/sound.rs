//! The brightness and the volume: their sliders on the card, one for every
//! display while they are not kept at the same brightness; the output and
//! the input chosen from pages of their own, each app's volume under the
//! outputs; and the keys that set them, shown on the OSD while the card is
//! closed.

use meridian_locale::tr;
use std::{
    rc::Rc,
    time::{Duration, Instant},
};

use meridian_config::groups;
use meridian_services::audio::{
    self, HELD as SLID_KEPT, HeldSlider, PaceAction, Stream as Playing,
};
use meridian_toolkit::{
    Align, Axis, Font, Insets, View, Widget, WidgetAccess, WidgetInput, WidgetLayout, WidgetLook,
    column, icon, label, level_slider, overlay, row, scroll, style::Style, surface::WidgetMaterial,
    symbol, volume_slider,
};
use serde::Serialize;
use zbus::DynamicType;

use super::{
    Event, Page,
    controls::Tiles,
    parts::{
        COMPACT_CHOICES_SPACING, COMPACT_HEADER, COMPACT_HEADER_PADDING, COMPACT_PAGE_SPACING,
        LIST_HEIGHT, PAGE_TITLE_FONT, SYMBOL, choice_sized, page, section_heading,
    },
    view::STATUS_CARD_WIDTH,
};
use crate::{
    bar::{
        Bars, Message, Spot,
        applets::{BarSurface, ICON_SIDES, status_symbol},
    },
    config,
    control_center::{bus, osd::Sets},
};

pub(super) const STEP: f64 = 0.05;
/// A key within this long of the last one steps on from what that one set.
const KEY_HOLD: Duration = Duration::from_secs(1);
const SLIDER_ICON: f32 = 28.0;
const SLIDER_SYMBOL: f32 = 18.0;
const APP_ICON: f32 = 24.0;
const COMPACT_APP_ICON: f32 = 16.0;
const COMPACT_SLIDER_SPACING: f32 = 8.0;
const COMPACT_SLIDER_PADDING: Insets = Insets {
    top: 0.0,
    right: 10.0,
    bottom: 0.0,
    left: 6.0,
};
const COMPACT_APP_PADDING: Insets = Insets {
    top: 2.0,
    right: 10.0,
    bottom: 0.0,
    left: 10.0,
};
const PERCENT_WIDTH: f32 = 34.0;
const VALUE_OPACITY: f32 = meridian_toolkit::style::Glass::DIM_OPACITY;

type Displays = Vec<(String, f64, bool)>;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(in crate::bar) enum Slider {
    Brightness,
    Display(String),
    Volume,
    Input,
    Peak(String),
    App(u32),
}

#[derive(Default)]
pub(super) struct KeyStep {
    level: f64,
    at: Option<Instant>,
    known: Vec<f64>,
}

impl KeyStep {
    fn stepped(&mut self, now: Instant, current: f64, step: f64, most: f64) -> f64 {
        let catching_up = self
            .at
            .is_some_and(|at| now.saturating_duration_since(at) < KEY_HOLD)
            && self
                .known
                .iter()
                .any(|known| (known - current).abs() < 1e-3);
        let from = if catching_up {
            self.level
        } else {
            self.known = vec![current];
            current
        };
        let level = (from + step).clamp(0.0, most.max(from));
        self.level = level;
        self.at = Some(now);
        self.known.push(level);
        level
    }
}

pub(super) fn volume_icon(level: f64, silent: bool) -> &'static str {
    if silent {
        "audio-volume-muted-symbolic"
    } else if level < 0.34 {
        "audio-volume-low-symbolic"
    } else if level < 0.67 {
        "audio-volume-medium-symbolic"
    } else if level <= 1.0 {
        "audio-volume-high-symbolic"
    } else {
        "audio-volume-overamplified-symbolic"
    }
}

impl Bars {
    pub(super) fn display_shows(&self) -> bool {
        self.brightness().is_some()
    }

    pub(super) fn peaks(&self) -> Vec<(String, f64)> {
        self.center
            .hdr
            .as_ref()
            .map(super::hdr::Hdr::peaks)
            .unwrap_or_default()
    }

    fn brightness(&self) -> Option<(f64, Displays)> {
        let backlight = self.center.services.backlight.as_ref();
        let level: f64 = bus::cached(backlight, "Brightness")?;
        (bus::owned(backlight) && bus::flag(backlight, "Available")).then(|| {
            (
                level,
                bus::cached(backlight, "Displays").unwrap_or_default(),
            )
        })
    }

    fn same_brightness() -> bool {
        config::get::<groups::Displays>().same_brightness
    }

    pub(super) fn top_volume() -> f64 {
        audio::max_volume(config::get::<groups::Sound>().louder)
    }

    pub(super) fn slid(&self, slider: &Slider, set: f64) -> f64 {
        self.center
            .held
            .as_ref()
            .and_then(|held| held.shown(slider, Instant::now()))
            .unwrap_or(set)
    }

    pub(super) fn level(
        slider: Slider,
        named: (View<Message>, String),
        end: Option<View<Message>>,
        (value, top): (f64, f64),
    ) -> View<Message> {
        let (slid, turned) = (slider.clone(), slider);
        let symbol = named.0.min_size(SLIDER_ICON, SLIDER_ICON);
        level_slider(
            (symbol, named.1),
            end,
            (value as f32, top as f32),
            super::controls::CARD_TILES.height,
            move |value, held| Message::Center(Event::Slide(slid.clone(), f64::from(value), held)),
        )
        .expand_width()
        .on_wheel(move |_, dy| Message::Center(Event::Wheel(turned.clone(), dy)))
    }

    pub(super) fn knob_level(
        slider: Slider,
        lead: View<Message>,
        name: String,
        (value, top): (f64, f64),
    ) -> View<Message> {
        let turned = slider.clone();
        let percent = overlay![
            label(percent_text(value))
                .font(Font::SMALL.tabular())
                .opacity(VALUE_OPACITY)
                .align(Align::End, Align::Center)
                .hidden_from_access()
        ]
        .min_size(PERCENT_WIDTH, 0.0)
        .align(Align::End, Align::Center);
        row![
            lead.align(Align::Start, Align::Center),
            knob_slider(slider, name, (value, top)),
            percent,
        ]
        .spacing(COMPACT_SLIDER_SPACING)
        .margin(COMPACT_SLIDER_PADDING)
        .on_wheel(move |_, dy| Message::Center(Event::Wheel(turned.clone(), dy)))
        .into()
    }

    pub(super) fn compact_app_level(
        slider: Slider,
        face: View<Message>,
        name: String,
        (value, top): (f64, f64),
    ) -> View<Message> {
        let turned = slider.clone();
        let header = row![
            face.align(Align::Start, Align::Center),
            label(name.clone())
                .font(Font::SMALL.bold())
                .ellipsize()
                .expand_width()
                .align(Align::Start, Align::Center)
                .hidden_from_access(),
            label(percent_text(value))
                .font(Font::SMALL.tabular())
                .opacity(VALUE_OPACITY)
                .align(Align::End, Align::Center)
                .hidden_from_access(),
        ]
        .spacing(COMPACT_SLIDER_SPACING);
        column![header, knob_slider(slider, name, (value, top))]
            .margin(COMPACT_APP_PADDING)
            .on_wheel(move |_, dy| Message::Center(Event::Wheel(turned.clone(), dy)))
            .into()
    }

    pub(super) fn display_view(&self) -> View<Message> {
        let rows = brightness_rows(
            self.brightness().as_ref(),
            Self::same_brightness(),
            |slider, level| self.slid(slider, level),
            |name| self.display_title(name),
        );
        slider_tile(super::controls::CARD_TILES, rows)
    }

    pub(super) fn display_title(&self, connector: &str) -> String {
        self.outputs
            .iter()
            .find(|output| output.name == connector && !output.description.is_empty())
            .map_or_else(|| connector.to_owned(), |output| output.description.clone())
    }

    pub(super) fn sound_view(&self) -> View<Message> {
        let Some((volume, silent)) = self.center.volume() else {
            return slider_tile(super::controls::CARD_TILES, Vec::new());
        };
        let audio = self.center.services.audio.as_ref();
        let outputs: Vec<(String, String)> = bus::cached(audio, "Outputs").unwrap_or_default();
        // The page of the outputs has each app's volume too.
        let more = (outputs.len() > 1 || !self.playing().is_empty()).then(|| {
            slider_button(
                "go-next-symbolic",
                tr!("sound-output"),
                Event::Open(Page::Outputs),
            )
        });
        let mut rows = vec![self.output_level(volume, silent, more)];
        let recording: Vec<String> =
            bus::cached(self.center.services.privacy.as_ref(), "Recording").unwrap_or_default();
        if bus::flag(audio, "HasInput") && !recording.is_empty() {
            let inputs: Vec<(String, String)> = bus::cached(audio, "Inputs").unwrap_or_default();
            let more = (inputs.len() > 1).then(|| {
                slider_button(
                    "go-next-symbolic",
                    tr!("sound-input"),
                    Event::Open(Page::Inputs),
                )
            });
            rows.push(self.input_level(more));
        }
        slider_tile(super::controls::CARD_TILES, rows)
    }

    fn output_parts(&self, volume: f64, silent: bool) -> (View<Message>, String, f64, f64) {
        output_parts_of(
            self.center.services.audio.as_ref(),
            volume,
            silent,
            Self::top_volume(),
            &|slider, value| self.slid(slider, value),
        )
    }

    fn input_parts(&self) -> (View<Message>, String, f64, f64) {
        input_parts_of(self.center.services.audio.as_ref(), &|slider, value| {
            self.slid(slider, value)
        })
    }

    pub(super) fn output_level(
        &self,
        volume: f64,
        silent: bool,
        more: Option<View<Message>>,
    ) -> View<Message> {
        let (mute, name, shown, top) = self.output_parts(volume, silent);
        Self::level(Slider::Volume, (mute, name), more, (shown, top))
    }

    pub(super) fn input_level(&self, more: Option<View<Message>>) -> View<Message> {
        let (mute, name, shown, top) = self.input_parts();
        Self::level(Slider::Input, (mute, name), more, (shown, top))
    }

    fn playing(&self) -> Vec<Playing> {
        bus::cached(self.center.services.audio.as_ref(), "Streams").unwrap_or_default()
    }

    pub(super) fn app_levels(&self, compact: bool) -> Vec<View<Message>> {
        let installed = crate::apps::installed();
        app_level_rows(
            self.playing(),
            &installed,
            compact,
            Self::top_volume(),
            |slider, value| self.slid(slider, value),
        )
    }

    pub(super) fn devices_page(&self, style: &Style, inputs: bool) -> View<Message> {
        let title = if inputs {
            tr!("sound-input")
        } else {
            tr!("sound-output")
        };
        let mut choices = self.device_choices(style, inputs, false);
        if !inputs {
            choices.extend(self.app_levels(false));
        }
        page(&title, None, Some(Message::Center(Event::Back)), choices)
    }

    pub(in crate::bar) fn volume_applet_view(
        &self,
        style: &Style,
        surface: BarSurface,
        spot: &Spot,
    ) -> Option<View<Message>> {
        let (level, silent) = self.center.volume()?;
        let button = self
            .button(
                surface,
                spot,
                status_symbol(volume_icon(level, silent), silent),
                ICON_SIDES,
            )
            .tooltip(tr!("volume"))
            .on_wheel(|_, dy| Message::Center(Event::Wheel(Slider::Volume, dy)));
        Some(self.opening(style, spot, button, || {
            self.volume_card(style, &spot.output, level, silent)
        }))
    }

    fn volume_card(&self, style: &Style, output: &str, level: f64, silent: bool) -> View<Message> {
        let content = volume_card_content(
            &self.center.services,
            style,
            (level, silent, Self::top_volume()),
            |slider, value| self.slid(slider, value),
            self.app_levels(true),
        );
        self.status_card(output, STATUS_CARD_WIDTH, content)
    }

    pub(super) fn device_choices(
        &self,
        style: &Style,
        inputs: bool,
        compact: bool,
    ) -> Vec<View<Message>> {
        device_choices_of(self.center.services.audio.as_ref(), style, inputs, compact)
    }

    fn call_audio(&self, method: &'static str, body: impl Serialize + DynamicType + 'static) {
        if let Some(queue) = &self.center.audio_queue {
            queue.call(method, body);
        }
    }

    pub(super) fn slide(&mut self, slider: Slider, value: f64, held: bool) {
        let now = Instant::now();
        match self
            .center
            .slider_pace
            .submit(slider.clone(), value, held, now)
        {
            PaceAction::SendNow(sent) => {
                self.set_slider(&slider, sent);
            }
            PaceAction::Defer(after) => {
                if self.center.slider_flush.is_none() {
                    self.center.slider_flush = Some(
                        self.sender
                            .after(after, Message::Center(Event::SliderFlush)),
                    );
                }
            }
            PaceAction::Skip => {}
        }
        self.center.held = Some(HeldSlider::new(slider, value, held, now));
        self.center.held_settle = (!held).then(|| {
            self.sender
                .after(SLID_KEPT, Message::Center(Event::SliderSettled))
        });
    }

    pub(super) fn flush_sliders(&mut self) {
        self.center.slider_flush = None;
        let (ready, next) = self.center.slider_pace.flush_due(Instant::now());
        for (slider, value) in ready {
            self.set_slider(&slider, value);
        }
        if let Some(after) = next {
            self.center.slider_flush = Some(
                self.sender
                    .after(after, Message::Center(Event::SliderFlush)),
            );
        }
    }

    pub(super) fn slider_settled(&mut self) {
        if self
            .center
            .held
            .as_ref()
            .is_some_and(|held| held.settled(Instant::now()))
        {
            self.center.held = None;
            self.center.held_settle = None;
        }
    }

    fn clear_held(&mut self, matches: impl FnOnce(&Slider) -> bool) {
        if self
            .center
            .held
            .as_ref()
            .is_some_and(|held| matches(held.slider()))
        {
            self.center.held = None;
            self.center.held_settle = None;
        }
    }

    pub(super) fn osd_slid(&mut self, sets: Sets, value: f64, held: bool) {
        match sets {
            Sets::Volume => {
                self.slide(Slider::Volume, value, held);
                self.center
                    .osd
                    .set_icon(Sets::Volume, volume_icon(value, value <= 0.0));
            }
            Sets::Brightness => {
                self.slide(Slider::Brightness, value, held);
            }
        }
    }

    pub(super) fn wheel(&mut self, slider: &Slider, notches: f32) {
        let services = &self.center.services;
        let step = -f64::from(notches) * STEP;
        let (current, top) = match slider {
            Slider::Brightness => {
                if let Some(backlight) = &services.backlight {
                    backlight.call("StepBrightness", (step,));
                }
                self.clear_held(|held| held == slider);
                return;
            }
            Slider::Display(name) => {
                if let Some(backlight) = &services.backlight {
                    backlight.call("StepDisplayBrightness", (name.clone(), step));
                }
                self.clear_held(|held| held == slider);
                return;
            }
            Slider::Volume => (
                bus::level(services.audio.as_ref(), "Volume"),
                Self::top_volume(),
            ),
            Slider::Input => (bus::level(services.audio.as_ref(), "InputVolume"), 1.0),
            Slider::App(id) => {
                let playing = self.playing();
                let found = playing.iter().find(|playing| playing.0 == *id);
                (found.map_or(0.0, |playing| playing.4), Self::top_volume())
            }
            Slider::Peak(name) => {
                let peaks = self.peaks();
                let level = peaks.iter().find(|(peaked, _)| peaked == name);
                (level.map_or(0.0, |(_, level)| *level), 1.0)
            }
        };
        let from = self.slid(slider, current);
        let value = (from + step).clamp(0.0, top.max(from));
        self.clear_held(|held| held == slider);
        self.center.slider_pace.clear(slider);
        self.set_slider(slider, value);
    }

    fn set_slider(&self, slider: &Slider, value: f64) {
        let backlight = self.center.services.backlight.as_ref();
        match slider {
            Slider::Brightness => {
                if let Some(backlight) = backlight {
                    backlight.call("SetBrightness", (value,));
                }
            }
            Slider::Display(name) => {
                if let Some(backlight) = backlight {
                    backlight.call("SetDisplayBrightness", (name.clone(), value));
                }
            }
            Slider::Volume | Slider::Input => {
                let method = if *slider == Slider::Volume {
                    "SetVolume"
                } else {
                    "SetInputVolume"
                };
                self.call_audio(method, (value,));
            }
            Slider::App(id) => {
                self.call_audio("SetStreamVolume", (*id, value));
            }
            Slider::Peak(name) => {
                if let Some(hdr) = &self.center.hdr {
                    hdr.set_peak(name, value);
                }
            }
        }
    }

    pub(in crate::bar) fn toggle_mute(&mut self, input: bool) {
        let target = if input { Slider::Input } else { Slider::Volume };
        self.clear_held(|held| *held == target);
        self.center.slider_pace.clear(&target);
        if let Some(audio) = &self.center.services.audio {
            let property = if input { "InputMuted" } else { "Muted" };
            let method = if input { "SetInputMuted" } else { "SetMuted" };
            let muted = bus::flag(Some(audio), property);
            self.call_audio(method, (!muted,));
        }
    }

    pub(super) fn choose_device(&mut self, name: &str, input: bool) {
        let target = if input { Slider::Input } else { Slider::Volume };
        self.clear_held(|held| *held == target);
        self.center.slider_pace.clear(&target);
        if self.center.services.audio.is_some() {
            let method = if input {
                "SetDefaultInput"
            } else {
                "SetDefaultOutput"
            };
            self.call_audio(method, (name.to_owned(),));
        }
    }

    pub(in crate::bar) fn center_open(&self) -> bool {
        self.open
            .as_ref()
            .is_some_and(|open| meridian_applets::kind(&open.instance) == "control-center")
    }

    pub(in crate::bar) fn volume_open(&self) -> bool {
        self.open
            .as_ref()
            .is_some_and(|open| meridian_applets::kind(&open.instance) == "volume")
    }

    pub(in crate::bar) fn show_level(&self, icon: &str, level: f64, top: f64) {
        if !self.center_open() {
            self.center
                .osd
                .show(icon, Some((level, top, Sets::Brightness)));
        }
    }

    fn show_volume(&mut self, level: f64, silent: bool, top: f64) {
        if self.center_open() || self.volume_open() {
            return;
        }
        self.center
            .osd
            .show(volume_icon(level, silent), Some((level, top, Sets::Volume)));
    }

    pub(in crate::bar) fn run_key(&mut self, action: &str) {
        if let Some(method) = media_method_for_key(
            action,
            bus::flag(self.center.services.audio.as_ref(), "SuppressAvrcpPlay"),
            self.shell.media.has_playing(),
        ) {
            self.shell.media.call(method);
            return;
        }
        match action {
            "volume-up" => self.step_volume(Self::key_volume_step()),
            "volume-down" => self.step_volume(-Self::key_volume_step()),
            "volume-mute" => self.key_mute(),
            "mic-mute" => self.key_input_mute(),
            "brightness-up" => self.step_brightness(STEP),
            "brightness-down" => self.step_brightness(-STEP),
            _ => {}
        }
    }

    fn key_volume_step() -> f64 {
        f64::from(config::get::<groups::Sound>().volume_step) / 100.0
    }

    fn key_mute(&mut self) {
        self.clear_held(|held| *held == Slider::Volume);
        self.center.slider_pace.clear(&Slider::Volume);
        let Some(audio) = self
            .center
            .services
            .audio
            .as_ref()
            .filter(|audio| bus::owned(Some(audio)))
        else {
            return;
        };
        let muted = !bus::flag(Some(audio), "Muted");
        let level = bus::level(Some(audio), "Volume");
        self.call_audio("SetMuted", (muted,));
        self.show_volume(
            if muted { 0.0 } else { level },
            muted || level <= 0.0,
            Self::top_volume().max(level),
        );
    }

    fn key_input_mute(&mut self) {
        self.clear_held(|held| *held == Slider::Input);
        self.center.slider_pace.clear(&Slider::Input);
        let Some(audio) = self
            .center
            .services
            .audio
            .as_ref()
            .filter(|audio| bus::owned(Some(audio)) && bus::flag(Some(audio), "HasInput"))
        else {
            return;
        };
        let muted = !bus::flag(Some(audio), "InputMuted");
        self.call_audio("SetInputMuted", (muted,));
        self.center.osd.show(
            if muted {
                "microphone-disabled-symbolic"
            } else {
                "audio-input-microphone-symbolic"
            },
            None,
        );
    }

    fn step_volume(&mut self, step: f64) {
        let top = Self::top_volume();
        let Some(audio) = self
            .center
            .services
            .audio
            .clone()
            .filter(|audio| bus::owned(Some(audio)) && bus::flag(Some(audio), "Available"))
        else {
            return;
        };
        let current = self.slid(&Slider::Volume, bus::level(Some(&audio), "Volume"));
        self.clear_held(|held| *held == Slider::Volume);
        self.center.slider_pace.clear(&Slider::Volume);
        let now = Instant::now();
        let level = self.center.key_volume.stepped(now, current, step, top);
        self.call_audio("SetVolume", (level,));
        // After the volume set, so that it is heard at the new volume.
        if self.center.key_sound.should_play(now) {
            self.call_audio("PlayIfQuiet", ("audio-volume-change",));
        }
        self.show_volume(level, level <= 0.0, top.max(level));
    }

    fn step_brightness(&mut self, step: f64) {
        self.clear_held(|held| matches!(held, Slider::Brightness | Slider::Display(_)));
        let Some(backlight) = self.center.services.backlight.clone().filter(|backlight| {
            bus::owned(Some(backlight)) && bus::flag(Some(backlight), "Available")
        }) else {
            return;
        };
        let osd = (!self.center_open()).then(|| Rc::clone(&self.center.osd));
        meridian_loop::spawn(async move {
            match backlight.ask::<(f64,)>("StepBrightness", &(step,)).await {
                Ok((level,)) => {
                    if let Some(osd) = osd {
                        osd.show(
                            "display-brightness-symbolic",
                            Some((level, 1.0, Sets::Brightness)),
                        );
                    }
                }
                Err(error) => tracing::warn!("the brightness was not stepped: {error}"),
            }
        });
    }
}

fn media_method_for_key(
    action: &str,
    suppress_avrcp_play: bool,
    any_playing: bool,
) -> Option<&'static str> {
    match action {
        "play-pause" => Some("PlayPause"),
        "avrcp-play" if !suppress_avrcp_play => Some("PlayPause"),
        "avrcp-play" => any_playing.then_some("Pause"),
        "media-pause" => Some("Pause"),
        "media-stop" => Some("Stop"),
        "next-track" => Some("Next"),
        "previous-track" => Some("Previous"),
        _ => None,
    }
}

fn brightness_rows(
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

fn device_choices_of(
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
        })
        .collect()
}

fn output_parts_of(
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

fn input_parts_of(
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
    services: &super::Services,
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
        list.push(section_heading(&tr!("sound-output"), None, true));
        list.extend(outputs);
    }
    if has_input {
        let inputs = device_choices_of(audio, style, true, true);
        if !inputs.is_empty() {
            list.push(section_heading(&tr!("sound-input"), None, true));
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
        .map(|(id, name, icon_name, app_id, volume, ..)| {
            let entry = meridian_desktop::apps::match_stream(installed, &app_id, &name);
            let display_name = meridian_desktop::apps::stream_label(entry, &name);
            let face = app_face_of(entry, &icon_name, icon_size);
            let slider = Slider::App(id);
            let value = slid(&slider, volume);
            let ceiling = top.max(volume).max(value);
            if compact {
                Bars::compact_app_level(slider, face, display_name, (value, ceiling))
            } else {
                let face = overlay![face.align(Align::Center, Align::Center)];
                Bars::level(slider, (face.into(), display_name), None, (value, ceiling))
            }
            .key(("app", id))
        });
    std::iter::once(section_heading(&tr!("apps"), None, compact))
        .chain(rows)
        .collect()
}

pub(super) fn slider_tile(tiles: Tiles, levels: Vec<View<Message>>) -> View<Message> {
    if levels.is_empty() {
        return overlay![]
            .min_size(0.0, tiles.height)
            .radius_within(super::CARD_RADIUS, super::CARD_PADDING.left)
            .control(true)
            .into();
    }
    column(levels).spacing(tiles.spacing).into()
}

fn knob_slider(slider: Slider, name: String, (value, top): (f64, f64)) -> View<Message> {
    volume_slider(value as f32, top as f32, 0.0, move |value, held| {
        Message::Center(Event::Slide(slider.clone(), f64::from(value), held))
    })
    .accessible_name(name)
    .align(Align::Fill, Align::Center)
}

fn percent_text(value: f64) -> String {
    let shown = if value.is_finite() { value } else { 0.0 };
    super::percent(shown * 100.0)
}

pub(super) fn slider_button(name: &str, tooltip: String, pressed: Event) -> View<Message> {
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

#[cfg(test)]
mod tests;
