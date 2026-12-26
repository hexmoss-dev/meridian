use std::time::Duration;

use crate::support;
use meridian::geometry::Size;
use meridian::{
    config::BackendKind,
    control::{Image, KeyAction, Request, Response, Shot, Switch, WindowInfo},
};
use wayland_client::protocol::wl_output::Transform;
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::Layer,
    zwlr_layer_surface_v1::{Anchor, KeyboardInteractivity},
};

use support::{
    BACKGROUND, Heard, Session, Solid, close_to,
    displays::{self, Ask, Outcome},
    input_method::InputMethod,
    locker::{Locker, Locking, Manner},
    solid::{Layered, Running},
    wait_until,
};

const AMBER: u32 = 0xC01C28;
const BLUE: u32 = 0x3584E4;
const ABANDONED: [u8; 3] = [115, 18, 23];
const COVER: [u8; 3] = [0, 0, 0];

fn rgb(color: u32) -> [u8; 3] {
    let [_, red, green, blue] = color.to_be_bytes();
    [red, green, blue]
}

fn covered(image: &Image, color: [u8; 3]) -> bool {
    let (width, height) = (
        image.width.cast_signed() - 1,
        image.height.cast_signed() - 1,
    );
    [(0, 0), (width / 2, height / 2), (width, height)]
        .into_iter()
        .all(|(x, y)| close_to(image.pixel(x, y), color))
}

#[track_caller]
fn wait_shown(session: &Session, color: [u8; 3]) {
    wait_until(
        || covered(&session.screenshot(), color),
        &format!("the screen showing {color:?}"),
    );
}

fn victim(session: &Session) -> (Running, WindowInfo) {
    let (client, window) = session.open_window(Solid::new("victim", 0x00AA00).with_input());
    session.move_window(window.id, 100, 100);
    session.settle();
    session.type_text("a");
    client
        .heard()
        .wait_for("a", |heard| *heard == Heard::Text("a".to_owned()));
    (client, session.window(window.id))
}

#[test]
fn a_lock_takes_the_screen_and_every_input() {
    let session = Session::start();
    let (client, window) = victim(&session);
    let inside = (window.x + 20, window.y + window.height - 20);
    let before = session.screenshot().pixel(inside.0, inside.1);

    let locker = Locker::lock(session.connect(), AMBER);
    locker.wait_locked();
    wait_shown(&session, rgb(AMBER));

    let mark = client.heard().mark();
    session.type_text("x");
    session.click(window.x + 50, window.y + 80);
    session.focus(window.id);
    session.chord(&["Super_L", "Up"]);
    session.settle();
    locker
        .heard()
        .wait_for("a key", |heard| matches!(heard, Locking::Key(_)));
    locker
        .heard()
        .wait_for("a button", |heard| *heard == Locking::Button);
    let reached: Vec<Heard> = client.heard().heard().split_off(mark);
    assert!(
        reached
            .iter()
            .all(|heard| matches!(heard, Heard::Focus(false) | Heard::Modifiers { .. })),
        "{reached:?}"
    );
    assert!(!session.window(window.id).maximized);

    locker.unlock();
    wait_until(
        || {
            let shot = session.screenshot();
            close_to(shot.pixel(0, 0), BACKGROUND) && shot.pixel(inside.0, inside.1) == before
        },
        "the desktop back",
    );
    session.type_text("d");
    client
        .heard()
        .wait_for("d", |heard| *heard == Heard::Text("d".to_owned()));
}

#[test]
fn ctrl_alt_backspace_does_not_end_a_locked_session() {
    let session = Session::start();
    let locker = Locker::lock(session.connect(), AMBER);
    locker.wait_locked();
    wait_shown(&session, rgb(AMBER));

    session.chord(&["Control_L", "Alt_L", "BackSpace"]);
    locker
        .heard()
        .wait_for("BackSpace", |heard| *heard == Locking::Key(14));
    locker.unlock();
    wait_until(
        || close_to(session.screenshot().pixel(0, 0), BACKGROUND),
        "the desktop back",
    );
}

#[test]
fn a_second_lock_is_refused() {
    let session = Session::start();
    let first = Locker::lock(session.connect(), AMBER);
    first.wait_locked();
    let second = Locker::lock(session.connect(), BLUE);
    second
        .heard()
        .wait_for("the lock refused", |heard| *heard == Locking::Finished);
    wait_shown(&session, rgb(AMBER));
}

