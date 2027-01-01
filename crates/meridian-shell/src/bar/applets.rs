//! The applets of a bar, each a button in its lane as the layout places
//! it: Search, the workspaces, the focused window and its app's menu, the
//! clock, what apps listen to or watch, the keyboard layout, the on-screen
//! keyboard, recording, the clipboard, keeping the screen on, Do Not
//! Disturb, the System Monitor, Now Playing and the programs.

pub(super) mod global_menu;
mod views;

use meridian_applets::{Lane, Placement};
use meridian_locale::tr;
use meridian_toolkit::{
    Align, Font, Insets, MENU_PADDING, Side, Spring, View, Widget, WidgetAccess, WidgetInput,
    WidgetLayout, WidgetLook, WidgetMotion, empty, icon, menu_card, overlay, paint, row,
    style::Style,
    surface::{Output, WidgetMaterial},
    symbol,
};

#[cfg(test)]
pub(in crate::bar) use self::views::CHIP_ROOM;
use self::views::PRIVACY_MARGIN;
use super::{
    Bars, CardPlace, Message, Spot, control_center::close_on_escape, dots, privacy::is_streamed,
};
use crate::{edge::Look, now_playing, program, search_card};

pub(super) const FONT: Font = Font::HEADING.tabular();
/// The room around a button of the bar, which is as tall as the rest.
pub(super) const BUTTON_MARGIN: Insets = Insets {
    top: 4.0,
    right: 1.0,
    bottom: 4.0,
    left: 1.0,
};
const SIDES: f32 = 12.0;
pub(in crate::bar) const ICON_SIDES: f32 = 6.0;
pub(in crate::bar) const PROGRAM_SIDES: f32 = 10.0;
const LAYOUT_SIDES: f32 = 8.0;
const NOW_PLAYING_SIDES: f32 = 2.0;
pub(super) const ICON: f32 = 16.0;
pub(in crate::bar) const DISABLED_ICON_OPACITY: f32 = 0.45;
pub(super) const MENU_GAP: f32 = 12.0;
const PILL_HEIGHT: f32 = 24.0;
const TOUCH_MIN_TARGET: f32 = 44.0;
pub(super) const KEPT: &[&str] = &[
    "search",
    "control-center",
    "clock",
    "privacy",
    "workspaces",
    "workspace-squares",
    "workspace-bars",
    "workspace-dots",
];
const LEFT_OUT_SPACING: f32 = 2.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Choice {
    NewWindow,
    Quit,
    Layout(u32),
    StopSharing,
    StopStreaming,
    StopRecording,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::bar) enum BarSurface {
    Plain,
    OnGlass,
    GlassHover,
}

impl BarSurface {
    pub(in crate::bar) fn resolve(glass: bool, look: Look, tinted: bool) -> Self {
        if !glass {
            Self::Plain
        } else if look.glass() {
            Self::OnGlass
        } else if look == Look::Transparent || (look == Look::AppColor && !tinted) {
            Self::GlassHover
        } else {
            Self::Plain
        }
    }

    pub(in crate::bar) const fn on_glass(self) -> bool {
        matches!(self, Self::OnGlass)
    }
}

enum Piece {
    Applet(Box<View<Message>>, Option<String>),
    Space(f32),
}

