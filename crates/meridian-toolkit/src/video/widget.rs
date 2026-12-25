//! Complete `video_player` widget and auto-hiding transport controls orchestration.

use std::{
    cell::Cell,
    rc::{Rc, Weak},
    time::Duration,
};

use meridian_motion::Spring;

use super::{VideoEvent, VideoPlayer, VideoPlayerInner, VideoState, controls, subtitles};
use crate::{
    View,
    i18n::tr,
    view::{
        Align, Insets, PointerEvent, Widget, WidgetAccess, WidgetInput, WidgetLayout, WidgetMotion,
    },
};

pub(super) const KEYBOARD_SEEK_STEP: Duration = Duration::from_secs(5);
const KEYBOARD_VOLUME_STEP: f32 = 0.05;

impl VideoPlayerInner {
    pub(super) fn show_controls_and_cancel(&self) {
        let was_hidden = {
            let mut controls = self.controls.borrow_mut();
            let was_hidden = controls.hidden;
            controls.hidden = false;
            controls.scrubbing = false;
            controls.cancel();
            was_hidden
        };
        if was_hidden {
            self.shared.signal();
        }
    }

    pub(super) fn note_controls_activity(self: &Rc<Self>) {
        let was_hidden = {
            let mut controls = self.controls.borrow_mut();
            let was_hidden = controls.hidden;
            controls.hidden = false;
            controls.cancel();
            if !controls.is_held() && controls::ControlsAutoHide::can_auto_hide(&self.state()) {
                let delay = controls.delay;
                controls.timer = Some(arm_controls_hide_timer(self, delay));
            }
            was_hidden
        };
        if was_hidden {
            self.shared.signal();
        }
    }

    pub(super) fn update_controls_hold(
        self: &Rc<Self>,
        update: impl FnOnce(&mut controls::ControlsAutoHide),
    ) {
        let revealed = {
            let mut controls = self.controls.borrow_mut();
            let was_hidden = controls.hidden;
            let was_held = controls.is_held();
            update(&mut controls);
            if controls.is_held() {
                controls.hidden = false;
                controls.cancel();
            } else if (was_held || controls.timer.is_none())
                && !controls.hidden
                && controls::ControlsAutoHide::can_auto_hide(&self.state())
            {
                let delay = controls.delay;
                controls.timer = Some(arm_controls_hide_timer(self, delay));
            }
            was_hidden && !controls.hidden
        };
        if revealed {
            self.shared.signal();
        }
    }

    pub(super) fn sync_controls_visibility(self: &Rc<Self>, state: &VideoState) -> bool {
        let mut controls = self.controls.borrow_mut();
        if !controls::ControlsAutoHide::can_auto_hide(state) || controls.is_held() {
            controls.hidden = false;
            controls.cancel();
            return true;
        }
        if !controls.hidden && controls.timer.is_none() {
            let delay = controls.delay;
            controls.timer = Some(arm_controls_hide_timer(self, delay));
        }
        !controls.hidden
    }
}

fn arm_controls_hide_timer(inner: &Rc<VideoPlayerInner>, delay: Duration) -> meridian_loop::Source {
    let weak = Rc::downgrade(inner);
    meridian_loop::after(delay, move || {
        let Some(inner) = weak.upgrade() else {
            return;
        };
        let hid = {
            let mut controls = inner.controls.borrow_mut();
            controls.timer = None;
            if controls.is_held() || !controls::ControlsAutoHide::can_auto_hide(&inner.state()) {
                false
            } else if !controls.hidden {
                controls.hidden = true;
                true
            } else {
                false
            }
        };
        if hid {
            inner.shared.signal();
        }
    })
}

struct ControlsMount {
    inner: Weak<VideoPlayerInner>,
    armed: Cell<bool>,
}

impl PartialEq for ControlsMount {
    fn eq(&self, other: &Self) -> bool {
        self.inner.ptr_eq(&other.inner)
    }
}

impl Drop for ControlsMount {
    fn drop(&mut self) {
        if self.armed.get()
            && let Some(inner) = self.inner.upgrade()
        {
            inner.controls.borrow_mut().reset_on_unmount();
        }
    }
}

fn mount_controls_guard<M>(mount: &ControlsMount) -> View<M> {
    mount.armed.set(true);
    crate::empty()
}