#[test]
fn a_dead_locker_leaves_the_session_locked_until_another_unlocks() {
    let session = Session::start();
    let (client, _window) = victim(&session);
    let first = Locker::lock(session.connect(), AMBER);
    first.wait_locked();
    first.kill();
    wait_shown(&session, ABANDONED);
    session.type_text("q");
    session.settle();
    assert_eq!(client.heard().typed(), "a");

    let rescue = Locker::lock(session.connect(), BLUE);
    rescue.wait_locked();
    wait_shown(&session, rgb(BLUE));
    rescue.unlock();
    session.type_text("e");
    client
        .heard()
        .wait_for("e", |heard| *heard == Heard::Text("e".to_owned()));
    assert_eq!(client.heard().typed(), "ae");
}

#[test]
fn dropping_the_lock_without_unlocking_keeps_it() {
    let session = Session::start();
    let locker = Locker::lock(session.connect(), AMBER);
    locker.wait_locked();
    locker.destroy();
    locker.wait_error("ext_session_lock_v1", 0);
    wait_shown(&session, ABANDONED);
}

#[test]
fn a_lock_given_up_before_it_held_the_session_gives_it_back() {
    let session = Session::start();
    let (client, _window) = victim(&session);
    let _locker = Locker::lock_in(session.connect(), AMBER, Manner::GivesUp);
    session.settle();
    session.type_text("g");
    client
        .heard()
        .wait_for("g", |heard| *heard == Heard::Text("g".to_owned()));
    wait_until(
        || close_to(session.screenshot().pixel(0, 0), BACKGROUND),
        "the desktop back",
    );
}

#[test]
fn a_lock_given_up_over_a_dead_locker_keeps_the_session_locked() {
    let session = Session::start();
    let (client, _window) = victim(&session);
    let first = Locker::lock(session.connect(), AMBER);
    first.wait_locked();
    first.kill();
    wait_shown(&session, ABANDONED);

    let _second = Locker::lock_in(session.connect(), BLUE, Manner::GivesUp);
    session.settle();
    session.type_text("q");
    session.settle();
    wait_shown(&session, ABANDONED);
    assert_eq!(client.heard().typed(), "a");
}

#[test]
fn an_output_whose_lock_surface_is_destroyed_shows_the_cover_until_another_is_made() {
    let session = Session::start();
    let mut locker = Locker::lock(session.connect(), AMBER);
    locker.wait_locked();
    wait_shown(&session, rgb(AMBER));

    locker.destroy_surface(0);
    wait_shown(&session, COVER);
    locker.cover_again(0);
    wait_shown(&session, rgb(AMBER));
}

#[test]
fn a_surface_drawn_on_before_cannot_become_a_lock_surface() {
    let session = Session::start();
    let locker = Locker::lock_in(session.connect(), AMBER, Manner::Predrawn);
    locker.wait_error("ext_session_lock_v1", 4);
}

#[test]
fn a_lock_surface_drawn_at_another_size_than_asked_ends_its_locker() {
    let session = Session::start();
    let locker = Locker::lock_in(session.connect(), AMBER, Manner::Oversized);
    locker.wait_error("ext_session_lock_surface_v1", 2);
}

#[test]
fn a_lock_surface_committed_before_its_first_configure_is_acknowledged_ends_its_locker() {
    let session = Session::start();
    let locker = Locker::lock_in(session.connect(), AMBER, Manner::CommitsFirst);
    locker.wait_error("ext_session_lock_surface_v1", 0);
}

#[test]
fn a_lock_surface_that_lets_go_of_its_buffer_ends_its_locker() {
    let session = Session::start();
    let locker = Locker::lock_in(session.connect(), AMBER, Manner::Unmaps);
    locker.wait_error("ext_session_lock_surface_v1", 1);
}

#[test]
fn one_surface_cannot_be_the_lock_surface_of_two_outputs() {
    let session = Session::configured(|config| {
        config.backend = BackendKind::Headless { outputs: 2 };
        config.output_size = Some(Size::from((640, 480)));
    });
    let locker = Locker::lock_in(session.connect(), AMBER, Manner::OneSurface);
    locker.wait_error("ext_session_lock_v1", 2);
}

#[test]
fn a_second_lock_surface_for_an_output_ends_its_locker() {
    let session = Session::start();
    let locker = Locker::lock_in(session.connect(), AMBER, Manner::Doubled);
    locker.wait_error("ext_session_lock_v1", 3);
}

