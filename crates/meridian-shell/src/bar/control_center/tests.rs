use super::*;

#[test]
fn screenshot_close_wait_matches_compositor_menu_fade_spring() {
    assert_eq!(CARD_FADE, Spring::QUICK);
}

#[test]
fn subpage_transition_direction_and_preset_poses_never_blank_card() {
    use meridian_motion::MotionStyle;

    for style in [
        MotionStyle::DepthPeel,
        MotionStyle::MagneticFan,
        MotionStyle::StackLift,
    ] {
        let root_pose = crate::motion::subpage_pose(style, false);
        let detail_pose = crate::motion::subpage_pose(style, true);
        assert!(root_pose.offset.0 < 0.0, "root card exits left");
        assert!(detail_pose.offset.0 > 0.0, "subpage enters from right");
    }
}
#[test]
fn light_probe_attempts_once_per_owner_and_resets_on_disconnect() {
    let mut probe = LightProbe::Unprobed;
    let mut generation = 0;

    // First owned event triggers a single ClaimLight probe.
    assert_eq!(
        step_light_probe(&mut probe, &mut generation, true, false),
        LightAction::Probe(1)
    );
    assert_eq!(probe, LightProbe::Claiming(1));

    // Repeated Changed events while probing or after failure do not re-claim.
    assert_eq!(
        step_light_probe(&mut probe, &mut generation, true, false),
        LightAction::None
    );
    finish_light_probe(&mut probe, 1);
    assert_eq!(probe, LightProbe::Done);
    assert_eq!(
        step_light_probe(&mut probe, &mut generation, true, false),
        LightAction::None
    );

    // Owner loss resets state so a restarted sensor proxy is probed once.
    assert_eq!(
        step_light_probe(&mut probe, &mut generation, false, false),
        LightAction::None
    );
    assert_eq!(probe, LightProbe::Unprobed);
    assert_eq!(
        step_light_probe(&mut probe, &mut generation, true, false),
        LightAction::Probe(3)
    );
    // Stale completion from an earlier generation does not mark the new probe done.
    finish_light_probe(&mut probe, 1);
    assert_eq!(probe, LightProbe::Claiming(3));
    finish_light_probe(&mut probe, 3);
    assert_eq!(probe, LightProbe::Done);
}

#[test]
fn probe_light_sensor_releases_light_when_ambient_sensor_is_absent() {
    let dir = tempfile::tempdir().expect("tempdir");
    let bus = meridian_testing::Bus::start(dir.path());
    let introspection = r#"<interface name="net.hadess.SensorProxy">
        <method name="ClaimLight"/>
        <method name="ReleaseLight"/>
        <property name="HasAmbientLight" type="b" access="read"/>
    </interface>"#;
    let service = meridian_testing::Service::builder("net.hadess.SensorProxy")
        .object_with_properties(
            "/net/hadess/SensorProxy",
            introspection,
            [("HasAmbientLight", meridian_testing::value(false))],
            |call, _| match call.method.as_str() {
                "ClaimLight" | "ReleaseLight" => Ok(meridian_testing::Reply::empty()),
                other => Err((
                    "org.freedesktop.DBus.Error.UnknownMethod".to_owned(),
                    format!("unknown {other}"),
                )),
            },
        )
        .start(bus.address());

    let mut running = meridian_loop::Loop::new().expect("loop");
    let address = bus.address().to_owned();
    let done = std::rc::Rc::new(std::cell::Cell::new(false));
    let finished = std::rc::Rc::clone(&done);
    meridian_loop::spawn(async move {
        let connection = zbus::connection::Builder::address(address.as_str())
            .build()
            .await
            .expect("bus connection");
        let watched = meridian_loop::bus::watch(
            &connection,
            (
                "net.hadess.SensorProxy",
                "/net/hadess/SensorProxy",
                "net.hadess.SensorProxy",
            ),
            false,
            |_| {},
        )
        .await
        .expect("watch sensors");
        probe_light_sensor(&watched).await;
        finished.set(true);
    });
    running.turn_until(|| done.get() && !service.calls_to("ReleaseLight").is_empty());
    assert_eq!(service.calls_to("ClaimLight").len(), 1);
    assert_eq!(
        service.calls_to("ReleaseLight").len(),
        1,
        "ReleaseLight must be called even when HasAmbientLight is false"
    );
}

