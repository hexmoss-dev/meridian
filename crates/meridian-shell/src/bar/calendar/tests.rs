use meridian_toolkit::{
    Context,
    surface::{Component, Surface, WindowOptions, window},
    testing::Driver,
};

use super::*;

#[test]
fn calendar_header_and_day_cells_are_keyboard_focusable_and_activatable() {
    struct CalendarHarness {
        events: Vec<&'static str>,
    }

    impl Component for CalendarHarness {
        type Message = Message;

        fn update(&mut self, message: Message) {
            match message {
                Message::Today => self.events.push("today"),
                Message::Turn(-1) => self.events.push("prev"),
                Message::Turn(1) => self.events.push("next"),
                Message::Choose(15) => self.events.push("day-15"),
                _ => {}
            }
        }

        fn view(&self, _: &Context) -> Vec<Surface<Message>> {
            let content = meridian_toolkit::column![
                month_heading("December 2026".to_owned()),
                day(
                    15,
                    DayIs {
                        today: false,
                        chosen: false,
                        other_month: false,
                    },
                    15,
                ),
            ];
            vec![window("calendar", WindowOptions::default(), content)]
        }
    }

    let mut driver = Driver::with_size(320.0, 200.0, |_| CalendarHarness { events: Vec::new() });
    for _ in 0..4 {
        driver.shortcut("Tab");
        driver.shortcut("Return");
    }
    assert_eq!(
        driver.with(|harness| harness.events.clone()),
        vec!["today", "prev", "next", "day-15"]
    );
}

#[test]
fn chosen_calendar_day_uses_glass_control_shades_instead_of_opaque_scheme_shades() {
    use meridian_toolkit::{
        Widget,
        style::{Choices, Scheme, Style},
    };

    struct ChosenDayHarness(Choices);

    impl Component for ChosenDayHarness {
        type Message = Message;

        fn choices(&self, _session: Choices) -> Choices {
            self.0
        }

        fn update(&mut self, _: Message) {}

        fn view(&self, _: &Context) -> Vec<Surface<Message>> {
            let cell = day(
                15,
                DayIs {
                    today: false,
                    chosen: true,
                    other_month: false,
                },
                15,
            )
            .key("chosen-day");
            vec![window("calendar-day", WindowOptions::default(), cell)]
        }
    }

    for scheme in [Scheme::Light, Scheme::Dark] {
        let choices = Choices {
            scheme,
            glass: true,
            ..Choices::default()
        };
        let style = Style::new(choices);
        let driver = Driver::with_size(120.0, 120.0, move |_| ChosenDayHarness(choices));
        let bg = driver
            .drawn_background_of_key("chosen-day")
            .expect("chosen day fill");
        let expected = style.controls(true).hover;
        assert!(
            (bg.color[3] - expected).abs() < 1e-4,
            "{scheme:?}: chosen calendar day on glass must use glass hover shade {expected}, got {}",
            bg.color[3]
        );
    }
}
