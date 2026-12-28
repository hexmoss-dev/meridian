use serde_json::json;

use super::SliderSpec;

#[test]
fn slider_spec_drops_inverted_empty_negative_step_or_non_finite_ranges() {
    for invalid in [
        json!({"type": "slider", "id": "x", "min": 2}),
        json!({"type": "slider", "id": "x", "min": 1, "max": 1}),
        json!({"type": "slider", "id": "x", "min": 0, "max": 1, "step": -0.1}),
        json!({"type": "slider", "id": "x", "min": -1e308, "max": 1e308}),
    ] {
        assert!(
            SliderSpec::parse(&invalid, None).is_none(),
            "should drop {invalid}"
        );
    }
    let valid = json!({"type": "slider", "id": "x", "min": 0, "max": 1});
    assert!(SliderSpec::parse(&valid, Some(f64::NAN)).is_none());
    assert!(SliderSpec::parse(&valid, Some(f64::INFINITY)).is_none());
}

#[test]
fn slider_spec_quantizes_and_clamps_valid_ranges() {
    let part = json!({
        "type": "slider",
        "id": "vol",
        "min": 10.0,
        "max": 20.0,
        "step": 2.5,
        "value": 15.0
    });
    let spec = SliderSpec::parse(&part, None).expect("valid slider");
    assert!((spec.share - 0.5).abs() < 1e-6);
    assert!((spec.value_at(0.3) - 12.5).abs() < 1e-6);
    assert!((spec.value_at(1.5) - 20.0).abs() < 1e-6);
    assert!((spec.value_at(f32::NAN) - 10.0).abs() < 1e-6);

    let continuous = json!({"type": "slider", "id": "c", "step": 0.0, "value": 5.0});
    let spec = SliderSpec::parse(&continuous, None).expect("continuous slider");
    assert!((spec.share - 1.0).abs() < 1e-6);
    assert!((spec.value_at(0.25) - 0.25).abs() < 1e-6);
}

#[test]
fn fitted_image_size_caps_tall_and_wide_images_preserving_aspect_ratio() {
    use super::{CARD_LEAST, IMAGE_MAX_HEIGHT, fitted_image_size};

    let (wide_w, wide_h) = fitted_image_size(520, 260);
    assert!((wide_w - CARD_LEAST).abs() < 1e-3);
    assert!((wide_h - 130.0).abs() < 1e-3);

    let (tall_w, tall_h) = fitted_image_size(200, 1200);
    assert!(
        tall_h <= IMAGE_MAX_HEIGHT + 1e-3,
        "tall image height must cap at {IMAGE_MAX_HEIGHT}, got {tall_h}"
    );
    assert!((tall_w - 40.0).abs() < 1e-3);
    assert!((tall_h - IMAGE_MAX_HEIGHT).abs() < 1e-3);

    assert_eq!(fitted_image_size(100, 80), (100.0, 80.0));
    assert_eq!(fitted_image_size(0, 100), (0.0, 0.0));
    assert_eq!(fitted_image_size(100, 0), (0.0, 0.0));
}

#[test]
fn custom_applet_card_caps_width_and_scrolls_tall_body() {
    use std::rc::Rc;

    use meridian_toolkit::{
        Align, Context, Placed, WidgetLayout,
        surface::{Component, Surface, WindowOptions, window},
        testing::Driver,
    };

    use super::{CARD_MAX_HEIGHT, CARD_PADDING, CARD_WIDEST, Event, applet_card, build_card};

    #[derive(Clone)]
    enum Msg {
        Placed(Placed),
        Applet,
    }

    struct CardHarness {
        card: serde_json::Value,
        placed: Option<Placed>,
    }

    impl Component for CardHarness {
        type Message = Msg;

        fn update(&mut self, msg: Msg) {
            if let Msg::Placed(placed) = msg {
                self.placed = Some(placed);
            }
        }

        fn view(&self, _cx: &Context) -> Vec<Surface<Msg>> {
            let wrap: Rc<dyn Fn(Event) -> Msg> = Rc::new(|_| Msg::Applet);
            let card = applet_card(build_card(&self.card, &|_| None, &|_| None, &wrap))
                .align(Align::Start, Align::Start)
                .on_placed(Msg::Placed);
            vec![window("card-probe", WindowOptions::default(), card)]
        }
    }

    let widgets: Vec<_> = (0..40)
        .map(|i| {
            json!({
                "type": "row",
                "id": format!("row-{i}"),
                "title": format!("Row {i}"),
                "value": "VeryLongRowValueSegment".repeat(12),
            })
        })
        .collect();
    for busy in [false, true] {
        let card = json!({
            "title": "ExtremelyLongCustomAppletCardTitleSegment".repeat(10),
            "busy": busy,
            "widgets": widgets,
        });
        let driver = Driver::with_size(1200.0, 1000.0, move |_| CardHarness {
            card: card.clone(),
            placed: None,
        });
        let placed = driver.with(|h| h.placed).expect("card must be placed");
        let max_outer_width = CARD_WIDEST + 2.0 * CARD_PADDING;
        assert!(
            placed.width <= max_outer_width + 1.0,
            "custom applet card width (busy={busy}) must cap at {max_outer_width} px, got {}",
            placed.width
        );
        let max_outer_height = CARD_MAX_HEIGHT + 80.0;
        assert!(
            placed.height <= max_outer_height,
            "tall custom applet card (busy={busy}) must scroll within bounded height (<={max_outer_height}), got {}",
            placed.height
        );
    }
}
