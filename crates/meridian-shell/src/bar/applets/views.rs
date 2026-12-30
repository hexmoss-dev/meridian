use meridian_applets::Placement;
use meridian_config::groups;
use meridian_locale::tr;
use meridian_toolkit::{
    Align, Insets, MenuItem, Side, Spring, View, WidgetAccess, WidgetInput, WidgetLayout,
    WidgetLook, empty, icon, label, menu, overlay, paint, row,
    style::Style,
    surface::{Anchor, KeyboardInteractivity, Layer, LayerOptions, Output, Surface, layer},
};

use super::{BarSurface, Choice, FONT, ICON, LAYOUT_SIDES, PROGRAM_SIDES, SIDES};
use crate::{
    apps,
    bar::{Bars, CardPlace, Message, Spot, control_center::close_on_escape, privacy::is_streamed},
    now_playing, program, system_monitor,
};

/// Between the focused window's icon and its name, and how wide the name
/// gets before it is cut short.
const WINDOW_SPACING: f32 = 6.0;
const WINDOW_NAME_WIDEST: f32 = 400.0;
/// A keyboard layout's short name, two letters wide whatever the
/// language, so that switching moves nothing beside it.
const LAYOUT_WIDTH: f32 = 20.0;
const PRIVACY_ICON: f32 = 14.0;
const PRIVACY_SPACING: f32 = 6.0;
pub(super) const PRIVACY_MARGIN: Insets = Insets {
    top: 5.0,
    right: 4.0,
    bottom: 5.0,
    left: 4.0,
};
const PRIVACY_PADDING: Insets = Insets {
    top: 2.0,
    right: 8.0,
    bottom: 2.0,
    left: 8.0,
};
/// Transparent layer padding around the fullscreen privacy chip so top-anchored
/// entrance and exit motion (`MagneticFan` bank and `StackLift` detach impulse)
/// clears `y = 0` without clipping the shrink-to-fit surface.
pub(in crate::bar) const CHIP_ROOM: Insets = Insets {
    top: 16.0,
    right: 12.0,
    bottom: 14.0,
    left: 14.0,
};
const URGENT_DOT: f32 = 4.0;
const URGENT_DOT_GAP: f32 = 2.0;
const GAUGE: f32 = 3.0;

impl Bars {
    pub(super) fn monitor_view(
        &self,
        style: &Style,
        surface: BarSurface,
        spot: &Spot,
        instance: &str,
    ) -> Option<View<Message>> {
        let choice = self.monitors.get(instance)?;
        let readout = system_monitor::readout(choice, &self.shell.monitor.history(), &FONT);
        let button = self.button(surface, spot, readout, PROGRAM_SIDES);
        let card = || {
            let history = self.shell.monitor.history();
            program::applet_card(system_monitor::card(&history))
        };
        Some(
            self.opening_card(style, spot, button, card)
                .tooltip(tr!("system-monitor")),
        )
    }

    pub(super) fn window_view(
        &self,
        style: &Style,
        surface: BarSurface,
        spot: &Spot,
    ) -> Option<View<Message>> {
        let window = self.focused()?;
        let (app, name) = self.app_of(&window);
        let panel = Self::panel();
        let mut content = Vec::new();
        if panel.window_icon {
            content.push(
                apps::face_of(app.as_ref(), std::slice::from_ref(&window))
                    .view(ICON)
                    .align(Align::Start, Align::Center),
            );
        }
        let shown_as = match panel.window_label {
            groups::WindowLabel::Title => Some(window.title.clone()),
            groups::WindowLabel::AppName => Some(name.clone()),
            groups::WindowLabel::None => None,
        };
        if let Some(text) = shown_as {
            content.push(
                label(text)
                    .font(FONT)
                    .ellipsize()
                    .max_text_width(WINDOW_NAME_WIDEST)
                    .align(Align::Start, Align::Center)
                    .into(),
            );
        }
        let button = self.button(
            surface,
            spot,
            row(content).spacing(WINDOW_SPACING).into(),
            SIDES,
        );
        Some(self.opening(style, spot, button, || {
            let (app, name) = self
                .window_menu
                .as_ref()
                .map_or((app, name), |opened_for| self.app_of(opened_for));
            Self::fallback_window_menu(app.is_some(), &name)
        }))
    }

