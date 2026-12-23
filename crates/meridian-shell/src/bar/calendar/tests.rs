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
