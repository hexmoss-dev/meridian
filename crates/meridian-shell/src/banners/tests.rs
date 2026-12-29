use meridian_config::groups::Motion;

use super::*;

#[test]
fn dragged_banner_tracks_directly_without_spring_lag() {
    assert_eq!(banner_spring(Some(42.0)), None);
    assert_eq!(banner_spring(Some(0.0)), None);
    assert_eq!(banner_spring(None), Some(SLIDE));
}

#[test]
fn usual_banner_dwell_is_constant_wall_clock_regardless_of_motion_speed() {
    let expected = Duration::from_millis(u64::from(STAYS_MSEC));
    for speed in [0.5, 1.0, 2.0] {
        let scaled = Motion {
            speed,
            ..Motion::default()
        };
        assert_ne!(
            Duration::from_millis(u64::from(crate::motion::at_speed_for(&scaled, STAYS_MSEC))),
            if (speed - 1.0).abs() < f64::EPSILON {
                Duration::ZERO
            } else {
                expected
            }
        );
        assert_eq!(banner_dwell(Stay::Usual), Some(expected));
    }
    assert_eq!(
        banner_dwell(Stay::For(Duration::from_secs(9))),
        Some(Duration::from_secs(9))
    );
    assert_eq!(banner_dwell(Stay::UntilDismissed), None);
}

#[test]
fn banner_dwell_pauses_during_drag_and_resets_on_release_or_touch() {
    let mut dwell = Dwell::default();
    assert!(!dwell.paused());

    // Dragging pauses dwell even without pointer hover.
    dwell.dragging = true;
    assert!(dwell.paused());

    // Hover leaving while still dragging keeps dwell paused.
    dwell.hovered = true;
    assert!(dwell.paused());
    dwell.hovered = false;
    assert!(dwell.paused());

    // Releasing drag unpauses so the dwell timer resets.
    dwell.dragging = false;
    assert!(!dwell.paused());

    // Replying keeps dwell paused across drag and hover transitions.
    dwell.answering = true;
    assert!(dwell.paused());
}

#[test]
fn banner_card_emits_touch_down_and_drag_phases_for_dwell_control() {
    use std::time::Instant;

    use meridian_toolkit::{
        surface::{WindowOptions, window},
        testing::Driver,
    };

    struct BannerHarness {
        notice: Notice,
        touched: usize,
        dwell: Dwell,
        drag_phases: Vec<DragPhase>,
        dismissed: bool,
    }

    impl Component for BannerHarness {
        type Message = Message;

        fn update(&mut self, message: Message) {
            match message {
                Message::Touched(_) => self.touched += 1,
                Message::Pointed(_, on) => self.dwell.hovered = on,
                Message::Row(notice::Event::Dragged(_, drag)) => {
                    self.drag_phases.push(drag.phase);
                    match drag.phase {
                        DragPhase::Began | DragPhase::Moved => self.dwell.dragging = true,
                        DragPhase::Ended | DragPhase::Refused => self.dwell.dragging = false,
                    }
                }
                Message::Row(notice::Event::Dismiss(_)) => self.dismissed = true,
                _ => {}
            }
        }

        fn view(&self, _cx: &Context) -> Vec<Surface<Message>> {
            let heard: Rc<dyn Fn(notice::Event) -> Message> = Rc::new(Message::Row);
            let drawn = Shown {
                banner: true,
                ..Shown::default()
            };
            vec![window(
                "banner-test",
                WindowOptions::default(),
                banner_card_view(&self.notice, drawn, &heard),
            )]
        }
    }

    let notice = Notice {
        id: 7,
        app: "Mail".to_owned(),
        icon: String::new(),
        image: None,
        summary: "New message".to_owned(),
        body: "Tap or drag to keep open".to_owned(),
        body_links: Vec::new(),
        links: Vec::new(),
        code: None,
        actions: Vec::new(),
        reply: None,
        time: 0,
        stays: Stay::Usual,
    };

    let mut driver = Driver::with_size(WIDTH, 120.0, move |_| BannerHarness {
        notice,
        touched: 0,
        dwell: Dwell::default(),
        drag_phases: Vec::new(),
        dismissed: false,
    });

    let start = Instant::now();
    driver.touch_down(1, 120.0, 40.0, start);
    assert_eq!(
        driver.with(|s| s.touched),
        1,
        "touch down must emit Touched"
    );

    // Drag past NEAR pauses dwell; release without throwing resumes dwell.
    driver.touch_move(1, 145.0, 40.0, start + Duration::from_millis(20));
    assert!(
        driver.with(|s| s.dwell.paused()),
        "touch drag must pause banner dwell"
    );
    driver.touch_up(1, start + Duration::from_millis(60));
    assert!(
        !driver.with(|s| s.dwell.paused()),
        "touch release must unpause banner dwell for timer reset"
    );
    assert!(driver.with(|s| s.drag_phases.contains(&DragPhase::Began)));
    assert!(driver.with(|s| s.drag_phases.contains(&DragPhase::Ended)));

    // Touch cancel mid-drag also unpauses dwell cleanly.
    driver.touch_down(2, 120.0, 40.0, start + Duration::from_millis(100));
    driver.touch_move(2, 145.0, 40.0, start + Duration::from_millis(120));
    assert!(driver.with(|s| s.dwell.paused()));
    driver.touch_cancel(start + Duration::from_millis(140));
    assert!(
        !driver.with(|s| s.dwell.paused()),
        "touch cancel must unpause banner dwell"
    );
    assert!(!driver.with(|s| s.dismissed));
}