    pub(super) fn fallback_window_menu(has_app: bool, name: &str) -> View<Message> {
        let mut items = Vec::new();
        if has_app {
            items.push(MenuItem::new(
                tr!("new-window"),
                Message::Chose(Choice::NewWindow),
            ));
        }
        items.push(MenuItem::new(
            tr!("quit-app", app = name),
            Message::Chose(Choice::Quit),
        ));
        menu([items])
    }

    pub(super) fn app_of(
        &self,
        window: &crate::wayland::Window,
    ) -> (Option<meridian_desktop::DesktopEntry>, String) {
        let app = self.shell.apps.for_app_id(&window.app_id);
        let name = app.as_ref().map_or_else(
            || {
                if window.app_id.is_empty() {
                    window.title.clone()
                } else {
                    window.app_id.clone()
                }
            },
            meridian_desktop::DesktopEntry::name,
        );
        (app, name)
    }

    pub(super) fn layout_view(
        &self,
        style: &Style,
        surface: BarSurface,
        spot: &Spot,
    ) -> Option<View<Message>> {
        let layouts = &self.layouts;
        if layouts.names.len() < 2 {
            return None;
        }
        let index = layouts.active.saturating_sub(1);
        let short = layouts.short.get(index).cloned().unwrap_or_default();
        let name = layouts.names.get(index).cloned().unwrap_or_default();
        let items: Vec<MenuItem<Message>> = (1u32..)
            .zip(&layouts.names)
            .map(|(number, name)| {
                MenuItem::new(name.clone(), Message::Chose(Choice::Layout(number)))
                    .checked(usize::try_from(number).is_ok_and(|number| number == layouts.active))
            })
            .collect();
        let content = label(short)
            .font(FONT)
            .centered()
            .min_size(LAYOUT_WIDTH, 0.0);
        let button = self.button(surface, spot, content.into(), LAYOUT_SIDES);
        Some(
            self.opening(style, spot, button, || menu([items]))
                .tooltip(name),
        )
    }

    pub(super) fn privacy_view(
        &self,
        style: &Style,
        spot: &Spot,
        placed: &[Placement],
    ) -> Option<View<Message>> {
        let streamed = is_streamed(&spot.output);
        let mut pill = self.privacy_pill(streamed, self.stop_recording(placed))?;
        if streamed || self.privacy.stoppable() {
            let mut items = Vec::new();
            if self.privacy.stoppable() {
                items.push(MenuItem::new(
                    tr!("stop-sharing"),
                    Message::Chose(Choice::StopSharing),
                ));
            }
            if streamed {
                items.push(MenuItem::new(
                    tr!("stop-streaming"),
                    Message::Chose(Choice::StopStreaming),
                ));
            }
            pill = pill.on_press(Message::Pressed(spot.output.clone(), spot.instance.clone()));
            pill = self.opening(style, spot, pill, || menu([items]));
        }
        Some(
            pill.margin(PRIVACY_MARGIN)
                .align(Align::Start, Align::Center),
        )
    }

