use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
};

use super::{
    matches_socket_event, should_query_systemd_env, watch_target, wayland_socket_from_env,
};

#[test]
fn systemd_fallback_respects_explicit_env_outside_systemd() {
    assert!(should_query_systemd_env(None, None, None));
    assert!(should_query_systemd_env(None, Some(OsStr::new("")), None));
    assert!(!should_query_systemd_env(
        None,
        Some(OsStr::new("nowhere")),
        None,
    ));
    assert!(should_query_systemd_env(
        None,
        Some(OsStr::new("wayland-stale")),
        Some(OsStr::new("inv-1")),
    ));
    assert!(!should_query_systemd_env(
        Some(OsStr::new("5")),
        None,
        Some(OsStr::new("inv-1")),
    ));
}

#[test]
fn watch_target_resolves_relative_absolute_and_default_sockets() {
    let runtime = Path::new("/run/user/1000");
    assert_eq!(
        watch_target(None, Some(runtime)),
        Some((runtime.to_path_buf(), "wayland-0".into()))
    );
    assert_eq!(
        watch_target(Some(OsStr::new("wayland-late")), Some(runtime)),
        Some((runtime.to_path_buf(), "wayland-late".into()))
    );
    assert_eq!(
        watch_target(Some(OsStr::new("/tmp/custom-wl")), Some(runtime)),
        Some((PathBuf::from("/tmp"), "custom-wl".into()))
    );
    assert_eq!(watch_target(None, None), None);
}

#[test]
fn socket_event_matching_gates_systemd_wildcards() {
    let target = OsStr::new("wayland-late");
    assert!(matches_socket_event(target, target, false));
    assert!(!matches_socket_event(
        OsStr::new("wayland-0"),
        target,
        false
    ));
    assert!(matches_socket_event(OsStr::new("wayland-1"), target, true));
    assert!(matches_socket_event(
        OsStr::new("meridian-wayland-1.sock"),
        target,
        true,
    ));
    assert!(!matches_socket_event(
        OsStr::new("wayland-1.lock"),
        target,
        true,
    ));
}

#[test]
fn wayland_socket_from_systemd_environment_handles_relative_and_absolute() {
    let runtime = Path::new("/run/user/1000");
    let env = vec![
        "FOO=bar".to_owned(),
        "WAYLAND_DISPLAY=wayland-0".to_owned(),
        "WAYLAND_DISPLAY=wayland-1".to_owned(),
    ];
    assert_eq!(
        wayland_socket_from_env(&env, Some(runtime)),
        Some(PathBuf::from("/run/user/1000/wayland-1"))
    );

    let fallback_runtime = vec![
        "XDG_RUNTIME_DIR=/run/user/1001".to_owned(),
        "WAYLAND_DISPLAY=wayland-2".to_owned(),
    ];
    assert_eq!(
        wayland_socket_from_env(&fallback_runtime, None),
        Some(PathBuf::from("/run/user/1001/wayland-2"))
    );

    let absolute = vec!["WAYLAND_DISPLAY=/tmp/meridian-wl".to_owned()];
    assert_eq!(
        wayland_socket_from_env(&absolute, None),
        Some(PathBuf::from("/tmp/meridian-wl"))
    );

    assert_eq!(wayland_socket_from_env(&[], Some(runtime)), None);
}
