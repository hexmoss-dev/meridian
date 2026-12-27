use super::*;

#[test]
fn page_turn_with_zero_linger_skips_leaving_state() {
    let mut current = Page::Card;
    let mut leaving = None;
    assert_eq!(
        apply_page_turn(&mut current, &mut leaving, Page::Network, Duration::ZERO),
        PageTurn::Immediate
    );
    assert_eq!(current, Page::Network);
    assert_eq!(leaving, None);
}

#[test]
fn rapid_back_navigation_clears_leaving_instead_of_duplicating_key() {
    let linger = Duration::from_millis(200);
    let mut current = Page::Card;
    let mut leaving = None;
    assert_eq!(
        apply_page_turn(&mut current, &mut leaving, Page::Network, linger),
        PageTurn::Fade(linger)
    );
    assert_eq!(current, Page::Network);
    assert_eq!(leaving, Some(Page::Card));

    assert_eq!(
        apply_page_turn(&mut current, &mut leaving, Page::Card, linger),
        PageTurn::Immediate
    );
    assert_eq!(current, Page::Card);
    assert_eq!(leaving, None);
}

#[test]
fn rapid_redirect_preserves_original_leaving_page_without_duplicate() {
    let linger = Duration::from_millis(200);
    let mut current = Page::Card;
    let mut leaving = None;
    assert_eq!(
        apply_page_turn(&mut current, &mut leaving, Page::Network, linger),
        PageTurn::Fade(linger)
    );
    assert_eq!(
        apply_page_turn(&mut current, &mut leaving, Page::Bluetooth, linger),
        PageTurn::Fade(linger)
    );
    assert_eq!(current, Page::Bluetooth);
    assert_eq!(leaving, Some(Page::Card));
    assert_ne!(Some(current), leaving);
}

#[test]
fn turning_to_same_page_is_unchanged() {
    let linger = Duration::from_millis(200);
    let mut current = Page::Network;
    let mut leaving = Some(Page::Card);
    assert_eq!(
        apply_page_turn(&mut current, &mut leaving, Page::Network, linger),
        PageTurn::Unchanged
    );
    assert_eq!(current, Page::Network);
    assert_eq!(leaving, Some(Page::Card));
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
            .expect("bus address")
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
