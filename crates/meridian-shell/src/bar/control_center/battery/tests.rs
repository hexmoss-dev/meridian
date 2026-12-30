use meridian_toolkit::{
    Align, Context, Tint, Widget, WidgetLayout,
    style::{Choices, Style},
    surface::{Component, Surface, WindowOptions, window},
    testing::Driver,
};

use super::*;
use crate::bar::control_center::view::{BATTERY_CARD_WIDTH, status_card_box};

struct BatteryCardProbe {
    percentage: f64,
    state: u32,
    tint: Tint,
    time_left_seconds: Option<i64>,
    wrapped: bool,
}

impl Component for BatteryCardProbe {
    type Message = Message;

    fn choices(&self, _: Choices) -> Choices {
        Choices::default()
    }

    fn update(&mut self, _: Message) {}

    fn view(&self, _cx: &Context) -> Vec<Surface<Message>> {
        let content = battery_card_content(
            self.percentage,
            self.state,
            self.tint,
            self.time_left_seconds,
        );
        let root = if self.wrapped {
            status_card_box(BATTERY_CARD_WIDTH, content)
                .align(Align::Start, Align::Start)
                .key("battery-card")
        } else {
            content
                .min_size(BATTERY_CARD_WIDTH, 0.0)
                .max_width(BATTERY_CARD_WIDTH)
                .align(Align::Start, Align::Start)
        };
        vec![window(
            "battery-card-probe",
            WindowOptions::new(),
            meridian_toolkit::overlay![root],
        )]
    }
}

#[test]
fn battery_charge_fraction_clamps_out_of_range_and_non_finite_values() {
    assert!((battery_charge_fraction(0.0) - 0.0).abs() < 1e-6);
    assert!((battery_charge_fraction(67.0) - 0.67).abs() < 1e-6);
    assert!((battery_charge_fraction(100.0) - 1.0).abs() < 1e-6);
    assert!((battery_charge_fraction(140.0) - 1.0).abs() < 1e-6);
    assert!((battery_charge_fraction(-12.0) - 0.0).abs() < 1e-6);
    assert!((battery_charge_fraction(f64::NAN) - 0.0).abs() < 1e-6);
    assert!((battery_charge_fraction(f64::INFINITY) - 0.0).abs() < 1e-6);
    assert!((battery_charge_fraction(f64::NEG_INFINITY) - 0.0).abs() < 1e-6);
}

fn same_color(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-4)
}

fn content_backgrounds(
    driver: &Driver<BatteryCardProbe>,
) -> Vec<meridian_toolkit::canvas::Rectangle> {
    driver
        .drawn_backgrounds()
        .into_iter()
        .filter(|rect| rect.rect.width < 400.0 || rect.rect.height < 400.0)
        .collect()
}

fn rendered_fill_color(percentage: f64, state: u32, saving: bool) -> (Tint, [f32; 4]) {
    let tint = battery_tint(percentage, state, saving, 20.0, 5.0);
    let driver = Driver::with_size(400.0, 400.0, move |_| BatteryCardProbe {
        percentage,
        state,
        tint,
        time_left_seconds: None,
        wrapped: false,
    });
    let track = driver
        .drawn_background_of_key("battery-charge-bar")
        .expect("charge bar track");
    let fill = content_backgrounds(&driver)
        .into_iter()
        .find(|rect| !same_color(rect.color, track.color))
        .expect("charge bar fill");
    (tint, fill.color)
}

#[test]
fn battery_tint_and_bar_paint_match_battery_states() {
    let style = Style::new(Choices::default());
    let cases = [
        (
            42.0,
            CHARGING,
            false,
            Tint::Plugged,
            style.success.background,
        ),
        (
            100.0,
            FULLY_CHARGED,
            false,
            Tint::Plugged,
            style.success.background,
        ),
        (
            80.0,
            PENDING_CHARGE,
            false,
            Tint::Plugged,
            style.success.background,
        ),
        (
            20.0,
            DISCHARGING,
            false,
            Tint::Low,
            style.warning.background,
        ),
        (67.0, DISCHARGING, true, Tint::Low, style.warning.background),
        (
            5.0,
            DISCHARGING,
            true,
            Tint::Critical,
            style.error.background,
        ),
        (
            67.0,
            DISCHARGING,
            false,
            Tint::Plain,
            style.accent.background,
        ),
    ];
    for (percentage, state, saving, expected_tint, expected_color) in cases {
        let (tint, color) = rendered_fill_color(percentage, state, saving);
        assert_eq!(tint, expected_tint);
        assert!(
            same_color(color, expected_color),
            "percentage={percentage} state={state} saving={saving}: got {color:?}, expected {expected_color:?}"
        );
    }
}

