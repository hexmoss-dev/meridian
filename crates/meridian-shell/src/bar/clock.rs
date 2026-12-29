//! The local session time and Notification Center panel button.

use meridian_config::groups;
use meridian_locale::tr;
use meridian_time::{Clock, Written, ZonedDateTime};
use meridian_toolkit::{
    Align, Keysym, Side, View, WidgetAccess, WidgetInput, WidgetLayout, label, row, style::Style,
    symbol,
};

use super::{
    Bars, CardPlace, Message, Spot,
    applets::{BarSurface, FONT, ICON, MENU_GAP},
};

const BUTTON_SIDES: f32 = 12.0;
const INDICATOR_SPACING: f32 = 6.0;

impl Bars {
    pub(super) fn twelve_hour() -> bool {
        Self::panel().clock_format == groups::HourFormat::TwelveHour
    }

    fn clock_time(at: &ZonedDateTime, dated: bool, twelve_hour: bool) -> String {
        let panel = Self::panel();
        let clock = if twelve_hour {
            Clock::TwelveHour
        } else {
            Clock::TwentyFourHour
        };
        let time = meridian_time::time(at.time(), clock, panel.clock_seconds);
        let date = match (dated && panel.clock_weekday, dated && panel.clock_date) {
            (true, true) => Some(Written::ShortWeekdayDayMonth),
            (true, false) => Some(Written::ShortWeekday),
            (false, true) => Some(Written::ShortDayMonth),
            (false, false) => None,
        };
        match date {
            Some(written) => format!("{} {time}", meridian_time::date(at.date(), written)),
            None => time,
        }
    }

    pub(super) fn clock_text(&self) -> String {
        let Some(now) = &self.now else {
            return String::new();
        };
        Self::clock_time(now, true, Self::twelve_hour())
    }

    pub(super) fn notification_center_view(
        &self,
        style: &Style,
        surface: BarSurface,
        spot: &Spot,
    ) -> View<Message> {
        let mut content = Vec::new();
        if Self::quiet() {
            content.push(
                symbol("notifications-disabled-symbolic", ICON).align(Align::Center, Align::Center),
            );
        }
        content.push(label(self.clock_text()).font(FONT).into());
        let output = spot.output.clone();
        let button = self
            .button(
                surface,
                spot,
                row(content).spacing(INDICATOR_SPACING).into(),
                BUTTON_SIDES,
            )
            .opens_menu()
            .tooltip(tr!("notification-center"))
            .on_placed(move |placed| {
                Message::Card(CardPlace::Button(output.clone(), "clock", placed))
            });
        if self.open.as_ref() != Some(spot) {
            return button;
        }
        button
            .popover(
                Side::Bottom,
                self.notification_center_frame(style, &spot.output),
            )
            .popover_offset(0.0, MENU_GAP)
            .on_popover_placed(|placed| Message::Card(CardPlace::Surface(placed)))
            .on_popover_dismissed(Message::MenuClosed)
    }

    fn notification_center_frame(&self, style: &Style, output: &str) -> View<Message> {
        self.card_frame(
            style,
            output,
            "clock",
            self.notification_center_content(style.motion_style),
            None,
            notification_center_escape,
        )
    }
}

fn notification_center_escape(keystroke: &meridian_toolkit::Keystroke) -> Option<Message> {
    (keystroke.pressed && keystroke.keysym == Keysym::Escape).then_some(Message::MenuClosed)
}