#[test]
fn banner_room_clears_vertical_motion_and_bank_tilt() {
    use meridian_motion::MotionStyle;

    let lift = crate::motion::banner_enter_pose(MotionStyle::StackLift, WIDTH);
    let lift_reach = lift.offset.1.abs() + lift.lift * 1.4;
    assert!(
        ROOM.top >= lift_reach + 10.0,
        "top room ({}) must clear StackLift upward travel ({lift_reach}) plus shadow",
        ROOM.top
    );

    let fan = crate::motion::banner_enter_pose(MotionStyle::MagneticFan, WIDTH);
    let tilt_drop = (WIDTH * 0.5) * fan.turn.abs().to_radians().sin();
    assert!(
        ROOM.bottom >= fan.offset.1 + tilt_drop + 16.0,
        "bottom room ({}) must clear MagneticFan travel + bank ({}) plus shadow",
        ROOM.bottom,
        fan.offset.1 + tilt_drop
    );

    for style in [
        MotionStyle::DepthPeel,
        MotionStyle::MagneticFan,
        MotionStyle::StackLift,
    ] {
        let ((left_exit_x, _), _) = crate::motion::banner_exit_pose(style, -1.0, WIDTH, true);
        assert!(
            ROOM.left >= left_exit_x.abs() + 24.0,
            "ROOM.left ({}) must clear {style:?} left exit ({left_exit_x}) plus shadow",
            ROOM.left
        );
    }

    assert!(
        crate::motion::banner_stack_scale(MotionStyle::DepthPeel, 2, true) < 1.0,
        "dismissed DepthPeel slot 2 preserves reduced stack scale"
    );
}

#[derive(Clone)]
enum StackProbeMsg {
    DismissTop,
    SecondPlaced(meridian_toolkit::Placed),
    Banner,
}

struct BannerStackProbe {
    cards: Vec<Card>,
    second_y: Option<f32>,
}

impl Component for BannerStackProbe {
    type Message = StackProbeMsg;

    fn update(&mut self, message: StackProbeMsg) {
        match message {
            StackProbeMsg::DismissTop => {
                if let Some(first) = self.cards.first_mut() {
                    first.going = Some((1.0, 0.0, 0));
                }
            }
            StackProbeMsg::SecondPlaced(placed) => self.second_y = Some(placed.y),
            StackProbeMsg::Banner => {}
        }
    }

    fn view(&self, _cx: &Context) -> Vec<Surface<StackProbeMsg>> {
        use meridian_motion::MotionStyle;
        use meridian_toolkit::surface::{WindowOptions, window};

        let heard: Rc<dyn Fn(notice::Event) -> Message> = Rc::new(Message::Row);
        let mut stack_index = 0usize;
        let mut above = 0.0;
        let items: Vec<_> = self
            .cards
            .iter()
            .map(|card| {
                let (slot, gap) = if let Some((_, _, leaving_slot)) = card.going {
                    (leaving_slot, 0.0)
                } else {
                    let current = stack_index;
                    let current_gap = above;
                    stack_index += 1;
                    above = SPACING;
                    (current, current_gap)
                };
                let view =
                    render_banner_item(card, None, slot, gap, MotionStyle::DepthPeel, true, &heard)
                        .map(|_| StackProbeMsg::Banner);
                if card.notice.id == 2 {
                    view.on_placed(StackProbeMsg::SecondPlaced)
                } else {
                    view
                }
            })
            .collect();
        vec![window(
            "banner-stack",
            WindowOptions::default(),
            column(items).spacing(0.0).margin(ROOM),
        )]
    }
}

fn sample_banner_card(id: u32) -> Card {
    Card {
        notice: Notice {
            id,
            app: "Mail".to_owned(),
            icon: String::new(),
            image: None,
            summary: format!("Banner {id}"),
            body: "Body line".to_owned(),
            body_links: Vec::new(),
            links: Vec::new(),
            code: None,
            actions: Vec::new(),
            reply: None,
            time: 0,
            stays: Stay::Usual,
        },
        stays: None,
        staying: None,
        dwell: Dwell::default(),
        going: None,
        skip_arrival: true,
        copied: false,
        answer: None,
    }
}

#[test]
fn dismissing_top_banner_collapses_height_immediately_for_lower_banners() {
    use meridian_toolkit::testing::Driver;

    let mut driver = Driver::with_size(600.0, 400.0, |_| BannerStackProbe {
        cards: vec![sample_banner_card(1), sample_banner_card(2)],
        second_y: None,
    });
    let before_y = driver
        .with(|probe| probe.second_y)
        .expect("second banner laid out");
    assert!(before_y > ROOM.top + 40.0);

    driver.send(StackProbeMsg::DismissTop);
    let after_y = driver
        .with(|probe| probe.second_y)
        .expect("second banner re-laid out");
    assert!(
        (after_y - ROOM.top).abs() < 1.0,
        "second banner must collapse straight to ROOM.top ({}) while first departs, got {after_y}",
        ROOM.top
    );
}
