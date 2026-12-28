use meridian_config::groups::Motion;

use super::*;

#[test]
fn dragged_notice_row_tracks_without_glide_spring() {
    assert_eq!(row_spring(Some(18.0)), None);
    assert_eq!(row_spring(None), Some(GLIDE));
}

#[test]
fn clear_schedule_skips_stagger_on_reduced_motion_and_clears_immediately_when_off() {
    let off = Motion {
        animations: false,
        ..Motion::default()
    };
    assert_eq!(clear_schedule(&off, 4), ClearSchedule::Immediate);

    let reduced = Motion {
        animations: true,
        reduced_motion: true,
        ..Motion::default()
    };
    let expected_settle = motion::settles_for(&reduced, GLIDE);
    assert_eq!(
        clear_schedule(&reduced, 4),
        ClearSchedule::Together(expected_settle)
    );
    assert!(expected_settle > motion::lingers_for(&reduced, GLIDE));

    let full = Motion::default();
    assert_eq!(
        clear_schedule(&full, 3),
        ClearSchedule::Staggered {
            apart: Duration::from_millis(u64::from(CLEARING_MSEC)),
            finish: Duration::from_millis(u64::from(CLEARING_MSEC) * 2)
                + motion::settles_for(&full, GLIDE),
        }
    );
}

#[test]
fn going_retains_throw_velocity() {
    let going = Going {
        toward: 1.0,
        velocity: 850.0,
    };
    assert_eq!(going.toward, 1.0);
    assert_eq!(going.velocity, 850.0);
}

#[test]
fn expanded_notice_groups_prune_on_dismiss_and_clear_on_clear_all() {
    let mut notices = Notices::default();
    notices.expanded.insert("Mail".to_owned());
    notices.expanded.insert("Chat".to_owned());
    notices.expanded.insert("GoneApp".to_owned());

    let remaining = vec![
        ("Mail".to_owned(), vec![1u32, 2]),
        ("Chat".to_owned(), vec![3u32]),
    ];
    notices.prune_expanded(&remaining);
    assert!(notices.expanded.contains("Mail"));
    assert!(
        !notices.expanded.contains("Chat"),
        "single-item group has no expand toggle and must be pruned"
    );
    assert!(
        !notices.expanded.contains("GoneApp"),
        "dismissed app must be pruned from expanded set"
    );

    notices.clear_expanded();
    assert_eq!(notices.expanded.len(), 0);
}

#[test]
fn notification_center_shows_empty_placeholder_or_notices_without_calendar() {
    use meridian_toolkit::{
        Context,
        surface::{Component, Surface, WindowOptions, window},
        testing::Driver,
    };

    use crate::notifications::{Notice, Stay};

    struct CenterView(Vec<(String, Rc<[Notice]>)>);

    impl Component for CenterView {
        type Message = Message;

        fn update(&mut self, _: Message) {}

        fn view(&self, _: &Context) -> Vec<Surface<Message>> {
            let content = render_notification_center(&self.0, &Notices::default(), 356.0);
            vec![window("notification-center", WindowOptions::new(), content)]
        }
    }

    let empty_driver = Driver::with_size(380.0, 200.0, |_| CenterView(Vec::new()));
    let empty_texts = empty_driver.texts();
    assert!(
        empty_texts.iter().any(|text| text == "No notifications"),
        "empty Notification Center must show placeholder: {empty_texts:?}"
    );
    assert!(
        !empty_texts
            .iter()
            .any(|text| matches!(text.as_str(), "Today" | "Clear All" | "Notifications")),
        "empty Notification Center must omit calendar and non-empty chrome: {empty_texts:?}"
    );

    let sample = Notice {
        id: 1,
        app: "Mail".to_owned(),
        summary: "New message".to_owned(),
        body: "Hello from inbox".to_owned(),
        body_links: Vec::new(),
        links: Vec::new(),
        icon: String::new(),
        image: None,
        actions: Vec::new(),
        code: None,
        time: 0,
        stays: Stay::Usual,
        reply: None,
    };
    let populated = Driver::with_size(380.0, 300.0, move |_| {
        CenterView(vec![("Mail".to_owned(), Rc::from([sample.clone()]))])
    });
    let texts = populated.texts();
    assert!(
        texts.iter().any(|text| text == "Notifications"),
        "{texts:?}"
    );
    assert!(texts.iter().any(|text| text == "Clear All"), "{texts:?}");
    assert!(texts.iter().any(|text| text == "New message"), "{texts:?}");
    assert!(
        !texts
            .iter()
            .any(|text| matches!(text.as_str(), "No notifications" | "Today")),
        "populated Notification Center must omit empty placeholder and calendar: {texts:?}"
    );
}
