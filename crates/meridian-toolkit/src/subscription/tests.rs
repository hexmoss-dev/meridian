use std::time::{Duration, Instant};

use super::*;
use crate::{App, Body, Context, Page, WindowState, label, testing::AppDriver};

#[derive(Clone)]
enum TickMsg {
    Tick,
    Channel(u32),
    SetEnabled(bool),
    Bump,
}

struct PacedApp {
    period: Duration,
    catch_up: bool,
    enabled: bool,
    ticks: u32,
    bumps: u32,
}

impl App for PacedApp {
    type Message = TickMsg;

    fn update(&mut self, msg: TickMsg) {
        match msg {
            TickMsg::Tick => self.ticks += 1,
            TickMsg::Channel(_) => {}
            TickMsg::SetEnabled(enabled) => self.enabled = enabled,
            TickMsg::Bump => self.bumps += 1,
        }
    }

    fn body(&self, _cx: &Context) -> Body<TickMsg> {
        Body::page(Page::new(label(format!(
            "ticks={} bumps={}",
            self.ticks, self.bumps
        ))))
    }

    fn subscriptions(&self, cx: &Context) -> Vec<Subscription<TickMsg>> {
        if !self.enabled {
            return Vec::new();
        }
        let sub = if self.catch_up {
            Subscription::every_while_visible_with_catch_up(cx, self.period)
        } else {
            Subscription::every_while_visible(cx, self.period)
        };
        vec![sub.map(|_| TickMsg::Tick)]
    }
}

fn spin_driver<A: App>(driver: &mut AppDriver<A>, for_time: Duration) {
    let deadline = Instant::now() + for_time;
    while Instant::now() < deadline {
        driver.settle();
        std::thread::sleep(Duration::from_millis(5));
    }
    driver.settle();
}

#[test]
fn every_while_visible_stops_while_suspended_and_resumes_without_catch_up_tick() {
    let period = Duration::from_millis(30);
    let mut driver = AppDriver::new(move |_| PacedApp {
        period,
        catch_up: false,
        enabled: true,
        ticks: 0,
        bumps: 0,
    });

    assert_eq!(driver.with(|app| app.ticks), 0);
    driver.run_until("initial ticks arrive while visible", |d| {
        d.with(|app| app.ticks >= 2)
    });

    driver.set_window_state(WindowState {
        suspended: true,
        ..WindowState::default()
    });
    let at_suspend = driver.with(|app| app.ticks);
    spin_driver(&mut driver, Duration::from_millis(100));
    assert_eq!(
        driver.with(|app| app.ticks),
        at_suspend,
        "timer must not fire while suspended"
    );

    driver.set_window_state(WindowState {
        suspended: false,
        ..WindowState::default()
    });
    assert_eq!(
        driver.with(|app| app.ticks),
        at_suspend,
        "every_while_visible must not fire an immediate catch-up tick on resume"
    );

    driver.run_until("ticks resume after becoming visible", |d| {
        d.with(|app| app.ticks >= at_suspend + 2)
    });
}

#[test]
fn every_while_visible_with_catch_up_fires_immediately_on_resume_not_on_initial_start() {
    let period = Duration::from_millis(200);
    let mut driver = AppDriver::new(move |_| PacedApp {
        period,
        catch_up: true,
        enabled: true,
        ticks: 0,
        bumps: 0,
    });

    // Initial startup while visible must not emit a spurious catch-up tick.
    assert_eq!(driver.with(|app| app.ticks), 0);

    // Unrelated state updates while visible keep the timer untouched.
    driver.send(TickMsg::Bump);
    assert_eq!(driver.with(|app| app.ticks), 0);

    driver.set_window_state(WindowState {
        suspended: true,
        ..WindowState::default()
    });
    spin_driver(&mut driver, Duration::from_millis(260));
    assert_eq!(
        driver.with(|app| app.ticks),
        0,
        "catch-up timer must stay silent while suspended"
    );

    // Resuming immediately delivers one catch-up tick before the 200 ms period elapses.
    driver.set_window_state(WindowState {
        suspended: false,
        ..WindowState::default()
    });
    assert_eq!(
        driver.with(|app| app.ticks),
        1,
        "resuming from suspended must fire one immediate catch-up tick"
    );

    // Another unrelated update while visible must not re-fire catch-up.
    driver.send(TickMsg::Bump);
    assert_eq!(driver.with(|app| app.ticks), 1);

    driver.run_until("periodic ticks continue after catch-up", |d| {
        d.with(|app| app.ticks >= 2)
    });
}

