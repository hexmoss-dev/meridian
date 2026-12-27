use meridian_desktop::terminal;

use super::*;

const DEMO_APP: &str = "[Desktop Entry]\nType=Application\nName=Demo\nExec=demo\n";

#[test]
fn a_flatpak_is_known_by_the_scope_it_runs_in() {
    let cgroup = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/\
                  app-flatpak-org.localsend.localsend_app-3625.scope\n";
    assert_eq!(
        flatpak_of(cgroup).as_deref(),
        Some("org.localsend.localsend_app")
    );
    assert_eq!(
        flatpak_of("0::/user.slice/user-1000.slice/session-2.scope\n"),
        None
    );
}

fn drive_for(loop_: &mut meridian_loop::Loop, duration: Duration) {
    let end = Instant::now() + duration;
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        loop_
            .turn(Some(left.min(Duration::from_millis(10))))
            .expect("loop turn");
    }
}

#[test]
fn rapid_desktop_burst_coalesces_into_single_notification() {
    let mut loop_ = meridian_loop::Loop::new().expect("loop");
    let dir = tempfile::tempdir().expect("tempdir");
    let folder = dir.path().to_path_buf();
    let watcher = Watcher::of(vec![folder.clone()]).expect("watcher");
    let load_dir = folder.clone();
    let apps = Apps::with_loader(
        Some(watcher),
        Duration::from_millis(80),
        Duration::from_millis(500),
        Arc::new(move || meridian_desktop::apps::all_in(std::slice::from_ref(&load_dir))),
    );
    INSTALLED.set(Some(Vec::new().into()));
    let notifications = Rc::new(Cell::new(0usize));
    let count = Rc::clone(&notifications);
    apps.connect_changed(move || count.set(count.get() + 1));

    for index in 0..10 {
        let path = folder.join(format!("org.example.App{index}.desktop"));
        fs::write(&path, DEMO_APP).expect("write desktop entry");
        drive_for(&mut loop_, Duration::from_millis(15));
    }
    drive_for(&mut loop_, Duration::from_millis(200));

    assert_eq!(
        notifications.get(),
        1,
        "rapid burst of desktop file writes must coalesce into one notification"
    );
    assert_eq!(installed().len(), 10);
    assert!(!CATALOG_SETTLING.get());
}

#[test]
fn catalog_settling_flag_tracks_pending_reload_window() {
    let mut loop_ = meridian_loop::Loop::new().expect("loop");
    let dir = tempfile::tempdir().expect("tempdir");
    let folder = dir.path().to_path_buf();
    let watcher = Watcher::of(vec![folder.clone()]).expect("watcher");
    let load_dir = folder.clone();
    let _apps = Apps::with_loader(
        Some(watcher),
        Duration::from_millis(120),
        Duration::from_millis(500),
        Arc::new(move || meridian_desktop::apps::all_in(std::slice::from_ref(&load_dir))),
    );
    INSTALLED.set(Some(Vec::new().into()));
    assert!(!CATALOG_SETTLING.get());

    fs::write(folder.join("org.example.New.desktop"), DEMO_APP).expect("write desktop entry");
    drive_for(&mut loop_, Duration::from_millis(30));
    assert!(
        CATALOG_SETTLING.get(),
        "catalog must report settling during debounce window"
    );

    drive_for(&mut loop_, Duration::from_millis(200));
    assert!(
        !CATALOG_SETTLING.get(),
        "catalog must clear settling once reload completes"
    );
    assert_eq!(installed().len(), 1);
}

#[test]
fn flush_settling_starts_pending_reload_without_waiting_settle_delay() {
    let mut loop_ = meridian_loop::Loop::new().expect("loop");
    let dir = tempfile::tempdir().expect("tempdir");
    let folder = dir.path().to_path_buf();
    let watcher = Watcher::of(vec![folder.clone()]).expect("watcher");
    let load_dir = folder.clone();
    let apps = Apps::with_loader(
        Some(watcher),
        Duration::from_secs(2),
        Duration::from_secs(5),
        Arc::new(move || meridian_desktop::apps::all_in(std::slice::from_ref(&load_dir))),
    );
    INSTALLED.set(Some(Vec::new().into()));

    fs::write(folder.join("org.example.Immediate.desktop"), DEMO_APP).expect("write desktop entry");
    apps.flush_settling();
    drive_for(&mut loop_, Duration::from_millis(120));
    assert!(
        !CATALOG_SETTLING.get(),
        "flushed reload must complete before the 2s settle delay"
    );
    assert!(find("org.example.Immediate.desktop").is_some());
    assert!(find_in(&installed(), "org.example.Immediate").is_some());
}

