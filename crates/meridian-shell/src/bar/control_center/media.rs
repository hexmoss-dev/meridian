//! The media tile: what the player shown plays, with its cover, and buttons
//! to go back, play or pause and go on; a press on the song brings its
//! player up. With nothing playing it says so. A song the player goes on
//! to shows on the OSD while the card is closed.

use std::collections::HashSet;

use meridian_locale::tr;
use meridian_toolkit::{
    Align, Insets, View, WidgetAccess, WidgetInput, WidgetLayout, WidgetLook, column, label,
    overlay, paint, row, surface::WidgetMaterial, symbol,
};

use super::{
    Event,
    controls::{TITLE_FONT, titled},
};
use crate::{
    bar::{Bars, Message},
    control_center::layout::Size,
    now_playing::{Action, Song},
    wayland::{Rect, Window},
};

const PADDING: Insets = Insets {
    top: 14.0,
    right: 10.0,
    bottom: 7.0,
    left: 14.0,
};
const COVER: f32 = 48.0;
const COVER_RADIUS: f32 = 8.0;
const NO_COVER: f32 = 21.0;
const SPACING: f32 = 10.0;
const SHORT_PADDING: f32 = 9.0;
const SHORT_NO_COVER: f32 = 18.0;
const SHORT_SPACING: f32 = 8.0;
/// How tall the buttons are, how wide where they do not share the tile's
/// width, and how far apart from what is before them.
const BUTTON: f32 = 28.0;
const SHORT_BUTTON: f32 = 30.0;

impl Bars {
    pub(super) fn media_view(&self, size: Size) -> View<Message> {
        let playback = &self.playback;
        let shown = playback.playing().cloned().unwrap_or_default();
        let title = playback
            .playing()
            .map_or_else(|| tr!("not-playing"), |playing| playing.title.clone());
        let song = media_titled(&title, &shown.artist);
        let tall = size == Size::Large;
        let tiles = super::controls::CARD_TILES;
        let short_cover = tiles.height - 2.0 * SHORT_PADDING;
        let cover = if tall {
            playback.cover_view(COVER, COVER_RADIUS, NO_COVER)
        } else {
            playback.cover_view(
                short_cover,
                meridian_toolkit::style::control_radius(short_cover),
                SHORT_NO_COVER,
            )
        }
        .inset()
        .align(Align::Start, Align::Center);
        let mut about = row![cover, song].spacing(if tall { SPACING } else { SHORT_SPACING });
        if shown.can_raise {
            about = about.on_press(Message::Center(Event::Raise));
        }
        let play = if playback.is_playing() {
            ("media-playback-pause-symbolic", tr!("pause"))
        } else {
            ("media-playback-start-symbolic", tr!("play"))
        };
        let button = |((name, tooltip), action, can): ((&str, String), Action, bool)| {
            let button = overlay![symbol(name, tiles.symbol).align(Align::Center, Align::Center)]
                .radius(meridian_toolkit::style::control_radius(BUTTON))
                .item_control(true)
                .tooltip(tooltip)
                .on_press(Message::NowPlaying(crate::now_playing::Event::Act(action)))
                .enabled(can);
            if tall {
                button.min_size(0.0, BUTTON).expand_width()
            } else {
                button.min_size(SHORT_BUTTON, BUTTON)
            }
        };
        let play = (play, Action::PlayPause, shown.can_play_pause);
        let buttons = if size == Size::Medium {
            vec![button(play)]
        } else {
            vec![
                button((
                    ("media-skip-backward-symbolic", tr!("previous")),
                    Action::Previous,
                    shown.can_go_previous,
                )),
                button(play),
                button((
                    ("media-skip-forward-symbolic", tr!("next")),
                    Action::Next,
                    shown.can_go_next,
                )),
            ]
        };
        let parts: View<Message> = if tall {
            column![
                about.expand_height().align(Align::Fill, Align::Start),
                row(buttons),
            ]
            .margin(PADDING)
            .into()
        } else {
            row![
                about.expand_width().align(Align::Fill, Align::Center),
                row(buttons).align(Align::End, Align::Center),
            ]
            .margin(Insets::all(SHORT_PADDING))
            .into()
        };
        overlay![parts]
            .min_size(0.0, tiles.height)
            .radius_within(super::CARD_RADIUS, super::CARD_PADDING.left)
            .background(paint::GLASS_CONTROL)
            .inset()
            .into()
    }

    pub(super) fn media_raised(&mut self) {
        self.playback
            .update(crate::now_playing::Event::Act(Action::Raise));
        self.menu_closed();
    }

    pub(in crate::bar) fn song_went_on(&self, song: Song) {
        let Some(playing) = self.playback.playing() else {
            return;
        };
        match song {
            Song::Plays => {
                let windows = self.shell.wayland.windows();
                let active_workspaces = self.shell.wayland.active_workspaces();
                if suppress_song_osd(
                    self.center_open(),
                    &windows,
                    &active_workspaces,
                    &playing.desktop_entry,
                ) {
                    self.center.osd.cancel_song();
                    return;
                }
                self.center.osd.show_song(playing);
            }
            Song::Covered => self.center.osd.show_cover_of(playing),
        }
    }
}