impl Bars {
    pub(super) fn lane(
        &self,
        style: &Style,
        look: Look,
        output: &Output,
        lane: Lane,
        placed: &[Placement],
    ) -> Option<View<Message>> {
        let tinted = self.tints.contains_key(&output.name);
        let surface = BarSurface::resolve(style.glass, look, tinted);
        let shade = self
            .shades
            .get(&output.name)
            .map_or_else(crate::edge::Shade::default, |entry| entry.tracker.shade());
        let dot_accent = dots::accent_for(look, shade, tinted);
        let in_lane: Vec<&Placement> = placed
            .iter()
            .filter(|placement| placement.lane == lane)
            .collect();
        let mut pieces: Vec<Piece> = Vec::new();
        if lane == Lane::Center {
            for placement in &in_lane {
                if let Some(privacy) = (placement.kind() == "privacy")
                    .then(|| {
                        let recording = self.stop_recording(placed);
                        self.privacy_pill(is_streamed(&output.name), recording)
                    })
                    .flatten()
                {
                    let balance = privacy
                        .margin(PRIVACY_MARGIN)
                        .align(Align::Start, Align::Center)
                        .opacity(0.0)
                        .enabled(false)
                        .key(format!("balance:{}", placement.instance))
                        .input_region();
                    pieces.push(Piece::Applet(Box::new(balance), None));
                }
            }
        }
        let mut gives_way = false;
        for (at, placement) in in_lane.iter().enumerate() {
            if placement.kind() == "space" {
                pieces.push(Piece::Space(Self::space_width(output, &placement.instance)));
                continue;
            }
            let spot = Spot {
                output: output.name.clone(),
                instance: placement.instance.clone(),
            };
            let Some(applet) = self.applet(style, surface, dot_accent, &spot, placement, placed)
            else {
                continue;
            };
            // Each glides to where it goes as one beside it grows or
            // shrinks, the workspaces as they change.
            let mut applet: View<Message> = overlay![applet]
                .animate(Spring::SWIFT)
                .key(&placement.instance)
                .into();
            if !self.stays(placement.kind()) {
                applet = applet.overflow_priority(rank(lane, at, in_lane.len()));
                gives_way = true;
            }
            // Solid, a press on an applet never reaches the bar under it.
            pieces.push(Piece::Applet(
                Box::new(applet.input_region()),
                Some(placement.instance.clone()),
            ));
        }
        if !pieces
            .iter()
            .any(|piece| matches!(piece, Piece::Applet(_, Some(_))))
        {
            return None;
        }
        if gives_way {
            // At the lane's inner end, where its applets leave from, with a
            // Space there further in.
            let applets = pieces
                .iter()
                .enumerate()
                .filter(|(_, piece)| matches!(piece, Piece::Applet(..)))
                .map(|(at, _)| at);
            let at = if lane == Lane::End {
                applets.min()
            } else {
                applets.max().map(|last| last + 1)
            }
            .unwrap_or_default();
            let more = self.more_view(style, surface, output, lane, placed);
            pieces.insert(at, Piece::Applet(Box::new(more.input_region()), None));
        }
        let revision = self
            .lane_revisions
            .get(&(output.name.clone(), lane))
            .copied()
            .unwrap_or(0);
        Some(Self::runs(
            style,
            output,
            lane,
            revision,
            look == Look::Floating,
            pieces,
        ))
    }

    fn runs(
        style: &Style,
        output: &Output,
        lane: Lane,
        revision: u64,
        islands: bool,
        pieces: Vec<Piece>,
    ) -> View<Message> {
        let mut shown: Vec<View<Message>> = Vec::new();
        let mut run: (Vec<View<Message>>, Vec<Option<String>>) = (Vec::new(), Vec::new());
        let mut runs = 0;
        let mut end_run =
            |shown: &mut Vec<View<Message>>,
             (views, instances): &mut (Vec<View<Message>>, Vec<Option<String>>)| {
                if views.is_empty() {
                    return;
                }
                let (name, instances, number) =
                    (output.name.clone(), std::mem::take(instances), runs);
                runs += 1;
                let row = row(std::mem::take(views))
                    .on_overflow(move |left| {
                        Message::LeftOut(
                            name.clone(),
                            lane,
                            number,
                            left.iter()
                                .filter_map(|&at| instances.get(at).cloned().flatten())
                                .collect(),
                        )
                    })
                    .align(Align::Start, Align::Center)
                    .key((lane, number, revision));
                shown.push(if islands {
                    Self::island(style, row.into()).collapse_when_empty()
                } else {
                    row.into()
                });
            };
        for piece in pieces {
            match piece {
                Piece::Applet(view, instance) => {
                    run.0.push(*view);
                    run.1.push(instance);
                }
                Piece::Space(width) => {
                    end_run(&mut shown, &mut run);
                    shown.push(empty().min_size(width, 0.0));
                }
            }
        }
        end_run(&mut shown, &mut run);
        row(shown).align(Align::Start, Align::Center).into()
    }