#[test]
fn escape_steps_back_from_armed_reset_subpages_and_edit_mode_before_closing() {
    assert_eq!(
        escape_action(Page::Network, false, false),
        EscapeAction::BackToCard
    );
    assert_eq!(escape_action(Page::Card, false, false), EscapeAction::Close);

    assert_eq!(
        escape_action(Page::Gallery, true, true),
        EscapeAction::Disarm
    );
    assert_eq!(
        escape_action(Page::Gallery, true, false),
        EscapeAction::BackToCard
    );
    assert_eq!(escape_action(Page::Card, true, true), EscapeAction::Disarm);
    assert_eq!(
        escape_action(Page::Card, true, false),
        EscapeAction::ExitEdit
    );
    assert_eq!(escape_action(Page::Card, false, false), EscapeAction::Close);
}

#[test]
fn frame_escape_emits_escape_event_on_escape_press() {
    use meridian_toolkit::{
        Context, WidgetInput, empty,
        surface::{Component, Surface, WindowOptions, window},
        testing::Driver,
    };

    struct FrameProbe(bool);

    impl Component for FrameProbe {
        type Message = Message;

        fn update(&mut self, message: Message) {
            if matches!(message, Message::Center(Event::Escape)) {
                self.0 = true;
            }
        }

        fn view(&self, _cx: &Context) -> Vec<Surface<Message>> {
            vec![window(
                "cc-frame",
                WindowOptions::default(),
                empty().on_key(view::frame_escape),
            )]
        }
    }

    let mut driver = Driver::with_size(400.0, 400.0, |_| FrameProbe(false));
    driver.shortcut("Escape");
    assert!(driver.with(|probe| probe.0));
}

struct FrostedTileProbe(meridian_toolkit::style::Choices);

impl meridian_toolkit::surface::Component for FrostedTileProbe {
    type Message = Message;

    fn choices(&self, _: meridian_toolkit::style::Choices) -> meridian_toolkit::style::Choices {
        self.0
    }

    fn update(&mut self, _: Message) {}

    fn view(
        &self,
        _cx: &meridian_toolkit::Context,
    ) -> Vec<meridian_toolkit::surface::Surface<Message>> {
        use meridian_toolkit::{
            Align, View, Widget, WidgetLayout, WidgetLook, column,
            style::Tier,
            surface::{WidgetMaterial, WindowOptions, window},
        };

        use crate::control_center::layout::Size;

        let tile = controls::plain_tile(
            controls::CARD_TILES,
            ("network-wireless-symbolic", "Wi-Fi", Some("Off")),
            Size::Medium,
            (false, false),
            "network",
        )
        .key("tile");
        let card: View<Message> = crate::program::applet_card(
            column![tile]
                .min_size(240.0, 0.0)
                .align(Align::Fill, Align::Start),
        )
        .key("applet-card");
        let cc_card: View<Message> = meridian_toolkit::overlay![
            controls::plain_tile(
                controls::CARD_TILES,
                ("bluetooth-symbolic", "Bluetooth", Some("Off")),
                Size::Medium,
                (false, false),
                "bluetooth",
            )
            .key("cc-tile")
        ]
        .min_size(240.0, 0.0)
        .radius(CARD_RADIUS)
        .part(Tier::Card)
        .key("cc-card")
        .into();
        vec![window(
            "frosted-probe",
            WindowOptions::default(),
            column![card, cc_card],
        )]
    }
}