    pub(in crate::bar) fn privacy_pill(
        &self,
        streamed: bool,
        recording: Option<View<Message>>,
    ) -> Option<View<Message>> {
        let privacy = &self.privacy;
        let mut icons = Vec::new();
        let symbol = privacy_icon;
        // A sandboxed app is told by its id, and named here as its entry
        // under that id says.
        let apps = (privacy.recording.iter())
            .map(|app| {
                (self.shell.apps.for_app_id(app)).map_or_else(|| app.clone(), |entry| entry.name())
            })
            .collect::<Vec<_>>()
            .join(", ");
        if !apps.is_empty() {
            icons.push(symbol(
                "audio-input-microphone-symbolic",
                tr!("microphone-in-use-by-apps", apps = &apps),
            ));
        }
        if privacy.filming {
            icons.push(symbol("camera-web-symbolic", tr!("camera-in-use")));
        }
        if privacy.sharing_screen {
            icons.push(symbol("video-display-symbolic", tr!("screen-shared")));
        }
        if streamed {
            icons.push(symbol(
                "network-transmit-symbolic",
                tr!("streaming-this-session"),
            ));
        }
        if privacy.controlled {
            icons.push(symbol(
                "preferences-desktop-remote-desktop-symbolic",
                tr!("controlled-remotely"),
            ));
        }
        icons.extend(recording);
        if icons.is_empty() {
            return None;
        }
        let pill_height = PRIVACY_ICON + PRIVACY_PADDING.top + PRIVACY_PADDING.bottom;
        let vertical_slop = ((44.0 - pill_height) / 2.0).max(0.0);
        Some(
            overlay![row(icons).spacing(PRIVACY_SPACING).margin(PRIVACY_PADDING)]
                .radius(meridian_toolkit::style::control_radius(pill_height))
                .touch_hit_slop(Insets {
                    top: vertical_slop,
                    right: PRIVACY_MARGIN.right,
                    bottom: vertical_slop,
                    left: PRIVACY_MARGIN.left,
                })
                .background(paint::WARNING)
                .foreground(paint::ON_WARNING)
                .focusable(false)
                .into(),
        )
    }

    pub(in crate::bar) fn stop_recording(&self, placed: &[Placement]) -> Option<View<Message>> {
        let record_shows = placed.iter().any(|placement| placement.kind() == "record");
        (self.recording && !record_shows).then(|| {
            privacy_icon("media-playback-stop-symbolic", tr!("stop-recording"))
                .on_press(Message::Chose(Choice::StopRecording))
        })
    }

    pub(in crate::bar) fn privacy_chip(
        &self,
        style: &Style,
        output: &Output,
    ) -> Option<Surface<Message>> {
        let recording = self
            .recording
            .then(|| privacy_icon("media-record-symbolic", tr!("recording-the-screen")));
        let pill = crate::motion::apply_pill_pose(
            self.privacy_pill(is_streamed(&output.name), recording)?
                .margin(CHIP_ROOM),
            style.motion_style,
            crate::motion::SurfaceAnchor::Top,
            Spring::QUICK,
        );
        let options = LayerOptions::new()
            .layer(Layer::Overlay)
            .anchor(Anchor::Top | Anchor::Right)
            .exclusive_zone(-1)
            .keyboard(KeyboardInteractivity::None)
            .output(&output.name)
            .namespace("privacy-chip")
            .passive(true);
        Some(
            layer(
                format!("privacy-chip:{}", output.name),
                options,
                overlay![pill],
            )
            .fading(Spring::QUICK),
        )
    }

    pub(super) fn record_view(&self, surface: BarSurface, spot: &Spot) -> View<Message> {
        let record = icon("media-record-symbolic", ICON).align(Align::Center, Align::Center);
        let mut content: Vec<View<_>> = vec![if self.recording {
            record.foreground(paint::ERROR).into()
        } else {
            record.into()
        }];
        if self.recording {
            content.push(
                label(now_playing::time(
                    self.shell.screenshots.recorded_for().unwrap_or(0),
                ))
                .font(FONT)
                .align(Align::Start, Align::Center)
                .into(),
            );
        }
        let tooltip = if self.recording {
            tr!("stop-recording")
        } else {
            tr!("record-the-screen")
        };
        self.button(
            surface,
            spot,
            row(content).spacing(WINDOW_SPACING).into(),
            PROGRAM_SIDES,
        )
        .tooltip(tooltip)
    }