#[test]
fn battery_footer_formats_time_estimates_and_fallback_statuses() {
    assert_eq!(
        battery_footer(DISCHARGING, Some(14_880)),
        Some(BatteryFooter::Estimate {
            label: "Time until empty".to_owned(),
            duration: "4 h 8 min".to_owned(),
        })
    );
    assert_eq!(
        battery_footer(PENDING_DISCHARGE, Some(2_700)),
        Some(BatteryFooter::Estimate {
            label: "Time until empty".to_owned(),
            duration: "45 min".to_owned(),
        })
    );
    assert_eq!(
        battery_footer(CHARGING, Some(3_600)),
        Some(BatteryFooter::Estimate {
            label: "Time until full".to_owned(),
            duration: "1 h".to_owned(),
        })
    );
    assert_eq!(
        battery_footer(CHARGING, Some(20)),
        Some(BatteryFooter::Estimate {
            label: "Time until full".to_owned(),
            duration: "Under a minute".to_owned(),
        })
    );
    assert_eq!(
        battery_footer(CHARGING, None),
        Some(BatteryFooter::Status("Charging".to_owned()))
    );
    assert_eq!(
        battery_footer(CHARGING, Some(0)),
        Some(BatteryFooter::Status("Charging".to_owned()))
    );
    assert_eq!(
        battery_footer(DISCHARGING, None),
        Some(BatteryFooter::Status("On Battery".to_owned()))
    );
    assert_eq!(
        battery_footer(FULLY_CHARGED, None),
        Some(BatteryFooter::Status("Fully Charged".to_owned()))
    );
    assert_eq!(
        battery_footer(PENDING_CHARGE, None),
        Some(BatteryFooter::Status("Not Charging".to_owned()))
    );
    assert_eq!(battery_footer(0, None), None);
}

#[test]
fn battery_popup_shows_charge_and_footer_without_power_controls() {
    let driver = Driver::with_size(400.0, 400.0, |_| BatteryCardProbe {
        percentage: 67.0,
        state: DISCHARGING,
        tint: Tint::Plain,
        time_left_seconds: Some(14_880),
        wrapped: true,
    });

    assert_eq!(
        driver.texts(),
        vec!["Battery Charge", "67%", "Time until empty", "4 h 8 min"]
    );
    let progress_value = driver
        .numeric_value_of("Battery")
        .expect("progress bar numeric value");
    assert!((progress_value - 67.0).abs() < 1e-4, "{progress_value}");
    for forbidden in [
        "Power Mode",
        "Power Saver",
        "Balanced",
        "Performance",
        "Power Settings",
    ] {
        assert!(
            !driver.shows(forbidden),
            "standalone battery popup must not show {forbidden}"
        );
    }

    let card = driver
        .drawn_background_of_key("battery-card")
        .expect("battery card background");
    assert!(
        (card.rect.width - (BATTERY_CARD_WIDTH + 2.0 * meridian_toolkit::MENU_PADDING)).abs() < 0.5
    );

    let full_driver = Driver::with_size(400.0, 400.0, |_| BatteryCardProbe {
        percentage: 100.0,
        state: FULLY_CHARGED,
        tint: Tint::Plugged,
        time_left_seconds: None,
        wrapped: true,
    });
    assert_eq!(
        full_driver.texts(),
        vec!["Battery Charge", "100%", "Fully Charged"]
    );
    assert_eq!(full_driver.numeric_value_of("Battery"), Some(100.0));

    let unknown_driver = Driver::with_size(400.0, 400.0, |_| BatteryCardProbe {
        percentage: 50.0,
        state: 0,
        tint: Tint::Plain,
        time_left_seconds: None,
        wrapped: true,
    });
    assert_eq!(unknown_driver.texts(), vec!["Battery Charge", "50%"]);
}

#[test]
fn battery_popup_draws_only_charge_bar_without_duplicate_icon() {
    let style = Style::new(Choices::default());
    // Inspect content directly so only the progress bar track and fill draw rectangles
    // (a duplicated battery icon would add outlined body and nub rectangles).
    let driver = Driver::with_size(400.0, 400.0, |_| BatteryCardProbe {
        percentage: 67.0,
        state: CHARGING,
        tint: Tint::Plugged,
        time_left_seconds: Some(2_700),
        wrapped: false,
    });
    assert_eq!(
        driver.texts(),
        vec!["Battery Charge", "67%", "Time until full", "45 min"]
    );
    let rects = content_backgrounds(&driver);
    assert_eq!(
        rects.len(),
        2,
        "expected only progress track and fill rectangles, got {rects:?}"
    );
    assert!(
        rects.iter().all(|rect| rect.border.is_none()),
        "charge bar must not draw an outlined battery icon: {rects:?}"
    );
    let track = driver
        .drawn_background_of_key("battery-charge-bar")
        .expect("charge bar track");
    let expected_inner =
        BATTERY_CARD_WIDTH - CARD_CONTENT_PADDING.left - CARD_CONTENT_PADDING.right;
    assert!((track.rect.width - expected_inner).abs() < 0.5);
    let fill = rects
        .iter()
        .find(|rect| same_color(rect.color, style.success.background))
        .expect("charging progress fill in success green");
    assert!((fill.rect.width - expected_inner * 0.67).abs() < 0.5);
}