#[test]
fn every_while_visible_removed_while_suspended_does_not_fire_catch_up_when_readded() {
    let period = Duration::from_millis(200);
    let mut driver = AppDriver::new(move |_| PacedApp {
        period,
        catch_up: true,
        enabled: true,
        ticks: 0,
        bumps: 0,
    });

    driver.set_window_state(WindowState {
        suspended: true,
        ..WindowState::default()
    });
    driver.send(TickMsg::SetEnabled(false));
    driver.set_window_state(WindowState {
        suspended: false,
        ..WindowState::default()
    });
    assert_eq!(driver.with(|app| app.ticks), 0);

    driver.send(TickMsg::SetEnabled(true));
    assert_eq!(
        driver.with(|app| app.ticks),
        0,
        "re-adding after removal must be a fresh start, not a resume catch-up"
    );
}

struct KeyedPacedApp {
    period: Duration,
    counts: [u32; 2],
}

impl App for KeyedPacedApp {
    type Message = TickMsg;

    fn update(&mut self, msg: TickMsg) {
        if let TickMsg::Channel(id) = msg
            && let Some(slot) = self.counts.get_mut(id as usize)
        {
            *slot += 1;
        }
    }

    fn body(&self, _cx: &Context) -> Body<TickMsg> {
        Body::page(Page::new(label("keyed")))
    }

    fn subscriptions(&self, cx: &Context) -> Vec<Subscription<TickMsg>> {
        [0_u32, 1_u32]
            .into_iter()
            .map(|id| {
                Subscription::every_while_visible_with_catch_up(cx, self.period)
                    .map_with(id, |key, _| TickMsg::Channel(*key))
            })
            .collect()
    }
}

#[test]
fn every_while_visible_supports_map_with_distinct_siblings() {
    let mut driver = AppDriver::new(|_| KeyedPacedApp {
        period: Duration::from_millis(200),
        counts: [0, 0],
    });
    assert_eq!(driver.with(|app| app.counts), [0, 0]);

    driver.set_window_state(WindowState {
        suspended: true,
        ..WindowState::default()
    });
    spin_driver(&mut driver, Duration::from_millis(260));
    assert_eq!(driver.with(|app| app.counts), [0, 0]);

    driver.set_window_state(WindowState {
        suspended: false,
        ..WindowState::default()
    });
    assert_eq!(
        driver.with(|app| app.counts),
        [1, 1],
        "each keyed sibling receives its own catch-up tick on resume"
    );
}

#[test]
fn every_while_visible_started_while_suspended_waits_until_visible() {
    let mut looping = meridian_loop::Loop::new().expect("loop");
    let inbox = std::rc::Rc::new(std::cell::RefCell::new(Vec::<Instant>::new()));
    let woken: std::rc::Rc<dyn crate::sender::Wake> = std::rc::Rc::new(DummyWake);
    let sender =
        crate::sender::Sender::new(std::rc::Rc::clone(&inbox), std::rc::Rc::downgrade(&woken));
    let mut subscribed = Subscribed::new();

    let style = meridian_style::Style::new(meridian_style::Choices::default());
    let mut suspended_cx = Context::of(&style);
    suspended_cx.window = Some(crate::app::WindowFacts {
        state: WindowState {
            suspended: true,
            ..WindowState::default()
        },
        ..crate::app::WindowFacts::default()
    });
    let mut visible_cx = Context::of(&style);
    visible_cx.window = Some(crate::app::WindowFacts::default());

    let period = Duration::from_millis(30);
    subscribed.follow(
        vec![Subscription::every_while_visible_with_catch_up(
            &suspended_cx,
            period,
        )],
        &sender,
    );
    let deadline = Instant::now() + Duration::from_millis(90);
    while Instant::now() < deadline {
        let _ = looping.turn(Some(Duration::from_millis(5)));
    }
    assert!(
        inbox.borrow().is_empty(),
        "subscription started while suspended must not tick before becoming visible"
    );

    subscribed.follow(
        vec![Subscription::every_while_visible_with_catch_up(
            &visible_cx,
            period,
        )],
        &sender,
    );
    assert_eq!(
        inbox.borrow().len(),
        1,
        "becoming visible fires one immediate catch-up tick"
    );
    drop(subscribed);
    drop(looping);
}

struct DummyWake;

impl crate::sender::Wake for DummyWake {
    fn wake(self: std::rc::Rc<Self>) {}
}