#[test]
fn flush_settling_runs_followup_reload_without_waiting_when_events_arrive_mid_scan() {
    let mut loop_ = meridian_loop::Loop::new().expect("loop");
    let dir = tempfile::tempdir().expect("tempdir");
    let folder = dir.path().to_path_buf();
    let watcher = Watcher::of(vec![folder.clone()]).expect("watcher");
    let load_dir = folder.clone();
    let loads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let load_count = Arc::clone(&loads);
    let apps = Apps::with_loader(
        Some(watcher),
        Duration::from_secs(2),
        Duration::from_secs(5),
        Arc::new(move || {
            if load_count.fetch_add(1, std::sync::atomic::Ordering::AcqRel) == 0 {
                std::thread::sleep(Duration::from_millis(60));
            }
            meridian_desktop::apps::all_in(std::slice::from_ref(&load_dir))
        }),
    );
    INSTALLED.set(Some(Vec::new().into()));

    fs::write(folder.join("org.example.First.desktop"), DEMO_APP).expect("write first");
    apps.flush_settling();
    drive_for(&mut loop_, Duration::from_millis(20));
    fs::write(folder.join("org.example.Second.desktop"), DEMO_APP).expect("write second");
    apps.flush_settling();
    drive_for(&mut loop_, Duration::from_millis(150));

    assert!(!CATALOG_SETTLING.get());
    assert!(find("org.example.First").is_some());
    assert!(find("org.example.Second").is_some());
}

#[test]
fn unchanged_desktop_rewrite_skips_listener_notification() {
    let mut loop_ = meridian_loop::Loop::new().expect("loop");
    let dir = tempfile::tempdir().expect("tempdir");
    let folder = dir.path().to_path_buf();
    let path = folder.join("org.example.Same.desktop");
    fs::write(&path, DEMO_APP).expect("write initial desktop entry");
    let initial = meridian_desktop::apps::all_in(std::slice::from_ref(&folder));
    let watcher = Watcher::of(vec![folder.clone()]).expect("watcher");
    let load_dir = folder.clone();
    let apps = Apps::with_loader(
        Some(watcher),
        Duration::from_millis(50),
        Duration::from_millis(250),
        Arc::new(move || meridian_desktop::apps::all_in(std::slice::from_ref(&load_dir))),
    );
    INSTALLED.set(Some(initial.into()));
    let notifications = Rc::new(Cell::new(0usize));
    let count = Rc::clone(&notifications);
    apps.connect_changed(move || count.set(count.get() + 1));

    // Identical rewrite (e.g. package reinstall) should not notify listeners.
    fs::write(&path, DEMO_APP).expect("rewrite identical desktop entry");
    drive_for(&mut loop_, Duration::from_millis(150));
    assert_eq!(
        notifications.get(),
        0,
        "byte-identical desktop entry rewrite must not trigger dock refresh"
    );

    // Actual metadata change notifies listeners once.
    fs::write(&path, DEMO_APP.replace("Name=Demo", "Name=Renamed"))
        .expect("write updated desktop entry");
    drive_for(&mut loop_, Duration::from_millis(150));
    assert_eq!(notifications.get(), 1);
}

#[test]
fn settled_unchanged_followup_notifies_after_mid_burst_notification() {
    let mut loop_ = meridian_loop::Loop::new().expect("loop");
    let dir = tempfile::tempdir().expect("tempdir");
    let folder = dir.path().to_path_buf();
    let path = folder.join("org.example.Removed.desktop");
    fs::write(&path, DEMO_APP).expect("write initial desktop entry");
    let initial = meridian_desktop::apps::all_in(std::slice::from_ref(&folder));
    let watcher = Watcher::of(vec![folder.clone()]).expect("watcher");
    let load_dir = folder.clone();
    let loads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let load_count = Arc::clone(&loads);
    let apps = Apps::with_loader(
        Some(watcher),
        Duration::from_millis(40),
        Duration::from_millis(200),
        Arc::new(move || {
            if load_count.fetch_add(1, std::sync::atomic::Ordering::AcqRel) == 0 {
                // Pause the first scan so a second event arrives while reading.
                std::thread::sleep(Duration::from_millis(60));
            }
            meridian_desktop::apps::all_in(std::slice::from_ref(&load_dir))
        }),
    );
    INSTALLED.set(Some(initial.into()));
    let states = Rc::new(RefCell::new(Vec::<bool>::new()));
    let seen = Rc::clone(&states);
    let apps_ref = Rc::clone(&apps);
    apps.connect_changed(move || seen.borrow_mut().push(apps_ref.settling()));

    // Remove the app, wait for the first scan to start, then trigger a no-op
    // desktop event mid-scan so `more == true` while the follow-up is unchanged.
    fs::remove_file(&path).expect("remove desktop entry");
    drive_for(&mut loop_, Duration::from_millis(55));
    let extra = folder.join("org.example.NoExec.desktop");
    fs::write(&extra, "[Desktop Entry]\nType=Application\nName=Ignored\n")
        .expect("write non-app desktop entry");
    drive_for(&mut loop_, Duration::from_millis(220));

    assert_eq!(
        *states.borrow(),
        vec![true, false],
        "follow-up settled scan must notify once settling ends even when catalog is unchanged"
    );
}