#[track_caller]
fn auto_hide_controls<M: Clone + 'static>(
    inner: &Rc<VideoPlayerInner>,
    state: &VideoState,
    map: &Rc<dyn Fn(VideoEvent) -> M>,
) -> View<M> {
    // Keep the event mapper pure: controls_view evaluates it eagerly for button
    // messages on every rebuild, while VideoPlayer::apply records real activity.
    let controls_map = Rc::clone(map);
    let hover_inner = Rc::clone(inner);
    let focus_inner = Rc::clone(inner);
    let mut bar = controls::controls_view(state, move |event| controls_map(event))
        .align(Align::Fill, Align::End)
        .margin(Insets::all(12.0))
        .on_pointer_direct(move |event| {
            let hovered = !matches!(event, PointerEvent::Leave);
            hover_inner.update_controls_hold(|c| c.hovered = hovered);
            false
        })
        .fade_transition(Spring::QUICK)
        .key("video-controls");
    bar.run_mut().focus = Some(Rc::new(move |focused| {
        focus_inner.update_controls_hold(|c| c.focused = focused);
    }));
    bar
}

fn stage_name(inner: &VideoPlayerInner) -> String {
    let title = inner
        .metadata
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .0
        .title
        .clone();
    title
        .filter(|title| !title.is_empty())
        .or_else(|| (!inner.media_name.is_empty()).then(|| inner.media_name.clone()))
        .unwrap_or_else(|| tr!("video"))
}

/// Complete video player widget combining [`VideoPlayer::surface`], timed
/// subtitle cues, overlaid floating transport controls that auto-hide after
/// idle playback, and non-conflicting keyboard shortcuts (`Space` play/pause,
/// `m` mute, `Left`/`Right` seek ±5 s, `Up`/`Down` volume ±5%).
#[track_caller]
pub fn video_player<M: Clone + 'static>(
    player: &VideoPlayer,
    map: impl Fn(VideoEvent) -> M + 'static,
) -> View<M> {
    let state = player.state();
    let visible = player.0.sync_controls_visibility(&state);
    let map: Rc<dyn Fn(VideoEvent) -> M> = Rc::new(map);
    let back = state.position.saturating_sub(KEYBOARD_SEEK_STEP);
    let forward = if state.duration.is_zero() {
        state.position.saturating_add(KEYBOARD_SEEK_STEP)
    } else {
        state
            .position
            .saturating_add(KEYBOARD_SEEK_STEP)
            .min(state.duration)
    };
    let louder = (state.volume + KEYBOARD_VOLUME_STEP).clamp(0.0, 1.0);
    let quieter = (state.volume - KEYBOARD_VOLUME_STEP).clamp(0.0, 1.0);
    let mount_guard = crate::view::memo(
        ControlsMount {
            inner: Rc::downgrade(&player.0),
            armed: Cell::new(false),
        },
        mount_controls_guard,
    )
    .key("video-controls-mount");
    let controls = visible.then(|| auto_hide_controls(&player.0, &state, &map));
    let subs = subtitles::subtitle_overlay(&state.subtitle_lines);
    let pointer_inner = Rc::clone(&player.0);
    let touch_inner = Rc::clone(&player.0);
    let key_inner = Rc::clone(&player.0);
    let activate_inner = Rc::clone(&player.0);
    let mut surface = player.surface().accessible_name(stage_name(&player.0));
    surface
        .handlers_mut()
        .access
        .get_or_insert_with(Box::default)
        .activate = Some(Rc::new(move || {
        activate_inner.note_controls_activity();
    }));
    let mut view: View<M> = crate::overlay![surface, mount_guard, ..subs, ..controls]
        .expand()
        .on_pointer_direct(move |event| {
            if !matches!(event, PointerEvent::Leave) {
                pointer_inner.note_controls_activity();
            }
            false
        })
        .on_key_direct(move |keystroke| {
            if keystroke.pressed {
                key_inner.note_controls_activity();
            }
            false
        })
        .shortcut("Space", map(VideoEvent::TogglePlay))
        .shortcut("m", map(VideoEvent::ToggleMute))
        .shortcut("Left", map(VideoEvent::Seek(back)))
        .shortcut("Right", map(VideoEvent::Seek(forward)))
        .into();
    view.run_mut().touch_activity = Some(Rc::new(move || {
        touch_inner.note_controls_activity();
    }));
    if state.has_audio {
        view.shortcut("Up", map(VideoEvent::SetVolume(louder)))
            .shortcut("Down", map(VideoEvent::SetVolume(quieter)))
    } else {
        view
    }
}
