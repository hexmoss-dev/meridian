use super::*;

fn pending(mode: StartupWindowMode, app_id: &str, scope: Option<&str>) -> PendingEntry {
    PendingEntry {
        mode,
        app_id: app_id.to_owned(),
        wm_class: None,
        pid: None,
        scope: scope.map(str::to_owned),
        expires: Instant::now() + AUTOSTART_GRACE,
    }
}

#[test]
fn matching_prefers_scope_and_respects_expiration_and_bounds() {
    let mut autostart = Autostart::default();
    let now = Instant::now();
    let later = now + Duration::from_secs(1);
    autostart.register(
        PendingEntry {
            mode: StartupWindowMode::Minimized,
            app_id: "org.example.Expired".to_owned(),
            wm_class: None,
            pid: None,
            scope: None,
            expires: now,
        },
        now,
    );
    assert!(
        autostart
            .take_match("org.example.Expired", None, None, later)
            .is_none()
    );

    for index in 0..(MAX_PENDING_AUTOSTART + 8) {
        autostart.register(
            pending(
                StartupWindowMode::Minimized,
                &format!("org.example.App{index}"),
                None,
            ),
            now,
        );
    }
    assert_eq!(autostart.pending.len(), MAX_PENDING_AUTOSTART);

    autostart.register(
        pending(
            StartupWindowMode::Hidden,
            "org.example.Chat",
            Some("app-meridian-org.example.Chat-99-1.scope"),
        ),
        now,
    );
    let matched = autostart
        .take_match(
            "unrelated-window-id",
            None,
            Some("app-meridian-org.example.Chat-99-1.scope"),
            now,
        )
        .expect("exact scope matches");
    assert_eq!(matched.mode, StartupWindowMode::Hidden);
    assert!(
        autostart
            .take_match(
                "org.example.Chat",
                None,
                Some("app-meridian-org.example.Chat-99-1.scope"),
                now
            )
            .is_none(),
        "match is one-shot"
    );
}

#[test]
fn tray_matching_handles_scope_pid_and_app_name() {
    let mut autostart = Autostart::default();
    let hidden = HiddenWindow {
        window: WindowId(1),
        entry_app_id: "org.example.Sync".to_owned(),
        wm_class: Some("SyncClient".to_owned()),
        pid: Some(4200),
        scope: Some("app-flatpak-org.example.Sync-77.scope".to_owned()),
        fallback_timer: None,
    };
    assert!(!autostart.has_matching_tray(&hidden, "org.example.Sync"));

    autostart.upsert_tray(TrayItem {
        key: ":1.9/StatusNotifierItem".to_owned(),
        pid: Some(4200),
        app_id: Some("sync-bin".to_owned()),
        scope: None,
    });
    assert!(autostart.has_matching_tray(&hidden, "org.example.Sync"));

    autostart.remove_tray(":1.9/StatusNotifierItem");
    assert!(!autostart.has_matching_tray(&hidden, "org.example.Sync"));

    autostart.upsert_tray(TrayItem {
        key: ":1.10/StatusNotifierItem".to_owned(),
        pid: None,
        app_id: None,
        scope: Some("app-flatpak-org.example.Sync-77.scope".to_owned()),
    });
    assert!(autostart.has_matching_tray(&hidden, "different"));
}

#[test]
fn tray_registry_respects_max_items_bound() {
    let mut autostart = Autostart::default();
    for index in 0..(MAX_TRAY_ITEMS + 10) {
        autostart.upsert_tray(TrayItem {
            key: format!(":1.{index}/item"),
            pid: None,
            app_id: Some(format!("app-{index}")),
            scope: None,
        });
    }
    assert_eq!(autostart.tray.len(), MAX_TRAY_ITEMS);
}