#[test]
fn unlocking_before_the_lock_held_the_session_ends_its_locker() {
    let session = Session::start();
    let locker = Locker::lock_in(session.connect(), AMBER, Manner::UnlocksAtOnce);
    locker.wait_error("ext_session_lock_v1", 1);
}

#[test]
fn a_configure_acknowledged_twice_ends_its_locker() {
    let session = Session::start();
    let locker = Locker::lock_in(session.connect(), AMBER, Manner::AcksTwice);
    locker.wait_error("ext_session_lock_surface_v1", 3);
}

#[test]
fn a_lock_holds_the_keyboard_against_an_exclusive_layer() {
    let session = Session::start();
    let layer = session.open(
        Solid::new("layer", 0x3060C0)
            .size(300, 40)
            .layered(Layered {
                layer: Layer::Top,
                anchor: Anchor::Top,
                keyboard: KeyboardInteractivity::Exclusive,
                ..Layered::default()
            }),
    );
    layer
        .heard()
        .wait_for("the layer drawn", |heard| *heard == Heard::Drawn);
    session.settle();
    session.type_text("a");
    layer
        .heard()
        .wait_for("a", |heard| *heard == Heard::Text("a".to_owned()));

    let locker = Locker::lock(session.connect(), AMBER);
    locker.wait_locked();
    locker
        .heard()
        .wait_for("the lock drawn", |heard| *heard == Locking::Drawn);
    session.settle();
    session.type_text("b");
    locker
        .heard()
        .wait_for("a key", |heard| matches!(heard, Locking::Key(_)));
    assert_eq!(layer.heard().typed(), "a");

    locker.unlock();
    session.settle();
    session.type_text("c");
    layer
        .heard()
        .wait_for("c", |heard| *heard == Heard::Text("c".to_owned()));
    assert_eq!(layer.heard().typed(), "ac");
}

#[test]
fn a_lock_covers_every_output() {
    let session = Session::configured(|config| {
        config.backend = BackendKind::Headless { outputs: 2 };
        config.output_size = Some(Size::from((640, 480)));
    });
    let locker = Locker::lock(session.connect(), AMBER);
    locker.wait_locked();
    for output in session.outputs() {
        wait_until(
            || covered(&session.shot(Shot::Output(output.name.clone())), rgb(AMBER)),
            &format!("{} covered", output.name),
        );
    }
}

#[test]
fn a_window_is_not_captured_while_the_session_is_locked() {
    let session = Session::start();
    let (_client, window) = victim(&session);
    let locker = Locker::lock(session.connect(), AMBER);
    locker.wait_locked();
    let capture = support::capture::Capture::new(
        session.connect(),
        &support::capture::Source::Window("victim"),
    );
    let shot = capture.shoot();
    session.focus(window.id);
    session.settle();
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(
        !capture
            .heard()
            .heard()
            .contains(&support::capture::Captured::Ready(shot.id()))
    );
    locker.unlock();
    session.focus(window.id);
    capture
        .heard()
        .wait_for("the frame after the unlock", |heard| {
            *heard == support::capture::Captured::Ready(shot.id())
        });
}

#[test]
fn the_lock_fades_in_before_it_holds_the_session_and_out_once_unlocked() {
    let session = Session::configured(|config| {
        config.desktop.animations.enabled = true;
        config.desktop.animations.speed = 0.25;
    });
    let middle = || {
        let shot = session.screenshot();
        shot.pixel(shot.width.cast_signed() / 2, shot.height.cast_signed() / 2)
    };
    let desktop = middle();
    let between = |pixel: [u8; 3]| !close_to(pixel, desktop) && !close_to(pixel, rgb(AMBER));

    let locker = Locker::lock(session.connect(), AMBER);
    let mut faded_in = false;
    wait_until(
        || {
            faded_in |= between(middle());
            locker.heard().heard().contains(&Locking::Locked)
        },
        "the session locked",
    );
    assert!(faded_in, "the lock was there at once");
    assert!(
        covered(&session.screenshot(), rgb(AMBER)),
        "locked before covered"
    );

    locker.unlock();
    let mut faded_out = false;
    wait_until(
        || {
            let pixel = middle();
            faded_out |= between(pixel);
            close_to(pixel, desktop)
        },
        "the desktop back",
    );
    assert!(faded_out, "the lock went at once");
}

