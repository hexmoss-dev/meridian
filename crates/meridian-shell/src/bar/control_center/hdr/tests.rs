use meridian_toolkit::{
    Context,
    surface::{Component, Surface, WindowOptions, window},
    testing::Driver,
};

use super::{HdrPeak, HdrPressAction, hdr_press_action, hdr_tile_view};
use crate::{
    bar::{
        Message,
        control_center::{
            Event, Page,
            controls::{CONTROLS, Control},
            sound::Slider,
        },
    },
    control_center::layout::Size,
};

struct HdrTile {
    on: bool,
    multi_capable: bool,
    peaks: Vec<HdrPeak>,
    events: Vec<Event>,
}

impl HdrTile {
    fn control() -> &'static Control {
        CONTROLS
            .iter()
            .find(|control| control.id == "hdr")
            .expect("hdr control")
    }
}

impl Component for HdrTile {
    type Message = Message;

    fn update(&mut self, message: Message) {
        if let Message::Center(event) = message {
            if let Event::Slide(Slider::Peak(ref connector), value, _) = event
                && let Some(peak) = self
                    .peaks
                    .iter_mut()
                    .find(|peak| peak.connector == *connector)
            {
                peak.level = value;
            }
            self.events.push(event);
        }
    }

    fn view(&self, _: &Context) -> Vec<Surface<Message>> {
        vec![window(
            "hdr-tile",
            WindowOptions::new().title("HDR Tile"),
            hdr_tile_view(
                Self::control(),
                Size::Medium,
                (self.on, true),
                self.multi_capable,
                &self.peaks,
            ),
        )]
    }
}

#[test]
fn hdr_off_renders_as_toggle_tile_without_slider() {
    let mut driver = Driver::with_size(173.0, 52.0, |_| HdrTile {
        on: false,
        multi_capable: false,
        peaks: Vec::new(),
        events: Vec::new(),
    });
    assert!(driver.shows("HDR"));
    assert!(driver.shows("Off"));
    assert_eq!(driver.numeric_value_of("HDR"), None);
    driver.press("HDR");
    assert!(
        driver
            .with(|tile| { matches!(tile.events.as_slice(), [Event::Pressed(id)] if id == "hdr") })
    );
}

#[test]
fn hdr_on_single_display_transforms_into_slider_and_icon_toggles_off() {
    let mut driver = Driver::with_size(173.0, 52.0, |_| HdrTile {
        on: true,
        multi_capable: false,
        peaks: vec![HdrPeak {
            connector: "DP-1".to_owned(),
            title: "HDR".to_owned(),
            level: 0.5,
        }],
        events: Vec::new(),
    });
    assert!((driver.numeric_value_of("HDR").expect("HDR slider") - 50.0).abs() < 1e-3);

    driver.set_value("HDR", 80.0);
    assert!(driver.with(|tile| {
        tile.events.iter().any(|event| {
            matches!(
                event,
                Event::Slide(Slider::Peak(name), value, false)
                    if name == "DP-1" && (*value - 0.8).abs() < 1e-3
            )
        })
    }));

    driver.increment("HDR");
    assert!((driver.numeric_value_of("HDR").expect("stepped HDR") - 85.0).abs() < 1e-3);

    driver.press("Turn Off");
    assert!(driver.with(|tile| {
        tile.events
            .iter()
            .any(|event| matches!(event, Event::Pressed(id) if id == "hdr"))
    }));
    assert_eq!(hdr_press_action(&["DP-1"]), HdrPressAction::Switch("DP-1"));
}

#[test]
fn hdr_on_multi_display_exposes_picker_and_press_opens_hdr_page() {
    let mut driver = Driver::with_size(173.0, 52.0, |_| HdrTile {
        on: true,
        multi_capable: true,
        peaks: vec![HdrPeak {
            connector: "DP-1".to_owned(),
            title: "HDR".to_owned(),
            level: 0.6,
        }],
        events: Vec::new(),
    });
    assert!((driver.numeric_value_of("HDR").expect("HDR slider") - 60.0).abs() < 1e-3);

    driver.press("All Displays");
    assert!(driver.with(|tile| {
        tile.events
            .iter()
            .any(|event| matches!(event, Event::Open(Page::Hdr)))
    }));
    driver.press("Displays");
    assert!(driver.with(|tile| {
        tile.events
            .iter()
            .any(|event| matches!(event, Event::Pressed(id) if id == "hdr"))
    }));
    assert_eq!(
        hdr_press_action(&["DP-1", "HDMI-A-1"]),
        HdrPressAction::OpenPage
    );
}