    fn space_width(output: &Output, instance: &str) -> f32 {
        meridian_applets::settings::SpaceWidth::of(&Self::panel(), instance)
            .along(output.width as f32)
    }

    /// Whether the applet of `kind` stays on a bar short of room: the
    /// kept ones, and Record while a recording runs, so the recording
    /// always shows on the bar.
    fn stays(&self, kind: &str) -> bool {
        KEPT.contains(&kind) || (kind == "record" && self.recording)
    }

    fn more_view(
        &self,
        style: &Style,
        surface: BarSurface,
        output: &Output,
        lane: Lane,
        placed: &[Placement],
    ) -> View<Message> {
        let spot = Spot::more(&output.name, lane);
        let left: Vec<String> = self
            .left_out
            .iter()
            .filter(|((of, of_lane, _), _)| *of == output.name && *of_lane == lane)
            .flat_map(|(_, left)| left.iter().cloned())
            .collect();
        let open = self.open.as_ref().is_some_and(|open| {
            *open == spot || (open.output == output.name && left.contains(&open.instance))
        });
        let button = bar_button(
            surface,
            icon("view-more-horizontal-symbolic", ICON)
                .align(Align::Center, Align::Center)
                .into(),
            ICON_SIDES,
            open,
            Self::button_height(),
        )
        .on_press(Message::More(output.name.clone(), lane))
        .opens_menu()
        .tooltip(tr!("more-applets"))
        .overflow_indicator()
        .key(&spot.instance);
        if !open || left.is_empty() {
            return button;
        }
        let listed = placed
            .iter()
            .filter(|placement| placement.lane == lane && left.contains(&placement.instance))
            .filter_map(|placement| {
                let spot = Spot {
                    output: output.name.clone(),
                    instance: placement.instance.clone(),
                };
                self.applet(
                    style,
                    BarSurface::OnGlass,
                    paint::ACCENT_TEXT,
                    &spot,
                    placement,
                    placed,
                )
                .map(|applet| applet.key(&placement.instance))
            });
        let card = crate::motion::apply_card_pose(
            menu_card(row(listed).spacing(LEFT_OUT_SPACING)),
            style.motion_style,
            crate::motion::SurfaceAnchor::Top,
            Spring::SWIFT,
        );
        button
            .popover(Side::Bottom, card)
            .popover_offset(0.0, MENU_GAP)
            .on_popover_dismissed(Message::MenuClosed)
    }

    pub(super) fn menu_gap(&self, spot: &Spot) -> f32 {
        if self.is_left_out(spot) {
            MENU_PADDING + MENU_GAP
        } else {
            MENU_GAP
        }
    }

    pub(super) fn is_left_out(&self, spot: &Spot) -> bool {
        self.left_out
            .iter()
            .any(|((output, _, _), left)| *output == spot.output && left.contains(&spot.instance))
    }

