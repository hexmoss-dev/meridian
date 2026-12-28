use meridian_applets::Placement;
use meridian_config::groups;
use meridian_locale::tr;
use meridian_toolkit::{
    Align, Font, Insets, Keysym, Side, Spring, View, Widget, WidgetAccess, WidgetInput,
    WidgetLayout, WidgetLook, WidgetMotion, battery, column, empty, icon, label, overlay, paint,
    row,
    style::{Style, Tier},
    surface::WidgetMaterial,
    symbol,
};

use super::{
    CARD_ACROSS, CARD_MARGIN, CARD_PADDING, CARD_RADIUS, Center, Event, Page, TURN,
    parts::{TOP_BUTTON, TOP_SYMBOL, choice, page, top_button},
    percent,
    sound::volume_icon,
};
use crate::bar::{
    Bars, CardPlace, Message, Spot,
    applets::{BarSurface, FONT, ICON, MENU_GAP},
    privacy::is_streamed,
};

const SPACING: f32 = 10.0;
const TOP_SPACING: f32 = 7.0;
const BATTERY_FONT: Font = Font::BODY.size(11.25);
const BATTERY_OPACITY: f32 = 0.8;
const BATTERY_SIDES: f32 = 12.0;
const INDICATOR_SPACING: f32 = 8.0;
const BATTERY_SPACING: f32 = 4.0;
const SIDES: f32 = 12.0;
const GLIDE: Spring = Spring::SWIFT;

impl Bars {
    pub(in crate::bar) fn center_view(
        &self,
        style: &Style,
        surface: BarSurface,
        spot: &Spot,
        placed: &[Placement],
    ) -> View<Message> {
        let center = &self.center;
        let mut indicators = Vec::new();
        if !placed.iter().any(|placement| placement.kind() == "privacy") {
            let streamed = is_streamed(&spot.output);
            indicators.extend(
                self.privacy_pill(streamed, self.stop_recording(placed))
                    .map(|pill| pill.align(Align::Start, Align::Center)),
            );
        }
        if center.airplane {
            indicators
                .push(symbol("airplane-mode-symbolic", ICON).align(Align::Center, Align::Center));
        }
        indicators.extend(self.network_indicators());
        indicators.extend(self.bluetooth_indicator());
        if let Some((level, silent)) = center.volume() {
            indicators
                .push(symbol(volume_icon(level, silent), ICON).align(Align::Center, Align::Center));
        }
        let written = Self::panel().battery_percentage;
        let inside = written
            && Self::panel().battery_percentage_place == groups::BatteryPercentagePlace::Inside;
        if let Some((level, charge)) = self.charge(inside) {
            let mut shown = vec![battery(&charge, ICON).align(Align::Center, Align::Center)];
            if written && !inside {
                shown.push(
                    label(percent(level))
                        .font(FONT)
                        .align(Align::Start, Align::Center)
                        .into(),
                );
            }
            indicators.push(row(shown).spacing(BATTERY_SPACING).into());
        }
        indicators.push(
            icon("system-shutdown-symbolic", ICON)
                .align(Align::Center, Align::Center)
                .into(),
        );
        let output = spot.output.clone();
        let button = self
            .button(
                surface,
                spot,
                row(indicators).spacing(INDICATOR_SPACING).into(),
                SIDES,
            )
            .opens_menu()
            .tooltip(tr!("control-center"))
            .on_placed(move |placed| {
                Message::Card(CardPlace::Button(output.clone(), "control-center", placed))
            });
        if self.open.as_ref() != Some(spot) {
            return button;
        }
        button
            .popover(Side::Bottom, self.center_frame(style, &spot.output))
            .popover_offset(0.0, MENU_GAP - CARD_MARGIN.top)
            .on_popover_placed(|placed| Message::Card(CardPlace::Surface(placed)))
            .on_popover_dismissed(Message::MenuClosed)
    }

    /// The card, over the room under it down to the bottom of the display
    /// of `output`, keeping the layer surface fixed height across pages;
    /// clicking outside the card closes it.
    fn center_frame(&self, style: &Style, output: &str) -> View<Message> {
        self.card_frame(
            output,
            "control-center",
            self.pages_view(style),
            Some(|x, y| Message::Center(Event::PressedAt(x, y))),
            frame_escape,
        )
    }

    pub(in crate::bar) fn card_frame(
        &self,
        output: &str,
        kind: &'static str,
        content: View<Message>,
        on_press_within: Option<fn(f32, f32) -> Message>,
        on_escape: fn(&meridian_toolkit::Keystroke) -> Option<Message>,
    ) -> View<Message> {
        let bottom = self
            .outputs
            .iter()
            .find(|shown| shown.name == output)
            .map_or(0.0, |shown| shown.height as f32);
        let under = self
            .card_buttons
            .get(&(output.to_owned(), kind))
            .map_or(0.0, |button| button.y + button.height)
            + MENU_GAP
            - CARD_MARGIN.top;
        let inside = overlay![content.margin(CARD_PADDING)]
            .radius(CARD_RADIUS)
            .clip()
            .animate(GLIDE);
        // As wide as it is whatever is on it, which is cut short.
        let width = self.card_across(output);
        let mut card = overlay![inside]
            .min_size(width, 0.0)
            .max_width(width)
            .radius(CARD_RADIUS)
            .part(Tier::Card)
            .animate(GLIDE)
            .absorbs_presses();
        if let Some(pressed) = on_press_within {
            card = card.on_press_within(pressed);
        }
        let card = card
            .on_placed(|placed| Message::Card(CardPlace::Body(placed)))
            .margin(CARD_MARGIN)
            .align(Align::Fill, Align::Start);
        overlay![card]
            .min_size(0.0, (bottom - under).max(0.0))
            .max_height((bottom - under).max(0.0))
            .focusable(false)
            .on_press(Message::MenuClosed)
            .on_key(on_escape)
            .into()
    }