const SHELL_XML: &str = r#"<node><interface name="org.gtk.Actions">
  <method name="Activate">
    <arg type="s" direction="in"/><arg type="av" direction="in"/>
    <arg type="a{sv}" direction="in"/>
  </method>
</interface></node>"#;

#[test]
fn under_the_lock_only_the_media_keys_and_the_power_button_reach_the_shell() {
    let directory = tempfile::tempdir().unwrap();
    let bus = support::bus::Bus::start(directory.path());
    let shell = meridian_testing::Service::builder("org.hexmoss.meridian.Shell")
        .object("/org/hexmoss/meridian/Shell", SHELL_XML, |_| {
            Ok(meridian_testing::Reply::empty())
        })
        .start(&bus.address);
    let address = bus.address.clone();
    let session = Session::configured(|config| {
        config
            .environment
            .push(("DBUS_SESSION_BUS_ADDRESS".into(), address.into()));
    });
    let told = || -> Vec<String> {
        shell
            .calls_to("Activate")
            .iter()
            .filter_map(|call| {
                call.try_args::<(
                    String,
                    Vec<zbus::zvariant::OwnedValue>,
                    std::collections::HashMap<String, zbus::zvariant::OwnedValue>,
                )>()
                .ok()
                .map(|(action, _, _)| action)
            })
            .collect()
    };
    let locker = Locker::lock(session.connect(), AMBER);
    locker.wait_locked();
    for keys in [
        &["Super_L", "a"][..],
        &["Super_L", "x"],
        &["Super_L", "v"],
        &["Print"],
    ] {
        session.chord(keys);
    }
    session.key("XF86AudioMute", KeyAction::Tap);
    session.key("XF86PowerOff", KeyAction::Tap);
    wait_until(
        || told().contains(&"power-button".to_owned()),
        "the power button told the shell",
    );
    assert_eq!(told(), ["volume-mute", "power-button"]);
}

fn assert_locked_input_skips_method(
    session: &Session,
    locker: &Locker,
    method: &mut InputMethod,
    keys_before: usize,
    mods_before: usize,
    text: &str,
    expected_key: u32,
) {
    session.type_text(text);
    session.settle();
    method.roundtrip();
    assert!(
        method.keys()[keys_before..].is_empty(),
        "the input method heard keys while locked: {:?}",
        &method.keys()[keys_before..]
    );
    assert!(
        method.modifiers()[mods_before..].is_empty(),
        "the input method heard modifiers while locked: {:?}",
        &method.modifiers()[mods_before..]
    );
    locker.heard().wait_for("the locker key", |heard| {
        *heard == Locking::Key(expected_key)
    });
    locker.heard().wait_for(
        "the locker shift modifier",
        |heard| matches!(heard, Locking::Modifiers(depressed) if *depressed != 0),
    );
}

#[test]
fn a_lock_releases_an_input_method_grab() {
    let session = Session::start();
    let mut method = InputMethod::new(session.connect());
    let (_editor, editor) = session.open_window(Solid::new("editor", 0xFFFFFF).with_text_field());
    session.focus(editor.id);
    method.wait_active();
    method.grab_keyboard();
    session.key("a", KeyAction::Tap);
    method.wait_key(30);

    let locker = Locker::lock(session.connect(), AMBER);
    locker.wait_locked();
    method.wait_inactive();
    session.settle();
    method.roundtrip();

    let keys_before = method.keys().len();
    let mods_before = method.modifiers().len();
    assert_locked_input_skips_method(
        &session,
        &locker,
        &mut method,
        keys_before,
        mods_before,
        "B",
        48,
    );

    locker.unlock();
    method.wait_active();
    method.grab_keyboard();
    session.key("d", KeyAction::Tap);
    method.wait_key(32);
}

#[test]
fn an_input_method_grab_is_ignored_while_locked() {
    let session = Session::start();
    let mut method = InputMethod::new(session.connect());
    let locker = Locker::lock(session.connect(), AMBER);
    locker.wait_locked();
    session.settle();
    method.roundtrip();

    let keys_before = method.keys().len();
    let mods_before = method.modifiers().len();
    method.request_keyboard_grab();
    method.roundtrip();
    assert_locked_input_skips_method(
        &session,
        &locker,
        &mut method,
        keys_before,
        mods_before,
        "C",
        46,
    );
}