    fn applet(
        &self,
        style: &Style,
        surface: BarSurface,
        dot_accent: meridian_toolkit::Paint,
        spot: &Spot,
        placement: &Placement,
        placed: &[Placement],
    ) -> Option<View<Message>> {
        let button =
            |content: View<Message>, sides: f32| self.button(surface, spot, content, sides);
        // On, on a pill in the accent, and told on to screen readers.
        let toggle = |content: View<Message>, on: bool| {
            let pill = bar_pill(content, PROGRAM_SIDES, Self::button_height());
            let open = self.open.as_ref() == Some(spot);
            let pill = if on {
                pill.chosen(surface.on_glass())
            } else {
                bar_surface_control(pill, surface, open)
            };
            pressable(spot, placed_on_bar(pill)).toggled(on)
        };
        let symbol = |name: &str| icon(name, ICON);
        let shown = match placement.kind() {
            "search" => button(symbol("system-search-symbolic").into(), ICON_SIDES)
                .opens_on_click()
                .tooltip(tr!("search")),
            "clipboard" => button(symbol("edit-paste-symbolic").into(), PROGRAM_SIDES)
                .opens_on_click()
                .tooltip(tr!("clipboard")),
            "workspaces" => self.switcher_view(style, surface.on_glass(), dot_accent, spot)?,
            "workspace-squares" => self.workspace_squares_view(dot_accent, spot)?,
            "workspace-bars" => self.workspace_bars_view(dot_accent, spot)?,
            "workspace-dots" => {
                if !self.shell.wayland.has_workspaces() {
                    return None;
                }
                let workspaces = self.shell.wayland.workspaces_on(Some(&spot.output));
                let output = spot.output.clone();
                let wheel_end = spot.output.clone();
                let hover_out = spot.output.clone();
                let resting = spot.output.clone();
                let dots = dots::view(&workspaces, Self::button_height(), dot_accent, |id| {
                    Message::Rested(resting.clone(), id.to_owned())
                });
                button(dots, SIDES)
                    .accessible_name(tr!("workspaces"))
                    .on_scroll(move |delta| Message::Wheel(output.clone(), delta))
                    .on_scroll_end(Message::WheelEnd(wheel_end))
                    .on_hover(move |inside| Message::WheelHover(hover_out.clone(), inside))
            }
            "global-menu" => self.global_menu_view(style, surface, spot)?,
            "window" => self.window_view(style, surface, spot)?,
            "clock" => self.notification_center_view(style, surface, spot),
            "privacy" => self.privacy_view(style, spot, placed)?,
            "keyboard-layout" => self.layout_view(style, surface, spot)?,
            "on-screen-keyboard" => {
                let (available, shown) = self.keyboard;
                if !available {
                    return None;
                }
                toggle(symbol("input-keyboard-symbolic").into(), shown)
                    .tooltip(tr!("on-screen-keyboard"))
            }
            "keep-awake" => {
                if !self.shell.wayland.can_inhibit_idle() {
                    return None;
                }
                toggle(
                    symbol("keep-awake-symbolic").into(),
                    self.shell.wayland.kept_awake(),
                )
                .tooltip(tr!("keep-the-screen-on"))
            }
            "do-not-disturb" => {
                let quiet = Self::quiet();
                let name = if quiet {
                    "notifications-disabled-symbolic"
                } else {
                    "preferences-system-notifications-symbolic"
                };
                toggle(symbol(name).into(), quiet).tooltip(tr!("do-not-disturb"))
            }
            "record" => self.record_view(surface, spot),
            "system-monitor" => self.monitor_view(style, surface, spot, &placement.instance)?,
            "now-playing" => {
                let look = *self.looks.get(&placement.instance)?;
                let playback = &self.playback;
                if !playback.shows(look) {
                    return None;
                }
                let pill = playback.pill(look, now_playing::Size::Bar, PILL_HEIGHT);
                let card = || program::applet_card(playback.card());
                self.opening_card(style, spot, button(pill, NOW_PLAYING_SIDES), card)
            }
            "tray" => self.tray_view(style, surface, spot)?,
            "network" => self.network_applet_view(style, surface, spot)?,
            "bluetooth" => self.bluetooth_applet_view(style, surface, spot)?,
            "volume" => self.volume_applet_view(style, surface, spot)?,
            "battery" => self.battery_applet_view(style, surface, spot)?,
            "control-center" => self.center_view(style, surface, spot, placed),
            _ => self.program_view(style, surface, spot)?,
        };
        Some(shown)
    }

