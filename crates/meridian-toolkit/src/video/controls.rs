use std::{
    rc::{Rc, Weak},
    time::Duration,
};

use meridian_motion::Spring;
use meridian_text::Font;

use super::{
    AudioTrackInfo, QualityInfo, SubtitleTrackInfo, VideoEvent, VideoPlayerInner, VideoState,
};
use crate::{
    MenuItem, Side, View,
    access::Role,
    button::{button, icon_button},
    controls::slider,
    i18n::tr,
    menu::menu,
    view::{
        Align, Insets, Widget, WidgetAccess, WidgetInput, WidgetLayout, WidgetLook, WidgetMotion,
        first_fitting, icon, label, spinner,
    },
};

const SEEK_BAR_MIN_WIDTH: f32 = 120.0;
const SEEK_BAR_NARROW_MIN_WIDTH: f32 = 72.0;
const VOLUME_SLIDER_WIDTH: f32 = 64.0;
const CENTER_PLAY_SIZE: f32 = 56.0;
const CENTER_PLAY_ICON: f32 = 28.0;
const SPEED_PRESETS: &[f32] = &[0.5, 0.75, 1.0, 1.25, 1.5, 2.0];
pub(super) const CONTROLS_HIDE_DELAY: Duration = Duration::from_secs(3);

pub(super) struct ControlsAutoHide {
    pub(super) hidden: bool,
    pub(super) touch_overlay: bool,
    pub(super) hovered: bool,
    pub(super) focused: bool,
    pub(super) scrubbing: bool,
    pub(super) open_popovers: usize,
    pub(super) mounts: usize,
    pub(super) external_hold: bool,
    pub(super) timer: Option<meridian_loop::Source>,
    pub(super) delay: Duration,
}

impl ControlsAutoHide {
    pub(super) fn new() -> Self {
        Self {
            hidden: false,
            touch_overlay: false,
            hovered: false,
            focused: false,
            scrubbing: false,
            open_popovers: 0,
            mounts: 0,
            external_hold: false,
            timer: None,
            delay: CONTROLS_HIDE_DELAY,
        }
    }

    pub(super) fn can_auto_hide(state: &VideoState) -> bool {
        state.playing && !state.ended && !state.buffering && state.error.is_none()
    }

    pub(super) fn is_held(&self) -> bool {
        self.hovered
            || self.focused
            || self.scrubbing
            || self.open_popovers > 0
            || self.external_hold
    }

    pub(super) fn cancel(&mut self) {
        self.timer = None;
    }

    pub(super) fn reset_on_unmount(&mut self) {
        self.timer = None;
        self.hovered = false;
        self.focused = false;
        self.scrubbing = false;
        self.open_popovers = 0;
        self.touch_overlay = false;
        self.hidden = false;
    }
}

struct PopoverHold {
    inner: Weak<VideoPlayerInner>,
}

impl PopoverHold {
    fn acquire(inner: &Rc<VideoPlayerInner>) -> Self {
        inner.update_controls_hold(|c| c.open_popovers += 1);
        Self {
            inner: Rc::downgrade(inner),
        }
    }
}

impl PartialEq for PopoverHold {
    fn eq(&self, other: &Self) -> bool {
        self.inner.ptr_eq(&other.inner)
    }
}

impl Drop for PopoverHold {
    fn drop(&mut self) {
        if let Some(inner) = self.inner.upgrade() {
            inner.update_controls_hold(|c| c.open_popovers = c.open_popovers.saturating_sub(1));
        }
    }
}

fn wrap_popover_hold<M: 'static>(
    hold: Option<&Weak<VideoPlayerInner>>,
    content: View<M>,
) -> View<M> {
    let Some(inner) = hold.and_then(Weak::upgrade) else {
        return content;
    };
    let guard = crate::view::memo(PopoverHold::acquire(&inner), |_| crate::empty())
        .key("video-popover-hold");
    crate::overlay![content, guard].into()
}

#[track_caller]
#[cfg(test)]
pub(super) fn controls_view<M: Clone + 'static>(
    state: &VideoState,
    map: impl Fn(VideoEvent) -> M + 'static,
) -> View<M> {
    controls_view_held(state, map, None)
}

