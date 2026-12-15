use std::time::Duration;

use meridian::control::{Request, Response, TrayItemUpdate};
use meridian_desktop::StartupWindowMode;

use crate::support::{
    Session, Solid,
    toplevels::{Listed, list},
    wait_until,
};

#[test]
fn minimized_autostart_window_maps_minimized_without_stealing_focus() {
    let session = Session::start();
    let (_front_client, front) = session.open_window(Solid::new("front.app", 0x3584E4));
    assert!(session.window(front.id).focused);

    let listing = list(session.connect());
    listing.heard().wait_for(
        "front listed",
        |heard| matches!(heard, Listed::Toplevel { app_id, .. } if app_id == "front.app"),
    );

    assert_eq!(
        session.request(Request::AutostartBackground {
            mode: StartupWindowMode::Minimized,
            app_id: "bg.app".to_owned(),
            wm_class: None,
            pid: None,
            scope: None,
        }),
        Response::Done
    );

    let (_bg_client, bg) = session.open_window(Solid::new("bg.app", 0xFF0000));
    session.settle();

    let bg_info = session.window(bg.id);
    assert!(bg_info.minimized);
    assert!(!bg_info.focused);
    assert!(session.window(front.id).focused);

    listing.heard().wait_for(
        "minimized autostart window listed",
        |heard| matches!(heard, Listed::Toplevel { app_id, .. } if app_id == "bg.app"),
    );

    let _second_client = session.open(Solid {
        title: "Second".to_owned(),
        ..Solid::new("bg.app", 0x00FF00)
    });
    let second = session.wait_window("Second");
    session.settle();
    assert_ne!(second.id, bg.id);
    let second_info = session.window(second.id);
    assert!(!second_info.minimized);
    assert!(second_info.focused);
}

#[test]
fn hidden_autostart_window_hides_with_matching_tray_and_falls_back_when_removed() {
    let session = Session::start();
    let (_front_client, front) = session.open_window(Solid::new("front.app", 0x3584E4));
    let listing = list(session.connect());
    listing.heard().wait_for(
        "front listed",
        |heard| matches!(heard, Listed::Toplevel { app_id, .. } if app_id == "front.app"),
    );

    assert_eq!(
        session.request(Request::TrayItem(TrayItemUpdate::Add {
            key: ":1.50/StatusNotifierItem".to_owned(),
            pid: None,
            app_id: Some("tray.app".to_owned()),
            scope: None,
        })),
        Response::Done
    );
    assert_eq!(
        session.request(Request::AutostartBackground {
            mode: StartupWindowMode::Hidden,
            app_id: "tray.app".to_owned(),
            wm_class: None,
            pid: None,
            scope: None,
        }),
        Response::Done
    );

    let (_tray_client, tray_win) = session.open_window(Solid::new("tray.app", 0xFF0000));
    session.settle();

    let info = session.window(tray_win.id);
    assert!(info.minimized);
    assert!(!info.focused);
    assert!(session.window(front.id).focused);
    assert!(
        !listing
            .heard()
            .heard()
            .iter()
            .any(|heard| matches!(heard, Listed::Toplevel { app_id, .. } if app_id == "tray.app")),
        "hidden window should be omitted from foreign toplevels while tray icon exists"
    );

    assert_eq!(
        session.request(Request::TrayItem(TrayItemUpdate::Remove(
            ":1.50/StatusNotifierItem".to_owned(),
        ))),
        Response::Done
    );
    listing.heard().wait_for(
        "tray removed falls back to minimized listing",
        |heard| matches!(heard, Listed::Toplevel { app_id, .. } if app_id == "tray.app"),
    );
    let after = session.window(tray_win.id);
    assert!(after.minimized);
    assert!(!after.focused);
    assert!(session.window(front.id).focused);
}

#[test]
fn hidden_autostart_window_falls_back_to_minimized_when_no_tray_registers() {
    let session = Session::configured(|config| {
        config.tray_grace = Some(Duration::from_millis(200));
    });
    let (_front_client, front) = session.open_window(Solid::new("front.app", 0x3584E4));
    let listing = list(session.connect());
    listing.heard().wait_for(
        "front listed",
        |heard| matches!(heard, Listed::Toplevel { app_id, .. } if app_id == "front.app"),
    );

    assert_eq!(
        session.request(Request::AutostartBackground {
            mode: StartupWindowMode::Hidden,
            app_id: "notray.app".to_owned(),
            wm_class: None,
            pid: None,
            scope: None,
        }),
        Response::Done
    );

    let (_notray_client, notray) = session.open_window(Solid::new("notray.app", 0xFF0000));
    let initial = session.window(notray.id);
    assert!(initial.minimized);
    assert!(!initial.focused);
    assert!(session.window(front.id).focused);

    listing.heard().wait_for(
        "fallback to minimized after grace expires",
        |heard| matches!(heard, Listed::Toplevel { app_id, .. } if app_id == "notray.app"),
    );
    wait_until(
        || {
            let info = session.window(notray.id);
            info.minimized && !info.focused && session.window(front.id).focused
        },
        "remains minimized without focus",
    );
}

#[test]
fn hidden_autostart_window_unhides_and_focuses_on_reveal() {
    let session = Session::start();
    let (_front_client, _front) = session.open_window(Solid::new("front.app", 0x3584E4));
    let listing = list(session.connect());

    assert_eq!(
        session.request(Request::TrayItem(TrayItemUpdate::Add {
            key: ":1.60/StatusNotifierItem".to_owned(),
            pid: None,
            app_id: Some("org.example.TrayChat".to_owned()),
            scope: None,
        })),
        Response::Done
    );
    assert_eq!(
        session.request(Request::AutostartBackground {
            mode: StartupWindowMode::Hidden,
            app_id: "org.example.TrayChat".to_owned(),
            wm_class: None,
            pid: None,
            scope: None,
        }),
        Response::Done
    );

    let (_chat_client, chat) = session.open_window(Solid::new("org.example.TrayChat", 0x00FF00));
    session.settle();
    assert!(
        !listing.heard().heard().iter().any(|heard| {
            matches!(heard, Listed::Toplevel { app_id, .. } if app_id == "org.example.TrayChat")
        }),
        "hidden window should not be published before reveal"
    );

    assert_eq!(
        session.request(Request::AutostartReveal("org.example.TrayChat".to_owned())),
        Response::Revealed(true)
    );
    listing.heard().wait_for("revealed window listed", |heard| {
        matches!(heard, Listed::Toplevel { app_id, .. } if app_id == "org.example.TrayChat")
    });
    let revealed = session.window(chat.id);
    assert!(!revealed.minimized);
    assert!(revealed.focused);

    assert_eq!(
        session.request(Request::AutostartReveal("org.example.TrayChat".to_owned())),
        Response::Revealed(false)
    );
}