fn assert_frosted_plate(
    driver: &meridian_toolkit::testing::Driver<FrostedTileProbe>,
    key: &str,
    style: &meridian_toolkit::style::Style,
) {
    let glass = driver
        .drawn_glass_of_key(key)
        .expect("frosted shell card emits glass");
    assert_eq!(glass.contrast, meridian_toolkit::canvas::Contrast::None);
    assert_eq!(glass.frost, 3);
    assert_eq!(glass.at_edge, [true; 4]);
    let bg = driver
        .drawn_background_of_key(key)
        .expect("frosted shell card paints fill");
    assert_eq!(
        bg.color,
        style.glass(meridian_toolkit::style::Tier::Card).fill
    );
    assert!(
        bg.border.is_none(),
        "frosted card uses double-hairline SurfaceRim without plain border"
    );
    let expected_rim = style.floating_rim();
    let (outer, inner) = driver.drawn_rims_of_key(key);
    let outer = outer.expect("frosted card draws outer dark hairline rim");
    assert!(outer.outer);
    assert_eq!(outer.color, expected_rim.outer_color());
    let inner = inner.expect("frosted card draws inner specular gradient rim");
    assert!(!inner.outer);
    assert_eq!(inner.color, expected_rim.inner_top());
    assert_eq!(inner.bottom, Some(expected_rim.inner_bottom()));
}

#[test]
fn applet_card_and_control_center_tiles_use_frosted_plate_with_inset_separation() {
    use meridian_toolkit::style::{Choices, DARK_GLASS_INK, LIGHT_GLASS_INK, Scheme, Style};

    for scheme in [Scheme::Light, Scheme::Dark] {
        let choices = Choices {
            scheme,
            glass: true,
            ..Choices::default()
        };
        let style = Style::new(choices);
        let driver = meridian_toolkit::testing::Driver::with_size(600.0, 600.0, |_| {
            FrostedTileProbe(choices)
        });
        assert_frosted_plate(&driver, "applet-card", &style);
        assert_frosted_plate(&driver, "cc-card", &style);
        let expected_ink = if scheme == Scheme::Light {
            LIGHT_GLASS_INK
        } else {
            DARK_GLASS_INK
        };
        let expected_fill = meridian_toolkit::style::alpha(expected_ink, style.controls(true).fill);
        for key in ["tile", "cc-tile"] {
            assert_eq!(driver.drawn_glass_of_key(key), None);
            let bg = driver
                .drawn_background_of_key(key)
                .expect("control center tile paints GLASS_CONTROL fill and inset rim");
            assert!(
                bg.color
                    .iter()
                    .zip(expected_fill)
                    .all(|(a, b)| (a - b).abs() < 1e-3),
                "{scheme:?} {key} fill {:?} != expected {expected_fill:?}",
                bg.color
            );
            let border = bg.border.expect("tile keeps 1 px inset rim");
            assert_eq!(border.width, 1.0);
            assert_eq!(border.color, style.inset().rim);
        }
    }
}

struct PopoverProbe(bool);

impl meridian_toolkit::surface::Component for PopoverProbe {
    type Message = Message;

    fn update(&mut self, _: Message) {}

    fn view(
        &self,
        cx: &meridian_toolkit::Context,
    ) -> Vec<meridian_toolkit::surface::Surface<Message>> {
        use meridian_toolkit::{
            Widget, WidgetLayout,
            surface::{WindowOptions, window},
        };

        let back = (!self.0).then_some(Message::Center(Event::Back));
        let row = parts::choice_sized(
            cx.style(),
            Some("network-wireless-symbolic"),
            "Home",
            true,
            self.0,
            Message::Center(Event::Back),
        )
        .key("row");
        let content = parts::page("Network", None, back, vec![row])
            .min_size(view::STATUS_CARD_WIDTH, 0.0)
            .max_width(view::STATUS_CARD_WIDTH);
        let card = meridian_toolkit::menu_card(content)
            .align(
                meridian_toolkit::Align::Start,
                meridian_toolkit::Align::Start,
            )
            .key("card");
        vec![window("popover-probe", WindowOptions::new(), card)]
    }
}