#[track_caller]
pub(super) fn controls_view_held<M: Clone + 'static>(
    state: &VideoState,
    map: impl Fn(VideoEvent) -> M + 'static,
    hold: Option<&Rc<VideoPlayerInner>>,
) -> View<M> {
    let map: Rc<dyn Fn(VideoEvent) -> M> = Rc::new(map);
    let hold = hold.map(Rc::downgrade);
    let wide = build_bar(state, &map, hold.as_ref(), false);
    let narrow = build_bar(state, &map, hold.as_ref(), true);
    let bar = first_fitting([wide, narrow]);
    let metrics = crate::density::density_metrics();
    let bar_height = metrics.small_button.max(metrics.slider_height) + 12.0;
    let mut view = View::from(crate::overlay![bar])
        .styled(|look, style| {
            crate::view::widget::material::app_part(
                look,
                style,
                meridian_style::Tier::Bar,
                style.floating,
            );
        })
        .radius(meridian_style::control_radius(bar_height))
        .input_region();
    view.look_mut().glass_scope = Some(crate::view::GlassScope::Dark);
    view
}

#[track_caller]
pub(super) fn center_play_button<M: Clone + 'static>(
    state: &VideoState,
    map: &Rc<dyn Fn(VideoEvent) -> M>,
) -> View<M> {
    let (icon_name, name) = if state.playing {
        ("media-playback-pause-symbolic", tr!("pause"))
    } else if state.ended {
        ("view-refresh-symbolic", tr!("replay"))
    } else {
        ("media-playback-start-symbolic", tr!("play"))
    };
    let mut view = View::from(
        crate::overlay![icon(icon_name, CENTER_PLAY_ICON).align(Align::Center, Align::Center)]
            .min_size(CENTER_PLAY_SIZE, CENTER_PLAY_SIZE)
            .max_width(CENTER_PLAY_SIZE)
            .max_height(CENTER_PLAY_SIZE)
            .align(Align::Center, Align::Center),
    )
    .styled(|look, style| {
        crate::view::widget::material::app_part(
            look,
            style,
            meridian_style::Tier::Bar,
            style.floating,
        );
    })
    .radius(CENTER_PLAY_SIZE / 2.0)
    .role(Role::Button)
    .accessible_name(name)
    .on_press(map(VideoEvent::TogglePlay))
    .fade_transition(Spring::QUICK)
    .input_region()
    .key("video-center-play");
    view.look_mut().glass_scope = Some(crate::view::GlassScope::Dark);
    view
}

#[track_caller]
fn build_bar<M: Clone + 'static>(
    state: &VideoState,
    map: &Rc<dyn Fn(VideoEvent) -> M>,
    hold: Option<&Weak<VideoPlayerInner>>,
    narrow: bool,
) -> View<M> {
    let play_btn = play_button(state, map);
    let busy = state.buffering.then(|| {
        spinner()
            .accessible_name(tr!("buffering"))
            .align(Align::Center, Align::Center)
            .key("buffering")
    });
    let elapsed = time_label(state.position, "elapsed");
    let seek_bar = seek_slider(state, map, narrow);
    let total = time_label(state.duration, "duration");
    let mute_btn = state.has_audio.then(|| mute_button(state, map));
    let vol_slider = (state.has_audio && !narrow).then(|| volume_slider(state, map));
    let speed_btn = speed_popover(state.rate, map, hold);
    let audio_btn = (state.audio_tracks.len() > 1)
        .then(|| audio_track_popover(&state.audio_tracks, state.active_audio_track, map, hold));
    let sub_btn = (!state.subtitle_tracks.is_empty()).then(|| {
        subtitle_popover(
            &state.subtitle_tracks,
            state.active_subtitle_track,
            map,
            hold,
        )
    });
    let quality_btn = (state.qualities.len() > 1)
        .then(|| quality_popover(&state.qualities, state.active_quality, map, hold));

    crate::row![
        play_btn,
        ..busy,
        elapsed,
        seek_bar,
        total,
        ..mute_btn,
        ..vol_slider,
        speed_btn,
        ..audio_btn,
        ..sub_btn,
        ..quality_btn,
    ]
    .spacing(if narrow { 6.0 } else { 8.0 })
    .align(Align::Fill, Align::Center)
    .margin(Insets::xy(12.0, 6.0))
    .into()
}