#[test]
fn fallback_terminals_prefer_caret_ahead_of_other_terminals() {
    let dir = tempfile::tempdir().expect("tempdir");
    for (id, name) in [
        ("org.gnome.Ptyxis.desktop", "Ptyxis"),
        ("foot.desktop", "Foot"),
        ("org.hexmoss.Caret.desktop", "Caret"),
    ] {
        fs::write(
            dir.path().join(id),
            format!(
                "[Desktop Entry]\nType=Application\nName={name}\nExec=true\n\
                 Categories=System;TerminalEmulator;\n"
            ),
        )
        .expect("write terminal entry");
    }
    let entries = meridian_desktop::apps::all_in(&[dir.path().to_path_buf()]);
    assert_eq!(
        terminal::preferred_in(&[], &entries, &TERMINALS).map(DesktopEntry::id),
        Some("org.hexmoss.Caret.desktop")
    );

    let without_caret: Vec<DesktopEntry> = entries
        .into_iter()
        .filter(|entry| entry.id() != "org.hexmoss.Caret.desktop")
        .collect();
    assert_eq!(
        terminal::preferred_in(&[], &without_caret, &TERMINALS).map(DesktopEntry::id),
        Some("org.gnome.Ptyxis.desktop")
    );
}

#[test]
fn new_starts_initial_load_off_thread_without_blocking_ui_queries() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let apps = Apps::new();
    assert!(
        apps.settling(),
        "Apps::new must start an initial off-thread catalog load"
    );
    assert!(
        CATALOG_SETTLING.get(),
        "CATALOG_SETTLING must be true during initial load"
    );
    assert!(installed().is_empty());
    assert_eq!(shown(), [] as [DesktopEntry; 0]);
    assert!(
        INSTALLED.with_borrow(Option::is_none),
        "initial UI query must not populate INSTALLED synchronously"
    );
}

#[test]
fn initial_load_populates_off_thread_and_notifies_without_blocking_ui() {
    let mut loop_ = meridian_loop::Loop::new().expect("loop");
    let dir = tempfile::tempdir().expect("tempdir");
    let folder = dir.path().to_path_buf();
    fs::write(folder.join("org.example.Demo.desktop"), DEMO_APP).expect("write desktop entry");
    let watcher = Watcher::of(vec![folder.clone()]).expect("watcher");
    let main_thread = std::thread::current().id();
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let release_rx = std::sync::Mutex::new(release_rx);

    let apps = Apps::start_with_loader(
        Some(watcher),
        Duration::from_millis(80),
        Duration::from_millis(500),
        Arc::new(move || {
            let _ = started_tx.send(std::thread::current().id());
            let _ = release_rx.lock().expect("release lock").recv();
            meridian_desktop::apps::all_in(std::slice::from_ref(&folder))
        }),
    );

    let notifications = Rc::new(Cell::new(0usize));
    let count = Rc::clone(&notifications);
    apps.connect_changed(move || count.set(count.get() + 1));

    assert!(apps.settling());
    assert!(CATALOG_SETTLING.get());
    assert!(installed().is_empty());
    assert_eq!(shown(), [] as [DesktopEntry; 0]);
    assert!(find("org.example.Demo").is_none());
    assert!(apps.for_app_id("org.example.Demo").is_none());
    assert!(INSTALLED.with_borrow(Option::is_none));

    let mut loader_thread = None;
    loop_.turn_until(|| {
        if let Ok(id) = started_rx.try_recv() {
            loader_thread = Some(id);
            true
        } else {
            false
        }
    });
    assert_ne!(
        loader_thread,
        Some(main_thread),
        "initial desktop scan must run off the UI thread"
    );
    assert!(apps.settling());
    assert!(installed().is_empty());
    assert!(apps.for_app_id("org.example.Demo").is_none());

    release_tx.send(()).expect("release loader");
    loop_.turn_until(|| !apps.settling());

    assert!(!CATALOG_SETTLING.get());
    assert_eq!(notifications.get(), 1);
    assert_eq!(installed().len(), 1);
    assert_eq!(shown().len(), 1);
    assert!(find("org.example.Demo").is_some());
    assert!(apps.for_app_id("org.example.Demo").is_some());
}
#[test]
fn default_app_during_settling_does_not_load_mime_database_on_main_thread() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let apps = Apps::new();
    assert!(apps.settling());
    assert!(default_app(DEFAULT_BROWSER).is_none());
    assert!(
        TYPES.with_borrow(Option::is_none),
        "default_app must not load the MIME database synchronously on the main thread"
    );
}

