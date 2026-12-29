use meridian_toolkit::{
    Placed,
    surface::{WindowOptions, window},
    testing::Driver,
};

use super::*;

#[derive(Debug, Clone, PartialEq)]
enum ProbeMsg {
    Chosen(Choice),
    Close,
    CardPlaced(Placed),
    LabelPlaced(Placed),
}

struct Probe {
    chosen: Option<Choice>,
    closed: bool,
    card: Option<Placed>,
    names: Option<[&'static str; 4]>,
    measured_label: Option<Placed>,
}

impl Component for Probe {
    type Message = ProbeMsg;

    fn choices(&self, session: Choices) -> Choices {
        session.for_shell()
    }

    fn update(&mut self, message: ProbeMsg) {
        match message {
            ProbeMsg::Chosen(choice) => self.chosen = Some(choice),
            ProbeMsg::Close => self.closed = true,
            ProbeMsg::CardPlaced(placed) => self.card = Some(placed),
            ProbeMsg::LabelPlaced(placed) => self.measured_label = Some(placed),
        }
    }

    fn view(&self, _: &Context) -> Vec<Surface<ProbeMsg>> {
        let card = match self.names {
            Some(names) => popup_card_with(ProbeMsg::Chosen, move |choice| {
                names[choice as usize].to_owned()
            }),
            None => popup_card(ProbeMsg::Chosen),
        }
        .on_placed(ProbeMsg::CardPlaced);
        let backdrop = popup_backdrop(card, ProbeMsg::Close);
        let root = match self.names {
            Some(names) => overlay![
                backdrop,
                label(names[Choice::Restart as usize])
                    .font(NAME_FONT)
                    .align(Align::Start, Align::Start)
                    .on_placed(ProbeMsg::LabelPlaced)
            ]
            .into(),
            None => backdrop,
        };
        vec![window("power-menu-probe", WindowOptions::default(), root)]
    }
}

fn start_probe() -> Driver<Probe> {
    Driver::with_size(1280.0, 800.0, |_| Probe {
        chosen: None,
        closed: false,
        card: None,
        names: None,
        measured_label: None,
    })
}

#[test]
fn power_popup_is_compact_centered_card_with_comfortable_touch_targets() {
    let driver = start_probe();
    let card = driver.with(|probe| probe.card).expect("card placed");
    assert!(
        card.width < 420.0 && card.height < 320.0,
        "power popup must be a compact floating card, got {card:?}"
    );
    assert!(
        card.x > 300.0 && card.y > 200.0,
        "power popup card must be centered in viewport, got {card:?}"
    );
    assert!(
        card.width >= 2.0 * 96.0 && card.height >= 2.0 * 72.0,
        "touch targets inside card must remain comfortable for tablet taps, got {card:?}"
    );
    for label_text in ["Power Off", "Restart", "Sleep", "Log Out"] {
        assert!(
            driver.shows(label_text),
            "power popup missing action {label_text}"
        );
    }
}

#[test]
fn power_popup_dispatches_choice_and_dismisses_on_escape_or_outside_tap() {
    let mut driver = start_probe();
    driver.press("Restart");
    assert_eq!(driver.with(|probe| probe.chosen), Some(Choice::Restart));

    let mut driver = start_probe();
    driver.shortcut("Escape");
    assert!(driver.with(|probe| probe.closed));

    let mut driver = start_probe();
    let card = driver.with(|probe| probe.card).expect("card placed");
    // Tap inside the card's inner padding: absorbed, must not dismiss.
    driver.click_at(card.x + 2.0, card.y + 2.0);
    assert!(
        !driver.with(|probe| probe.closed),
        "tap inside card padding must be absorbed"
    );
    // Tap outside the floating card: dismisses the popup.
    driver.click_at(16.0, 16.0);
    assert!(
        driver.with(|probe| probe.closed),
        "tap outside floating card must dismiss popup"
    );
}

#[test]
fn power_popup_tile_accommodates_ukrainian_restart_with_horizontal_margin() {
    let driver = Driver::with_size(1280.0, 800.0, |_| Probe {
        chosen: None,
        closed: false,
        card: None,
        names: Some(["Вимкнути", "Перезавантажити", "Сон", "Вийти"]),
        measured_label: None,
    });
    let card = driver.with(|probe| probe.card).expect("card placed");
    let restart_label = driver
        .with(|probe| probe.measured_label)
        .expect("Ukrainian restart label measured");
    let restart_tile = driver
        .drawn_background_of_key(("power-tile", Choice::Restart))
        .expect("restart tile rendered");
    let horizontal_margin = (restart_tile.rect.width - restart_label.width) / 2.0;
    assert!(
        horizontal_margin >= TILE_PADDING_X,
        "Ukrainian 'Перезавантажити' ({:.1} px) needs >= {:.1} px horizontal margin per side inside tile ({:.1} px), got {:.1} px",
        restart_label.width,
        TILE_PADDING_X,
        restart_tile.rect.width,
        horizontal_margin,
    );
    for choice in Choice::ALL {
        let tile = driver
            .drawn_background_of_key(("power-tile", choice))
            .unwrap_or_else(|| panic!("tile {choice:?} rendered"));
        assert!(
            (tile.rect.width - restart_tile.rect.width).abs() < 0.5
                && (tile.rect.height - restart_tile.rect.height).abs() < 0.5,
            "all tiles must stay uniform in size: {choice:?} was {:?}, restart was {:?}",
            tile.rect,
            restart_tile.rect,
        );
    }
    assert!(
        card.width < 420.0 && card.height < 320.0,
        "localized power popup must stay balanced and compact, got {card:?}"
    );
}

#[test]
fn power_popup_renders_and_dispatches_across_all_motion_presets() {
    use meridian_motion::MotionStyle;

    struct StyledProbe {
        motion_style: MotionStyle,
        chosen: Option<Choice>,
        card: Option<Placed>,
    }

    impl Component for StyledProbe {
        type Message = ProbeMsg;

        fn choices(&self, session: Choices) -> Choices {
            Choices {
                motion_style: self.motion_style,
                ..session.for_shell()
            }
        }

        fn update(&mut self, message: ProbeMsg) {
            match message {
                ProbeMsg::Chosen(choice) => self.chosen = Some(choice),
                ProbeMsg::CardPlaced(placed) => self.card = Some(placed),
                ProbeMsg::Close | ProbeMsg::LabelPlaced(_) => {}
            }
        }

        fn view(&self, cx: &Context) -> Vec<Surface<ProbeMsg>> {
            let card = popup_card_for_style(cx.style().motion_style, ProbeMsg::Chosen)
                .on_placed(ProbeMsg::CardPlaced);
            vec![
                window(
                    "power-style-probe",
                    WindowOptions::default(),
                    popup_backdrop(card, ProbeMsg::Close),
                )
                .fading(Spring::SWIFT),
            ]
        }
    }

    for motion_style in [
        MotionStyle::DepthPeel,
        MotionStyle::MagneticFan,
        MotionStyle::StackLift,
    ] {
        let mut driver = Driver::with_size(1280.0, 800.0, |_| StyledProbe {
            motion_style,
            chosen: None,
            card: None,
        });
        assert!(
            driver.with(|probe| probe.card).is_some(),
            "card laid out under {motion_style:?}"
        );
        driver.press("Sleep");
        assert_eq!(driver.with(|probe| probe.chosen), Some(Choice::Suspend));
    }
}