#[track_caller]
fn play_button<M: Clone + 'static>(
    state: &VideoState,
    map: &Rc<dyn Fn(VideoEvent) -> M>,
) -> View<M> {
    let (icon, name) = if state.playing {
        ("media-playback-pause-symbolic", tr!("pause"))
    } else if state.ended {
        ("view-refresh-symbolic", tr!("replay"))
    } else {
        ("media-playback-start-symbolic", tr!("play"))
    };
    icon_button(icon, name)
        .flat()
        .small()
        .on_glass()
        .on_press(map(VideoEvent::TogglePlay))
        .key("play")
        .into()
}

#[track_caller]
fn time_label<M>(duration: Duration, key: &'static str) -> View<M> {
    label(format_time(duration))
        .font(Font::SMALL.tabular())
        .align(Align::Center, Align::Center)
        .key(key)
        .into()
}

#[track_caller]
fn seek_slider<M: Clone + 'static>(
    state: &VideoState,
    map: &Rc<dyn Fn(VideoEvent) -> M>,
    narrow: bool,
) -> View<M> {
    let total_ms = state.duration.as_millis() as f32;
    let fraction = if total_ms > 0.0 {
        (state.position.as_millis() as f32 / total_ms).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let seek_map = Rc::clone(map);
    let seek_duration = state.duration;
    let min_w = if narrow {
        SEEK_BAR_NARROW_MIN_WIDTH
    } else {
        SEEK_BAR_MIN_WIDTH
    };
    slider(fraction, move |share, held| {
        let target = Duration::from_secs_f64(seek_duration.as_secs_f64() * f64::from(share));
        if held {
            seek_map(VideoEvent::Scrub(target))
        } else {
            seek_map(VideoEvent::Seek(target))
        }
    })
    .accessible_name(tr!("seek"))
    .min_width(min_w)
    .expand_width()
}

#[track_caller]
fn mute_button<M: Clone + 'static>(
    state: &VideoState,
    map: &Rc<dyn Fn(VideoEvent) -> M>,
) -> View<M> {
    let icon_name = if state.muted || state.volume <= 0.001 {
        "audio-volume-muted-symbolic"
    } else if state.volume < 0.34 {
        "audio-volume-low-symbolic"
    } else if state.volume < 0.67 {
        "audio-volume-medium-symbolic"
    } else {
        "audio-volume-high-symbolic"
    };
    let label_text = if state.muted {
        tr!("unmute")
    } else {
        tr!("mute")
    };
    icon_button(icon_name, label_text)
        .flat()
        .small()
        .on_glass()
        .on_press(map(VideoEvent::ToggleMute))
        .key("mute")
        .into()
}

#[track_caller]
fn volume_slider<M: Clone + 'static>(
    state: &VideoState,
    map: &Rc<dyn Fn(VideoEvent) -> M>,
) -> View<M> {
    let level = if state.muted {
        0.0
    } else {
        state.volume.clamp(0.0, 1.0)
    };
    let vol_map = Rc::clone(map);
    slider(level, move |share, _| vol_map(VideoEvent::SetVolume(share)))
        .accessible_name(tr!("volume"))
        .min_width(VOLUME_SLIDER_WIDTH)
        .clamp(VOLUME_SLIDER_WIDTH, VOLUME_SLIDER_WIDTH)
        .key("volume")
}

#[track_caller]
fn speed_popover<M: Clone + 'static>(
    rate: f32,
    map: &Rc<dyn Fn(VideoEvent) -> M>,
    hold: Option<&Weak<VideoPlayerInner>>,
) -> View<M> {
    let speed_map = Rc::clone(map);
    let hold = hold.cloned();
    button(format_rate(rate))
        .flat()
        .small()
        .on_glass()
        .accessible_name(tr!("playback-speed"))
        .tooltip(tr!("playback-speed"))
        .popover_on_press_lazy(
            Side::Top,
            move || {
                let items: Vec<MenuItem<M>> = SPEED_PRESETS
                    .iter()
                    .map(|&preset| {
                        MenuItem::new(format_rate(preset), speed_map(VideoEvent::SetRate(preset)))
                            .checked((rate - preset).abs() < 0.01)
                    })
                    .collect();
                wrap_popover_hold(hold.as_ref(), menu([items]))
            },
            None,
        )
        .key("speed")
        .into()
}