    pub(super) fn program_view(
        &self,
        style: &Style,
        surface: BarSurface,
        spot: &Spot,
    ) -> Option<View<Message>> {
        let applet = self.programs.get(&spot.instance)?;
        let program = applet.program();
        let named = apps::Face::named(program.icon());
        let face = named.view(ICON).align(Align::Center, Align::Center);
        // A symbolic icon asks for attention in the accent; a picture,
        // which keeps its colors, with the dock's dot in the accent under
        // it.
        let face = match (program.state().urgent, named) {
            (false, _) => face,
            (true, apps::Face::Picture(_)) => overlay![
                face,
                empty()
                    .min_size(URGENT_DOT, URGENT_DOT)
                    .radius(URGENT_DOT / 2.0)
                    .background(paint::ACCENT_TEXT)
                    .align(Align::Center, Align::Center)
                    .offset(0.0, f32::midpoint(ICON, URGENT_DOT) + URGENT_DOT_GAP),
            ]
            .into(),
            (true, _) => face.foreground(paint::ACCENT_TEXT),
        };
        let face = match program.gauge() {
            Some(gauge) => overlay![
                face,
                program::gauge(gauge, ICON, GAUGE)
                    .align(Align::Center, Align::Center)
                    .offset(0.0, f32::midpoint(ICON, GAUGE) + URGENT_DOT_GAP),
            ]
            .into(),
            None => face,
        };
        let mut content = vec![face];
        let state = program.state();
        let opens_menu = state.has_popup();
        if !state.label.is_empty() {
            let shown = |text: &str| label(text).font(FONT).align(Align::Start, Align::Center);
            content.push(if state.label_room.is_empty() {
                shown(&state.label).into()
            } else {
                overlay![shown(&state.label_room).opacity(0.0), shown(&state.label)].into()
            });
        }
        drop(state);
        let (output, instance) = (spot.output.clone(), spot.instance.clone());
        let wheeled = spot.instance.clone();
        let mut button = self
            .button(
                surface,
                spot,
                row(content).spacing(WINDOW_SPACING).into(),
                PROGRAM_SIDES,
            )
            .on_secondary_press(move |_, _| Message::Secondary(output.clone(), instance.clone()))
            .on_wheel(move |dx, dy| {
                Message::Program(wheeled.clone(), program::Event::Scrolled(dx, dy))
            })
            .accessible_name(program.accessible_name());
        if opens_menu {
            button = button.opens_menu();
        }
        let tooltip = program.tooltip();
        if tooltip != program.name() {
            button = button.accessible_description(tooltip.clone());
        }
        let placed_spot = spot.clone();
        button = button
            .tooltip(tooltip)
            .on_placed(move |placed| Message::Card(CardPlace::Button(placed_spot.clone(), placed)));
        if self.open.as_ref() == Some(spot)
            && let Some(popup) = applet.popup()
        {
            if applet.open_popup() == Some(program::Popup::Card) {
                let framed = self.framed_card(style, spot, popup, close_on_escape);
                button = button
                    .popover(Side::Bottom, framed)
                    .popover_offset(0.0, self.menu_gap(spot))
                    .on_popover_placed(|placed| Message::Card(CardPlace::Surface(placed)))
                    .on_popover_dismissed(Message::MenuClosed);
            } else {
                let popup = crate::motion::apply_card_pose(
                    popup,
                    style.motion_style,
                    crate::motion::SurfaceAnchor::Top,
                    Spring::SWIFT,
                );
                button = button
                    .popover(Side::Bottom, popup)
                    .popover_offset(0.0, self.menu_gap(spot))
                    .on_popover_dismissed(Message::MenuClosed);
            }
        }
        Some(button)
    }
}

fn privacy_icon(name: &str, tooltip: String) -> View<Message> {
    icon(name, PRIVACY_ICON)
        .align(Align::Center, Align::Center)
        .tooltip(tooltip)
        .into()
}