fn open_switcher(session: &Session) -> ((Running, WindowInfo), (Running, WindowInfo)) {
    let (first_client, first) = session.open_window(Solid::new("first", 0xFF0000));
    session.move_window(first.id, 20, 20);
    let (second_client, second) = session.open_window(Solid::new("second", 0x0000FF));
    session.move_window(second.id, 540, 20);
    session.settle();
    let before = session.screenshot().pixel(480, 300);
    session.key("Alt_L", KeyAction::Press);
    session.key("Tab", KeyAction::Tap);
    wait_until(
        || session.screenshot().pixel(480, 300) != before,
        "the window switcher shown",
    );
    ((first_client, first), (second_client, second))
}

#[test]
fn a_lock_closes_the_window_switcher_before_alt_is_released() {
    let session = Session::start();
    let ((_first_client, _first), (_second_client, second)) = open_switcher(&session);

    let locker = Locker::lock(session.connect(), AMBER);
    locker.wait_locked();
    wait_shown(&session, rgb(AMBER));

    session.key("Alt_L", KeyAction::Release);
    session.settle();
    locker.unlock();
    session.settle();

    assert!(
        session.window(second.id).focused,
        "releasing Alt while locked must not switch windows behind the lock"
    );
}

#[test]
fn a_lock_takes_clicks_when_locked_with_the_window_switcher_open() {
    let session = Session::start();
    let _windows = open_switcher(&session);

    let locker = Locker::lock(session.connect(), AMBER);
    locker.wait_locked();
    wait_shown(&session, rgb(AMBER));

    let mark = locker.heard().mark();
    session.click(100, 100);
    locker
        .heard()
        .wait_since(mark, "the lock button", |heard| *heard == Locking::Button);

    session.key("Alt_L", KeyAction::Release);
    session.key("Alt_L", KeyAction::Press);
    session.key("Tab", KeyAction::Tap);
    session.settle();
    let mark = locker.heard().mark();
    session.click(120, 120);
    locker
        .heard()
        .wait_since(mark, "a button after Alt+Tab while locked", |heard| {
            *heard == Locking::Button
        });
}

#[test]
fn lock_surface_pointer_hits_subsurfaces_and_respects_input_region() {
    let session = Session::start();
    let output = &session.outputs()[0];
    let locker = Locker::lock_in(session.connect(), AMBER, Manner::SubsurfaceAndHole);
    locker.wait_locked();
    wait_shown(&session, rgb(AMBER));

    // Subsurface is 40x40 at (20, 20): clicking (30, 35) must enter the subsurface at (10, 15).
    let mark = locker.heard().mark();
    session.click(output.x + 30, output.y + 35);
    locker
        .heard()
        .wait_since(mark, "pointer entered lock subsurface", |heard| {
            *heard
                == Locking::PointerEnter {
                    subsurface: true,
                    x: 10,
                    y: 15,
                }
        });
    // Clicking the subsurface must not move keyboard focus off the root lock surface.
    session.settle();
    let since_sub_click: Vec<Locking> = locker.heard().heard().split_off(mark);
    assert!(
        !since_sub_click.contains(&Locking::KeyboardEnter { subsurface: true }),
        "keyboard focus moved to lock subsurface: {since_sub_click:?}"
    );

    // Right half is outside the lock surface's input region: clicking it must not hit the locker.
    let hole_mark = locker.heard().mark();
    session.click(output.x + output.width - 20, output.y + 35);
    session.settle();
    let in_hole: Vec<Locking> = locker.heard().heard().split_off(hole_mark);
    assert!(
        !in_hole
            .iter()
            .any(|heard| matches!(heard, Locking::Button | Locking::PointerEnter { .. })),
        "pointer hit transparent lock input region: {in_hole:?}"
    );
}

