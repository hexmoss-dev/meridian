//! The standalone battery panel applet: shows charge on machines with a
//! battery (honoring the percentage display settings) and opens a compact
//! charge and remaining-time card.

use meridian_config::groups;
use meridian_locale::tr;
use meridian_toolkit::{
    Align, Font, Insets, Paint, Tint, View, Widget, WidgetAccess, WidgetLayout, WidgetLook,
    battery, column, label, paint, progress, row, style::Style,
};

use super::{
    CHARGING, DISCHARGING, FULLY_CHARGED, PENDING_CHARGE, PENDING_DISCHARGE,
    parts::{COMPACT_HEADING_PADDING, PAGE_TITLE_FONT},
    percent,
    view::BATTERY_CARD_WIDTH,
};
use crate::bar::{
    Bars, Message, Spot,
    applets::{BarSurface, FONT, ICON, ICON_SIDES, PROGRAM_SIDES},
};

const BATTERY_SPACING: f32 = 4.0;
const CARD_SPACING: f32 = 8.0;
const ROW_SPACING: f32 = 8.0;
const CARD_CONTENT_PADDING: Insets = Insets {
    top: 6.0,
    right: COMPACT_HEADING_PADDING.right,
    bottom: 6.0,
    left: COMPACT_HEADING_PADDING.left,
};
const PERCENT_FONT: Font = PAGE_TITLE_FONT.tabular();
const STATUS_FONT: Font = Font::BODY.size(10.5);
const STATUS_OPACITY: f32 = meridian_toolkit::style::Glass::DIM_OPACITY;

#[derive(Debug, Clone, PartialEq, Eq)]
enum BatteryFooter {
    Estimate { label: String, duration: String },
    Status(String),
}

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
        Some(self.opening_card(style, spot, button, || self.battery_card(&spot.output)))
    }

    fn battery_card(&self, output: &str) -> View<Message> {
        let Some((percentage, state)) = self.center.battery() else {
            return meridian_toolkit::empty();
        };
        let Some((_, charge)) = self.charge(false) else {
            return meridian_toolkit::empty();
        };
        self.status_card(
            output,
            BATTERY_CARD_WIDTH,
            battery_card_content(
                percentage,
                state,
                charge.tint,
                self.center.time_left_seconds(),
            ),
        )
    }
}

pub(super) fn battery_tint(
    percentage: f64,
    state: u32,
    saving: bool,
    low: f64,
    critical: f64,
) -> Tint {
    Tint::of(
        percentage,
        matches!(state, CHARGING | FULLY_CHARGED | PENDING_CHARGE),
        saving,
        low,
        critical,
    )
}

fn battery_charge_fraction(percentage: f64) -> f32 {
    if percentage.is_finite() {
        (percentage / 100.0).clamp(0.0, 1.0) as f32
    } else {
        0.0
    }
}

fn battery_bar_paint(tint: Tint) -> Paint {
    match tint {
        Tint::Plugged => paint::SUCCESS,
        Tint::Low => paint::WARNING,
        Tint::Critical => paint::ERROR,
        _ => paint::ACCENT,
    }
}

fn battery_card_content(
    percentage: f64,
    state: u32,
    tint: Tint,
    time_left_seconds: Option<i64>,
) -> View<Message> {
    let header = row![
        label(tr!("battery-charge"))
            .font(PAGE_TITLE_FONT)
            .ellipsize()
            .expand_width()
            .align(Align::Start, Align::Center),
        label(percent(percentage))
            .font(PERCENT_FONT)
            .align(Align::End, Align::Center),
    ]
    .spacing(ROW_SPACING);
    let bar = progress(battery_bar_paint(tint), battery_charge_fraction(percentage))
        .accessible_name(tr!("battery"))
        .key("battery-charge-bar");
    let mut parts: Vec<View<Message>> = vec![header.into(), bar];
    if let Some(footer) = battery_footer(state, time_left_seconds) {
        parts.push(battery_footer_view(footer));
    }
    column(parts)
        .spacing(CARD_SPACING)
        .padding(CARD_CONTENT_PADDING)
        .into()
}

fn battery_footer_view(footer: BatteryFooter) -> View<Message> {
    match footer {
        BatteryFooter::Estimate {
            label: title,
            duration,
        } => row![
            label(title)
                .font(STATUS_FONT)
                .opacity(STATUS_OPACITY)
                .ellipsize()
                .expand_width()
                .align(Align::Start, Align::Center),
            label(duration)
                .font(STATUS_FONT.tabular())
                .opacity(STATUS_OPACITY)
                .align(Align::End, Align::Center),
        ]
        .spacing(ROW_SPACING)
        .into(),
        BatteryFooter::Status(status) => label(status)
            .font(STATUS_FONT)
            .opacity(STATUS_OPACITY)
            .ellipsize()
            .align(Align::Start, Align::Center)
            .into(),
    }
}

fn battery_footer(state: u32, seconds: Option<i64>) -> Option<BatteryFooter> {
    let remaining = seconds.filter(|&secs| secs > 0);
    match state {
        CHARGING => Some(match remaining {
            Some(secs) => BatteryFooter::Estimate {
                label: tr!("time-until-full"),
                duration: format_battery_duration(secs),
            },
            None => BatteryFooter::Status(tr!("charging")),
        }),
        DISCHARGING | PENDING_DISCHARGE => Some(match remaining {
            Some(secs) => BatteryFooter::Estimate {
                label: tr!("time-until-empty"),
                duration: format_battery_duration(secs),
            },
            None => BatteryFooter::Status(tr!("on-battery")),
        }),
        FULLY_CHARGED => Some(BatteryFooter::Status(tr!("fully-charged"))),
        PENDING_CHARGE => Some(BatteryFooter::Status(tr!("not-charging"))),
        _ => None,
    }
}

fn format_battery_duration(seconds: i64) -> String {
    let minutes = seconds.saturating_add(30) / 60;
    match (minutes / 60, minutes % 60) {
        (0, 0) => tr!("under-a-minute"),
        (0, minutes) => tr!("minutes-min", minutes = &minutes.to_string()),
        (hours, 0) => tr!("hours-h", hours = &hours.to_string()),
        (hours, minutes) => tr!(
            "hours-h-minutes-min",
            hours = &hours.to_string(),
            minutes = &minutes.to_string()
        ),
    }
}

#[cfg(test)]
mod tests;
