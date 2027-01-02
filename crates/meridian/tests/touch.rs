use crate::support;
use std::{collections::HashMap, time::Duration};

use meridian_testing::{Reply, value};
use zbus::OwnedVariant;

use meridian::{
    Config,
    config::BackendKind,
    control::{
        Fake, KeyAction, PenAction, PointerAction, Request, Response, Shot, Switch, TouchAction,
    },
    settings::WorkspaceCount,
};

use support::{
    Heard, SIZE, Session, Solid, close_to,
    heard::{Pointing, Touching},
    solid::{Layered, Running},
    wait_until,
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::Layer,
    zwlr_layer_surface_v1::{Anchor, KeyboardInteractivity},
};

const WIDTH: i32 = 400;
const HEIGHT: i32 = 300;
const COLOR: u32 = 0x3584E4;

struct Probe {
    session: Session,
    client: Running,
    surface: (i32, i32),
}

impl Probe {
    fn start() -> Self {
        Self::with(Session::start(), Solid::new("probe", COLOR))
    }

    fn configured(change: impl FnOnce(&mut Config)) -> Self {
        Self::with(Session::configured(change), Solid::new("probe", COLOR))
    }

    fn with(session: Session, solid: Solid) -> Self {
        session.request(Request::Fake(Fake::Touchscreen(true)));
        let (client, window) = session.open_window(solid.size(WIDTH, HEIGHT).hearing_pointer());
        session.move_window(window.id, 100, 100);
        session.focus(window.id);
        session.settle();
        let window = session.window(window.id);
        let surface = (window.x, window.y + window.height - HEIGHT);
        Self {
            session,
            client,
            surface,
        }
    }

    fn touch(&self, action: TouchAction) {
        self.session.request(Request::Touch(action));
    }

    fn down(&self, finger: u32, (x, y): (f64, f64)) {
        self.touch(TouchAction::Down { finger, x, y });
    }

    fn to(&self, finger: u32, (x, y): (f64, f64)) {
        self.touch(TouchAction::Move { finger, x, y });
    }

    fn up(&self, finger: u32) {
        self.touch(TouchAction::Up { finger });
    }

