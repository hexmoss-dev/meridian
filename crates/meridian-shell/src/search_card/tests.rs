use meridian_toolkit::{
    Align, Context, Insets, View, Widget, WidgetInput, WidgetLayout, column, empty, overlay,
    style::{CONTINUOUS, Choices},
    surface::{Component, Surface, WindowOptions, window},
    testing::Driver,
};

use super::{
    Message,
    results::{Hit, Opens, themed},
    view::{FIELD, ROW, ROWS_PADDING, WIDTH, card_frame, hit_row, row_radius},
};

struct CardProbe {
    choices: Choices,
    height: f32,
    include_row: bool,
}

impl Component for CardProbe {
    type Message = Message;

    fn choices(&self, _: Choices) -> Choices {
        self.choices
    }

    fn update(&mut self, _: Message) {}

    fn view(&self, cx: &Context) -> Vec<Surface<Message>> {
        let style = cx.style();
        let inside: View<Message> = if self.include_row {
            let hit = Hit {
                opens: Opens::Sum("4".to_owned()),
                title: "= 4".to_owned(),
                kind: "enter-copies-it",
                icon: themed("accessories-calculator-symbolic"),
            };
            column![
                empty().min_size(WIDTH, FIELD),
                overlay![hit_row(&hit, 0, true, row_radius(style)).key("hit-row")]
                    .min_size(WIDTH - 2.0 * ROWS_PADDING, ROW)
                    .margin(Insets::all(ROWS_PADDING)),
            ]
            .min_size(WIDTH, self.height)
            .into()
        } else {
            empty().min_size(WIDTH, self.height)
        };
        let card = card_frame(WIDTH, inside, style).align(Align::Center, Align::Start);
        vec![window("search-probe", WindowOptions::default(), card)]
    }
}

fn measured(choices: Choices, height: f32, include_row: bool) -> (f32, Option<f32>) {
    let driver = Driver::with_size(1200.0, 900.0, |_| CardProbe {
        choices,
        height,
        include_row,
    });
    let card = driver
        .drawn_glass_of_key("search-card")
        .expect("search card emits glass");
    let row = driver
        .drawn_background_of_key("hit-row")
        .map(|rect| rect.radii[0]);
    (card.radii[0], row)
}

#[test]
fn search_card_keeps_consistent_corner_radius_when_empty_or_populated() {
    for simple_corners in [false, true] {
        let divisor = if simple_corners { 1.0 } else { CONTINUOUS };
        for corner_scale in [0.0, 0.5, 1.0, 1.5, 2.0] {
            let choices = Choices {
                corner_scale,
                simple_corners,
                ..Choices::default()
            };
            let (empty_radius, _) = measured(choices, FIELD, false);
            let (populated_radius, row_radius) =
                measured(choices, FIELD + 1.0 + ROW + 2.0 * ROWS_PADDING, true);
            let (browse_radius, _) = measured(choices, (WIDTH * 0.75).round(), false);

            assert!(
                (empty_radius - populated_radius).abs() < 1e-4,
                "scale={corner_scale} simple={simple_corners}: empty={empty_radius} populated={populated_radius}"
            );
            assert!(
                (empty_radius - browse_radius).abs() < 1e-4,
                "scale={corner_scale} simple={simple_corners}: empty={empty_radius} browse={browse_radius}"
            );

            let row_radius = row_radius.expect("selected hit row paints background");
            let expected_row = (populated_radius - ROWS_PADDING / divisor).max(0.0);
            assert!(
                (row_radius - expected_row).abs() < 1e-4,
                "scale={corner_scale} simple={simple_corners}: outer={populated_radius} row={row_radius} expected_row={expected_row}"
            );
        }
    }
}

struct KeyProbe {
    stepping: bool,
    with_entry: bool,
    received: Vec<Message>,
}

impl Component for KeyProbe {
    type Message = Message;

    fn update(&mut self, message: Message) {
        self.received.push(message);
    }

    fn view(&self, _cx: &Context) -> Vec<Surface<Message>> {
        let layer = if self.with_entry {
            super::view::field_view("", self.stepping)
        } else {
            meridian_toolkit::button("Outside")
                .on_press(Message::Move(0))
                .into()
        };
        vec![window(
            "search-keys",
            WindowOptions::default(),
            super::root_overlay(vec![layer]),
        )]
    }
}

#[test]
fn escape_dismisses_root_overlay_when_focus_is_outside_entry() {
    let mut driver = Driver::with_size(800.0, 600.0, |_| KeyProbe {
        stepping: false,
        with_entry: false,
        received: Vec::new(),
    });
    driver.focus("Outside");
    driver.shortcut("Escape");
    assert!(
        driver.with(|probe| probe.received.iter().any(|m| matches!(m, Message::Close))),
        "Escape outside entry must close the search card"
    );
}