#[test]
fn a_lock_surface_reconfigured_during_a_blocked_commit_stays_alive() {
    let session = Session::start();
    let output = session.outputs().into_iter().next().expect("an output");
    assert_eq!((output.width, output.height), (960, 640));

    let locker = Locker::lock_in(
        session.connect(),
        AMBER,
        Manner::TimedFirstCommit(Duration::from_millis(500)),
    );
    locker
        .heard()
        .wait_for("first configure committed", |heard| {
            *heard
                == Locking::Configured {
                    width: 960,
                    height: 640,
                }
        });

    let outcome = displays::configure(
        session.connect(),
        &output.name,
        &Ask {
            transform: Some(Transform::_90),
            ..Ask::default()
        },
        false,
    );
    assert_eq!(outcome, Outcome::Succeeded);

    locker
        .heard()
        .wait_for("second configure committed", |heard| {
            *heard
                == Locking::Configured {
                    width: 640,
                    height: 960,
                }
        });

    wait_until(
        || {
            let heard = locker.heard().heard();
            assert!(
                !heard
                    .iter()
                    .any(|event| matches!(event, Locking::Error(..))),
                "locker ended with protocol error: {heard:?}"
            );
            let shot = session.screenshot();
            shot.width == 640 && shot.height == 960 && covered(&shot, rgb(AMBER))
        },
        "the rotated lock surface shown at 640x960",
    );

    locker.wait_locked();
    locker.unlock();
    wait_until(
        || close_to(session.screenshot().pixel(0, 0), BACKGROUND),
        "the desktop back",
    );
}

#[test]
fn committing_a_lock_surface_without_a_buffer_is_a_protocol_error() {
    let session = Session::start();
    let locker = Locker::lock_in(session.connect(), AMBER, Manner::BufferlessCommit);
    locker.wait_error("ext_session_lock_surface_v1", 1);
}

#[test]
fn disable_and_reenable_output_while_locked_accepts_new_lock_surface_without_duplicate_output_error()
 {
    let session = Session::configured(|config| {
        config.backend = BackendKind::Headless { outputs: 2 };
        config.output_size = Some(Size::from((640, 480)));
    });
    let second = session.outputs()[1].name.clone();

    let locker = Locker::lock_in(session.connect(), AMBER, Manner::FollowsDisplays);
    locker.wait_locked();
    wait_shown(&session, rgb(AMBER));

    assert_eq!(
        displays::configure(
            session.connect(),
            &second,
            &Ask {
                off: true,
                ..Ask::default()
            },
            false,
        ),
        Outcome::Succeeded
    );
    let mark = locker.heard().mark();
    assert_eq!(
        displays::configure(session.connect(), &second, &Ask::default(), false),
        Outcome::Succeeded
    );

    wait_until(
        || {
            let heard = locker.heard().heard();
            assert!(
                !heard
                    .iter()
                    .any(|event| matches!(event, Locking::Error(..))),
                "locker ended with protocol error: {heard:?}"
            );
            heard[mark..].iter().any(|event| {
                *event
                    == Locking::Configured {
                        width: 640,
                        height: 480,
                    }
            })
        },
        "re-enabled output received configure without DuplicateOutput error",
    );

    wait_until(
        || covered(&session.shot(Shot::Output(second.clone())), rgb(AMBER)),
        "re-enabled output covered by the new lock surface",
    );

    locker.unlock();
    wait_until(
        || close_to(session.screenshot().pixel(0, 0), BACKGROUND),
        "the desktop back",
    );
}

#[test]
fn locked_session_rejects_toplevel_and_layer_popup_grabs() {
    let session = Session::start();
    let mut window = support::xdg::Window::new(session.connect(), "xdg", (200, 200), true);
    window.listen_pointer();
    let info = session.wait_window("xdg");
    session.move_window(info.id, 100, 100);
    session.settle();
    session.click(140, 150);
    let serial = window.last_press_serial().expect("window press serial");

    let mut bar = support::layer_shell::Placed::new(
        session.connect(),
        "panel",
        Layer::Top,
        support::layer_shell::Asked {
            size: (200, 32),
            anchor: Anchor::Top,
            ..Default::default()
        },
    );
    bar.draw((200, 32));
    session.settle();

    let locker = Locker::lock(session.connect(), AMBER);
    locker.wait_locked();
    wait_shown(&session, rgb(AMBER));

    let app_popup = window.try_grab_popup((10, 10, 20, 20), (80, 60), serial);
    assert!(
        window.dismissed(&app_popup),
        "toplevel popup grab must be dismissed while locked"
    );
    let layer_popup = bar.try_grab_popup((80, 60), 0);
    assert!(
        bar.popup_done(&layer_popup),
        "layer popup grab must be dismissed while locked"
    );

    let mark = locker.heard().mark();
    session.click(120, 120);
    locker
        .heard()
        .wait_since(mark, "lock surface still receives clicks", |heard| {
            *heard == Locking::Button
        });
}