    fn slide(&self, fingers: &HashMap<u32, (f64, f64)>, (dx, dy): (f64, f64)) {
        const STEPS: u32 = 8;
        for step in 1..=STEPS {
            let part = f64::from(step) / f64::from(STEPS);
            for (&finger, &(x, y)) in fingers {
                self.to(finger, (x + dx * part, y + dy * part));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn at(&self, x: i32, y: i32) -> (f64, f64) {
        (f64::from(self.surface.0 + x), f64::from(self.surface.1 + y))
    }

    fn point(&self, (x, y): (f64, f64)) {
        self.session
            .request(Request::Pointer(PointerAction::MoveTo { x, y }));
    }

    fn pointer_place(&self) -> (f64, f64) {
        match self.session.request(Request::PointerPlace) {
            Response::PointerPlace { x, y, .. } => (x, y),
            other => panic!("pointer place: {other:?}"),
        }
    }

    fn heard_since(&self, mark: usize) -> Vec<Heard> {
        self.session.settle();
        self.client.heard().heard().split_off(mark)
    }

    fn touches_since(&self, mark: usize) -> Vec<Touching> {
        self.heard_since(mark)
            .into_iter()
            .filter_map(|heard| match heard {
                Heard::Touch(touching) => Some(touching),
                _ => None,
            })
            .collect()
    }

    fn shows_window(&self) -> bool {
        let [_, red, green, blue] = COLOR.to_be_bytes();
        self.shows([red, green, blue])
    }

    fn shows(&self, color: [u8; 3]) -> bool {
        let middle = (self.surface.0 + WIDTH / 2, self.surface.1 + HEIGHT / 2);
        close_to(self.session.screenshot().pixel(middle.0, middle.1), color)
    }
}

fn overview_active(session: &Session) -> bool {
    match session.request(Request::Overview(None)) {
        Response::Overview { active, .. } => active,
        other => panic!("overview: {other:?}"),
    }
}

fn workspaces(session: &Session) -> (usize, usize) {
    match session.request(Request::Workspaces(None)) {
        Response::Workspaces { count, active } => (count, active),
        other => panic!("workspaces: {other:?}"),
    }
}

const BOTTOM: f64 = 635.0;

#[test]
fn a_finger_on_a_window_reaches_it_as_touch() {
    let probe = Probe::start();
    let mark = probe.client.heard().mark();
    probe.down(1, probe.at(20, 30));
    probe.to(1, probe.at(40, 50));
    probe.up(1);
    let touches = probe.touches_since(mark);
    assert!(
        matches!(
            touches.as_slice(),
            [
                Touching::Down {
                    x: 20.0,
                    y: 30.0,
                    ..
                },
                Touching::Motion {
                    x: 40.0,
                    y: 50.0,
                    ..
                },
                Touching::Up { .. },
            ]
        ),
        "{touches:?}"
    );
}

#[test]
fn a_window_asking_to_move_by_a_finger_s_press_follows_the_finger() {
    let probe = Probe::with(
        Session::start(),
        Solid::new("probe", COLOR).moving_on_touch(),
    );
    let window = |session: &Session| session.windows().remove(0);
    let before = window(&probe.session);
    let mark = probe.client.heard().mark();
    probe.down(1, probe.at(20, 30));
    probe.session.settle();
    for step in 1..=6 {
        probe.to(1, probe.at(20 + 20 * step, 30 + 10 * step));
    }
    probe.up(1);
    let after = window(&probe.session);
    assert_eq!(
        (after.x - before.x, after.y - before.y),
        (120, 60),
        "the window not where the finger took it"
    );
    let touches = probe.touches_since(mark);
    assert!(
        matches!(
            touches.as_slice(),
            [Touching::Down { .. }, Touching::Cancel]
        ),
        "the window heard the finger it gave away: {touches:?}"
    );
}

#[test]
fn a_window_asking_to_move_once_dragged_keeps_the_point_taken_under_the_finger() {
    let probe = Probe::with(
        Session::start(),
        Solid::new("probe", COLOR).moving_once_dragged(),
    );
    let window = |session: &Session| session.windows().remove(0);
    let before = window(&probe.session);
    probe.down(1, probe.at(20, 30));
    probe.session.settle();
    probe.to(1, probe.at(36, 30));
    probe.session.settle();
    for step in 1..=5 {
        probe.to(1, probe.at(36 + 20 * step, 30 + 10 * step));
    }
    probe.up(1);
    let after = window(&probe.session);
    assert_eq!(
        (after.x - before.x, after.y - before.y),
        (116, 50),
        "the window not where the finger took it"
    );
}

#[test]
fn a_finger_on_meridian_s_titlebar_moves_the_window() {
    let probe = Probe::start();
    let window = |session: &Session| session.windows().remove(0);
    let before = window(&probe.session);
    let on_titlebar = (
        f64::from(probe.surface.0 + WIDTH / 2),
        f64::from(probe.surface.1 - 10),
    );
    probe.down(1, on_titlebar);
    for step in 1..=6 {
        probe.to(
            1,
            (
                on_titlebar.0 + f64::from(20 * step),
                on_titlebar.1 + f64::from(10 * step),
            ),
        );
    }
    probe.up(1);
    probe.session.settle();
    let after = window(&probe.session);
    assert_eq!((after.x - before.x, after.y - before.y), (120, 60));
}

#[test]
fn a_finger_done_with_a_titlebar_puts_the_pointer_back_where_the_mouse_left_it() {
    let probe = Probe::start();
    probe.point((20.0, 20.0));
    let on_titlebar = (
        f64::from(probe.surface.0 + WIDTH / 2),
        f64::from(probe.surface.1 - 10),
    );
    probe.down(1, on_titlebar);
    probe.to(1, (on_titlebar.0 + 60.0, on_titlebar.1 + 30.0));
    probe.up(1);
    assert_eq!(probe.pointer_place(), (20.0, 20.0));
}

#[test]
fn a_finger_takes_the_pointer_off_an_app_until_the_mouse_moves_again() {
    let probe = Probe::start();
    probe.point(probe.at(50, 50));
    probe.session.settle();
    let mark = probe.client.heard().mark();
    probe.down(1, probe.at(200, 150));
    probe.up(1);
    let heard = pointing(probe.heard_since(mark));
    assert_eq!(heard, [Pointing::Left]);
    let mark = probe.client.heard().mark();
    probe.point(probe.at(60, 50));
    let heard = pointing(probe.heard_since(mark));
    assert_eq!(
        heard,
        [Pointing::Motion(50.0, 50.0), Pointing::Motion(60.0, 50.0)]
    );
}

fn touchless() -> Probe {
    Probe::with(Session::start(), Solid::new("probe", COLOR).touchless())
}

fn pointing(heard: Vec<Heard>) -> Vec<Pointing> {
    heard
        .into_iter()
        .filter_map(|heard| match heard {
            Heard::Pointer(pointing) => Some(pointing),
            _ => None,
        })
        .collect()
}

fn buttons(pointing: &[Pointing]) -> Vec<bool> {
    pointing
        .iter()
        .filter_map(|pointing| match pointing {
            Pointing::Button { pressed, .. } => Some(*pressed),
            _ => None,
        })
        .collect()
}

fn scrolled(pointing: &[Pointing]) -> f64 {
    pointing
        .iter()
        .filter_map(|pointing| match pointing {
            Pointing::Axis {
                vertical: true,
                value,
            } => Some(*value),
            _ => None,
        })
        .sum()
}

#[test]
fn a_tap_on_an_app_taking_no_touch_clicks() {
    let probe = touchless();
    let mark = probe.client.heard().mark();
    probe.down(1, probe.at(20, 30));
    probe.up(1);
    let heard = pointing(probe.heard_since(mark));
    assert_eq!(buttons(&heard), [true, false], "{heard:?}");
    assert!(scrolled(&heard).abs() < f64::EPSILON, "{heard:?}");
}

#[test]
fn a_tap_on_an_app_taking_no_touch_leaves_no_pointer_on_it() {
    let probe = touchless();
    probe.point((20.0, 20.0));
    let mark = probe.client.heard().mark();
    probe.down(1, probe.at(20, 30));
    probe.up(1);
    let heard = pointing(probe.heard_since(mark));
    assert_eq!(heard.last(), Some(&Pointing::Left), "{heard:?}");
    assert_eq!(probe.pointer_place(), (20.0, 20.0));
}

#[test]
fn a_finger_dragged_on_an_app_taking_no_touch_scrolls_it() {
    let probe = touchless();
    let mark = probe.client.heard().mark();
    let from = probe.at(200, 250);
    probe.down(1, from);
    probe.slide(&HashMap::from([(1, from)]), (0.0, -100.0));
    probe.up(1);
    let heard = pointing(probe.heard_since(mark));
    assert!(buttons(&heard).is_empty(), "a button: {heard:?}");
    assert!(
        (scrolled(&heard) - 100.0).abs() < 1.0,
        "scrolled {}: {heard:?}",
        scrolled(&heard)
    );
    assert!(
        heard.contains(&Pointing::AxisStop { vertical: true }),
        "not told the finger lifted: {heard:?}"
    );
}

#[test]
fn a_finger_held_still_on_an_app_taking_no_touch_drags_with_the_button() {
    let probe = touchless();
    let mark = probe.client.heard().mark();
    let from = probe.at(100, 100);
    probe.down(1, from);
    std::thread::sleep(Duration::from_millis(700));
    probe.slide(&HashMap::from([(1, from)]), (80.0, 0.0));
    probe.up(1);
    let heard = pointing(probe.heard_since(mark));
    assert_eq!(buttons(&heard), [true, false], "{heard:?}");
    assert!(scrolled(&heard).abs() < f64::EPSILON, "{heard:?}");
    assert!(
        heard
            .iter()
            .any(|pointing| matches!(pointing, Pointing::Motion(x, _) if *x > 170.0)),
        "the pointer did not follow: {heard:?}"
    );
}

#[test]
fn touch_without_a_touchscreen_is_refused() {
    let session = Session::start();
    let answer = session
        .ask(Request::Touch(TouchAction::Up { finger: 1 }))
        .recv()
        .expect("an answer");
    assert!(matches!(answer, Response::Error(_)), "{answer:?}");
}

#[test]
fn two_fingers_on_a_window_both_reach_it() {
    let probe = Probe::start();
    let mark = probe.client.heard().mark();
    probe.down(1, probe.at(100, 100));
    probe.down(2, probe.at(200, 100));
    probe.to(1, probe.at(80, 100));
    probe.to(2, probe.at(220, 100));
    probe.up(1);
    probe.up(2);
    let touches = probe.touches_since(mark);
    let downs = touches
        .iter()
        .filter(|touch| matches!(touch, Touching::Down { .. }))
        .count();
    let ups = touches
        .iter()
        .filter(|touch| matches!(touch, Touching::Up { .. }))
        .count();
    assert_eq!((downs, ups), (2, 2), "{touches:?}");
    assert!(!touches.contains(&Touching::Cancel), "{touches:?}");
}

#[test]
fn three_fingers_up_open_the_overview_taking_the_touch_back_from_the_window() {
    let probe = Probe::start();
    let mark = probe.client.heard().mark();
    let fingers = HashMap::from([
        (1, probe.at(100, 250)),
        (2, probe.at(200, 250)),
        (3, probe.at(300, 250)),
    ]);
    for (&finger, &at) in &fingers {
        probe.down(finger, at);
    }
    probe.slide(&fingers, (0.0, -240.0));
    std::thread::sleep(Duration::from_millis(150));
    for &finger in fingers.keys() {
        probe.up(finger);
    }
    wait_until(|| overview_active(&probe.session), "the overview open");
    let touches = probe.touches_since(mark);
    assert!(touches.is_empty(), "three-finger swipe leaked: {touches:?}");
}

#[test]
fn three_fingers_across_go_to_the_next_workspace() {
    let probe = Probe::configured(|config| config.desktop.workspaces = WorkspaceCount::Fixed(2));
    let fingers = HashMap::from([
        (1, probe.at(300, 100)),
        (2, probe.at(300, 150)),
        (3, probe.at(300, 200)),
    ]);
    for (&finger, &at) in &fingers {
        probe.down(finger, at);
    }
    probe.slide(&fingers, (-500.0, 0.0));
    std::thread::sleep(Duration::from_millis(150));
    for &finger in fingers.keys() {
        probe.up(finger);
    }
    wait_until(
        || workspaces(&probe.session) == (2, 2),
        "the second workspace shown",
    );
}

fn spread(probe: &Probe, from: f64, to: f64) {
    const STEPS: u32 = 8;
    let middle = probe.at(WIDTH / 2, HEIGHT / 2);
    let offsets = [(-60.0, -30.0), (60.0, -30.0), (0.0, 60.0)];
    let place = |scale: f64, (dx, dy): (f64, f64)| (middle.0 + dx * scale, middle.1 + dy * scale);
    for (finger, &offset) in (1..).zip(&offsets) {
        probe.down(finger, place(from, offset));
    }
    for step in 1..=STEPS {
        let scale = from + (to - from) * f64::from(step) / f64::from(STEPS);
        for (finger, &offset) in (1..).zip(&offsets) {
            probe.to(finger, place(scale, offset));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    for finger in 1..=3 {
        probe.up(finger);
    }
    probe.session.settle();
}

#[test]
fn three_fingers_spread_make_the_window_in_use_fullscreen_and_a_pinch_takes_it_back() {
    let probe = Probe::start();
    let id = probe.session.windows()[0].id;
    let mark = probe.client.heard().mark();
    spread(&probe, 1.0, 2.0);
    assert!(
        probe.session.window(id).fullscreen,
        "spread: not fullscreen"
    );
    assert!(
        !overview_active(&probe.session),
        "spread: the overview open"
    );
    spread(&probe, 2.0, 1.0);
    assert!(
        !probe.session.window(id).fullscreen,
        "pinched: still fullscreen"
    );
    let touches = probe.touches_since(mark);
    assert!(touches.is_empty(), "three-finger pinch leaked: {touches:?}");
}

#[test]
fn a_tap_on_the_top_edge_still_reaches_the_window_there() {
    let probe = Probe::start();
    let id = probe.session.windows()[0].id;
    probe.session.fullscreen(id, Switch::On);
    probe.session.settle();
    let mark = probe.client.heard().mark();
    probe.down(1, (300.0, 5.0));
    probe.up(1);
    let touches = probe.touches_since(mark);
    assert!(
        matches!(
            touches.as_slice(),
            [
                Touching::Down {
                    x: 300.0,
                    y: 5.0,
                    ..
                },
                Touching::Up { .. }
            ]
        ),
        "{touches:?}"
    );
}

#[test]
fn a_finger_beside_a_window_resizes_it_from_further_than_the_pointer() {
    let probe = Probe::start();
    let id = probe.session.windows()[0].id;
    let before = probe.session.window(id);
    let (right, middle) = (
        f64::from(before.x + before.width),
        f64::from(before.y + before.height / 2),
    );
    probe.down(1, (right + 18.0, middle));
    probe.slide(&HashMap::from([(1, (right + 18.0, middle))]), (60.0, 0.0));
    probe.up(1);
    probe.session.settle();
    let after = probe.session.window(id);
    assert_eq!(
        (after.x, after.width),
        (before.x, before.width + 60),
        "{after:?}"
    );
}

#[test]
fn the_sides_are_the_window_s() {
    let probe = Probe::start();
    let id = probe.session.windows()[0].id;
    probe.session.fullscreen(id, Switch::On);
    probe.session.settle();
    let mark = probe.client.heard().mark();
    probe.down(1, (5.0, 300.0));
    probe.to(1, (200.0, 300.0));
    probe.up(1);
    let touches = probe.touches_since(mark);
    assert!(
        matches!(touches.first(), Some(Touching::Down { x: 5.0, .. })),
        "{touches:?}"
    );
}

fn rise(probe: &Probe, rise: f64) {
    probe.down(1, (480.0, BOTTOM));
    probe.slide(&HashMap::from([(1, (480.0, BOTTOM))]), (0.0, -rise));
}

#[test]
fn over_a_fullscreen_window_the_bottom_edge_is_the_window_s() {
    let probe = Probe::start();
    let id = probe.session.windows()[0].id;
    probe.session.fullscreen(id, Switch::On);
    probe.session.settle();
    let mark = probe.client.heard().mark();
    rise(&probe, 250.0);
    probe.up(1);
    probe.session.settle();
    assert!(
        matches!(
            probe.touches_since(mark).first(),
            Some(Touching::Down { .. })
        ),
        "the window not touched"
    );
}

const SHELL_XML: &str = r#"<node><interface name="org.gtk.Actions">
  <method name="Activate">
    <arg type="s" direction="in"/><arg type="av" direction="in"/>
    <arg type="a{sv}" direction="in"/>
  </method>
</interface></node>"#;

struct WithShell {
    probe: Probe,
    shell: meridian_testing::Service,
    _bus: support::bus::Bus,
    _directory: tempfile::TempDir,
}

impl WithShell {
    fn start() -> Self {
        Self::configured(|_| {})
    }

    fn configured(change: impl FnOnce(&mut Config)) -> Self {
        let directory = tempfile::tempdir().expect("a directory for the bus");
        let bus = support::bus::Bus::start(directory.path());
        let shell = meridian_testing::Service::builder("org.hexmoss.meridian.Shell")
            .object("/org/hexmoss/meridian/Shell", SHELL_XML, |_| {
                Ok(Reply::empty())
            })
            .start(&bus.address);
        let address = bus.address.clone();
        let probe = Probe::configured(|config| {
            config
                .environment
                .push(("DBUS_SESSION_BUS_ADDRESS".into(), address.into()));
            change(config);
        });
        Self {
            probe,
            shell,
            _bus: bus,
            _directory: directory,
        }
    }

    fn told(&self) -> Vec<String> {
        self.shell
            .calls_to("Activate")
            .iter()
            .map(|call| {
                let (action, _, _): (String, Vec<OwnedVariant>, HashMap<String, OwnedVariant>) =
                    call.args();
                action
            })
            .collect()
    }

    fn last_told(&self, told: &str) -> Option<f64> {
        self.shell
            .calls_to("Activate")
            .iter()
            .rev()
            .find_map(|call| {
                let (action, parameters, _): (
                    String,
                    Vec<OwnedVariant>,
                    HashMap<String, OwnedVariant>,
                ) = call.try_args().ok()?;
                (action == told).then(|| parameters.first()?.downcast_ref::<f64>().ok())?
            })
    }

    #[track_caller]
    fn wait_told(&self, action: &str) {
        wait_until(
            || self.told().iter().any(|told| told == action),
            &format!("the shell told {action}"),
        );
    }
}

fn hidden_dock_of(session: &Session, height: i32) -> Running {
    let dock = session.open(
        Solid::new("dock", 0x202020)
            .size(0, height)
            .hearing_pointer()
            .layered(Layered {
                anchor: Anchor::Bottom | Anchor::Left | Anchor::Right,
                zone: 0,
                ..Layered::default()
            }),
    );
    dock.heard()
        .wait_for("hidden dock drawn", |heard| *heard == Heard::Drawn);
    session.request(Request::DockReach(height));
    session.settle();
    dock
}

fn hidden_dock(session: &Session) -> Running {
    hidden_dock_of(session, 80)
}

fn always_dock(session: &Session, color: u32, height: i32) -> Running {
    let dock = session.open(
        Solid::new("dock", color)
            .size(0, height)
            .hearing_pointer()
            .layered(Layered {
                anchor: Anchor::Bottom | Anchor::Left | Anchor::Right,
                zone: height,
                ..Layered::default()
            }),
    );
    dock.heard()
        .wait_for("always dock drawn", |heard| *heard == Heard::Drawn);
    session.request(Request::DockReach(height));
    session.settle();
    dock
}

#[test]
fn a_short_finger_up_from_the_bottom_raises_the_dock_and_lets_it_out_once_lifted() {
    let with = WithShell::start();
    let probe = &with.probe;
    let _dock = hidden_dock(&probe.session);
    rise(probe, 60.0);
    wait_until(
        || {
            with.last_told("dock-risen")
                .is_some_and(|rise| (rise - 60.0).abs() < 1.0)
        },
        "the dock risen with the finger",
    );
    assert!(
        !with.told().iter().any(|told| told == "reveal-dock"),
        "the dock sent out before the finger let go"
    );
    probe.up(1);
    with.wait_told("reveal-dock");
}

fn swipe_down(probe: &Probe) {
    probe.down(1, (480.0, 2.0));
    probe.slide(&HashMap::from([(1, (480.0, 2.0))]), (0.0, 150.0));
    probe.up(1);
}

fn opened_connectivity_shelf(with: &WithShell) -> bool {
    with.told().iter().any(|told| told == "connectivity-shelf")
}

#[test]
fn a_finger_down_from_the_top_opens_the_connectivity_shelf() {
    let with = WithShell::start();
    swipe_down(&with.probe);
    with.wait_told("connectivity-shelf");
}

/// A finger down from the top edge closes a menu holding the input, which
/// would otherwise stay over what the finger brings.
#[test]
fn a_finger_down_from_the_top_closes_a_menu_on_its_way() {
    let session = Session::start();
    session.request(Request::Fake(Fake::Touchscreen(true)));
    let (client, window) = session.open_window(Solid::new("app", COLOR).with_menu());
    session.settle();
    let (x, y) = window.center();
    session.click(x, y);
    client
        .heard()
        .wait_for("the menu", |heard| *heard == Heard::PopupShown);
    let touch = |action| session.request(Request::Touch(action));
    touch(TouchAction::Down {
        finger: 1,
        x: 480.0,
        y: 2.0,
    });
    for step in 1..=8 {
        touch(TouchAction::Move {
            finger: 1,
            x: 480.0,
            y: 2.0 + 30.0 * f64::from(step),
        });
        std::thread::sleep(Duration::from_millis(10));
    }
    touch(TouchAction::Up { finger: 1 });
    client.heard().wait_for("the menu dismissed", |heard| {
        *heard == Heard::PopupDismissed
    });
}

const BAR: u32 = 0x202020;

#[test]
fn over_a_fullscreen_window_a_finger_from_the_top_brings_the_bar_in_first() {
    let with = WithShell::start();
    let session = &with.probe.session;
    let _bar = session.open(Solid::new("bar", BAR).size(300, 32).layered(Layered {
        anchor: Anchor::Top | Anchor::Left | Anchor::Right,
        zone: 32,
        ..Layered::default()
    }));
    session.fullscreen(session.windows()[0].id, Switch::On);
    let bar_shown = || {
        session.settle();
        let [_, red, green, blue] = BAR.to_be_bytes();
        close_to(session.screenshot().pixel(480, 16), [red, green, blue])
    };
    wait_until(|| !bar_shown(), "the bar under the fullscreen window");
    swipe_down(&with.probe);
    wait_until(bar_shown, "the bar brought in");
    assert!(
        !opened_connectivity_shelf(&with),
        "the Connectivity Shelf opened with the bar hidden"
    );
    swipe_down(&with.probe);
    with.wait_told("connectivity-shelf");
    // Let alone, it goes back up.
    wait_until(|| !bar_shown(), "the bar gone back up");
}

#[test]
fn the_bar_brought_in_stays_while_its_menu_is_open() {
    let probe = Probe::start();
    let session = &probe.session;
    let bar = session.open(Solid::new("bar", BAR).size(300, 32).layered(Layered {
        anchor: Anchor::Top | Anchor::Left | Anchor::Right,
        zone: 32,
        popup: true,
        menu: true,
        ..Layered::default()
    }));
    session.fullscreen(session.windows()[0].id, Switch::On);
    let bar_shown = || {
        session.settle();
        let [_, red, green, blue] = BAR.to_be_bytes();
        close_to(session.screenshot().pixel(480, 16), [red, green, blue])
    };
    swipe_down(&probe);
    wait_until(bar_shown, "the bar brought in");
    session.click(18, 16);
    bar.heard()
        .wait_for("the bar's menu", |heard| *heard == Heard::PopupShown);
    std::thread::sleep(Duration::from_secs(4));
    assert!(bar_shown(), "the bar gone up from under its menu");
    session.click(480, 400);
    wait_until(|| !bar_shown(), "the bar gone back up after its menu");
}

#[test]
fn a_finger_up_from_the_bottom_only_brings_the_dock_out() {
    let with = WithShell::start();
    let probe = &with.probe;
    let _dock = hidden_dock(&probe.session);
    let mark = probe.client.heard().mark();
    rise(probe, 250.0);
    with.wait_told("reveal-dock");
    probe.up(1);
    std::thread::sleep(Duration::from_millis(300));
    probe.session.settle();
    assert!(probe.shows_window(), "the window put aside");
    assert!(!overview_active(&probe.session), "the overview open");
    assert!(probe.touches_since(mark).is_empty(), "the window touched");
}

fn standing_in(config: &mut Config) {
    config.desktop.behaviour.bottom_edge_gestures = true;
}

#[test]
fn standing_in_for_three_fingers_a_finger_let_go_on_its_way_up_goes_home() {
    let with = WithShell::configured(standing_in);
    let probe = &with.probe;
    assert!(probe.shows_window());
    rise(probe, 450.0);
    probe.up(1);
    wait_until(|| !probe.shows_window(), "the window put aside");
    std::thread::sleep(Duration::from_millis(300));
    assert!(!overview_active(&probe.session), "the overview opened");
}

#[test]
fn standing_in_for_three_fingers_a_finger_up_past_the_dock_opens_the_overview() {
    let with = WithShell::configured(standing_in);
    let probe = &with.probe;
    let _dock = hidden_dock(&probe.session);
    rise(probe, 450.0);
    wait_until(
        || {
            with.last_told("dock-risen")
                .is_some_and(|rise| (rise - 80.0).abs() < 1.0)
        },
        "the hidden dock reached full rise",
    );
    std::thread::sleep(Duration::from_millis(150));
    probe.up(1);
    wait_until(|| overview_active(&probe.session), "the overview open");
    with.wait_told("overview");
}

#[test]
fn standing_in_for_three_fingers_a_short_finger_up_still_only_brings_the_dock_out() {
    let with = WithShell::configured(standing_in);
    let probe = &with.probe;
    let _dock = hidden_dock(&probe.session);
    rise(probe, 60.0);
    probe.up(1);
    with.wait_told("reveal-dock");
    std::thread::sleep(Duration::from_millis(300));
    assert!(!overview_active(&probe.session), "the overview open");
}

#[test]
fn standing_in_for_three_fingers_a_finger_along_the_bottom_goes_to_the_next_workspace() {
    let probe = Probe::configured(|config| {
        standing_in(config);
        config.desktop.workspaces = WorkspaceCount::Fixed(2);
    });
    probe.down(1, (600.0, BOTTOM));
    probe.slide(&HashMap::from([(1, (600.0, BOTTOM))]), (-500.0, 0.0));
    std::thread::sleep(Duration::from_millis(150));
    probe.up(1);
    wait_until(
        || workspaces(&probe.session) == (2, 2),
        "the second workspace shown",
    );
}

#[test]
fn without_standing_in_a_finger_along_the_bottom_stays_on_its_workspace() {
    let probe = Probe::configured(|config| config.desktop.workspaces = WorkspaceCount::Fixed(2));
    probe.down(1, (300.0, BOTTOM));
    probe.slide(&HashMap::from([(1, (300.0, BOTTOM))]), (200.0, 0.0));
    probe.up(1);
    probe.session.settle();
    assert_eq!(workspaces(&probe.session), (2, 1), "the workspace changed");
}

fn dark(session: &Session) -> bool {
    session.outputs().iter().all(|output| !output.powered)
}

fn darkened(handheld: bool, double_tap_to_wake: bool) -> Probe {
    let probe = Probe::configured(|config| {
        config.desktop.behaviour.handheld = handheld;
        config.desktop.behaviour.double_tap_to_wake = double_tap_to_wake;
    });
    let mark = probe.client.heard().mark();
    probe.session.request(Request::OutputPower {
        output: None,
        on: false,
    });
    wait_until(|| dark(&probe.session), "the screen dark");
    let mut suspended = false;
    probe
        .client
        .heard()
        .wait_since(mark, "the window suspended", |heard| {
            if matches!(heard, Heard::Suspended(true)) {
                suspended = true;
                false
            } else {
                suspended && matches!(heard, Heard::Configured(..))
            }
        });
    probe.session.settle();
    probe
}

fn tap(probe: &Probe, at: (f64, f64)) {
    probe.down(1, at);
    probe.up(1);
}

#[test]
fn two_taps_on_a_handheld_s_dark_screen_light_it_and_reach_no_app() {
    let probe = darkened(true, true);
    let mark = probe.client.heard().mark();
    tap(&probe, probe.at(50, 50));
    probe.session.settle();
    assert!(dark(&probe.session), "one tap lit the screen");
    tap(&probe, probe.at(60, 55));
    wait_until(|| !dark(&probe.session), "the screen lit");
    assert_eq!(probe.touches_since(mark), [], "the taps reached the app");
}

#[test]
fn waking_outputs_with_input_clears_dark_tap_tracking() {
    let probe = darkened(true, true);
    probe.down(1, probe.at(50, 50));
    probe.session.settle();
    probe
        .session
        .key("Shift_L", meridian::control::KeyAction::Tap);
    wait_until(|| !dark(&probe.session), "the screen lit");
    let mark = probe.client.heard().mark();
    probe.down(1, probe.at(50, 50));
    probe.up(1);
    probe.session.settle();
    let touches = probe.touches_since(mark);
    assert!(
        touches
            .iter()
            .any(|touch| matches!(touch, Touching::Up { id: 1 })),
        "wake_outputs left slot 1 trapped in dark_taps and swallowed touch up: {touches:?}"
    );
}

#[test]
fn taps_apart_or_with_double_tap_off_leave_a_handheld_s_screen_dark() {
    let probe = darkened(true, true);
    tap(&probe, probe.at(20, 20));
    tap(&probe, probe.at(300, 250));
    probe.session.settle();
    assert!(dark(&probe.session), "taps far apart lit the screen");

    let probe = darkened(true, false);
    tap(&probe, probe.at(50, 50));
    tap(&probe, probe.at(50, 50));
    probe.session.settle();
    assert!(
        dark(&probe.session),
        "a double tap lit it with the switch off"
    );
}

fn power(probe: &Probe, on: bool) {
    probe
        .session
        .request(Request::OutputPower { output: None, on });
    wait_until(|| dark(&probe.session) != on, "the screen lit or dark");
}

#[test]
fn a_finger_never_lifted_from_an_edge_as_the_screen_went_dark_holds_nothing_after() {
    let probe = Probe::configured(|config| config.desktop.behaviour.handheld = true);
    probe.down(1, (480.0, 2.0));
    probe.slide(&HashMap::from([(1, (480.0, 2.0))]), (0.0, 150.0));
    power(&probe, false);
    power(&probe, true);
    let mark = probe.client.heard().mark();
    probe.down(2, probe.at(50, 50));
    probe.up(2);
    probe.session.settle();
    assert!(
        matches!(
            probe.touches_since(mark).first(),
            Some(Touching::Down { .. })
        ),
        "the finger after reached nothing"
    );
}

#[test]
fn a_finger_never_lifted_from_the_dark_screen_keeps_no_double_tap_from_lighting_it() {
    let probe = darkened(true, true);
    probe.down(3, probe.at(200, 200));
    power(&probe, true);
    power(&probe, false);
    tap(&probe, probe.at(50, 50));
    tap(&probe, probe.at(55, 50));
    wait_until(|| !dark(&probe.session), "the screen lit");
}

#[test]
fn key_wake_clears_unfinished_dark_screen_touch() {
    let probe = darkened(true, true);
    probe.down(3, probe.at(200, 200));
    probe.session.key("a", KeyAction::Tap);
    wait_until(|| !dark(&probe.session), "the screen lit by a key");
    power(&probe, false);
    tap(&probe, probe.at(50, 50));
    tap(&probe, probe.at(55, 50));
    wait_until(|| !dark(&probe.session), "the screen lit by a double tap");
}

#[test]
fn a_finger_lights_a_computer_s_dark_screen() {
    let probe = darkened(false, false);
    tap(&probe, probe.at(50, 50));
    wait_until(|| !dark(&probe.session), "the screen lit");
}

#[test]
fn the_sound_s_keys_leave_a_dark_screen_dark() {
    let probe = darkened(false, false);
    for key in [
        "XF86AudioRaiseVolume",
        "XF86AudioLowerVolume",
        "XF86AudioMute",
        "XF86AudioPlay",
        "XF86AudioNext",
        "XF86AudioPrev",
    ] {
        probe.session.key(key, KeyAction::Tap);
    }
    probe.session.settle();
    assert!(dark(&probe.session), "lit by a key for the sound");
    probe.session.key("a", KeyAction::Tap);
    wait_until(|| !dark(&probe.session), "the screen lit");
}

#[test]
fn pen_input_on_a_handheld_s_dark_screen_leaves_it_dark() {
    let probe = darkened(true, true);
    let mark = probe.client.heard().mark();
    let (x, y) = probe.at(50, 50);
    probe
        .session
        .request(Request::Pen(PenAction::Near { x, y }));
    probe.session.request(Request::Pen(PenAction::Tip(true)));
    probe.session.request(Request::Pen(PenAction::MoveTo {
        x: x + 10.0,
        y: y + 10.0,
        pressure: 0.5,
    }));
    probe.session.request(Request::Pen(PenAction::Tip(false)));
    probe.session.request(Request::Pen(PenAction::Away));
    probe.session.settle();
    assert!(dark(&probe.session), "stylus lit a dark handheld screen");
    assert!(
        probe.heard_since(mark).is_empty(),
        "stylus input reached a client while dark"
    );
}

#[test]
fn a_touchscreen_s_wake_up_key_follows_double_tap_to_wake() {
    let probe = darkened(true, false);
    probe.session.key("XF86WakeUp", KeyAction::Tap);
    probe.session.settle();
    assert!(dark(&probe.session), "lit with the switch off");

    let probe = darkened(true, true);
    probe.session.key("XF86WakeUp", KeyAction::Tap);
    wait_until(|| !dark(&probe.session), "the screen lit");
}

const SENSORS: &str = "net.hadess.SensorProxy";
const SENSORS_PATH: &str = "/net/hadess/SensorProxy";
const SENSORS_XML: &str = r#"<node><interface name="net.hadess.SensorProxy">
  <method name="ClaimProximity"/>
  <method name="ReleaseProximity"/>
  <property name="HasProximity" type="b" access="read"/>
  <property name="ProximityNear" type="b" access="read"/>
</interface></node>"#;

struct WithSensors {
    probe: Probe,
    sensors: meridian_testing::Service,
    _bus: support::bus::Bus,
    _directory: tempfile::TempDir,
}

impl WithSensors {
    fn start(near: bool) -> Self {
        Self::reading_in(near, Duration::ZERO)
    }

    fn reading_in(near: bool, reads: Duration) -> Self {
        let directory = tempfile::tempdir().expect("a directory for the bus");
        let bus = support::bus::Bus::start(directory.path());
        let sensors = meridian_testing::Service::builder(SENSORS)
            .object_with_properties(
                SENSORS_PATH,
                SENSORS_XML,
                [
                    ("HasProximity", value(true)),
                    ("ProximityNear", value(near)),
                ],
                move |call, _| {
                    if call.method == "ClaimProximity" {
                        std::thread::sleep(reads);
                    }
                    Ok(Reply::empty())
                },
            )
            .start(&bus.address);
        let address = bus.address.clone();
        let probe = Probe::configured(|config| {
            config
                .environment
                .push(("DBUS_SYSTEM_BUS_ADDRESS".into(), address.into()));
            config.desktop.behaviour.handheld = true;
            config.desktop.behaviour.double_tap_to_wake = true;
        });
        Self {
            probe,
            sensors,
            _bus: bus,
            _directory: directory,
        }
    }

    fn calls(&self, method: &str) -> usize {
        self.sensors.calls_to(method).len()
    }

    fn darken(&self) {
        self.probe.session.request(Request::OutputPower {
            output: None,
            on: false,
        });
        wait_until(|| dark(&self.probe.session), "the screen dark");
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(self.calls("ClaimProximity"), 0, "claimed while dark");
    }

    fn read(&self, times: usize) {
        wait_until(
            || self.calls("ClaimProximity") == times && self.calls("ReleaseProximity") == times,
            "the proximity sensor read and let go of",
        );
        std::thread::sleep(Duration::from_millis(100));
        self.probe.session.settle();
    }
}

#[test]
fn something_near_a_handheld_s_dark_screen_keeps_double_taps_from_lighting_it() {
    let with = WithSensors::start(true);
    let probe = &with.probe;
    probe.session.settle();
    assert_eq!(with.calls("ClaimProximity"), 0, "claimed while lit");
    with.darken();
    tap(probe, probe.at(50, 50));
    tap(probe, probe.at(50, 50));
    with.read(1);
    assert!(
        dark(&probe.session),
        "a double tap lit it with something near"
    );
    probe.session.key("XF86WakeUp", KeyAction::Tap);
    with.read(2);
    assert!(
        dark(&probe.session),
        "the wake-up key lit it with something near"
    );

    with.sensors
        .properties(SENSORS_PATH)
        .set("ProximityNear", value(false));
    tap(probe, probe.at(50, 50));
    tap(probe, probe.at(50, 50));
    wait_until(|| !dark(&probe.session), "the screen lit by a double tap");
    with.read(3);
}

#[test]
fn a_handheld_s_dark_screen_with_nothing_near_lights_to_its_wake_up_key() {
    let with = WithSensors::start(false);
    with.darken();
    with.probe.session.key("XF86WakeUp", KeyAction::Tap);
    wait_until(|| !dark(&with.probe.session), "the screen lit");
    with.read(1);
}

#[test]
fn a_proximity_sensor_slow_to_read_lets_a_double_tap_light_the_screen() {
    let with = WithSensors::reading_in(true, Duration::from_secs(2));
    let probe = &with.probe;
    with.darken();
    tap(probe, probe.at(50, 50));
    tap(probe, probe.at(50, 50));
    wait_until(|| !dark(&probe.session), "the screen lit");
    with.read(1);
}

/// Three fingers on the touchpad up by `rise`, lifted after a moment so
/// that they let go slowly.
fn three_up(session: &Session, rise: f64) {
    let swipe = |action| session.request(Request::Pointer(action));
    swipe(PointerAction::SwipeBegin { fingers: 3 });
    swipe(PointerAction::SwipeBy { dx: 0.0, dy: -20.0 });
    swipe(PointerAction::SwipeBy {
        dx: 0.0,
        dy: 20.0 - rise,
    });
    std::thread::sleep(Duration::from_millis(150));
    swipe(PointerAction::SwipeEnd { cancelled: false });
}

#[test]
fn three_fingers_up_in_the_overview_do_not_open_apps() {
    let with = WithShell::start();
    let session = &with.probe.session;
    session.request(Request::Overview(Some(Switch::On)));
    wait_until(|| overview_active(session), "the overview open");
    three_up(session, 220.0);
    session.settle();
    assert!(overview_active(session), "the overview closed");
    assert!(
        !with
            .told()
            .iter()
            .any(|action| action == "apps-pull" || action == "show-apps"),
        "swiping up in the overview asked to open apps: {:?}",
        with.told()
    );
}

#[test]
fn staggered_three_finger_swipe_leaks_no_touch_to_client() {
    let probe = Probe::start();
    let mark = probe.client.heard().mark();
    let fingers = HashMap::from([
        (1, probe.at(100, 250)),
        (2, probe.at(180, 250)),
        (3, probe.at(260, 250)),
    ]);
    probe.down(1, fingers[&1]);
    std::thread::sleep(Duration::from_millis(20));
    probe.down(2, fingers[&2]);
    std::thread::sleep(Duration::from_millis(25));
    probe.down(3, fingers[&3]);
    probe.slide(&fingers, (0.0, -240.0));
    std::thread::sleep(Duration::from_millis(150));
    for finger in 1..=3 {
        probe.up(finger);
    }
    wait_until(|| overview_active(&probe.session), "the overview open");
    assert!(
        probe.touches_since(mark).is_empty(),
        "staggered three-finger swipe leaked touches"
    );
}

#[test]
fn slow_staggered_three_finger_swipe_cancels_delivered_client_touches() {
    let probe = Probe::start();
    let mark = probe.client.heard().mark();
    let fingers = HashMap::from([
        (1, probe.at(100, 250)),
        (2, probe.at(180, 250)),
        (3, probe.at(260, 250)),
    ]);
    probe.down(1, fingers[&1]);
    std::thread::sleep(Duration::from_millis(100));
    probe.down(2, fingers[&2]);
    probe.down(3, fingers[&3]);
    probe.slide(&fingers, (0.0, -240.0));
    std::thread::sleep(Duration::from_millis(150));
    for finger in 1..=3 {
        probe.up(finger);
    }
    wait_until(|| overview_active(&probe.session), "the overview open");
    let touches = probe.touches_since(mark);
    assert!(
        touches.contains(&Touching::Cancel),
        "slow stagger did not cancel delivered touch: {touches:?}"
    );
}

#[test]
fn three_finger_flick_commits_on_first_lift_without_trapping_remaining_finger() {
    let probe = Probe::configured(|config| config.desktop.workspaces = WorkspaceCount::Fixed(2));
    let fingers = HashMap::from([
        (1, probe.at(260, 100)),
        (2, probe.at(260, 150)),
        (3, probe.at(260, 200)),
    ]);
    for (&finger, &at) in &fingers {
        probe.down(finger, at);
    }
    probe.slide(&fingers, (-220.0, 0.0));
    probe.up(3);
    std::thread::sleep(Duration::from_millis(150));
    let base = (fingers[&1].0 - 220.0, fingers[&1].1);
    for step in 1..=4 {
        probe.to(1, (base.0 + 60.0 * f64::from(step), base.1));
        std::thread::sleep(Duration::from_millis(10));
    }
    probe.up(2);
    probe.up(1);
    wait_until(
        || workspaces(&probe.session) == (2, 2),
        "flick did not commit on first finger lift",
    );

    probe.session.request(Request::Workspaces(Some(1)));
    probe.session.settle();
    let mark = probe.client.heard().mark();
    probe.down(1, probe.at(100, 100));
    probe.up(1);
    let touches = probe.touches_since(mark);
    assert!(
        matches!(
            touches.as_slice(),
            [Touching::Down { .. }, Touching::Up { .. }]
        ),
        "finger remained trapped after lift: {touches:?}"
    );
}

#[test]
fn three_finger_touch_swipe_switches_touched_output_while_pointer_rests_elsewhere() {
    let session = Session::configured(|config| {
        config.backend = BackendKind::Headless { outputs: 2 };
        config.desktop.workspaces = WorkspaceCount::Fixed(2);
    });
    session.request(Request::Fake(Fake::Touchscreen(true)));
    session.request(Request::Pointer(PointerAction::MoveTo {
        x: 1200.0,
        y: 300.0,
    }));
    session.settle();

    let fingers = HashMap::from([
        (1, (580.0, 200.0)),
        (2, (640.0, 200.0)),
        (3, (700.0, 200.0)),
    ]);
    for (&finger, &(x, y)) in &fingers {
        session.request(Request::Touch(TouchAction::Down { finger, x, y }));
    }
    for step in 1..=8 {
        let shift = -560.0 * f64::from(step) / 8.0;
        for (&finger, &(x, y)) in &fingers {
            session.request(Request::Touch(TouchAction::Move {
                finger,
                x: x + shift,
                y,
            }));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(Duration::from_millis(150));
    for finger in 1..=3 {
        session.request(Request::Touch(TouchAction::Up { finger }));
    }

    wait_until(
        || match session.request(Request::WorkspaceList) {
            Response::WorkspaceList(rows) => {
                rows.len() == 2 && rows[0].active == 2 && rows[1].active == 1
            }
            _ => false,
        },
        "touched output did not switch while pointer output stayed put",
    );
}

#[test]
fn withdrawing_a_finger_on_a_titlebar_close_button_does_not_close_the_window() {
    let probe = Probe::start();
    let window = probe.session.windows().remove(0);
    let close = (
        f64::from(window.x + window.width - 25),
        f64::from(window.y + 20),
    );
    probe.down(1, close);
    probe.session.settle();
    probe.touch(TouchAction::Cancel { finger: 1 });
    probe.session.settle();
    assert_eq!(
        probe.session.windows().len(),
        1,
        "withdrawing a titlebar finger closed the window"
    );
}

#[test]
fn withdrawing_a_resting_finger_on_a_touchless_app_emits_no_scroll_or_click() {
    let probe = touchless();
    let mark = probe.client.heard().mark();
    probe.down(1, probe.at(60, 60));
    probe.session.settle();
    probe.touch(TouchAction::Cancel { finger: 1 });
    let heard = pointing(probe.heard_since(mark));
    assert!(
        buttons(&heard).is_empty(),
        "withdrawn touchless finger emitted button event: {heard:?}"
    );
    assert!(
        !heard
            .iter()
            .any(|event| matches!(event, Pointing::Axis { .. } | Pointing::AxisStop { .. })),
        "withdrawn resting finger emitted scroll axis: {heard:?}"
    );
}

fn client_touches_since(client: &Running, mark: usize) -> Vec<Touching> {
    client
        .heard()
        .heard()
        .split_off(mark)
        .into_iter()
        .filter_map(|heard| match heard {
            Heard::Touch(touch) => Some(touch),
            _ => None,
        })
        .collect()
}

#[test]
fn single_slot_cancel_preserves_other_client_touches() {
    let session = Session::start();
    session.request(Request::Fake(Fake::Touchscreen(true)));
    let (left, left_win) =
        session.open_window(Solid::new("left", COLOR).size(260, 260).hearing_pointer());
    let (right, right_win) = session.open_window(
        Solid::new("right", 0x2EC27E)
            .size(260, 260)
            .hearing_pointer(),
    );
    session.move_window(left_win.id, 60, 120);
    session.move_window(right_win.id, 460, 120);
    session.settle();
    let (lx, ly) = session.window(left_win.id).center();
    let (rx, ry) = session.window(right_win.id).center();
    let (left_mark, right_mark) = (left.heard().mark(), right.heard().mark());

    session.request(Request::Touch(TouchAction::Down {
        finger: 1,
        x: f64::from(lx),
        y: f64::from(ly),
    }));
    session.request(Request::Touch(TouchAction::Down {
        finger: 2,
        x: f64::from(rx),
        y: f64::from(ry),
    }));
    session.settle();

    session.request(Request::Touch(TouchAction::Cancel { finger: 1 }));
    session.request(Request::Touch(TouchAction::Move {
        finger: 2,
        x: f64::from(rx) + 25.0,
        y: f64::from(ry),
    }));
    session.request(Request::Touch(TouchAction::Up { finger: 2 }));
    session.settle();

    left.heard()
        .wait_since(left_mark, "cancelled client cancel", |heard| {
            *heard == Heard::Touch(Touching::Cancel)
        });
    right
        .heard()
        .wait_since(right_mark, "unrelated client touch up", |heard| {
            matches!(heard, Heard::Touch(Touching::Up { .. }))
        });
    let right_touches = client_touches_since(&right, right_mark);
    assert!(
        !right_touches.contains(&Touching::Cancel),
        "{right_touches:?}"
    );
}

#[test]
fn withdrawing_a_dragged_overview_finger_clears_overview_drag() {
    let probe = Probe::start();
    let session = &probe.session;
    session.request(Request::Overview(Some(Switch::On)));
    wait_until(|| overview_active(session), "the overview open");
    session.settle();

    // Touch and drag the centered window card, then cancel the finger.
    let start = (400.0, 340.0);
    probe.down(1, start);
    session.settle();
    for step in 1..=6 {
        probe.to(1, (start.0 + 15.0 * f64::from(step), start.1));
        std::thread::sleep(Duration::from_millis(10));
    }
    probe.touch(TouchAction::Cancel { finger: 1 });
    session.settle();

    // Tapping empty overview space closes overview only when no drag remains stuck.
    probe.down(2, (20.0, 20.0));
    probe.up(2);
    wait_until(
        || !overview_active(session),
        "overview stayed stuck dragging after finger cancel",
    );
}

#[test]
fn three_finger_touch_pinch_on_empty_output_does_not_unfullscreen_other_output() {
    let session = Session::configured(|config| {
        config.backend = BackendKind::Headless { outputs: 2 };
    });
    session.request(Request::Fake(Fake::Touchscreen(true)));
    let (_client, window) = session.open_window(Solid::new("left", COLOR).size(300, 200));
    session.fullscreen(window.id, Switch::On);
    session.settle();
    assert!(session.window(window.id).fullscreen);

    // Pinch inward on the empty second output (x >= 800).
    let middle = (1200.0, 300.0);
    let offsets = [(-120.0, -60.0), (120.0, -60.0), (0.0, 120.0)];
    for (finger, &(dx, dy)) in (1..).zip(&offsets) {
        session.request(Request::Touch(TouchAction::Down {
            finger,
            x: middle.0 + dx,
            y: middle.1 + dy,
        }));
    }
    for step in 1..=8 {
        let scale = 1.0 - 0.5 * f64::from(step) / 8.0;
        for (finger, &(dx, dy)) in (1..).zip(&offsets) {
            session.request(Request::Touch(TouchAction::Move {
                finger,
                x: middle.0 + dx * scale,
                y: middle.1 + dy * scale,
            }));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    for finger in 1..=3 {
        session.request(Request::Touch(TouchAction::Up { finger }));
    }
    session.settle();
    assert!(
        session.window(window.id).fullscreen,
        "pinch on empty second output exited fullscreen on first output"
    );
}

#[test]
fn withdrawing_a_downward_overview_drag_does_not_close_the_window() {
    let probe = Probe::start();
    let session = &probe.session;
    session.request(Request::Overview(Some(Switch::On)));
    wait_until(|| overview_active(session), "the overview open");
    session.settle();

    // Drag the centered window card past the bottom close line, then cancel the finger.
    let start = (400.0, 340.0);
    probe.down(1, start);
    session.settle();
    for step in 1..=8 {
        probe.to(1, (start.0, start.1 + 31.0 * f64::from(step)));
        std::thread::sleep(Duration::from_millis(10));
    }
    probe.touch(TouchAction::Cancel { finger: 1 });
    session.settle();

    assert_eq!(
        session.windows().len(),
        1,
        "withdrawing a downward overview drag closed the window"
    );
    probe.down(2, (20.0, 20.0));
    probe.up(2);
    wait_until(
        || !overview_active(session),
        "overview stayed stuck dragging after downward cancel",
    );
}

#[test]
fn pending_finger_drifting_onto_on_screen_keyboard_blocks_three_finger_gesture() {
    let probe = Probe::start();
    let session = &probe.session;
    let keys = session.open(
        Solid::new("keyboard", 0x30_A040)
            .size(0, 200)
            .hearing_pointer()
            .layered(Layered {
                layer: Layer::Overlay,
                anchor: Anchor::Left | Anchor::Right | Anchor::Bottom,
                ..Layered::default()
            }),
    );
    keys.heard()
        .wait_for("the keys drawn", |heard| *heard == Heard::Drawn);
    session.request(Request::OnScreenKeyboard(Some(Switch::On)));
    wait_until(
        || {
            matches!(
                session.request(Request::OnScreenKeyboard(None)),
                Response::OnScreenKeyboard { shown: true }
            )
        },
        "the on-screen keyboard shown",
    );
    session.settle();

    let keyboard_top = f64::from(SIZE.1 - 200);
    let mut positions = HashMap::from([
        (1, (400.0, keyboard_top - 4.0)),
        (2, (250.0, 220.0)),
        (3, (550.0, 220.0)),
    ]);
    probe.down(1, positions[&1]);
    positions.insert(1, (400.0, keyboard_top + 4.0));
    probe.to(1, positions[&1]);
    probe.down(2, positions[&2]);
    probe.down(3, positions[&3]);
    for step in 1..=8 {
        for (&finger, &(x, y)) in &positions {
            probe.to(finger, (x, y - 25.0 * f64::from(step)));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    for finger in 1..=3 {
        probe.up(finger);
    }
    session.settle();
    assert!(
        !overview_active(session),
        "three-finger gesture activated after pending finger 1 drifted onto the on-screen keyboard"
    );
}

#[test]
fn diagonal_upward_swipe_past_hidden_dock_opens_overview_not_workspace() {
    let probe = Probe::configured(|config| {
        standing_in(config);
        config.desktop.workspaces = WorkspaceCount::Fixed(2);
    });
    let _dock = hidden_dock_of(&probe.session, 72);
    probe.down(1, (480.0, BOTTOM));
    // ~10 degree diagonal upward swipe past the hidden dock zone.
    probe.slide(&HashMap::from([(1, (480.0, BOTTOM))]), (64.0, -360.0));
    std::thread::sleep(Duration::from_millis(120));
    probe.up(1);
    wait_until(|| overview_active(&probe.session), "overview did not open");
    assert_eq!(
        workspaces(&probe.session),
        (2, 1),
        "diagonal upward swipe flipped into workspace switching"
    );
}

#[test]
fn always_visible_dock_bypasses_dock_zone_and_keeps_icons_tappable() {
    let probe = Probe::configured(standing_in);
    let dock = always_dock(&probe.session, 0x202020, 64);

    // Touching 14 px above the bottom edge hits the Always dock instead of
    // being captured as a bottom-edge gesture.
    let dock_mark = dock.heard().mark();
    let icon_y = f64::from(SIZE.1) - 14.0;
    probe.down(1, (480.0, icon_y));
    probe.slide(&HashMap::from([(1, (480.0, icon_y))]), (0.0, -40.0));
    probe.up(1);
    probe.session.settle();
    let dock_touches = client_touches_since(&dock, dock_mark);
    assert!(
        dock_touches
            .iter()
            .any(|touch| matches!(touch, Touching::Down { .. })),
        "touch on always-visible dock was stolen: {dock_touches:?}"
    );
    assert!(!overview_active(&probe.session));

    // Starting inside the bottom bezel strip bypasses DOCK_ZONE and tracks
    // Overview immediately after 12 px, opening well under the old 270 px bar.
    rise(&probe, 190.0);
    std::thread::sleep(Duration::from_millis(120));
    probe.up(1);
    wait_until(
        || overview_active(&probe.session),
        "overview did not open from always-visible dock bezel",
    );
}

#[test]
fn hidden_dock_scales_pull_zone_to_actual_dock_reach() {
    let probe = Probe::configured(standing_in);
    let _dock = hidden_dock_of(&probe.session, 52);
    // 215 px clears 52 + 150 = 202 px, while falling short of the old 120 + 150 = 270 px.
    rise(&probe, 215.0);
    std::thread::sleep(Duration::from_millis(120));
    probe.up(1);
    wait_until(
        || overview_active(&probe.session),
        "overview did not scale dock zone to actual dock reach",
    );
}

#[test]
fn gentle_upward_drag_and_brief_pause_open_overview_while_fast_flick_goes_home() {
    let probe = Probe::configured(standing_in);

    // Fast upward drag followed by a brief 70 ms pause (shorter than 100 ms)
    // must open Overview rather than triggering Home.
    rise(&probe, 260.0);
    std::thread::sleep(Duration::from_millis(70));
    probe.up(1);
    wait_until(
        || overview_active(&probe.session),
        "brief pause before lift triggered Home instead of Overview",
    );
    probe.session.request(Request::Overview(Some(Switch::Off)));
    wait_until(|| !overview_active(&probe.session), "overview closed");

    // Gentle upward drag (~350 px/s) lifted without pausing opens Overview.
    probe.down(1, (480.0, BOTTOM));
    for step in 1..=16 {
        probe.to(1, (480.0, BOTTOM - 12.5 * f64::from(step)));
        std::thread::sleep(Duration::from_millis(35));
    }
    probe.up(1);
    wait_until(
        || overview_active(&probe.session),
        "gentle upward drag triggered Home instead of Overview",
    );
    probe.session.request(Request::Overview(Some(Switch::Off)));
    wait_until(|| !overview_active(&probe.session), "overview closed");

    // Deliberate fast upward flick lifted in motion goes Home.
    rise(&probe, 300.0);
    probe.up(1);
    wait_until(|| !probe.shows_window(), "fast flick did not go Home");
    assert!(!overview_active(&probe.session));
}

#[test]
fn upward_bottom_edge_swipe_closes_overview() {
    let probe = Probe::configured(standing_in);
    probe.session.request(Request::Overview(Some(Switch::On)));
    wait_until(|| overview_active(&probe.session), "overview open");
    probe.session.settle();

    rise(&probe, 240.0);
    std::thread::sleep(Duration::from_millis(100));
    probe.up(1);
    wait_until(
        || !overview_active(&probe.session),
        "upward bottom-edge swipe did not close overview",
    );
    assert!(
        probe.shows_window(),
        "closing overview from bottom edge triggered Show Desktop"
    );
}

#[test]
fn exclusive_layer_scratchpad_and_menus_suppress_edge_gestures() {
    let with = WithShell::configured(standing_in);
    let probe = &with.probe;
    let _dock = hidden_dock(&probe.session);

    // Exclusive overlay (Search / App Grid / Power Menu) suppresses bottom and top edges.
    let overlay = probe.session.open(
        Solid::new("search", 0x101010)
            .size(0, 0)
            .hearing_pointer()
            .layered(Layered {
                layer: Layer::Overlay,
                anchor: Anchor::all(),
                keyboard: KeyboardInteractivity::Exclusive,
                ..Layered::default()
            }),
    );
    overlay
        .heard()
        .wait_for("exclusive overlay drawn", |heard| *heard == Heard::Drawn);
    probe.session.settle();
    let mark = overlay.heard().mark();
    rise(probe, 250.0);
    std::thread::sleep(Duration::from_millis(120));
    probe.up(1);
    swipe_down(probe);
    probe.session.settle();
    assert!(!overview_active(&probe.session));
    assert!(
        with.told().is_empty(),
        "edge actions fired over exclusive layer: {:?}",
        with.told()
    );
    assert!(
        client_touches_since(&overlay, mark)
            .iter()
            .any(|touch| matches!(touch, Touching::Down { .. })),
        "touch over exclusive overlay was swallowed"
    );
    drop(overlay);
    probe.session.settle();

    // Open scratchpad suppresses bottom and top edge gestures.
    probe.session.chord(&["Super_L", "Shift_L", "grave"]);
    probe.session.settle();
    probe.session.chord(&["Super_L", "grave"]);
    probe.session.settle();
    rise(probe, 250.0);
    std::thread::sleep(Duration::from_millis(120));
    probe.up(1);
    swipe_down(probe);
    probe.session.settle();
    assert!(!overview_active(&probe.session));
    assert!(
        with.told().is_empty(),
        "edge actions fired over scratchpad: {:?}",
        with.told()
    );
    probe.session.chord(&["Super_L", "grave"]);
    probe.session.settle();

    // Open menu suppresses bottom-edge gesture instead of force-opening Overview.
    let (menu_client, menu_win) = probe
        .session
        .open_window(Solid::new("menu-app", 0x408040).size(300, 200).with_menu());
    probe.session.move_window(menu_win.id, 200, 200);
    probe.session.settle();
    let (cx, cy) = probe.session.window(menu_win.id).center();
    probe.session.click(cx, cy);
    menu_client
        .heard()
        .wait_for("menu shown", |heard| *heard == Heard::PopupShown);
    probe.session.settle();
    rise(probe, 250.0);
    std::thread::sleep(Duration::from_millis(120));
    probe.up(1);
    probe.session.settle();
    assert!(!overview_active(&probe.session));
    assert!(
        with.told().is_empty(),
        "edge actions fired over open menu: {:?}",
        with.told()
    );
}

#[test]
fn exact_bezel_touch_does_not_bypass_docked_on_screen_keyboard() {
    let probe = Probe::configured(standing_in);
    let session = &probe.session;
    let keys = session.open(
        Solid::new("keyboard", 0x30_A040)
            .size(0, 200)
            .hearing_pointer()
            .layered(Layered {
                layer: Layer::Overlay,
                anchor: Anchor::Left | Anchor::Right | Anchor::Bottom,
                ..Layered::default()
            }),
    );
    keys.heard()
        .wait_for("keys drawn", |heard| *heard == Heard::Drawn);
    session.request(Request::OnScreenKeyboard(Some(Switch::On)));
    wait_until(
        || {
            matches!(
                session.request(Request::OnScreenKeyboard(None)),
                Response::OnScreenKeyboard { shown: true }
            )
        },
        "on-screen keyboard shown",
    );
    session.settle();

    // Exact bottom bezel coordinate y == size.h (as rotated _270 panels emit).
    let exact_bottom = f64::from(SIZE.1);
    probe.down(1, (480.0, exact_bottom));
    probe.slide(&HashMap::from([(1, (480.0, exact_bottom))]), (0.0, -260.0));
    std::thread::sleep(Duration::from_millis(120));
    probe.up(1);
    session.settle();
    assert!(
        !overview_active(session),
        "exact bottom-bezel touch bypassed docked on-screen keyboard"
    );
}

#[test]
fn canceled_or_pulled_back_dock_rise_dismisses_instead_of_revealing() {
    let with = WithShell::start();
    let probe = &with.probe;
    let _dock = hidden_dock(&probe.session);

    // Pulled up 50 px then pulled back down to 10 px before lifting -> dismiss-dock.
    probe.down(1, (480.0, BOTTOM));
    probe.slide(&HashMap::from([(1, (480.0, BOTTOM))]), (0.0, -50.0));
    wait_until(
        || with.last_told("dock-risen").is_some_and(|r| r >= 45.0),
        "dock rose with finger",
    );
    probe.to(1, (480.0, BOTTOM - 10.0));
    probe.up(1);
    with.wait_told("dismiss-dock");
    assert!(
        !with.told().iter().any(|action| action == "reveal-dock"),
        "pulled-back dock rise fired reveal-dock: {:?}",
        with.told()
    );

    // Canceled mid-rise -> dismiss-dock, never reveal-dock.
    let before = with
        .told()
        .iter()
        .filter(|action| *action == "dismiss-dock")
        .count();
    probe.down(1, (480.0, BOTTOM));
    probe.slide(&HashMap::from([(1, (480.0, BOTTOM))]), (0.0, -50.0));
    probe.touch(TouchAction::Cancel { finger: 1 });
    wait_until(
        || {
            with.told()
                .iter()
                .filter(|action| *action == "dismiss-dock")
                .count()
                > before
        },
        "canceled dock rise dismissed",
    );
    assert!(
        !with.told().iter().any(|action| action == "reveal-dock"),
        "canceled dock rise fired reveal-dock: {:?}",
        with.told()
    );
}

#[test]
fn swipe_home_targets_touched_output_on_multi_monitor() {
    let session = Session::configured(|config| {
        config.backend = BackendKind::Headless { outputs: 2 };
        standing_in(config);
    });
    session.request(Request::Fake(Fake::Touchscreen(true)));
    let (_left_client, left) = session.open_window(Solid::new("left", 0xC03030).size(300, 200));
    session.move_window(left.id, 100, 120);
    session.request(Request::Pointer(PointerAction::MoveTo {
        x: f64::from(SIZE.0 + 200),
        y: 200.0,
    }));
    let (_right_client, right) = session.open_window(Solid::new("right", 0x30A040).size(300, 200));
    session.move_window(right.id, SIZE.0 + 100, 120);
    session.settle();

    let outputs = session.outputs();
    let (left_out, right_out) = (outputs[0].clone(), outputs[1].clone());
    let (lx, ly) = session.window(left.id).center();
    let (rx, ry) = session.window(right.id).center();
    let left_local = (lx - left_out.x, ly - left_out.y);
    let right_local = (rx - right_out.x, ry - right_out.y);
    let left_pixel = || {
        session
            .shot(Shot::Output(left_out.name.clone()))
            .pixel(left_local.0, left_local.1)
    };
    let right_pixel = || {
        session
            .shot(Shot::Output(right_out.name.clone()))
            .pixel(right_local.0, right_local.1)
    };
    assert!(close_to(left_pixel(), [0xC0, 0x30, 0x30]));
    assert!(close_to(right_pixel(), [0x30, 0xA0, 0x40]));

    // Fast upward flick on output 0 puts aside only output 0's window.
    session.request(Request::Touch(TouchAction::Down {
        finger: 1,
        x: 400.0,
        y: BOTTOM,
    }));
    for step in 1..=8 {
        session.request(Request::Touch(TouchAction::Move {
            finger: 1,
            x: 400.0,
            y: BOTTOM - 45.0 * f64::from(step),
        }));
        std::thread::sleep(Duration::from_millis(10));
    }
    session.request(Request::Touch(TouchAction::Up { finger: 1 }));
    wait_until(
        || !close_to(left_pixel(), [0xC0, 0x30, 0x30]),
        "left output window put aside",
    );
    assert!(
        close_to(right_pixel(), [0x30, 0xA0, 0x40]),
        "swipe home hid window on untouched second monitor"
    );
}

#[test]
fn fullscreen_bottom_edge_requires_two_swipes_when_standing_in() {
    const DOCK_COLOR: u32 = 0x208040;
    let with = WithShell::configured(standing_in);
    let probe = &with.probe;
    let _dock = always_dock(&probe.session, DOCK_COLOR, 48);
    let id = probe.session.windows()[0].id;
    probe.session.fullscreen(id, Switch::On);
    let dock_visible = || {
        probe.session.settle();
        let [_, r, g, b] = DOCK_COLOR.to_be_bytes();
        close_to(
            probe.session.screenshot().pixel(480, SIZE.1 - 24),
            [r, g, b],
        )
    };
    wait_until(|| !dock_visible(), "dock covered by fullscreen window");

    // Horizontal first drag along the bottom reaches the fullscreen window.
    let mark = probe.client.heard().mark();
    probe.down(1, (300.0, BOTTOM));
    probe.slide(&HashMap::from([(1, (300.0, BOTTOM))]), (180.0, 0.0));
    probe.up(1);
    assert!(
        probe
            .touches_since(mark)
            .iter()
            .any(|touch| matches!(touch, Touching::Down { .. })),
        "horizontal scrub over fullscreen window did not reach app"
    );

    // First upward swipe uncovers dock and arms the edge without opening Overview.
    rise(probe, 200.0);
    probe.up(1);
    with.wait_told("reveal-dock");
    wait_until(dock_visible, "dock uncovered over fullscreen window");
    assert!(!overview_active(&probe.session));

    // Second upward swipe within the reveal window opens Overview.
    rise(probe, 220.0);
    std::thread::sleep(Duration::from_millis(120));
    probe.up(1);
    wait_until(
        || overview_active(&probe.session),
        "second bottom-edge swipe over fullscreen did not open overview",
    );
}

#[test]
fn swipe_home_does_not_flash_overview_or_reveal_dock_to_shell() {
    let with = WithShell::configured(standing_in);
    let probe = &with.probe;
    let _dock = hidden_dock(&probe.session);
    rise(probe, 450.0);
    probe.up(1);
    wait_until(|| !probe.shows_window(), "window put aside");
    with.wait_told("dismiss-dock");
    let told = with.told();
    assert!(
        !told.iter().any(|action| action == "overview"),
        "swipe_home flashed overview to shell: {told:?}"
    );
    assert!(
        !told.iter().any(|action| action == "reveal-dock"),
        "swipe_home flashed reveal-dock to shell: {told:?}"
    );
}

#[test]
fn edge_gestures_pulse_edge_haptics_when_crossing_thresholds() {
    let with = WithShell::configured(standing_in);
    let probe = &with.probe;
    probe.session.request(Request::Fake(Fake::Motor(true)));
    let drain_felt = || match probe.session.request(Request::Felt) {
        Response::Felt(felt) => felt,
        other => panic!("felt: {other:?}"),
    };
    let _ = drain_felt();

    rise(probe, 240.0);
    std::thread::sleep(Duration::from_millis(120));
    probe.up(1);
    wait_until(|| overview_active(&probe.session), "overview open");
    assert!(
        drain_felt().iter().any(|feel| feel == "edge"),
        "opening overview from bottom edge did not pulse edge haptics"
    );

    probe.session.request(Request::Overview(Some(Switch::Off)));
    wait_until(|| !overview_active(&probe.session), "overview closed");
    let _ = drain_felt();
    swipe_down(probe);
    with.wait_told("connectivity-shelf");
    assert!(
        drain_felt().iter().any(|feel| feel == "edge"),
        "top-edge Connectivity Shelf swipe did not pulse edge haptics"
    );
}

#[test]
fn touch_hits_window_before_neighbor_resize_border_and_dismisses_scratchpad_glass() {
    let session = Session::start();
    session.request(Request::Fake(Fake::Touchscreen(true)));
    let (lower_client, lower) = session.open_window(
        Solid::new("lower", 0x30_60C0)
            .size(300, 220)
            .hearing_pointer(),
    );
    session.move_window(lower.id, 100, 100);
    let (_upper_client, upper) = session.open_window(Solid::new("upper", 0xC0_3030).size(300, 220));
    session.move_window(upper.id, 300, 100);
    session.settle();
    let upper = session.window(upper.id);

    // Touch 10 px left of upper's left edge: inside lower's surface AND within
    // upper's 24 px FINGER_BORDER. Window hit-testing must win over resize border.
    let tap_x = f64::from(upper.x - 10);
    let tap_y = f64::from(upper.y + 120);
    let mark = lower_client.heard().mark();
    session.request(Request::Touch(TouchAction::Down {
        finger: 1,
        x: tap_x,
        y: tap_y,
    }));
    session.request(Request::Touch(TouchAction::Up { finger: 1 }));
    session.settle();
    let lower_heard = lower_client.heard().heard().split_off(mark);
    assert!(
        lower_heard
            .iter()
            .any(|heard| matches!(heard, Heard::Touch(Touching::Down { .. }))),
        "touch over lower window content must reach lower window instead of upper resize border: {lower_heard:?}"
    );
    assert!(session.window(lower.id).focused);

    // Send upper to scratchpad, open scratchpad, then tap the dim glass outside it.
    session.focus(upper.id);
    session.settle();
    session.request(Request::Action(meridian::control::Action::MoveToScratchpad));
    session.request(Request::Action(meridian::control::Action::Scratchpad));
    session.settle();
    assert!(
        session.window(upper.id).focused,
        "scratchpad window must be open and focused"
    );

    session.request(Request::Touch(TouchAction::Down {
        finger: 2,
        x: 20.0,
        y: 20.0,
    }));
    session.request(Request::Touch(TouchAction::Up { finger: 2 }));
    session.settle();
    assert!(
        !session.window(upper.id).focused,
        "tapping scratchpad dim glass must dismiss scratchpad on touch"
    );
}