#[track_caller]
fn audio_track_popover<M: Clone + 'static>(
    tracks: &[AudioTrackInfo],
    active: Option<usize>,
    map: &Rc<dyn Fn(VideoEvent) -> M>,
    hold: Option<&Weak<VideoPlayerInner>>,
) -> View<M> {
    let tracks = tracks.to_vec();
    let track_map = Rc::clone(map);
    let hold = hold.cloned();
    icon_button("audio-x-generic-symbolic", tr!("audio-track"))
        .flat()
        .small()
        .on_glass()
        .popover_on_press_lazy(
            Side::Top,
            move || {
                let items: Vec<MenuItem<M>> = tracks
                    .iter()
                    .map(|track| {
                        MenuItem::new(
                            track.label.clone(),
                            track_map(VideoEvent::SelectAudioTrack(track.index)),
                        )
                        .checked(active == Some(track.index))
                    })
                    .collect();
                wrap_popover_hold(hold.as_ref(), menu([items]))
            },
            None,
        )
        .key("audio-tracks")
        .into()
}

#[track_caller]
fn subtitle_popover<M: Clone + 'static>(
    tracks: &[SubtitleTrackInfo],
    active: Option<usize>,
    map: &Rc<dyn Fn(VideoEvent) -> M>,
    hold: Option<&Weak<VideoPlayerInner>>,
) -> View<M> {
    let tracks = tracks.to_vec();
    let sub_map = Rc::clone(map);
    let hold = hold.cloned();
    icon_button("insert-text-symbolic", tr!("subtitles"))
        .flat()
        .small()
        .on_glass()
        .popover_on_press_lazy(
            Side::Top,
            move || {
                let mut items = Vec::with_capacity(tracks.len() + 1);
                items.push(
                    MenuItem::new(
                        tr!("subtitles-off"),
                        sub_map(VideoEvent::SelectSubtitleTrack(None)),
                    )
                    .checked(active.is_none()),
                );
                for track in &tracks {
                    items.push(
                        MenuItem::new(
                            track.label.clone(),
                            sub_map(VideoEvent::SelectSubtitleTrack(Some(track.index))),
                        )
                        .checked(active == Some(track.index)),
                    );
                }
                wrap_popover_hold(hold.as_ref(), menu([items]))
            },
            None,
        )
        .key("subtitle-tracks")
        .into()
}

#[track_caller]
fn quality_popover<M: Clone + 'static>(
    qualities: &[QualityInfo],
    active: Option<usize>,
    map: &Rc<dyn Fn(VideoEvent) -> M>,
    hold: Option<&Weak<VideoPlayerInner>>,
) -> View<M> {
    let qualities = qualities.to_vec();
    let quality_map = Rc::clone(map);
    let hold = hold.cloned();
    icon_button("emblem-system-symbolic", tr!("quality"))
        .flat()
        .small()
        .on_glass()
        .popover_on_press_lazy(
            Side::Top,
            move || {
                let items: Vec<MenuItem<M>> = qualities
                    .iter()
                    .map(|opt| {
                        MenuItem::new(
                            opt.label.clone(),
                            quality_map(VideoEvent::SelectQuality(opt.index)),
                        )
                        .checked(active == Some(opt.index))
                    })
                    .collect();
                wrap_popover_hold(hold.as_ref(), menu([items]))
            },
            None,
        )
        .key("quality")
        .into()
}

pub(super) fn format_rate(rate: f32) -> String {
    let rounded = (rate * 100.0).round() as i32;
    if rounded % 100 == 0 {
        format!("{}x", rounded / 100)
    } else if rounded % 10 == 0 {
        format!("{rate:.1}x")
    } else {
        format!("{rate:.2}x")
    }
}

pub(super) fn format_time(duration: Duration) -> String {
    let total_secs = duration.as_secs();
    let hours = total_secs / 3600;
    let minutes = (total_secs % 3600) / 60;
    let seconds = total_secs % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

#[cfg(test)]
mod tests;
