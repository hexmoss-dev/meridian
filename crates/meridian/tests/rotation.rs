//! The display turning with the device, as a stand-in for iio-sensor-proxy
//! on the session's own system bus tells it.

use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

use meridian::{
    Config,
    config::{BackendKind, SettingsSource},
};
use meridian_config::{
    Store,
    groups::{Motion, Toggles},
};
use meridian_testing::{Bus, Compositor, Reply, Service, Session, Window, value, wait_until};
use tempfile::TempDir;

const SENSORS: &str = "net.hadess.SensorProxy";
const SENSORS_PATH: &str = "/net/hadess/SensorProxy";
const INTROSPECTION: &str = r#"<node><interface name="net.hadess.SensorProxy">
  <method name="ClaimAccelerometer"/>
  <method name="ReleaseAccelerometer"/>
  <property name="HasAccelerometer" type="b" access="read"/>
  <property name="AccelerometerOrientation" type="s" access="read"/>
</interface></node>"#;

fn sensors(session: &Session) -> Service {
    sensors_found(session, true, "normal")
}

fn sensors_found(session: &Session, found: bool, orientation: &str) -> Service {
    start_sensors_on(
        session.system_bus().address(),
        found,
        orientation,
        |_, _| Ok(Reply::empty()),
    )
}

fn start_sensors_on(
    address: &str,
    found: bool,
    orientation: &str,
    on_call: impl Fn(&meridian_testing::Call, &meridian_testing::Properties) -> meridian_testing::Answer
    + Send
    + 'static,
) -> Service {
    Service::builder(SENSORS)
        .object_with_properties(
            SENSORS_PATH,
            INTROSPECTION,
            [
                ("HasAccelerometer", value(found)),
                ("AccelerometerOrientation", value(orientation)),
            ],
            on_call,
        )
        .start(address)
}

fn start_system_bus() -> (TempDir, Bus) {
    let bus_dir = tempfile::Builder::new()
        .prefix("meridian-rotation-bus-")
        .tempdir()
        .expect("bus tempdir");
    let bus = Bus::start(bus_dir.path());
    (bus_dir, bus)
}

fn compositor_with_system_bus(
    bus: &Bus,
    rotation_locked: bool,
    animations: bool,
) -> (TempDir, Compositor) {
    let directory = tempfile::Builder::new()
        .prefix("meridian-rotation-")
        .tempdir()
        .expect("tempdir for rotation test");
    let root = directory.path();
    let config_dir = root.join("config");
    let state_dir = root.join("state");
    std::fs::create_dir_all(&config_dir).expect("config directory");
    std::fs::create_dir_all(&state_dir).expect("state directory");
    let store = Store::desktop_in(&config_dir, &state_dir);
    store
        .update(|toggles: &mut Toggles| toggles.rotation_locked = rotation_locked)
        .expect("rotation_locked written");
    store
        .update(|motion: &mut Motion| motion.animations = animations)
        .expect("motion written");
    let compositor = Compositor::start(Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some((960, 640).into()),
        settings: SettingsSource::Files(store),
        environment: vec![
            ("DBUS_SYSTEM_BUS_ADDRESS".into(), bus.address().into()),
            ("DBUS_SESSION_BUS_ADDRESS".into(), "disabled:".into()),
        ],
        ..Config::default()
    });
    (directory, compositor)
}

fn compositor_size(compositor: &Compositor) -> (i32, i32) {
    let output = &compositor.outputs()[0];
    (output.width, output.height)
}

fn turn(sensors: &Service, orientation: &str) {
    sensors
        .properties(SENSORS_PATH)
        .set("AccelerometerOrientation", value(orientation));
}

fn size(session: &Session) -> (i32, i32) {
    let output = &session.compositor().outputs()[0];
    (output.width, output.height)
}

fn hold(session: &Session, held: bool) {
    (session.config())
        .update(|toggles: &mut Toggles| toggles.rotation_locked = held)
        .expect("the rotation lock written");
}

#[test]
fn the_display_turns_with_the_device() {
    let session = Session::builder().system_bus().start();
    let sensors = sensors(&session);
    turn(&sensors, "left-up");
    wait_until("the display standing", || size(&session) == (640, 960));
    turn(&sensors, "bottom-up");
    wait_until("the display lying", || size(&session) == (960, 640));
    turn(&sensors, "right-up");
    wait_until("the display standing again", || {
        size(&session) == (640, 960)
    });
}

