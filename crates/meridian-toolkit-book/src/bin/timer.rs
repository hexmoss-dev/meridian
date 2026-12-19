use std::{process::ExitCode, time::Duration};

use meridian_toolkit::{paint, prelude::*, subscription};

const ID: &str = "com.example.Timer";

// ANCHOR: presets
const PRESETS: [(&str, u32); 3] = [("5 min", 5 * 60), ("15 min", 15 * 60), ("25 min", 25 * 60)];
// ANCHOR_END: presets

// ANCHOR: message
#[derive(Debug, Clone)]
enum Message {
    PickPreset(usize),
    Toggle,
    Reset,
    Tick,
}
// ANCHOR_END: message

// ANCHOR: state
struct TimerApp {
    preset: usize,
    total_secs: u32,
    remaining_secs: u32,
    running: bool,
    sender: Sender<Message>,
}

impl TimerApp {
    fn new(sender: Sender<Message>) -> Self {
        let total = PRESETS[2].1;
        Self {
            preset: 2,
            total_secs: total,
            remaining_secs: total,
            running: false,
            sender,
        }
    }

    fn formatted(&self) -> String {
        format!(
            "{:02}:{:02}",
            self.remaining_secs / 60,
            self.remaining_secs % 60
        )
    }

    fn elapsed_fraction(&self) -> f32 {
        if self.total_secs == 0 {
            return 0.0;
        }
        let elapsed = self.total_secs.saturating_sub(self.remaining_secs);
        elapsed as f32 / self.total_secs as f32
    }
}
// ANCHOR_END: state

impl App for TimerApp {
    type Message = Message;

    // ANCHOR: update
    fn update(&mut self, message: Message) {
        match message {
            Message::PickPreset(index) => {
                if let Some(&(_, secs)) = PRESETS.get(index) {
                    self.preset = index;
                    self.total_secs = secs;
                    self.remaining_secs = secs;
                    self.running = false;
                }
            }
            Message::Toggle => {
                if self.remaining_secs == 0 {
                    self.remaining_secs = self.total_secs;
                }
                self.running = !self.running;
            }
            Message::Reset => {
                self.running = false;
                self.remaining_secs = self.total_secs;
            }
            Message::Tick => {
                if !self.running {
                    return;
                }
                self.remaining_secs = self.remaining_secs.saturating_sub(1);
                if self.remaining_secs == 0 {
                    self.running = false;
                    self.sender.toast("Time is up");
                }
            }
        }
    }
    // ANCHOR_END: update

    // ANCHOR: subscriptions
    fn subscriptions(&self, _: &Context) -> Vec<Subscription<Message>> {
        if self.running {
            vec![subscription::every(Duration::from_secs(1)).map(|_| Message::Tick)]
        } else {
            Vec::new()
        }
    }
    // ANCHOR_END: subscriptions

    // ANCHOR: body
    fn body(&self, _: &Context) -> Body<Message> {
        let presets = toggle_group(
            PRESETS
                .iter()
                .enumerate()
                .map(|(at, (name, _))| Toggle::text(*name, Message::PickPreset(at))),
            Some(self.preset),
        );

        let clock = label(self.formatted()).font(Font::LARGE_TITLE.size(44.0));
        let bar = progress(paint::ACCENT, self.elapsed_fraction());

        let primary = button(if self.running { "Pause" } else { "Start" })
            .suggested()
            .on_press(Message::Toggle);
        let reset = button("Reset")
            .enabled(self.remaining_secs != self.total_secs || self.running)
            .on_press(Message::Reset);

        let content = col![
            presets.align(Align::Center, Align::Center),
            clock.align(Align::Center, Align::Center),
            bar,
            row![primary, reset]
                .spacing(10.0)
                .align(Align::Center, Align::Center),
        ]
        .spacing(22.0)
        .margin(Insets::all(28.0))
        .clamp(360.0, 260.0)
        .align(Align::Center, Align::Center);

        Body::page(Page::new(content))
            .window_title("Timer")
            .shortcut("space", Message::Toggle)
            .shortcut("r", Message::Reset)
    }
    // ANCHOR_END: body
}

// ANCHOR: main
fn main() -> ExitCode {
    Program::new(ID)
        .name("Timer")
        .size(440, 340)
        .min_size(340, 300)
        .run(TimerApp::new)
}
// ANCHOR_END: main

// ANCHOR: tests
#[cfg(test)]
mod tests {
    use meridian_toolkit::testing::AppDriver;

    use super::*;

    #[test]
    fn preset_changes_the_duration_and_start_counts_down() {
        let mut app = AppDriver::new(TimerApp::new);
        assert!(app.shows("25:00"));

        app.press("5 min");
        assert!(app.shows("05:00"));

        app.press("Start");
        assert!(app.shows("Pause"));

        app.send(Message::Tick);
        assert!(app.shows("04:59"));

        app.press("Reset");
        assert!(app.shows("05:00"));
        assert!(app.shows("Start"));
    }
}
// ANCHOR_END: tests