#[test]
fn status_card_width_and_compact_popover_density_match_menu_card() {
    use meridian_toolkit::testing::Driver;

    assert_eq!(view::STATUS_CARD_WIDTH, 268.0);
    assert_eq!(view::BATTERY_CARD_WIDTH, 240.0);
    assert_eq!(view::status_card_width(None, 268.0), 268.0);
    assert_eq!(view::status_card_width(Some(1280.0), 268.0), 268.0);
    assert_eq!(
        view::status_card_width(Some(240.0), 268.0),
        240.0 - 2.0 * CARD_EDGE_MARGIN - 2.0 * meridian_toolkit::MENU_PADDING
    );

    let compact = Driver::with_size(400.0, 400.0, |_| PopoverProbe(true));
    let full = Driver::with_size(400.0, 400.0, |_| PopoverProbe(false));
    let compact_row = compact
        .drawn_background_of_key("row")
        .expect("compact choice background");
    let full_row = full
        .drawn_background_of_key("row")
        .expect("full choice background");
    assert!((compact_row.rect.height - 30.0).abs() < 0.5);
    assert!((full_row.rect.height - 38.0).abs() < 0.5);
    let card_bg = compact
        .drawn_background_of_key("card")
        .expect("menu card background");
    assert!((card_bg.rect.width - (268.0 + 2.0 * meridian_toolkit::MENU_PADDING)).abs() < 0.5);
    let expected_compact_radius = 15.0 / meridian_toolkit::style::CONTINUOUS;
    assert!(
        (compact_row.radii[0] - expected_compact_radius).abs() < 0.1,
        "compact radius {} != expected {expected_compact_radius}",
        compact_row.radii[0]
    );
}

#[test]
fn center_frame_box_omits_outer_margin_and_card_place_rect_strips_frame_origin() {
    use meridian_toolkit::{
        Align, Context, WidgetLayout, empty,
        surface::{Component, Surface, WindowOptions, window},
        testing::Driver,
    };

    use crate::bar::CardPlace;

    struct FrameBoxProbe {
        frame: Option<Placed>,
        card: Option<Placed>,
    }

    impl Component for FrameBoxProbe {
        type Message = Message;

        fn update(&mut self, message: Message) {
            match message {
                Message::Card(CardPlace::Frame(placed)) => self.frame = Some(placed),
                Message::Card(CardPlace::Body(placed)) => self.card = Some(placed),
                _ => {}
            }
        }

        fn view(&self, _cx: &Context) -> Vec<Surface<Message>> {
            let inside = empty().min_size(CARD_ACROSS, 200.0);
            let boxed = view::card_frame_box(
                CARD_ACROSS,
                500.0,
                meridian_motion::MotionStyle::DepthPeel,
                inside,
                Some(|x, y| Message::Center(Event::PressedAt(x, y))),
                view::frame_escape,
            )
            .align(Align::Start, Align::Start);
            vec![window("cc-box", WindowOptions::default(), boxed)]
        }
    }

    let driver = Driver::with_size(600.0, 600.0, |_| FrameBoxProbe {
        frame: None,
        card: None,
    });
    let frame = driver.with(|probe| probe.frame).expect("frame placed");
    let card = driver.with(|probe| probe.card).expect("card placed");
    assert!((frame.width - CARD_ACROSS).abs() < 0.5);
    assert!((card.width - CARD_ACROSS).abs() < 0.5);
    assert!((card.x - frame.x).abs() < 0.5);
    assert!((card.y - frame.y).abs() < 0.5);

    // Shadow room offsets both frame and card identically; subtracting frame origin preserves output coords.
    let rect = card_place_rect(
        Placed {
            x: 1800.0,
            y: 4.0,
            width: 110.0,
            height: 24.0,
        },
        Placed {
            x: -272.0,
            y: 36.0,
            width: CARD_ACROSS,
            height: 1028.0,
        },
        Placed {
            x: 16.0,
            y: 12.0,
            width: CARD_ACROSS,
            height: 1028.0,
        },
        Placed {
            x: 16.0,
            y: 12.0,
            width: CARD_ACROSS,
            height: 320.0,
        },
    );
    assert_eq!(
        rect,
        Rect {
            x: 1528,
            y: 40,
            width: 380,
            height: 320,
        }
    );
}

#[derive(Clone)]
enum StatusFrameMsg {
    Bar(Box<Message>),
    SetState { count: usize, room_height: f32 },
    ResetClosed,
}

struct StatusFrameProbe {
    count: usize,
    room_height: f32,
    frame: Option<Placed>,
    card: Option<Placed>,
    closed: bool,
}