    pub(super) fn button(
        &self,
        surface: BarSurface,
        spot: &Spot,
        content: View<Message>,
        sides: f32,
    ) -> View<Message> {
        let button = bar_button(
            surface,
            content,
            sides,
            self.open.as_ref() == Some(spot),
            Self::button_height(),
        );
        pressable(spot, button)
    }

    pub(super) fn button_height() -> f32 {
        Self::height() - BUTTON_MARGIN.top - BUTTON_MARGIN.bottom
    }

    pub(in crate::bar) fn opening_card(
        &self,
        style: &Style,
        spot: &Spot,
        button: View<Message>,
        card: impl FnOnce() -> View<Message>,
    ) -> View<Message> {
        let placed_spot = spot.clone();
        let button = button
            .opens_menu()
            .on_placed(move |placed| Message::Card(CardPlace::Button(placed_spot.clone(), placed)));
        if self.open.as_ref() != Some(spot) {
            return button;
        }
        let framed = self.framed_card(style, spot, card(), close_on_escape);
        button
            .popover(Side::Bottom, framed)
            .popover_offset(0.0, self.menu_gap(spot))
            .on_popover_placed(|placed| Message::Card(CardPlace::Surface(placed)))
            .on_popover_dismissed(Message::MenuClosed)
    }

    pub(in crate::bar) fn opening(
        &self,
        style: &Style,
        spot: &Spot,
        button: View<Message>,
        card: impl FnOnce() -> View<Message>,
    ) -> View<Message> {
        let button = button.opens_menu();
        if self.open.as_ref() != Some(spot) {
            return button;
        }
        let card = crate::motion::apply_card_pose(
            card(),
            style.motion_style,
            crate::motion::SurfaceAnchor::Top,
            Spring::SWIFT,
        );
        button
            .popover(Side::Bottom, card)
            .popover_offset(0.0, self.menu_gap(spot))
            .on_popover_dismissed(Message::MenuClosed)
    }

    pub(super) fn pressed(&mut self, spot: Spot) {
        let kind = meridian_applets::kind(&spot.instance).to_owned();
        // What opens elsewhere closes the card it was pressed on.
        if matches!(kind.as_str(), "clipboard" | "record") && self.is_left_out(&spot) {
            self.menu_closed();
        }
        match kind.as_str() {
            "search" => self.application.activate(search_card::ACTION, None),
            "clipboard" => self.application.activate("clipboard-history", None),
            "workspace-dots" => meridian_control::tell("overview toggle"),
            "on-screen-keyboard" => {
                let switch = if self.keyboard.1 { "off" } else { "on" };
                meridian_control::tell(&format!("on-screen-keyboard {switch}"));
            }
            "keep-awake" => {
                let awake = !self.shell.wayland.kept_awake();
                self.shell.wayland.keep_awake(awake);
            }
            "do-not-disturb" => Self::set_quiet(!Self::quiet()),
            "record" => {
                if self.shell.screenshots.recording() {
                    self.shell.screenshots.stop_recording();
                } else {
                    self.shell.screenshots.open_to_record();
                }
            }
            "global-menu" if !self.global_menu.visible() => {}
            "clock" | "global-menu" | "window" | "keyboard-layout" | "system-monitor"
            | "now-playing" | "privacy" | "network" | "bluetooth" | "volume" | "battery"
            | "control-center" => {
                self.open(spot);
            }
            _ => self.press_program(spot, 1),
        }
    }

    pub(super) fn middle(&mut self, spot: Spot) {
        if meridian_applets::kind(&spot.instance) == "volume" {
            self.toggle_mute(false);
        } else if self.looks.contains_key(&spot.instance) {
            self.now_playing(now_playing::Event::Act(now_playing::Action::PlayPause));
        } else {
            self.press_program(spot, 2);
        }
    }

    pub(super) fn program_spot(&self, instance: &str) -> Option<Spot> {
        self.outputs.iter().find_map(|output| {
            self.placed
                .get(&output.name)?
                .iter()
                .any(|placement| placement.instance == instance)
                .then(|| Spot {
                    output: output.name.clone(),
                    instance: instance.to_owned(),
                })
        })
    }

