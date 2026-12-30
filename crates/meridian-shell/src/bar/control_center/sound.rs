//! The brightness and the volume: their sliders on the card, one for every
//! display while they are not kept at the same brightness; the output and
//! the input chosen from pages of their own, each app's volume under the
//! outputs; and the keys that set them, shown on the OSD while the card is
//! closed.

mod views;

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
    Align, Font, Insets, View, WidgetAccess, WidgetInput, WidgetLayout, WidgetLook, label,
    level_slider, overlay, row, style::Style,
};
use serde::Serialize;
use zbus::DynamicType;

use self::views::{
    app_level_rows, brightness_rows, device_choices_of, input_parts_of, knob_slider,
    output_parts_of, percent_text, volume_card_content,
};
pub(super) use self::views::{slider_button, slider_tile};
use super::{Event, Page, parts::page, view::STATUS_CARD_WIDTH};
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
const COMPACT_APP_MUTE: f32 = 22.0;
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
    bottom: 6.0,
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
        levels: (f64, f64),
        muted: bool,
    ) -> View<Message> {
        views::compact_app_level_view(slider, face, name, levels, muted)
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
        Some(self.opening_card(style, spot, button, || {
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

    pub(super) fn toggle_app_mute(&mut self, id: u32, muted: bool) {
        let target = Slider::App(id);
        self.clear_held(|held| *held == target);
        self.center.slider_pace.clear(&target);
        if self.center.services.audio.is_some() {
            self.call_audio("SetStreamMuted", (id, muted));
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

#[cfg(test)]
mod tests;