#[test]
fn overview_and_switcher_reject_toplevel_popup_grabs() {
    let session = Session::start();
    let (_other, _) = session.open_window(Solid::new("other", 0x0000FF));
    let mut window = support::xdg::Window::new(session.connect(), "xdg", (200, 200), true);
    window.listen_pointer();
    let info = session.wait_window("xdg");
    session.move_window(info.id, 100, 100);
    session.settle();
    session.click(140, 150);
    let serial = window.last_press_serial().expect("window press serial");

    session.request(Request::Overview(Some(Switch::On)));
    session.settle();
    let overview_popup = window.try_grab_popup((10, 10, 20, 20), (80, 60), serial);
    assert!(
        window.dismissed(&overview_popup),
        "toplevel popup grab must be dismissed while overview is active"
    );
    session.request(Request::Overview(Some(Switch::Off)));
    session.settle();

    let mut bar = support::layer_shell::Placed::new(
        session.connect(),
        "panel",
        Layer::Top,
        support::layer_shell::Asked {
            size: (200, 32),
            anchor: Anchor::Top,
            ..Default::default()
        },
    );
    bar.draw((200, 32));
    session.settle();

    session.key("Alt_L", KeyAction::Press);
    session.key("Tab", KeyAction::Tap);
    session.settle();
    let switcher_popup = window.try_grab_popup((10, 10, 20, 20), (80, 60), serial);
    assert!(
        window.dismissed(&switcher_popup),
        "toplevel popup grab must be dismissed while switcher is open"
    );
    let layer_popup = bar.try_grab_popup((80, 60), 0);
    assert!(
        bar.popup_done(&layer_popup),
        "layer popup grab must be dismissed while switcher is open"
    );
    session.key("Alt_L", KeyAction::Release);
    session.settle();
}

#[test]
fn locked_session_blocks_activation_foreign_toplevel_and_pick() {
    let session = Session::start();
    let (first_client, first) =
        session.open_window(Solid::new("first", 0xFF0000).size(200, 200).with_input());
    session.move_window(first.id, 40, 40);
    let (second_client, second) =
        session.open_window(Solid::new("second", 0x0000FF).size(200, 200).with_input());
    session.move_window(second.id, 300, 40);
    session.settle();

    let Heard::Opened {
        surface: first_surface,
        ..
    } = first_client.heard().wait_for("first opened", |heard| {
        matches!(heard, Heard::Opened { .. })
    })
    else {
        unreachable!()
    };
    let Heard::Opened {
        surface: second_surface,
        ..
    } = second_client.heard().wait_for("second opened", |heard| {
        matches!(heard, Heard::Opened { .. })
    })
    else {
        unreachable!()
    };

    session.click(350, 100);
    let Heard::Pressed { serial, .. } = second_client.heard().wait_for("second pressed", |heard| {
        matches!(heard, Heard::Pressed { .. })
    }) else {
        unreachable!()
    };
    let token = support::handoff::token(&second_surface, Some(serial));

    let dock = support::toplevels::Dock::new(session.connect());
    dock.heard().wait_for("second listed", |heard| {
        matches!(heard, support::toplevels::Told::Toplevel(t) if t.app_id == "second" && t.states.activated)
    });

    let locker = Locker::lock(session.connect(), AMBER);
    locker.wait_locked();
    wait_shown(&session, rgb(AMBER));

    support::handoff::activate(&first_surface, &token);
    dock.ask("first", support::toplevels::Ask::Activate);
    dock.ask("second", support::toplevels::Ask::Minimize);
    dock.ask("second", support::toplevels::Ask::Maximize);
    dock.ask("second", support::toplevels::Ask::Close);
    session.settle();

    let pick_reply = session.ask(Request::PickColor);
    assert!(
        matches!(
            pick_reply.recv_timeout(Duration::from_secs(5)),
            Ok(Response::Error(_))
        ),
        "pick must return an immediate error while locked"
    );

    let mark = locker.heard().mark();
    session.click(120, 120);
    locker.heard().wait_since(
        mark,
        "lock surface receives clicks after pick refusal",
        |heard| *heard == Locking::Button,
    );

    locker.unlock();
    session.settle();
    let after_second = session.window(second.id);
    assert!(
        after_second.focused,
        "second window must keep focus after lock"
    );
    assert!(
        !after_second.minimized,
        "second window must not be minimized while locked"
    );
    assert!(
        !after_second.maximized,
        "second window must not be maximized while locked"
    );
    assert!(
        !session.window(first.id).focused,
        "first window must not steal focus while locked"
    );
}
