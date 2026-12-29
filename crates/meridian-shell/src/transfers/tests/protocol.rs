use meridian_locale::tr;
use zbus::Variant;

use super::super::*;

fn props(pairs: &[(&str, Variant<'_>)]) -> Properties {
    pairs
        .iter()
        .map(|(key, value)| ((*key).to_owned(), bus::owned(value.clone())))
        .collect()
}

#[test]
fn report_enforces_caller_isolation_and_updates_in_place() {
    let mut reg = Registry::default();
    let a = props(&[
        ("title", Variant::from("Copying A")),
        ("progress", Variant::from(0.25)),
    ]);
    let b = props(&[
        ("title", Variant::from("Copying B")),
        ("progress", Variant::from(0.75)),
    ]);
    reg.report(":1.10", "1".into(), &a).unwrap();
    reg.report(":1.20", "1".into(), &b).unwrap();
    assert_eq!(reg.entries.len(), 2);

    assert!(reg.remove(":1.20", "1"));
    assert!(!reg.remove(":1.20", "1"));
    assert_eq!(reg.entries.len(), 1);
    assert_eq!(reg.entries[0].key.sender, ":1.10");

    let updated = props(&[
        ("title", Variant::from("Copying A")),
        ("detail", Variant::from("50 MB of 100 MB")),
        ("progress", Variant::from(0.5)),
    ]);
    reg.report(":1.10", "1".into(), &updated).unwrap();
    assert_eq!(reg.entries.len(), 1);
    assert_eq!(reg.entries[0].progress, Some(0.5));
    assert_eq!(reg.entries[0].detail, "50 MB of 100 MB");
}

#[test]
fn report_rejects_invalid_args_non_finite_progress_and_limits() {
    let mut reg = Registry::default();
    let valid = props(&[("title", Variant::from("Copy"))]);
    assert_eq!(
        reg.report(":1.1", String::new(), &valid).unwrap_err().0,
        bus::error::INVALID_ARGS
    );
    assert_eq!(
        reg.report(":1.1", "x".repeat(MAX_ID_BYTES + 1), &valid)
            .unwrap_err()
            .0,
        bus::error::INVALID_ARGS
    );
    assert_eq!(
        reg.report(":1.1", "1".into(), &Properties::new())
            .unwrap_err()
            .0,
        bus::error::INVALID_ARGS
    );
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let p = props(&[
            ("title", Variant::from("Copy")),
            ("progress", Variant::from(bad)),
        ]);
        assert_eq!(
            reg.report(":1.1", "1".into(), &p).unwrap_err().0,
            bus::error::INVALID_ARGS
        );
    }
    let bad_state = props(&[
        ("title", Variant::from("Copy")),
        ("state", Variant::from("unknown")),
    ]);
    assert_eq!(
        reg.report(":1.1", "1".into(), &bad_state).unwrap_err().0,
        bus::error::INVALID_ARGS
    );

    let negative = props(&[
        ("title", Variant::from("Preparing")),
        ("progress", Variant::from(-1.0)),
    ]);
    reg.report(":1.1", "indet".into(), &negative).unwrap();
    assert_eq!(reg.entries[0].progress, None);

    let over = props(&[
        ("title", Variant::from("Clamp")),
        ("progress", Variant::from(2.5)),
    ]);
    reg.report(":1.1", "over".into(), &over).unwrap();
    assert_eq!(reg.entries[1].progress, Some(1.0));

    for idx in 2..MAX_JOBS_PER_SENDER {
        reg.report(":1.1", format!("j{idx}"), &valid).unwrap();
    }
    assert_eq!(
        reg.report(":1.1", "too-many".into(), &valid).unwrap_err().0,
        bus::error::LIMITS_EXCEEDED
    );
}

#[test]
fn remove_sender_clears_only_disconnected_client_and_updates_summary() {
    let mut reg = Registry::default();
    let a = props(&[
        ("title", Variant::from("A")),
        ("progress", Variant::from(0.2)),
        ("state", Variant::from("running")),
    ]);
    let b = props(&[
        ("title", Variant::from("B")),
        ("progress", Variant::from(0.8)),
        ("state", Variant::from("waiting")),
    ]);
    reg.report(":1.1", "a".into(), &a).unwrap();
    reg.report(":1.2", "b".into(), &b).unwrap();
    let summary = reg.summary();
    assert_eq!(summary.active, 2);
    assert!(summary.waiting);
    assert!((summary.progress.unwrap() - 0.5).abs() < 1e-4);

    assert!(reg.remove_sender(":1.2"));
    assert!(!reg.remove_sender(":1.2"));
    let summary = reg.summary();
    assert_eq!(summary.active, 1);
    assert!(!summary.waiting);
    assert!((summary.progress.unwrap() - 0.2).abs() < 1e-4);
}

#[test]
fn dispatch_returns_shown_flag_and_rejects_unknown_members() {
    let mut reg = Registry::default();
    let report = Message::method_call(PATH, "Report")
        .interface(INTERFACE)
        .sender(":1.42")
        .build(&("job-1", props(&[("title", Variant::from("Copy"))])))
        .unwrap();
    let (reply, change) = dispatch(&mut reg, &report, || true).unwrap();
    assert_eq!(change, ChangeKind::Immediate);
    assert_eq!(reply, Reply::Shown(true));

    let (reply, change) = dispatch(&mut reg, &report, || false).unwrap();
    assert_eq!(change, ChangeKind::None);
    assert_eq!(reply, Reply::Shown(false));

    let remove = Message::method_call(PATH, "Remove")
        .interface(INTERFACE)
        .sender(":1.42")
        .build(&("job-1",))
        .unwrap();
    assert_eq!(
        dispatch(&mut reg, &remove, || true).unwrap(),
        (Reply::Empty, ChangeKind::Immediate)
    );
    assert_eq!(
        dispatch(&mut reg, &remove, || true).unwrap(),
        (Reply::Empty, ChangeKind::None)
    );

    let unknown = Message::method_call(PATH, "Pause")
        .interface(INTERFACE)
        .sender(":1.42")
        .build(&())
        .unwrap();
    assert_eq!(
        dispatch(&mut reg, &unknown, || true).unwrap_err().0,
        bus::error::UNKNOWN_METHOD
    );
}

#[test]
fn truncate_utf8_preserves_multibyte_boundaries() {
    let text = "ф".repeat(400);
    let cut = truncate_utf8(&text, MAX_TEXT_BYTES);
    assert!(cut.len() <= MAX_TEXT_BYTES);
    assert!(cut.len() >= MAX_TEXT_BYTES - 2);
}

#[test]
fn report_deduplicates_identical_and_sub_percent_progress_updates() {
    let mut reg = Registry::default();
    let initial = props(&[
        ("title", Variant::from("Copying Archive")),
        ("detail", Variant::from("50 MB of 100 MB")),
        ("progress", Variant::from(0.500)),
    ]);
    assert_eq!(
        reg.report(":1.1", "job".into(), &initial).unwrap(),
        ChangeKind::Immediate
    );

    // Identical repeat produces no change.
    assert_eq!(
        reg.report(":1.1", "job".into(), &initial).unwrap(),
        ChangeKind::None
    );

    // Sub-percent progress jitter within the same rounded percent skips redraw.
    let jitter = props(&[
        ("title", Variant::from("Copying Archive")),
        ("detail", Variant::from("50 MB of 100 MB")),
        ("progress", Variant::from(0.504)),
    ]);
    assert_eq!(
        reg.report(":1.1", "job".into(), &jitter).unwrap(),
        ChangeKind::None
    );

    // Crossing into the next percent triggers a coalescable progress update.
    let next_percent = props(&[
        ("title", Variant::from("Copying Archive")),
        ("detail", Variant::from("50 MB of 100 MB")),
        ("progress", Variant::from(0.506)),
    ]);
    assert_eq!(
        reg.report(":1.1", "job".into(), &next_percent).unwrap(),
        ChangeKind::Progress
    );

    // State change notifies immediately.
    let done = props(&[
        ("title", Variant::from("Copying Archive")),
        ("detail", Variant::from("50 MB of 100 MB")),
        ("progress", Variant::from(1.0)),
        ("state", Variant::from("done")),
    ]);
    assert_eq!(
        reg.report(":1.1", "job".into(), &done).unwrap(),
        ChangeKind::Immediate
    );
}

#[test]
fn rapid_progress_bursts_coalesce_and_immediate_flushes_pending_timer() {
    let mut running = meridian_loop::Loop::new().expect("event loop");
    let notifier = Rc::new(Notifier::default());
    let calls = Rc::new(Cell::new(0_u32));
    let calls_cb = Rc::clone(&calls);
    let _id = notifier.follow(move || calls_cb.set(calls_cb.get() + 1));

    let coalesce = Duration::from_millis(25);
    // Burst of 10 rapid progress updates emits once immediately and once after coalesce.
    for _ in 0..10 {
        notifier.notify(ChangeKind::Progress, coalesce);
    }
    assert_eq!(calls.get(), 1);
    assert!(notifier.pending.borrow().is_some());

    let notifier_check = Rc::clone(&notifier);
    let calls_check = Rc::clone(&calls);
    let _finish = meridian_loop::after(Duration::from_millis(90), move || {
        assert_eq!(calls_check.get(), 2);
        assert!(notifier_check.pending.borrow().is_none());

        // Arm a new coalesced progress update, then immediately flush with a state change.
        notifier_check.notify(ChangeKind::Progress, coalesce);
        assert_eq!(calls_check.get(), 3);
        notifier_check.notify(ChangeKind::Progress, coalesce);
        assert_eq!(calls_check.get(), 3);
        assert!(notifier_check.pending.borrow().is_some());

        notifier_check.notify(ChangeKind::Immediate, coalesce);
        assert_eq!(calls_check.get(), 4);
        assert!(notifier_check.pending.borrow().is_none());
        meridian_loop::quit();
    });

    running.run().expect("run loop");
    assert_eq!(calls.get(), 4);
}

#[test]
fn dock_applet_placed_tracks_dock_configuration() {
    let mut dock = groups::Dock::default();
    assert!(dock_applet_placed_in(&dock));
    dock.applets = vec![("center".to_owned(), "apps".to_owned())];
    assert!(!dock_applet_placed_in(&dock));
    dock.applets
        .push(("center".to_owned(), APPLET_ID.to_owned()));
    assert!(dock_applet_placed_in(&dock));
}

#[test]
fn report_accepts_paused_state_and_tracks_active_summary() {
    let mut reg = Registry::default();
    let paused = props(&[
        ("title", Variant::from("Copying archive")),
        ("progress", Variant::from(0.45)),
        ("state", Variant::from("paused")),
        ("pausable", Variant::from(true)),
    ]);
    assert_eq!(
        reg.report(":1.1", "1".into(), &paused).unwrap(),
        ChangeKind::Immediate
    );
    assert_eq!(reg.entries[0].state, TransferState::Paused);
    assert!(reg.entries[0].pausable);
    assert!(reg.entries[0].state.is_active());
    let summary = reg.summary();
    assert_eq!(summary.active, 1);
    assert!(summary.paused);
    assert!(INTROSPECTION.contains(r#"<signal name="Pause">"#));
    assert!(INTROSPECTION.contains(r#"<signal name="Resume">"#));

    // Adding a running transfer clears the all-paused summary flag.
    let running = props(&[
        ("title", Variant::from("Extracting")),
        ("progress", Variant::from(0.55)),
        ("state", Variant::from("running")),
    ]);
    reg.report(":1.1", "2".into(), &running).unwrap();
    let mixed = reg.summary();
    assert_eq!(mixed.active, 2);
    assert!(!mixed.paused);

    // Once the second transfer finishes, the remaining active one is paused again.
    let done = props(&[
        ("title", Variant::from("Extracting")),
        ("progress", Variant::from(1.0)),
        ("state", Variant::from("done")),
    ]);
    reg.report(":1.1", "2".into(), &done).unwrap();
    let paused_again = reg.summary();
    assert_eq!(paused_again.active, 1);
    assert!(paused_again.paused);
}

#[test]
fn pausable_change_triggers_immediate_update() {
    let mut reg = Registry::default();
    let initial = props(&[
        ("title", Variant::from("Copying archive")),
        ("progress", Variant::from(0.45)),
        ("state", Variant::from("running")),
    ]);
    assert_eq!(
        reg.report(":1.1", "1".into(), &initial).unwrap(),
        ChangeKind::Immediate
    );
    assert!(!reg.entries[0].pausable);
    let now_pausable = props(&[
        ("title", Variant::from("Copying archive")),
        ("progress", Variant::from(0.45)),
        ("state", Variant::from("running")),
        ("pausable", Variant::from(true)),
    ]);
    assert_eq!(
        reg.report(":1.1", "1".into(), &now_pausable).unwrap(),
        ChangeKind::Immediate
    );
    assert!(reg.entries[0].pausable);
}

#[test]
fn pause_resume_and_cancel_gating_respects_state_and_pausable() {
    let mut reg = Registry::default();
    let key = |id: &str| TransferKey {
        sender: ":1.1".into(),
        id: id.into(),
    };
    let report_one = |reg: &mut Registry, id: &str, state: &str, pausable: bool| {
        let p = props(&[
            ("title", Variant::from("Job")),
            ("state", Variant::from(state)),
            ("pausable", Variant::from(pausable)),
        ]);
        reg.report(":1.1", id.into(), &p).unwrap();
    };

    report_one(&mut reg, "run-no", "running", false);
    assert!(!reg.can_pause(&key("run-no")));
    assert!(!reg.can_resume(&key("run-no")));
    assert!(reg.can_cancel(&key("run-no")));

    report_one(&mut reg, "run-yes", "running", true);
    assert!(reg.can_pause(&key("run-yes")));
    assert!(!reg.can_resume(&key("run-yes")));
    assert!(reg.can_cancel(&key("run-yes")));

    report_one(&mut reg, "paused-yes", "paused", true);
    assert!(!reg.can_pause(&key("paused-yes")));
    assert!(reg.can_resume(&key("paused-yes")));
    assert!(reg.can_cancel(&key("paused-yes")));

    report_one(&mut reg, "paused-no", "paused", false);
    assert!(!reg.can_pause(&key("paused-no")));
    assert!(!reg.can_resume(&key("paused-no")));
    assert!(reg.can_cancel(&key("paused-no")));

    report_one(&mut reg, "wait-yes", "waiting", true);
    assert!(!reg.can_pause(&key("wait-yes")));
    assert!(!reg.can_resume(&key("wait-yes")));
    assert!(reg.can_cancel(&key("wait-yes")));

    report_one(&mut reg, "done-yes", "done", true);
    assert!(!reg.can_pause(&key("done-yes")));
    assert!(!reg.can_resume(&key("done-yes")));
    assert!(!reg.can_cancel(&key("done-yes")));
}

#[test]
fn tooltip_includes_paused_state_when_all_active_are_paused() {
    let single_det = Summary {
        total: 1,
        active: 1,
        progress: Some(0.45),
        waiting: false,
        paused: true,
        failed: false,
    };
    assert_eq!(
        tooltip(&single_det),
        format!("{} · {} · 45%", tr!("transfers"), tr!("paused"))
    );

    let single_indet = Summary {
        progress: None,
        ..single_det.clone()
    };
    assert_eq!(
        tooltip(&single_indet),
        format!("{} · {}", tr!("transfers"), tr!("paused"))
    );

    let multi = Summary {
        total: 2,
        active: 2,
        progress: Some(0.45),
        waiting: false,
        paused: true,
        failed: false,
    };
    assert_eq!(
        tooltip(&multi),
        format!(
            "{} · {} · 45%",
            tr!("count-transfer", count = 2),
            tr!("paused")
        )
    );
}

#[test]
fn report_parses_file_uri_and_path_targets_with_bounds_and_rejects_bad_type() {
    let mut reg = Registry::default();
    let bad_type = props(&[
        ("title", Variant::from("Copy")),
        ("targets", Variant::from("not-an-array")),
    ]);
    assert_eq!(
        reg.report(":1.1", "bad".into(), &bad_type).unwrap_err().0,
        bus::error::INVALID_ARGS
    );

    let mut many: Vec<String> = (0..20)
        .map(|i| format!("file:///run/media/alice/USB/dir{i}"))
        .collect();
    many.insert(0, "file:///run/media/alice/USB/dir0".to_owned());
    many.insert(1, "/run/media/alice/USB/raw%20path".to_owned());
    many.insert(2, "relative/path".to_owned());
    many.insert(3, format!("/{}", "a".repeat(5000)));
    let valid = props(&[
        ("title", Variant::from("Copying")),
        ("targets", Variant::from(many)),
    ]);
    reg.report(":1.1", "ok".into(), &valid).unwrap();
    let targets = &reg.entries[0].targets;
    assert_eq!(targets.len(), 16);
    assert_eq!(targets[0], PathBuf::from("/run/media/alice/USB/dir0"));
    assert_eq!(targets[1], PathBuf::from("/run/media/alice/USB/raw%20path"));
}

#[test]
fn active_for_mounts_matches_component_boundaries_and_active_states_only() {
    let mut reg = Registry::default();
    let make = |title: &str, state: &str, target: &str| {
        props(&[
            ("title", Variant::from(title)),
            ("state", Variant::from(state)),
            ("targets", Variant::from(vec![target.to_owned()])),
        ])
    };
    reg.report(
        ":1.1",
        "1".into(),
        &make("Copy", "running", "file:///run/media/alice/USB/Photos"),
    )
    .unwrap();
    reg.report(
        ":1.1",
        "2".into(),
        &make("Paused", "paused", "file:///run/media/alice/USB"),
    )
    .unwrap();
    reg.report(
        ":1.1",
        "3".into(),
        &make("Other", "running", "file:///run/media/alice/USB2/Photos"),
    )
    .unwrap();
    reg.report(
        ":1.1",
        "4".into(),
        &make("Done", "done", "file:///run/media/alice/USB/Old"),
    )
    .unwrap();

    let matched = reg.active_for_mounts(&[PathBuf::from("/run/media/alice/USB")]);
    let ids: Vec<&str> = matched.iter().map(|entry| entry.key.id.as_str()).collect();
    assert_eq!(ids, vec!["1", "2"]);
}

#[test]
fn report_preserves_non_utf8_percent_encoded_file_uri_targets() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

    let mut reg = Registry::default();
    let raw_path = Path::new(OsStr::from_bytes(b"/run/media/alice/USB/\xFFdir"));
    let uri = meridian_desktop::exec::uri_of_path(raw_path);
    let info = props(&[
        ("title", Variant::from("Copy")),
        ("targets", Variant::from(vec![uri])),
    ]);
    reg.report(":1.1", "raw".into(), &info).unwrap();
    assert_eq!(reg.entries[0].targets, vec![raw_path.to_path_buf()]);
    assert_eq!(
        reg.active_for_mounts(&[PathBuf::from("/run/media/alice/USB")])
            .len(),
        1
    );
}

#[test]
fn dispatch_ignores_external_reports_for_internally_managed_connect_app_id() {
    let mut reg = Registry::default();
    let info = props(&[
        ("title", Variant::from("photo.png")),
        ("state", Variant::from("done")),
        ("app-id", Variant::from(INTERNAL_MANAGED_APP_ID)),
    ]);
    let call = Message::method_call(PATH, "Report")
        .interface(INTERFACE)
        .sender(":1.99")
        .build(&("t-1", info))
        .unwrap();
    let (reply, change) = dispatch(&mut reg, &call, || true).unwrap();
    assert_eq!(reply, Reply::Shown(true));
    assert_eq!(change, ChangeKind::None);
    assert_eq!(reg.entries, Vec::new());
}
