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
                    Vec<zbus::OwnedVariant>,
                    std::collections::HashMap<String, zbus::OwnedVariant>,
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

struct LiveEis {
    context: reis::ei::Context,
    converter: reis::event::EiEventConverter,
    devices: Vec<reis::event::Device>,
    sequence: u32,
    _session: (
        wayland_client::Connection,
        meridian_protocols::eis::client::meridian_eis_session_v1::MeridianEisSessionV1,
    ),
}

enum EisAsk {
    Waiting,
    Given(std::os::fd::OwnedFd),
    Failed,
}

impl
    wayland_client::Dispatch<
        meridian_protocols::eis::client::meridian_eis_session_v1::MeridianEisSessionV1,
        (),
    > for EisAsk
{
    fn event(
        asking: &mut Self,
        _: &meridian_protocols::eis::client::meridian_eis_session_v1::MeridianEisSessionV1,
        event: meridian_protocols::eis::client::meridian_eis_session_v1::Event,
        (): &(),
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
        use meridian_protocols::eis::client::meridian_eis_session_v1::Event;
        match event {
            Event::Connection { fd } => *asking = Self::Given(fd),
            Event::Failed => *asking = Self::Failed,
            _ => {}
        }
    }
}

impl wayland_client::Dispatch<meridian_protocols::eis::client::meridian_eis_v1::MeridianEisV1, ()>
    for EisAsk
{
    fn event(
        _: &mut Self,
        _: &meridian_protocols::eis::client::meridian_eis_v1::MeridianEisV1,
        _: meridian_protocols::eis::client::meridian_eis_v1::Event,
        (): &(),
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
    }
}

impl
    wayland_client::Dispatch<
        wayland_client::protocol::wl_registry::WlRegistry,
        wayland_client::globals::GlobalListContents,
    > for EisAsk
{
    fn event(
        _: &mut Self,
        _: &wayland_client::protocol::wl_registry::WlRegistry,
        _: wayland_client::protocol::wl_registry::Event,
        _: &wayland_client::globals::GlobalListContents,
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
    }
}