    fn card_across(&self, output: &str) -> f32 {
        self.outputs
            .iter()
            .find(|shown| shown.name == output)
            .map_or(CARD_ACROSS, |shown| {
                CARD_ACROSS.min(shown.width as f32 - CARD_MARGIN.left - CARD_MARGIN.right)
            })
    }

    /// How far one page of tiles is from the next: the card's whole width,
    /// so adjacent pages align to the card edges outside its inner padding.
    pub(super) fn tile_pitch(&self) -> f32 {
        self.card_inside() + CARD_PADDING.left + CARD_PADDING.right
    }

    pub(in crate::bar) fn card_inside(&self) -> f32 {
        let across = self
            .open
            .as_ref()
            .map_or(CARD_ACROSS, |spot| self.card_across(&spot.output));
        (across - CARD_PADDING.left - CARD_PADDING.right).max(0.0)
    }

    fn pages_view(&self, style: &Style) -> View<Message> {
        let center = &self.center;
        let keyed = |page: Page| self.page_view(style, page).key(page).animate(TURN);
        let shown = match center.leaving {
            Some(leaving) => vec![
                keyed(center.page).opacity(0.0),
                keyed(leaving).visible_height(0.0).opacity(0.0),
            ],
            None => vec![keyed(center.page)],
        };
        overlay(shown).into()
    }

    fn page_view(&self, style: &Style, shown: Page) -> View<Message> {
        match shown {
            Page::Card => {
                let parts = vec![self.top_row(), self.controls_view()];
                column(parts).spacing(SPACING).into()
            }
            Page::Gallery => self.gallery_page(style),
            Page::Network => self.network_page(style),
            Page::Mobile => self.mobile_page(style),
            Page::Bluetooth => self.bluetooth_page(style),
            Page::Stream => self.stream_page(style),
            Page::Hdr => self.hdr_page(style),
            Page::Outputs => self.devices_page(style, false),
            Page::Inputs => self.devices_page(style, true),
            Page::Power => page(
                &tr!("power"),
                None,
                Message::Center(Event::Back),
                [
                    (tr!("suspend"), "suspend"),
                    (tr!("restart-4"), "restart"),
                    (tr!("power-off-2"), "power-off"),
                    (tr!("log-out-3"), "log-out"),
                ]
                .into_iter()
                .map(|(text, action)| {
                    choice(
                        style,
                        None,
                        &text,
                        false,
                        Message::Center(Event::Run(action)),
                    )
                })
                .collect(),
            ),
        }
    }

    fn top_row(&self) -> View<Message> {
        let backed = Center::top_row_backed();
        let button = |name: &str, tooltip: String, pressed: Event| {
            top_button(backed, name, tooltip, Message::Center(pressed))
        };
        let screenshot = button(
            "camera-photo-symbolic",
            tr!("take-a-screenshot-2"),
            Event::Screenshot,
        );
        let mut top = Vec::new();
        let mut after = Vec::new();
        if let Some(level) = self.battery_level() {
            top.extend(level);
            after.push(screenshot);
        } else {
            top.push(screenshot);
        }
        top.push(empty().expand_width());
        top.extend(after);
        top.push(self.edit_button());
        top.push(button(
            "emblem-system-symbolic",
            tr!("settings-2"),
            Event::Run("settings"),
        ));
        top.push(button(
            "system-lock-screen-symbolic",
            tr!("lock-screen"),
            Event::Run("lock"),
        ));
        top.push(button(
            "system-shutdown-symbolic",
            tr!("power-off-or-log-out"),
            Event::Open(Page::Power),
        ));
        row(top).spacing(TOP_SPACING).into()
    }

    fn battery_level(&self) -> Option<Vec<View<Message>>> {
        let (level, charge) = self.charge(false)?;
        let shown = vec![
            battery(&charge, TOP_SYMBOL).align(Align::Center, Align::Center),
            label(
                std::iter::once(percent(level))
                    .chain(self.center.time_left())
                    .collect::<Vec<_>>()
                    .join(" · "),
            )
            .font(BATTERY_FONT)
            .opacity(BATTERY_OPACITY)
            .align(Align::Start, Align::Center)
            .into(),
        ];
        if !Center::top_row_backed() {
            return Some(shown);
        }
        Some(vec![
            overlay![row(shown).spacing(TOP_SPACING).margin(Insets {
                top: 0.0,
                right: BATTERY_SIDES,
                bottom: 0.0,
                left: BATTERY_SIDES,
            })]
            .min_size(0.0, TOP_BUTTON)
            .radius(meridian_toolkit::style::control_radius(TOP_BUTTON))
            .background(paint::GLASS_CONTROL)
            .inset()
            .into(),
        ])
    }
}

pub(super) fn frame_escape(keystroke: &meridian_toolkit::Keystroke) -> Option<Message> {
    (keystroke.pressed && keystroke.keysym == Keysym::Escape)
        .then_some(Message::Center(Event::Escape))
}