impl meridian_toolkit::surface::Component for StatusFrameProbe {
    type Message = StatusFrameMsg;

    fn update(&mut self, message: StatusFrameMsg) {
        use crate::bar::CardPlace;

        match message {
            StatusFrameMsg::Bar(inner) => match *inner {
                Message::Card(CardPlace::Frame(placed)) => self.frame = Some(placed),
                Message::Card(CardPlace::Body(placed)) => self.card = Some(placed),
                Message::MenuClosed => self.closed = true,
                _ => {}
            },
            StatusFrameMsg::SetState { count, room_height } => {
                self.count = count;
                self.room_height = room_height;
            }
            StatusFrameMsg::ResetClosed => self.closed = false,
        }
    }

    fn view(
        &self,
        cx: &meridian_toolkit::Context,
    ) -> Vec<meridian_toolkit::surface::Surface<StatusFrameMsg>> {
        use meridian_toolkit::{
            Align, Widget, WidgetLayout,
            surface::{WindowOptions, window},
        };

        let rows = (0..self.count)
            .map(|index| {
                parts::choice_sized(
                    cx.style(),
                    Some("bluetooth-active-symbolic"),
                    &format!("Headset {index}"),
                    index == 0,
                    true,
                    Message::Center(Event::Back),
                )
                .key(("bt", index))
            })
            .collect();
        let content = parts::page("Bluetooth", None, None, rows);
        let card = view::status_card_box(view::STATUS_CARD_WIDTH, content).key("status-card");
        let framed = view::framed_card_box(
            self.room_height,
            meridian_motion::MotionStyle::DepthPeel,
            card,
            view::close_on_escape,
        )
        .map(|msg| StatusFrameMsg::Bar(Box::new(msg)))
        .align(Align::Start, Align::Start);
        vec![window("status-card-probe", WindowOptions::new(), framed)]
    }
}

#[test]
fn status_card_frame_resizes_inside_fixed_room_and_dismisses_outside_or_on_escape() {
    use meridian_toolkit::testing::Driver;

    let mut driver = Driver::with_size(600.0, 600.0, |_| StatusFrameProbe {
        count: 0,
        room_height: 420.0,
        frame: None,
        card: None,
        closed: false,
    });
    let frame_initial = driver.with(|probe| probe.frame).expect("frame placed");
    let card_initial = driver.with(|probe| probe.card).expect("card placed");
    assert!((frame_initial.height - 420.0).abs() < 0.5);
    assert!(card_initial.height < 100.0);

    // Pressing inside the visible card body is absorbed and does not dismiss.
    driver.click_at(card_initial.x + 20.0, card_initial.y + 12.0);
    assert!(
        !driver.with(|probe| probe.closed),
        "clicks inside status card body must not dismiss"
    );

    // Toggling Bluetooth on adds rows: outer frame height stays fixed while the
    // visible menu_card body grows inside the room-height frame.
    driver.send(StatusFrameMsg::SetState {
        count: 4,
        room_height: 420.0,
    });
    let frame_grown = driver.with(|probe| probe.frame).expect("frame placed");
    let card_grown = driver.with(|probe| probe.card).expect("card placed");
    assert!(
        (frame_grown.height - 420.0).abs() < 0.5,
        "outer popup frame must stay fixed height across content changes: {frame_grown:?}"
    );
    assert!(
        card_grown.height > card_initial.height + 80.0 && card_grown.height < 420.0,
        "status card body must grow to fit added rows: initial={} grown={}",
        card_initial.height,
        card_grown.height
    );
    let drawn_card = driver
        .drawn_background_of_key("status-card")
        .expect("status card menu_card background");
    assert!(
        (drawn_card.rect.width - (view::STATUS_CARD_WIDTH + 2.0 * meridian_toolkit::MENU_PADDING))
            .abs()
            < 0.5,
        "status card must preserve compact menu_card width: {drawn_card:?}"
    );
    assert!(
        (drawn_card.rect.height - card_grown.height).abs() < 0.5,
        "drawn menu_card height must match visible body height: {drawn_card:?} vs {card_grown:?}"
    );

    // Shrinking back keeps the outer frame fixed while the card returns cleanly.
    driver.send(StatusFrameMsg::SetState {
        count: 0,
        room_height: 420.0,
    });
    let frame_shrunk = driver.with(|probe| probe.frame).expect("frame placed");
    let card_shrunk = driver.with(|probe| probe.card).expect("card placed");
    assert!((frame_shrunk.height - 420.0).abs() < 0.5);
    assert!((card_shrunk.height - card_initial.height).abs() < 0.5);

    // On a short display, a tall list stays clamped within available room_height.
    driver.send(StatusFrameMsg::SetState {
        count: 20,
        room_height: 240.0,
    });
    let card_clamped = driver.with(|probe| probe.card).expect("clamped card");
    assert!(
        card_clamped.height <= 240.0 + 0.5,
        "tall status card must stay bounded by room_height: {card_clamped:?}"
    );

    // Clicking the transparent dismiss area below a short card closes it.
    driver.send(StatusFrameMsg::SetState {
        count: 2,
        room_height: 420.0,
    });
    let card_short = driver.with(|probe| probe.card).expect("short card");
    driver.click_at(card_short.x + 20.0, card_short.y + card_short.height + 40.0);
    assert!(
        driver.with(|probe| probe.closed),
        "clicking transparent room below status card must dismiss"
    );

    // Escape also dismisses the framed status card.
    driver.send(StatusFrameMsg::ResetClosed);
    driver.shortcut("Escape");
    assert!(
        driver.with(|probe| probe.closed),
        "pressing Escape must dismiss status card"
    );
}

