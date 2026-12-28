use meridian_toolkit::{
    Context, overlay,
    style::{Choices, Scheme, Style},
    surface::{Component, Surface, WindowOptions, window},
    testing::Driver,
};

use super::{Area, CaptureChoice, Message, Mode, can_capture, overlay::size_label};

struct SizeBadgeProbe {
    choices: Choices,
    area: Area,
    scale: f64,
}

impl Component for SizeBadgeProbe {
    type Message = Message;

    fn choices(&self, _: Choices) -> Choices {
        self.choices
    }

    fn update(&mut self, _: Message) {}

    fn view(&self, _cx: &Context) -> Vec<Surface<Message>> {
        vec![window(
            "shot",
            WindowOptions::new(),
            overlay![size_label(&self.area, self.scale)],
        )]
    }
}

#[test]
fn size_label_uses_bar_glass_and_opaque_fallback_across_schemes() {
    let area = Area::new(40.0, 60.0, 320.0, 240.0);
    for scheme in [Scheme::Light, Scheme::Dark] {
        for glass in [true, false] {
            let choices = Choices {
                scheme,
                glass,
                ..Choices::default()
            };
            let style = Style::new(choices);
            let driver = Driver::with_size(600.0, 400.0, |_| SizeBadgeProbe {
                choices,
                area,
                scale: 2.0,
            });
            assert!(driver.shows("640 × 480"));
            let drawn = driver.drawn_background_of_key("size-label");
            if glass {
                if scheme == Scheme::Light {
                    let drawn = drawn.expect("light glass size-label cool sheen drawn");
                    assert_eq!(
                        drawn.color,
                        style.glass(meridian_toolkit::style::Tier::Bar).fill
                    );
                    assert_eq!(drawn.border, None);
                } else {
                    assert_eq!(drawn, None);
                }
                assert_eq!(
                    driver
                        .drawn_glass_of_key("size-label")
                        .expect("size-label glass emitted")
                        .frost,
                    2
                );
            } else {
                let drawn = drawn.expect("opaque size-label background drawn");
                assert_eq!(drawn.color, style.overlay.background);
                let border = drawn.border.expect("opaque bar border");
                assert_eq!(border.color, style.overlay.rim);
            }
        }
    }
}

#[test]
fn video_capturable_requires_two_physical_pixels_identifier_and_idle_recorder() {
    let choice = |width, height, scale, has_identifier| {
        Some(CaptureChoice {
            area: Area::new(0.0, 0.0, width, height),
            scale,
            has_alone: false,
            has_identifier,
        })
    };
    assert!(!can_capture(
        true,
        Mode::Selection,
        false,
        choice(80.0, 0.0, 1.0, false)
    ));
    assert!(!can_capture(
        true,
        Mode::Selection,
        false,
        choice(80.0, 1.0, 1.0, false)
    ));
    assert!(can_capture(
        true,
        Mode::Selection,
        false,
        choice(1.0, 1.0, 2.0, false)
    ));
    assert!(!can_capture(
        true,
        Mode::Selection,
        true,
        choice(120.0, 80.0, 1.0, false)
    ));
    assert!(!can_capture(
        true,
        Mode::Window,
        false,
        choice(300.0, 200.0, 1.0, false)
    ));
    assert!(can_capture(
        true,
        Mode::Window,
        false,
        choice(300.0, 200.0, 1.0, true)
    ));
}