fn open_live_eis_session(
    stream: std::os::unix::net::UnixStream,
    granted: support::eis::Granted,
    targets: &[support::eis::Target<'_>],
) -> (
    wayland_client::Connection,
    meridian_protocols::eis::client::meridian_eis_session_v1::MeridianEisSessionV1,
    std::os::fd::OwnedFd,
) {
    use meridian_protocols::eis::client::meridian_eis_v1::MeridianEisV1;
    use wayland_client::{Connection, globals::registry_queue_init};

    let connection = Connection::from_socket(stream).expect("connection");
    let (globals, mut queue) = registry_queue_init::<EisAsk>(&connection).expect("globals");
    let handle = queue.handle();
    let manager: MeridianEisV1 = globals.bind(&handle, 1..=1, ()).expect("meridian_eis_v1");
    let session = manager.create_session(granted, &handle, ());
    for target in targets {
        match target {
            support::eis::Target::Output(name, mapping) => {
                session.add_output((*name).to_owned(), (*mapping).to_owned());
            }
            support::eis::Target::Toplevel(id, mapping) => {
                session.add_toplevel((*id).to_owned(), (*mapping).to_owned());
            }
        }
    }
    session.connect();
    let mut asking = EisAsk::Waiting;
    while matches!(asking, EisAsk::Waiting) {
        queue.blocking_dispatch(&mut asking).expect("connect");
    }
    let EisAsk::Given(fd) = asking else {
        panic!("EIS connect failed");
    };
    (connection, session, fd)
}

impl LiveEis {
    fn connect(
        stream: std::os::unix::net::UnixStream,
        granted: support::eis::Granted,
        targets: &[support::eis::Target<'_>],
    ) -> Self {
        use reis::ei::{self, handshake::ContextType};
        use reis::event::EiEventConverter;

        let (connection, session, fd) = open_live_eis_session(stream, granted, targets);
        let context = ei::Context::new(std::os::unix::net::UnixStream::from(fd)).expect("ei");
        let handshake =
            reis::handshake::ei_handshake_blocking(&context, "lock-test", ContextType::Sender)
                .expect("handshake");
        let mut live = Self {
            converter: EiEventConverter::new(&context, handshake),
            context,
            devices: Vec::new(),
            sequence: 0,
            _session: (connection, session),
        };
        live.wait_for_devices();
        live.sync();
        live
    }

    fn poll_once(&mut self) -> bool {
        use reis::{PendingRequestResult, enumflags2::BitFlags, event::EiEvent};
        use rustix::event::{PollFd, PollFlags, Timespec, poll};

        let mut fds = [PollFd::new(&self.context, PollFlags::IN)];
        let timeout = Timespec {
            tv_sec: 0,
            tv_nsec: 20_000_000,
        };
        if poll(&mut fds, Some(&timeout)).unwrap_or(0) > 0 {
            let _ = self.context.read();
        }
        while let Some(PendingRequestResult::Request(event)) = self.context.pending_event() {
            self.converter.handle_event(event).expect("ei event");
        }
        let mut bound = false;
        while let Some(event) = self.converter.next_event() {
            match event {
                EiEvent::SeatAdded(added) => {
                    added.seat.bind_capabilities(BitFlags::all());
                    bound = true;
                }
                EiEvent::DeviceAdded(added) => self.devices.push(added.device),
                _ => {}
            }
        }
        let _ = self.context.flush();
        bound
    }

    fn wait_for_devices(&mut self) {
        let mut bound = false;
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while (!bound || self.devices.is_empty()) && std::time::Instant::now() < deadline {
            bound |= self.poll_once();
        }
    }

    fn sync(&mut self) {
        use std::{cell::Cell, rc::Rc};

        let done = Rc::new(Cell::new(false));
        let callback = self.converter.connection().connection().sync(1);
        let told = Rc::clone(&done);
        self.converter
            .add_callback_handler(callback, move |_| told.set(true));
        let _ = self.context.flush();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !done.get() {
            assert!(std::time::Instant::now() < deadline, "EIS sync timed out");
            self.poll_once();
        }
    }

    fn device(&self, capability: reis::event::DeviceCapability) -> reis::event::Device {
        self.devices
            .iter()
            .find(|device| device.has_capability(capability))
            .cloned()
            .expect("device with capability")
    }

    fn start_device(&mut self, device: &reis::event::Device) {
        let serial = self.converter.connection().serial();
        self.sequence += 1;
        device.device().start_emulating(serial, self.sequence);
    }

    fn frame(&self, device: &reis::event::Device) {
        let serial = self.converter.connection().serial();
        device.device().frame(serial, 0);
    }
}

struct LiveEisDevices {
    kb: reis::event::Device,
    text: reis::event::Device,
    rel_ptr: reis::event::Device,
    abs_ptr: reis::event::Device,
    touch: reis::event::Device,
}

impl LiveEisDevices {
    fn from_live(live: &LiveEis) -> Self {
        use reis::event::DeviceCapability;
        Self {
            kb: live.device(DeviceCapability::Keyboard),
            text: live.device(DeviceCapability::Text),
            rel_ptr: live.device(DeviceCapability::Pointer),
            abs_ptr: live.device(DeviceCapability::PointerAbsolute),
            touch: live.device(DeviceCapability::Touch),
        }
    }
}

fn hold_all_eis_inputs(live: &mut LiveEis, devs: &LiveEisDevices, inside: (f32, f32)) {
    use reis::ei;

    const BTN_LEFT: u32 = 272;
    const KEY_LEFTSHIFT: u32 = 42;

    live.start_device(&devs.abs_ptr);
    devs.abs_ptr
        .interface::<ei::PointerAbsolute>()
        .expect("abs")
        .motion_absolute(inside.0, inside.1);
    live.frame(&devs.abs_ptr);
    live.start_device(&devs.kb);
    devs.kb
        .interface::<ei::Keyboard>()
        .expect("kb")
        .key(KEY_LEFTSHIFT, ei::keyboard::KeyState::Press);
    live.frame(&devs.kb);
    live.start_device(&devs.text);
    devs.text
        .interface::<ei::Text>()
        .expect("text")
        .keysym(u32::from(b'b'), ei::keyboard::KeyState::Press);
    live.frame(&devs.text);
    live.start_device(&devs.rel_ptr);
    devs.rel_ptr
        .interface::<ei::Button>()
        .expect("btn")
        .button(BTN_LEFT, ei::button::ButtonState::Press);
    live.frame(&devs.rel_ptr);
    live.start_device(&devs.touch);
    devs.touch
        .interface::<ei::Touchscreen>()
        .expect("touch")
        .down(1, inside.0 + 10.0, inside.1 + 10.0);
    live.frame(&devs.touch);
    live.sync();
}

fn send_locked_eis_burst(live: &mut LiveEis, devs: &LiveEisDevices, inside: (f32, f32)) {
    use reis::ei;

    const BTN_LEFT: u32 = 272;
    const KEY_A: u32 = 30;

    let keyboard = devs.kb.interface::<ei::Keyboard>().expect("kb");
    keyboard.key(KEY_A, ei::keyboard::KeyState::Press);
    keyboard.key(KEY_A, ei::keyboard::KeyState::Released);
    live.frame(&devs.kb);
    devs.text
        .interface::<ei::Text>()
        .expect("text")
        .utf8("secret");
    live.frame(&devs.text);
    devs.rel_ptr
        .interface::<ei::Pointer>()
        .expect("rel")
        .motion_relative(25.0, 15.0);
    let buttons = devs.rel_ptr.interface::<ei::Button>().expect("btn");
    buttons.button(BTN_LEFT, ei::button::ButtonState::Press);
    buttons.button(BTN_LEFT, ei::button::ButtonState::Released);
    live.frame(&devs.rel_ptr);
    let touchscreen = devs.touch.interface::<ei::Touchscreen>().expect("touch");
    touchscreen.down(2, inside.0, inside.1);
    touchscreen.up(2);
    live.frame(&devs.touch);
    live.sync();
}

fn assert_held_eis_active(client: &Running) {
    use support::heard::{Pointing, Touching};

    const BTN_LEFT: u32 = 272;
    const KEY_LEFTSHIFT: u32 = 42;

    client.heard().wait_for("held key", |heard| {
        *heard
            == Heard::Key {
                code: KEY_LEFTSHIFT,
                pressed: true,
            }
    });
    client.heard().wait_for("held button", |heard| {
        *heard
            == Heard::Pointer(Pointing::Button {
                button: BTN_LEFT,
                pressed: true,
            })
    });
    client.heard().wait_for("held touch", |heard| {
        matches!(heard, Heard::Touch(Touching::Down { .. }))
    });
}

fn assert_held_eis_released(client: &Running, mark: usize) {
    use support::heard::{Pointing, Touching};

    const BTN_LEFT: u32 = 272;
    const KEY_LEFTSHIFT: u32 = 42;

    let released = client.heard().heard().split_off(mark);
    assert!(
        released.contains(&Heard::Key {
            code: KEY_LEFTSHIFT,
            pressed: false,
        }),
        "held EIS key must be released on lock: {released:?}"
    );
    assert!(
        released.contains(&Heard::Pointer(Pointing::Button {
            button: BTN_LEFT,
            pressed: false,
        })),
        "held EIS button must be released on lock: {released:?}"
    );
    assert!(
        released.contains(&Heard::Touch(Touching::Cancel)),
        "held EIS touch must be cancelled on lock: {released:?}"
    );
}

#[test]
fn non_stream_eis_input_is_dropped_while_locked_and_held_input_is_released_on_lock() {
    use reis::ei;
    use support::eis::Granted;

    const KEY_A: u32 = 30;

    let session = Session::start();
    let (client, window) =
        session.open_window(Solid::new("probe", BLUE).size(400, 300).hearing_pointer());
    session.move_window(window.id, 100, 100);
    session.focus(window.id);
    session.settle();
    let info = session.window(window.id);
    let inside = ((info.x + 80) as f32, (info.y + info.height - 80) as f32);

    let mut live = LiveEis::connect(
        session.connect(),
        Granted::Keyboard | Granted::Pointer | Granted::Touchscreen,
        &[],
    );
    let devs = LiveEisDevices::from_live(&live);
    hold_all_eis_inputs(&mut live, &devs, inside);
    session.settle();
    assert_held_eis_active(&client);

    let release_mark = client.heard().mark();
    let locker = Locker::lock(session.connect(), AMBER);
    locker.wait_locked();
    wait_shown(&session, rgb(AMBER));
    session.settle();
    assert_held_eis_released(&client, release_mark);

    let lock_mark = locker.heard().mark();
    let app_mark = client.heard().mark();
    send_locked_eis_burst(&mut live, &devs, inside);
    session.settle();
    let lock_heard = locker.heard().heard().split_off(lock_mark);
    assert!(
        !lock_heard
            .iter()
            .any(|event| matches!(event, Locking::Key(_) | Locking::Button)),
        "non-stream EIS input reached the lock screen: {lock_heard:?}"
    );
    let app_heard = client.heard().heard().split_off(app_mark);
    assert!(
        !app_heard.iter().any(|event| matches!(
            event,
            Heard::Key { .. } | Heard::Text(_) | Heard::Pointer(_) | Heard::Touch(_)
        )),
        "non-stream EIS input reached the app while locked: {app_heard:?}"
    );

    locker.unlock();
    session.settle();
    let after_mark = client.heard().mark();
    let keyboard = devs.kb.interface::<ei::Keyboard>().expect("kb");
    keyboard.key(KEY_A, ei::keyboard::KeyState::Press);
    keyboard.key(KEY_A, ei::keyboard::KeyState::Released);
    live.frame(&devs.kb);
    live.sync();
    client
        .heard()
        .wait_since(after_mark, "key after unlock", |heard| {
            *heard
                == Heard::Key {
                    code: KEY_A,
                    pressed: true,
                }
        });
}

#[test]
fn stream_display_eis_works_while_locked_and_non_stream_eis_is_blocked() {
    use support::{
        eis::{Emulator, Granted, Target},
        frames::{Taker, Told},
    };

    const KEY_A: u32 = 30;
    const KEY_B: u32 = 48;

    let session = Session::start();
    let _window = session.open_window(Solid::new("stream-app", BLUE));
    let taker = Taker::take_session(session.connect(), (1280, 720), 60_000, 120);
    let told = taker.client.heard().wait_for("stream ready", |told| {
        matches!(told, Told::Done | Told::Stopped)
    });
    assert_eq!(told, Told::Done);
    session.settle();

    let mut stream_eis = Emulator::connect(
        session.connect(),
        Granted::Keyboard | Granted::Pointer,
        &[Target::Output("STREAM-1", "stream")],
    );
    let mut remote_eis =
        Emulator::connect(session.connect(), Granted::Keyboard | Granted::Pointer, &[]);

    let locker = Locker::lock_in(session.connect(), AMBER, Manner::FollowsDisplays);
    locker.wait_locked();
    session.settle();

    let mark = locker.heard().mark();
    assert!(remote_eis.tap(KEY_B));
    assert!(remote_eis.click(support::BTN_LEFT));
    session.settle();
    let from_remote = locker.heard().heard().split_off(mark);
    assert!(
        !from_remote
            .iter()
            .any(|event| matches!(event, Locking::Key(KEY_B) | Locking::Button)),
        "non-stream EIS reached stream lock screen: {from_remote:?}"
    );

    assert!(stream_eis.tap(KEY_A));
    assert!(stream_eis.click(support::BTN_LEFT));
    locker
        .heard()
        .wait_since(mark, "stream EIS key on lock", |event| {
            *event == Locking::Key(KEY_A)
        });
    locker
        .heard()
        .wait_since(mark, "stream EIS click on lock", |event| {
            *event == Locking::Button
        });
}

fn assert_data_control_blocked_while_locked(
    session: &Session,
    reader: &support::clipboard::Controller,
) {
    use std::io::Read as _;
    use support::clipboard::{Controller, Held};

    let mut read_end = std::fs::File::from(reader.ask_again(1).pop().expect("pipe"));
    let mut leaked = String::new();
    read_end.read_to_string(&mut leaked).expect("read EOF");
    assert!(
        leaked.is_empty(),
        "stale data-control offer leaked bytes while locked: {leaked:?}"
    );

    let locked_writer = Controller::new(session.connect());
    let locked_reader = Controller::new(session.connect());
    locked_writer.set("poisoned", false);
    session.settle();
    assert!(
        !locked_reader
            .heard()
            .heard()
            .iter()
            .any(|held| matches!(held, Held::Clipboard(Some(_)))),
        "new data-control client received selection while locked: {:?}",
        locked_reader.heard().heard()
    );
}

#[test]
fn data_control_withholds_offers_and_rejects_reads_and_writes_while_locked() {
    use support::clipboard::{Controller, Held, wlr_clipboard};

    let session = Session::start();
    let writer = Controller::new(session.connect());
    let reader = Controller::new(session.connect());
    let wlr_reader = wlr_clipboard(session.connect());
    writer.set("before-lock", false);
    reader.heard().wait_for("ext before lock", |held| {
        *held == Held::Clipboard(Some("before-lock".to_owned()))
    });
    wlr_reader.heard().wait_for("wlr before lock", |held| {
        *held == Held::Clipboard(Some("before-lock".to_owned()))
    });

    let clear_mark = reader.heard().mark();
    let wlr_clear_mark = wlr_reader.heard().mark();
    let locker = Locker::lock(session.connect(), AMBER);
    locker.wait_locked();
    wait_shown(&session, rgb(AMBER));
    reader
        .heard()
        .wait_since(clear_mark, "ext clipboard cleared on lock", |held| {
            *held == Held::Clipboard(None)
        });
    wlr_reader
        .heard()
        .wait_since(wlr_clear_mark, "wlr clipboard cleared on lock", |held| {
            *held == Held::Clipboard(None)
        });
    assert_data_control_blocked_while_locked(&session, &reader);

    let restore_mark = reader.heard().mark();
    let wlr_restore_mark = wlr_reader.heard().mark();
    locker.unlock();
    session.settle();
    reader
        .heard()
        .wait_since(restore_mark, "ext clipboard restored on unlock", |held| {
            *held == Held::Clipboard(Some("before-lock".to_owned()))
        });
    wlr_reader.heard().wait_since(
        wlr_restore_mark,
        "wlr clipboard restored on unlock",
        |held| *held == Held::Clipboard(Some("before-lock".to_owned())),
    );
    writer.set("after-unlock", false);
    reader
        .heard()
        .wait_since(restore_mark, "ext clipboard updated after unlock", |held| {
            *held == Held::Clipboard(Some("after-unlock".to_owned()))
        });
}
