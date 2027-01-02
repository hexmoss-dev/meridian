use std::{
    cell::{Cell, RefCell},
    path::Path,
    rc::Rc,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use meridian_desktop::{DesktopEntry, KeyFile, Target, launch};

use super::{LaunchError, resolve_opener};

const WAIT_LIMIT: Duration = Duration::from_secs(5);

fn sample_entry() -> DesktopEntry {
    let keyfile = KeyFile::parse(
        "[Desktop Entry]\nType=Application\nName=Opener\nExec=true %u\n\
         MimeType=x-scheme-handler/x-meridian-test;\n",
    );
    DesktopEntry::of("opener.desktop", Path::new("/tmp/opener.desktop"), keyfile)
        .expect("valid desktop entry")
}

fn wait_for_recv<T>(looping: &mut meridian_loop::Loop, rx: &mpsc::Receiver<T>) -> T {
    let deadline = Instant::now() + WAIT_LIMIT;
    loop {
        looping
            .turn(Some(Duration::from_millis(5)))
            .expect("turn loop");
        match rx.try_recv() {
            Ok(value) => return value,
            Err(mpsc::TryRecvError::Empty) => {
                assert!(Instant::now() < deadline, "resolver never started");
            }
            Err(mpsc::TryRecvError::Disconnected) => panic!("resolver channel disconnected"),
        }
    }
}

fn wait_for_outcome<T>(looping: &mut meridian_loop::Loop, slot: &RefCell<Option<T>>) -> T {
    let deadline = Instant::now() + WAIT_LIMIT;
    while slot.borrow().is_none() {
        assert!(Instant::now() < deadline, "resolver never completed");
        looping
            .turn(Some(Duration::from_millis(5)))
            .expect("turn loop");
    }
    slot.borrow_mut().take().expect("resolved outcome")
}

#[test]
fn resolve_opener_runs_lookup_off_the_ui_thread() {
    let mut looping = meridian_loop::Loop::new().expect("loop");
    let ui_thread = thread::current().id();
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();

    let resolved = Rc::new(RefCell::new(None));
    let slot = Rc::clone(&resolved);
    let entry = sample_entry();
    meridian_loop::spawn(async move {
        let outcome = resolve_opener(Target::of_uri("x-meridian-test:link"), move |_| {
            started_tx
                .send(thread::current().id())
                .expect("report worker thread");
            release_rx.recv().expect("release worker");
            Ok(entry)
        })
        .await;
        slot.replace(Some(outcome));
    });

    let worker_thread = wait_for_recv(&mut looping, &started_rx);
    assert_ne!(
        worker_thread, ui_thread,
        "opener resolution must run off the UI thread"
    );

    let ui_ran = Rc::new(Cell::new(false));
    let mark_ui = Rc::clone(&ui_ran);
    meridian_loop::idle(move || mark_ui.set(true));
    looping.settle().expect("settle UI work");
    assert!(ui_ran.get(), "UI loop must stay responsive while blocked");
    assert!(resolved.borrow().is_none(), "resolver must wait on barrier");

    release_tx.send(()).expect("unblock resolver");
    let (app, terminal, target) = wait_for_outcome(&mut looping, &resolved).expect("resolved");
    assert_eq!(app.id(), "opener.desktop");
    assert!(terminal.is_none());
    assert_eq!(target.uri(), "x-meridian-test:link");
}

#[test]
fn resolve_opener_maps_no_app_error() {
    let mut looping = meridian_loop::Loop::new().expect("loop");
    let resolved = Rc::new(RefCell::new(None));
    let slot = Rc::clone(&resolved);
    meridian_loop::spawn(async move {
        let outcome = resolve_opener(Target::of_uri("x-meridian-test:missing"), |target| {
            Err(launch::Error::NoApp(target.uri()))
        })
        .await;
        slot.replace(Some(outcome));
    });

    let error = wait_for_outcome(&mut looping, &resolved).expect_err("missing opener error");
    assert!(matches!(error, LaunchError::NoApp(detail) if detail == "x-meridian-test:missing"));
}