    pub(super) fn press_program(&mut self, spot: Spot, button: u32) {
        let Some(popup) = self
            .programs
            .get(&spot.instance)
            .and_then(|applet| applet.press(button))
        else {
            return;
        };
        let output = spot.output.clone();
        let instance = spot.instance.clone();
        self.open(spot);
        if let Some(applet) = self.programs.get_mut(&instance) {
            applet.opened(popup);
        }
        if self.framed_card_open() {
            self.shell.open_card.set_center_open(Some(output));
        }
    }

    pub(super) fn chose(&mut self, choice: Choice) {
        let window = self.window_menu.take();
        self.menu_closed();
        match choice {
            Choice::NewWindow => {
                if let Some(window) = window {
                    self.new_window(&window);
                }
            }
            Choice::Quit => {
                if let Some(window) = window {
                    self.quit_app(&window);
                }
            }
            Choice::Layout(number) => meridian_control::switch_layout(number as usize),
            Choice::StopSharing => self.privacy.stop_sharing(),
            Choice::StopStreaming => meridian_control::tell("stop-stream"),
            Choice::StopRecording => self.shell.screenshots.stop_recording(),
        }
    }
}

pub(in crate::bar) const fn status_icon_opacity(disabled: bool) -> f32 {
    if disabled { DISABLED_ICON_OPACITY } else { 1.0 }
}

pub(in crate::bar) fn status_symbol(name: &str, disabled: bool) -> View<Message> {
    symbol(name, ICON)
        .opacity(status_icon_opacity(disabled))
        .align(Align::Center, Align::Center)
}

pub(super) fn bar_button(
    surface: BarSurface,
    content: View<Message>,
    sides: f32,
    open: bool,
    tall: f32,
) -> View<Message> {
    placed_on_bar(bar_surface_control(
        bar_pill(content, sides, tall),
        surface,
        open,
    ))
}

fn bar_surface_control(pill: View<Message>, surface: BarSurface, open: bool) -> View<Message> {
    match surface {
        BarSurface::Plain => pill.bar_control(false, open),
        BarSurface::OnGlass => pill.bar_control(true, open),
        BarSurface::GlassHover => pill.bar_glass_hover(open),
    }
}

fn pressable(spot: &Spot, button: View<Message>) -> View<Message> {
    button
        .on_press(Message::Pressed(spot.output.clone(), spot.instance.clone()))
        .on_middle_press(Message::Middle(spot.output.clone(), spot.instance.clone()))
}

fn bar_pill(content: View<Message>, sides: f32, tall: f32) -> View<Message> {
    let vertical_slop = ((TOUCH_MIN_TARGET - tall) / 2.0).max(0.0);
    overlay![
        content
            .margin(Insets {
                top: 0.0,
                right: sides,
                bottom: 0.0,
                left: sides,
            })
            .align(Align::Center, Align::Center)
    ]
    .min_size(0.0, tall)
    .radius(meridian_toolkit::style::control_radius(tall))
    .touch_hit_slop(Insets {
        top: vertical_slop,
        right: BUTTON_MARGIN.right,
        bottom: vertical_slop,
        left: BUTTON_MARGIN.left,
    })
    .into()
}

fn placed_on_bar(pill: View<Message>) -> View<Message> {
    pill.focusable(false)
        .margin(BUTTON_MARGIN)
        .align(Align::Start, Align::Center)
}

fn rank(lane: Lane, at: usize, count: usize) -> u32 {
    let inward = u32::try_from(match lane {
        Lane::End => at,
        Lane::Start | Lane::Center => count - 1 - at,
    })
    .unwrap_or(u32::MAX / 4);
    match lane {
        Lane::End => 2 * inward,
        Lane::Start => 2 * inward + 1,
        Lane::Center => u32::MAX / 2 + inward,
    }
}