fn suppress_song_osd(
    center_open: bool,
    windows: &[Window],
    active_workspaces: &HashSet<(String, String)>,
    desktop_entry: &str,
) -> bool {
    if center_open {
        return true;
    }
    if windows
        .iter()
        .any(|window| window.activated && !window.minimized && window.fullscreen)
    {
        return true;
    }
    player_visible_on_screen(windows, active_workspaces, desktop_entry)
}

fn player_visible_on_screen(
    windows: &[Window],
    active_workspaces: &HashSet<(String, String)>,
    desktop_entry: &str,
) -> bool {
    if desktop_entry.is_empty() {
        return false;
    }
    windows.iter().any(|window| {
        !window.minimized
            && same_app(&window.app_id, desktop_entry)
            && on_active_workspace(window, active_workspaces)
            && (window.activated || !occluded_by_higher_windows(window, windows, active_workspaces))
    })
}

fn on_active_workspace(window: &Window, active_workspaces: &HashSet<(String, String)>) -> bool {
    if active_workspaces.is_empty() {
        return true;
    }
    let Some(workspace) = &window.workspace else {
        return true;
    };
    if workspace.1 == "*" {
        return active_workspaces
            .iter()
            .any(|(output, _)| output == &workspace.0);
    }
    active_workspaces.contains(workspace)
}

fn same_workspace(first: &Window, second: &Window) -> bool {
    let (Some((first_output, first_ws)), Some((second_output, second_ws))) =
        (&first.workspace, &second.workspace)
    else {
        return true;
    };
    first_output == second_output && (first_ws == second_ws || first_ws == "*" || second_ws == "*")
}

fn stacks_above(other: &Window, player: &Window) -> bool {
    other.activated
        || other.fullscreen
        || other.last_active > player.last_active
        || (other.last_active == player.last_active && other.id > player.id)
}

fn occluder_bounds(
    player: &Window,
    other: &Window,
    active_workspaces: &HashSet<(String, String)>,
    player_bounds: Bounds,
) -> Option<Bounds> {
    if other.id == player.id
        || other.minimized
        || !on_active_workspace(other, active_workspaces)
        || !same_workspace(player, other)
        || !stacks_above(other, player)
    {
        return None;
    }
    other
        .frame
        .and_then(Bounds::from_rect)
        .filter(|occluder| player_bounds.intersects(*occluder))
}

fn occluded_by_higher_windows(
    player: &Window,
    windows: &[Window],
    active_workspaces: &HashSet<(String, String)>,
) -> bool {
    let Some(player_bounds) = player.frame.and_then(Bounds::from_rect) else {
        return true;
    };
    let mut visible = vec![player_bounds];
    let mut next = Vec::new();
    for other in windows {
        let Some(occluder) = occluder_bounds(player, other, active_workspaces, player_bounds)
        else {
            continue;
        };
        next.clear();
        for piece in &visible {
            piece.subtract(occluder, &mut next);
        }
        std::mem::swap(&mut visible, &mut next);
        if visible.is_empty() {
            return true;
        }
    }
    false
}

#[derive(Clone, Copy)]
struct Bounds {
    left: i64,
    top: i64,
    right: i64,
    bottom: i64,
}

impl Bounds {
    fn from_rect(rect: Rect) -> Option<Self> {
        if rect.width <= 0 || rect.height <= 0 {
            return None;
        }
        let left = i64::from(rect.x);
        let top = i64::from(rect.y);
        Some(Self {
            left,
            top,
            right: left + i64::from(rect.width),
            bottom: top + i64::from(rect.height),
        })
    }

    fn intersects(self, other: Self) -> bool {
        self.left < other.right
            && other.left < self.right
            && self.top < other.bottom
            && other.top < self.bottom
    }

    fn subtract(self, occluder: Self, out: &mut Vec<Self>) {
        let left = self.left.max(occluder.left);
        let top = self.top.max(occluder.top);
        let right = self.right.min(occluder.right);
        let bottom = self.bottom.min(occluder.bottom);
        if left >= right || top >= bottom {
            out.push(self);
            return;
        }
        if self.top < top {
            out.push(Self {
                bottom: top,
                ..self
            });
        }
        if bottom < self.bottom {
            out.push(Self {
                top: bottom,
                ..self
            });
        }
        if self.left < left {
            out.push(Self {
                top,
                right: left,
                bottom,
                ..self
            });
        }
        if right < self.right {
            out.push(Self {
                left: right,
                top,
                bottom,
                ..self
            });
        }
    }
}

fn media_titled(title: &str, artist: &str) -> View<Message> {
    if !artist.is_empty() {
        return titled(title, Some(artist));
    }
    label(title)
        .font(TITLE_FONT)
        .wrap()
        .max_lines(2)
        .align(Align::Start, Align::Center)
        .expand_width()
        .into()
}

fn same_app(app_id: &str, entry: &str) -> bool {
    let name = |id: &str| {
        id.trim_end_matches(".desktop")
            .rsplit('.')
            .next()
            .unwrap_or_default()
            .to_lowercase()
    };
    !entry.is_empty() && name(app_id) == name(entry)
}

#[cfg(test)]
mod tests;