#[test]
fn pinned_caches_defaults_off_thread_and_refreshes_on_reload() {
    let mut loop_ = meridian_loop::Loop::new().expect("loop");
    let dir = tempfile::tempdir().expect("tempdir");
    let folder = dir.path().to_path_buf();
    fs::write(folder.join("org.example.Browser.desktop"), DEMO_APP).expect("write browser");
    let watcher = Watcher::of(vec![folder.clone()]).expect("watcher");
    let load_dir = folder.clone();
    let defaults_loads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let load_count = Arc::clone(&defaults_loads);
    let main_thread = std::thread::current().id();
    let loader_threads = Arc::new(std::sync::Mutex::new(Vec::new()));
    let threads = Arc::clone(&loader_threads);

    let apps = Apps::start_with_loaders(
        Some(watcher),
        Duration::from_millis(40),
        Duration::from_millis(200),
        Arc::new(move || meridian_desktop::apps::all_in(std::slice::from_ref(&load_dir))),
        Arc::new(move |entries, _| {
            threads
                .lock()
                .expect("threads lock")
                .push(std::thread::current().id());
            let run = load_count.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            let browser = entries
                .iter()
                .find(|entry| entry.id() == "org.example.Browser.desktop")
                .map(|entry| format!("{}-{run}", entry.id()));
            PinnedDefaults {
                browser,
                terminal: Some("org.hexmoss.Caret.desktop".to_owned()),
            }
        }),
    );

    loop_.turn_until(|| !apps.settling());
    assert_eq!(defaults_loads.load(std::sync::atomic::Ordering::Acquire), 1);
    assert!(
        loader_threads
            .lock()
            .expect("threads lock")
            .iter()
            .all(|thread| *thread != main_thread),
        "default app resolution must run off the main thread"
    );

    let favorites = vec![
        DEFAULT_BROWSER.to_owned(),
        DEFAULT_TERMINAL.to_owned(),
        "org.example.Pinned.desktop".to_owned(),
    ];
    let first = resolve_pinned(&favorites);
    let second = resolve_pinned(&favorites);
    assert_eq!(
        first,
        vec![
            "org.example.Browser.desktop-0",
            "org.hexmoss.Caret.desktop",
            "org.example.Pinned.desktop",
        ]
    );
    assert_eq!(second, first);
    assert_eq!(
        defaults_loads.load(std::sync::atomic::Ordering::Acquire),
        1,
        "repeated pinned lookups must read cached defaults without disk I/O"
    );

    fs::write(folder.join("org.example.Extra.desktop"), DEMO_APP).expect("write extra");
    drive_for(&mut loop_, Duration::from_millis(150));
    assert_eq!(defaults_loads.load(std::sync::atomic::Ordering::Acquire), 2);
    assert_eq!(
        resolve_pinned(&favorites)[0],
        "org.example.Browser.desktop-1"
    );
}

#[test]
fn unmatched_app_id_misses_are_bounded_without_evicting_installed_hits() {
    let dir = tempfile::tempdir().expect("tempdir");
    let folder = dir.path().to_path_buf();
    fs::write(folder.join("org.example.Installed.desktop"), DEMO_APP).expect("write desktop entry");
    let entries = meridian_desktop::apps::all_in(std::slice::from_ref(&folder));
    let apps = Apps::with_loader(
        None,
        Duration::from_millis(50),
        Duration::from_millis(200),
        Arc::new(move || entries.clone()),
    );
    INSTALLED.set(Some(
        meridian_desktop::apps::all_in(std::slice::from_ref(&folder)).into(),
    ));

    assert!(apps.for_app_id("org.example.Installed").is_some());
    for i in 0..1_000 {
        assert!(apps.for_app_id(&format!("ephemeral.app.{i}")).is_none());
    }

    assert!(
        apps.found.borrow().len() <= 1 + MAX_MISSING_APP_IDS,
        "found cache grew to {} past {}",
        apps.found.borrow().len(),
        1 + MAX_MISSING_APP_IDS
    );
    assert_eq!(apps.missing_order.borrow().len(), MAX_MISSING_APP_IDS);
    assert!(
        matches!(
            apps.found.borrow().get("org.example.Installed"),
            Some(Some(_))
        ),
        "installed app cache hit must not be evicted by negative misses"
    );
}
