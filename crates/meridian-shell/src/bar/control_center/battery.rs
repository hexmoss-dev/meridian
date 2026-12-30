//! The standalone battery panel applet: shows charge on machines with a
//! battery (honoring the percentage display settings) and opens a compact
//! status and power-mode card.

use meridian_config::groups;
use meridian_locale::tr;
use meridian_toolkit::{
    Align, Font, Insets, View, Weight, Widget, WidgetAccess, WidgetLayout, WidgetLook, battery,
    column, label, row, style::Style,
};

use super::{
    CHARGING, DISCHARGING, Event, FULLY_CHARGED, PENDING_CHARGE, PENDING_DISCHARGE,
    parts::{
        COMPACT_CHOICES_SPACING, COMPACT_HEADING_PADDING, COMPACT_PAGE_SPACING, TOP_SYMBOL,
        choice_sized, section_heading,
    },
    percent,
    view::BATTERY_CARD_WIDTH,
};
use crate::{
    bar::{
        Bars, Message, Spot,
        applets::{BarSurface, FONT, ICON, ICON_SIDES, PROGRAM_SIDES},
    },
    control_center::bus,
};

const BATTERY_SPACING: f32 = 4.0;
const HEADER_SPACING: f32 = 10.0;
const LEVEL_FONT: Font = Font::BODY.weight(Weight::BOLD).size(14.0);
const STATUS_FONT: Font = Font::BODY.size(10.5);
const STATUS_OPACITY: f32 = meridian_toolkit::style::Glass::DIM_OPACITY;

impl Bars {
    pub(in crate::bar) fn battery_open(&self) -> bool {
        self.open
            .as_ref()
            .is_some_and(|open| meridian_applets::kind(&open.instance) == "battery")
    }

    pub(in crate::bar) fn battery_applet_view(
        &self,
        style: &Style,
        surface: BarSurface,
        spot: &Spot,
    ) -> Option<View<Message>> {
        let panel = Self::panel();
        let written = panel.battery_percentage;
        let inside =
            written && panel.battery_percentage_place == groups::BatteryPercentagePlace::Inside;
        let (level, charge) = self.charge(inside)?;
        let mut shown = vec![battery(&charge, ICON).align(Align::Center, Align::Center)];
        let sides = if written && !inside {
            shown.push(
                label(percent(level))
                    .font(FONT)
                    .align(Align::Start, Align::Center)
                    .into(),
            );
            PROGRAM_SIDES
        } else {
            ICON_SIDES
        };
        let button = self
            .button(
                surface,
                spot,
                row(shown).spacing(BATTERY_SPACING).into(),
                sides,
            )
            .tooltip(tr!("battery"));
        Some(self.opening_card(style, spot, button, || {
            self.battery_card(style, &spot.output)
        }))
    }

    fn battery_card(&self, style: &Style, output: &str) -> View<Message> {
        let Some((percentage, state)) = self.center.battery() else {
            return meridian_toolkit::empty();
        };
        let Some((_, charge)) = self.charge(false) else {
            return meridian_toolkit::empty();
        };
        let mut parts: Vec<View<Message>> =
            vec![self.battery_card_header(percentage, state, charge)];
        self.battery_power_modes_section(style, &mut parts);
        parts.push(choice_sized(
            style,
            Some("emblem-system-symbolic"),
            &tr!("power-settings"),
            false,
            true,
            Message::Center(Event::Held("power")),
        ));
        self.status_card(
            output,
            BATTERY_CARD_WIDTH,
            column(parts).spacing(COMPACT_PAGE_SPACING).into(),
        )
    }

    fn battery_card_header(
        &self,
        percentage: f64,
        state: u32,
        charge: meridian_toolkit::Charge,
    ) -> View<Message> {
        let mut header_lines: Vec<View<Message>> = vec![
            label(percent(percentage))
                .font(LEVEL_FONT)
                .align(Align::Start, Align::Center)
                .into(),
        ];
        if let Some(status) = battery_status_line(state, self.center.time_left()) {
            header_lines.push(
                label(status)
                    .font(STATUS_FONT)
                    .opacity(STATUS_OPACITY)
                    .ellipsize()
                    .align(Align::Start, Align::Center)
                    .into(),
            );
        }
        row![
            battery(&charge, TOP_SYMBOL).align(Align::Center, Align::Center),
            column(header_lines).expand_width(),
        ]
        .spacing(HEADER_SPACING)
        .margin(Insets {
            top: 4.0,
            right: COMPACT_HEADING_PADDING.right,
            bottom: 4.0,
            left: COMPACT_HEADING_PADDING.left,
        })
        .into()
    }

    fn battery_power_modes_section(&self, style: &Style, parts: &mut Vec<View<Message>>) {
        if !bus::owned(self.center.services.profiles.as_ref()) {
            return;
        }
        let (modes, active) = self.center.power_modes();
        if modes.is_empty() {
            return;
        }
        parts.push(section_heading(&tr!("power-mode"), None, true).key(("section", "power-mode")));
        let rows: Vec<View<Message>> = modes
            .into_iter()
            .filter_map(|mode| {
                let (icon, name) = super::controls::profile_display(mode)?;
                Some(
                    choice_sized(
                        style,
                        Some(icon),
                        &name,
                        mode == active,
                        true,
                        Message::Center(Event::PowerMode(mode)),
                    )
                    .key(("power-mode", mode)),
                )
            })
            .collect();
        parts.push(column(rows).spacing(COMPACT_CHOICES_SPACING).into());
    }
}

fn battery_status_line(state: u32, time_left: Option<String>) -> Option<String> {
    let status = match state {
        CHARGING => Some(tr!("charging")),
        DISCHARGING | PENDING_DISCHARGE => Some(tr!("on-battery")),
        FULLY_CHARGED => Some(tr!("fully-charged")),
        PENDING_CHARGE => Some(tr!("not-charging")),
        _ => None,
    };
    let joined: Vec<String> = status.into_iter().chain(time_left).collect();
    (!joined.is_empty()).then(|| joined.join(" · "))
}

#[cfg(test)]
mod tests;