#[test]
fn shift_tab_moves_backward_and_browse_tab_steps_tiles() {
    use meridian_toolkit::Keysym;

    let mut search = Driver::with_size(800.0, 600.0, |_| KeyProbe {
        stepping: false,
        with_entry: true,
        received: Vec::new(),
    });
    search.shortcut("Tab");
    search.shortcut("<Shift>Tab");
    search.shortcut("ISO_Left_Tab");
    let moves: Vec<isize> = search.with(|probe| {
        probe
            .received
            .iter()
            .filter_map(|m| match *m {
                Message::Move(delta) => Some(delta),
                _ => None,
            })
            .collect()
    });
    assert_eq!(moves, vec![1, -1, -1]);

    let mut browse = Driver::with_size(800.0, 600.0, |_| KeyProbe {
        stepping: true,
        with_entry: true,
        received: Vec::new(),
    });
    browse.shortcut("Tab");
    browse.shortcut("<Shift>Tab");
    browse.shortcut("ISO_Left_Tab");
    let steps: Vec<Keysym> = browse.with(|probe| {
        probe
            .received
            .iter()
            .filter_map(|m| match *m {
                Message::Step(key) => Some(key),
                _ => None,
            })
            .collect()
    });
    assert_eq!(steps, vec![Keysym::Right, Keysym::Left, Keysym::Left]);
}

#[test]
fn search_card_uses_frosted_tier_card_glass_with_scheme_locked_ink() {
    use meridian_toolkit::canvas::Contrast;
    use meridian_toolkit::style::{DARK_GLASS_INK, LIGHT_GLASS_INK, Scheme, Style, Tier};

    for scheme in [Scheme::Light, Scheme::Dark] {
        let choices = Choices {
            scheme,
            glass: true,
            ..Choices::default()
        };
        let style = Style::new(choices);
        let driver = Driver::with_size(1200.0, 900.0, |_| CardProbe {
            choices,
            height: FIELD,
            include_row: false,
        });
        let glass = driver
            .drawn_glass_of_key("search-card")
            .expect("search card emits frosted glass");
        assert_eq!(glass.contrast, Contrast::None);
        assert_eq!(glass.frost, 3);
        assert_eq!(glass.at_edge, [true; 4]);
        let background = driver
            .drawn_background_of_key("search-card")
            .expect("search card paints frosted fill and rim");
        assert_eq!(background.color, style.glass(Tier::Card).fill);
        let expected_ink = if scheme == Scheme::Light {
            LIGHT_GLASS_INK
        } else {
            DARK_GLASS_INK
        };
        assert_eq!(style.glass(Tier::Card).foreground, expected_ink);
    }
}

#[test]
fn settings_search_hides_streaming_matches_when_stream_package_is_absent() {
    use meridian_pages::Availability;

    use super::results::matching_settings_pages;

    let without_stream = Availability {
        streaming: false,
        bluetooth: true,
        wifi: true,
    };
    let with_stream = Availability::all();

    let absent_streaming: Vec<&str> = matching_settings_pages("streaming", without_stream, false)
        .into_iter()
        .map(|page| page.name)
        .collect();
    assert!(
        !absent_streaming.contains(&"connectivity"),
        "streaming query must not surface Connectivity when meridian-stream is absent: {absent_streaming:?}"
    );

    let absent_connectivity: Vec<&str> =
        matching_settings_pages("connectivity", without_stream, false)
            .into_iter()
            .map(|page| page.name)
            .collect();
    assert!(absent_connectivity.contains(&"connectivity"));

    let present_streaming: Vec<&str> = matching_settings_pages("streaming", with_stream, false)
        .into_iter()
        .map(|page| page.name)
        .collect();
    assert!(present_streaming.contains(&"connectivity"));
}

#[test]
fn launcher_and_search_card_containers_render_under_all_motion_presets() {
    use meridian_motion::MotionStyle;

    struct StyledCardProbe {
        motion_style: MotionStyle,
        browsing: bool,
    }

    impl Component for StyledCardProbe {
        type Message = Message;

        fn choices(&self, session: Choices) -> Choices {
            Choices {
                motion_style: self.motion_style,
                ..session.for_shell()
            }
        }

        fn update(&mut self, _: Message) {}

        fn view(&self, cx: &Context) -> Vec<Surface<Message>> {
            let style = cx.style();
            let height = if self.browsing {
                (WIDTH * 0.75).round()
            } else {
                FIELD
            };
            let pose = if self.browsing {
                crate::motion::launcher_card_pose(style.motion_style)
            } else {
                crate::motion::card_pose(style.motion_style, crate::motion::SurfaceAnchor::Top)
            };
            let spring = crate::motion::search_card_spring(self.browsing);
            let card = crate::motion::apply_fade_pose(
                card_frame(WIDTH, empty().min_size(WIDTH, height), style)
                    .align(Align::Center, Align::Start),
                pose,
                spring,
            );
            vec![
                window(
                    "search-motion-probe",
                    WindowOptions::default(),
                    overlay![card],
                )
                .fading(spring),
            ]
        }
    }

    for motion_style in [
        MotionStyle::DepthPeel,
        MotionStyle::MagneticFan,
        MotionStyle::StackLift,
    ] {
        for browsing in [false, true] {
            let driver = Driver::with_size(1200.0, 900.0, |_| StyledCardProbe {
                motion_style,
                browsing,
            });
            assert!(
                driver.drawn_glass_of_key("search-card").is_some(),
                "card container must paint glass under {motion_style:?} (browsing={browsing})"
            );
        }
    }
}