#[test]
fn an_accelerometer_found_after_the_sensors_came_turns_the_display() {
    let session = Session::builder().system_bus().start();
    let sensors = sensors_found(&session, false, "undefined");
    wait_until("the accelerometer claimed", || {
        !sensors.calls_to("ClaimAccelerometer").is_empty()
    });
    sensors
        .properties(SENSORS_PATH)
        .set("HasAccelerometer", value(true));
    turn(&sensors, "left-up");
    wait_until("the display standing", || size(&session) == (640, 960));
}

#[test]
fn the_rotation_lock_holds_the_display_as_it_is() {
    let session = Session::builder()
        .system_bus()
        .config::<Toggles>(|toggles| toggles.rotation_locked = true)
        .start();
    let sensors = sensors(&session);
    turn(&sensors, "left-up");
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert_eq!(size(&session), (960, 640), "turned while held");
    assert!(
        sensors.calls_to("ClaimAccelerometer").is_empty(),
        "claimed while held"
    );
}

#[test]
fn held_once_turned_the_display_stays_turned_and_follows_again_once_let_go() {
    let session = Session::builder().system_bus().start();
    let sensors = sensors(&session);
    turn(&sensors, "left-up");
    wait_until("the display standing", || size(&session) == (640, 960));
    hold(&session, true);
    wait_until("the accelerometer let go of", || {
        !sensors.calls_to("ReleaseAccelerometer").is_empty()
    });
    assert_eq!(size(&session), (640, 960), "turned back as it was held");
    turn(&sensors, "bottom-up");
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert_eq!(size(&session), (640, 960), "turned while held");
    hold(&session, false);
    wait_until("the display lying as the device is", || {
        size(&session) == (960, 640)
    });
}

#[test]
fn the_accelerometer_is_let_go_of_while_the_display_is_dark() {
    use meridian::control::Request;
    let session = Session::builder().system_bus().start();
    let sensors = sensors(&session);
    let calls = |method| sensors.calls_to(method).len();
    wait_until("the accelerometer claimed", || {
        calls("ClaimAccelerometer") == 1
    });
    let power = |on| {
        session
            .compositor()
            .request(Request::OutputPower { output: None, on });
    };
    power(false);
    wait_until("the accelerometer let go of in the dark", || {
        calls("ReleaseAccelerometer") == 1
    });
    turn(&sensors, "left-up");
    power(true);
    wait_until("the accelerometer claimed once lit", || {
        calls("ClaimAccelerometer") == 2
    });
    wait_until(
        "the display standing as the device turned in the dark",
        || size(&session) == (640, 960),
    );
}

#[test]
fn the_overview_open_as_the_display_turns_is_laid_out_on_it_again() {
    use meridian::control::{Request, Response, Switch};
    let session = Session::builder().system_bus().start();
    let sensors = sensors(&session);
    let compositor = session.compositor();
    let _windows = [
        Window::open(compositor, "one"),
        Window::open(compositor, "two"),
    ];
    wait_until("both windows", || compositor.windows().len() == 2);
    compositor.request(Request::Overview(Some(Switch::On)));
    turn(&sensors, "left-up");
    wait_until("the display standing", || size(&session) == (640, 960));
    wait_until(
        "each window laid out on the display standing",
        || match compositor.request(Request::Overview(None)) {
            Response::Overview { places, .. } => {
                places.len() == 2
                    && places
                        .iter()
                        .all(|place| place.x >= 0 && place.x + place.width <= 640)
            }
            other => panic!("overview: {other:?}"),
        },
    );
}

#[test]
fn a_window_in_the_overview_takes_the_shape_its_turned_display_gives_it() {
    use meridian::control::{Request, Response, Switch};
    let session = Session::builder().system_bus().start();
    let sensors = sensors(&session);
    let compositor = session.compositor();
    let _window = Window::open(compositor, "one");
    let id = compositor.wait_window("one").id;
    compositor.maximize(id, true);
    wait_until("the window lying wide", || {
        let window = compositor.window(id);
        window.maximized && window.width > window.height
    });
    compositor.request(Request::Overview(Some(Switch::On)));
    turn(&sensors, "left-up");
    wait_until("the window standing", || {
        let window = compositor.window(id);
        window.height > window.width
    });
    wait_until(
        "its place in the overview standing too",
        || match compositor.request(Request::Overview(None)) {
            Response::Overview { places, .. } => {
                places.len() == 1 && places[0].height > places[0].width
            }
            other => panic!("overview: {other:?}"),
        },
    );
}

const ROTATE_BUTTON: (i32, i32) = (960 - 16 - 24, 640 - 16 - 24);

fn held_with_an_app() -> (Session, Service, Window) {
    let session = Session::builder()
        .system_bus()
        .config::<Toggles>(|toggles| toggles.rotation_locked = true)
        .start();
    let sensors = sensors(&session);
    let window = Window::open(session.compositor(), "app");
    wait_until("the accelerometer claimed for the app", || {
        !sensors.calls_to("ClaimAccelerometer").is_empty()
    });
    session.compositor().settle();
    (session, sensors, window)
}