#[test]
fn framed_applet_cards_defer_dock_popup_dodge_and_stay_clear_while_closing() {
    use crate::{control_center::open_card::OpenCard, program};

    for kind in [
        "control-center",
        "clock",
        "bluetooth",
        "network",
        "volume",
        "battery",
        "now-playing",
        "system-monitor",
    ] {
        assert!(
            crate::bar::is_framed_card_applet(kind, None),
            "{kind} must be tracked as a framed card"
        );
    }
    assert!(crate::bar::is_framed_card_applet(
        "weather",
        Some(program::Popup::Card)
    ));
    for menu_kind in [
        "window",
        "global-menu",
        "keyboard-layout",
        "privacy",
        "tray",
    ] {
        assert!(
            !crate::bar::is_framed_card_applet(menu_kind, None),
            "menu applet {menu_kind} must not be treated as a framed card"
        );
    }
    assert!(!crate::bar::is_framed_card_applet(
        "weather",
        Some(program::Popup::Menu)
    ));

    let open_card = OpenCard::default();
    let frame_popup = Rect {
        x: 1580,
        y: 36,
        width: 280,
        height: 1028,
    };
    let dock_plate = Rect {
        x: 660,
        y: 1012,
        width: 600,
        height: 68,
    };
    open_card.set_center_open(Some("DP-1".to_owned()));
    assert!(
        open_card.defers_popup_on("DP-1", Some(frame_popup)),
        "open framed status card must defer full-height popup so Dock ignores transparent room"
    );
    let visible_body = card_place_rect(
        Placed {
            x: 1700.0,
            y: 4.0,
            width: 32.0,
            height: 24.0,
        },
        Placed {
            x: -120.0,
            y: 32.0,
            width: 280.0,
            height: 1028.0,
        },
        Placed {
            x: 16.0,
            y: 12.0,
            width: 280.0,
            height: 1028.0,
        },
        Placed {
            x: 16.0,
            y: 12.0,
            width: 280.0,
            height: 180.0,
        },
    );
    open_card.set(Some(("DP-1".to_owned(), visible_body)));
    assert!(
        !open_card.over("DP-1", &dock_plate),
        "short visible Bluetooth card must not trigger Dock card-avoidance"
    );
    open_card.close_bar_card(Some(frame_popup));
    assert!(
        open_card.defers_popup_on("DP-1", Some(frame_popup)),
        "closing framed status card must keep retiring popup deferred until unmapped"
    );
    assert!(!open_card.defers_popup_on("DP-1", None));
}