fn at_the_button(session: &Session) -> [u8; 3] {
    session
        .compositor()
        .screenshot()
        .pixel(ROTATE_BUTTON.0, ROTATE_BUTTON.1)
}

#[test]
fn held_with_an_app_in_front_a_button_turns_the_display_once() {
    let (session, sensors, _window) = held_with_an_app();
    let before = at_the_button(&session);
    turn(&sensors, "left-up");
    wait_until("the button offered", || at_the_button(&session) != before);
    assert_eq!(size(&session), (960, 640), "turned while held");
    session.compositor().click(ROTATE_BUTTON.0, ROTATE_BUTTON.1);
    wait_until("the display standing", || size(&session) == (640, 960));
    assert!(
        session.config().get::<Toggles>().rotation_locked,
        "the lock let go"
    );
    turn(&sensors, "normal");
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert_eq!(size(&session), (640, 960), "turned back while held");
}

#[test]
fn the_button_goes_as_the_device_is_turned_back() {
    let (session, sensors, _window) = held_with_an_app();
    let before = at_the_button(&session);
    turn(&sensors, "left-up");
    wait_until("the button offered", || at_the_button(&session) != before);
    turn(&sensors, "normal");
    // Well before the while it is offered for runs out.
    let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while at_the_button(&session) != before {
        assert!(
            std::time::Instant::now() < until,
            "the button still offered"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[test]
fn initial_accelerometer_orientation_rotates_display_before_startup_finishes() {
    let (_bus_dir, bus) = start_system_bus();
    let sensors = start_sensors_on(bus.address(), true, "right-up", |call, _| {
        if call.method == "ClaimAccelerometer" {
            std::thread::sleep(Duration::from_millis(40));
        }
        Ok(Reply::empty())
    });

    let (_dir, compositor) = compositor_with_system_bus(&bus, false, true);
    assert_eq!(
        compositor_size(&compositor),
        (640, 960),
        "display was not already rotated on first outputs() check"
    );
    assert_eq!(
        sensors.calls_to("ClaimAccelerometer").len(),
        1,
        "accelerometer must be claimed once"
    );
    let shot = compositor.screenshot();
    assert_eq!((shot.width, shot.height), (640, 960));
}

#[test]
fn rotation_lock_ignores_initial_accelerometer_orientation() {
    let (_bus_dir, bus) = start_system_bus();
    let sensors = start_sensors_on(bus.address(), true, "right-up", |_, _| Ok(Reply::empty()));

    let (_dir, compositor) = compositor_with_system_bus(&bus, true, false);
    assert_eq!(
        compositor_size(&compositor),
        (960, 640),
        "rotation lock must ignore initial orientation"
    );
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(compositor_size(&compositor), (960, 640));
    assert!(
        sensors.calls_to("ClaimAccelerometer").is_empty(),
        "accelerometer must not be claimed when rotation is locked"
    );
}

#[test]
fn startup_without_sensor_proxy_does_not_wait_for_orientation_timeout() {
    let (_bus_dir, bus) = start_system_bus();

    let started = Instant::now();
    let (_dir, compositor) = compositor_with_system_bus(&bus, false, false);
    let elapsed = started.elapsed();

    assert_eq!(compositor_size(&compositor), (960, 640));
    assert!(
        elapsed < Duration::from_millis(180),
        "startup without SensorProxy took {elapsed:?} instead of returning immediately"
    );
}

#[test]
fn late_initial_orientation_after_timeout_still_rotates_display() {
    let (_bus_dir, bus) = start_system_bus();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let release_rx = std::sync::Mutex::new(release_rx);
    let _sensors = start_sensors_on(bus.address(), true, "left-up", move |call, _| {
        if call.method == "ClaimAccelerometer" {
            let _ = release_rx
                .lock()
                .expect("release lock")
                .recv_timeout(Duration::from_secs(5));
        }
        Ok(Reply::empty())
    });
    // Drop the sender before `_sensors` so unwinding unblocks the handler immediately.
    let unblock = release_tx;

    let started = Instant::now();
    let (_dir, compositor) = compositor_with_system_bus(&bus, false, false);
    let elapsed = started.elapsed();
    assert!(
        elapsed >= Duration::from_millis(180),
        "stalled SensorProxy should hit the bounded initial wait, took {elapsed:?}"
    );
    assert_eq!(compositor_size(&compositor), (960, 640));

    let _ = unblock.send(());
    wait_until("late initial orientation applied", || {
        compositor_size(&compositor) == (640, 960)
    });
}
