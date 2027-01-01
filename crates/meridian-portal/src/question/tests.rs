use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};

use meridian_locale::tr;

use super::{app_name, app_names_in};

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "meridian-portal-question-{label}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).expect("temp dir created");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn app_name_resolves_off_thread_and_handles_empty_and_unknown_ids() {
    let mut event_loop = meridian_loop::Loop::new().expect("event loop starts");
    let empty_name = Rc::new(RefCell::new(None));
    let unknown_name = Rc::new(RefCell::new(None));
    let desktop_name = Rc::new(RefCell::new(None));

    let apps_dir = TempDir::new("apps");
    fs::write(
        apps_dir.path().join("org.example.Recorder.desktop"),
        "[Desktop Entry]\nType=Application\nName=Example Recorder\nExec=recorder\n",
    )
    .expect("desktop entry written");

    let empty_slot = Rc::clone(&empty_name);
    meridian_loop::spawn(async move {
        empty_slot.replace(Some(app_name("").await));
    });

    let unknown_slot = Rc::clone(&unknown_name);
    meridian_loop::spawn(async move {
        unknown_slot.replace(Some(app_name("org.example.missing-portal-app").await));
    });

    let desktop_slot = Rc::clone(&desktop_name);
    let folder = apps_dir.path().to_path_buf();
    meridian_loop::spawn(async move {
        let mut names = app_names_in(
            Some(vec![folder]),
            vec!["org.example.Recorder".to_owned(), String::new()],
        )
        .await;
        desktop_slot.replace(names.remove("org.example.Recorder"));
    });

    event_loop.turn_until(|| {
        empty_name.borrow().is_some()
            && unknown_name.borrow().is_some()
            && desktop_name.borrow().is_some()
    });
    assert_eq!(
        empty_name.borrow().as_deref(),
        Some(tr!("an-application").as_str())
    );
    assert_eq!(
        unknown_name.borrow().as_deref(),
        Some("org.example.missing-portal-app")
    );
    assert_eq!(desktop_name.borrow().as_deref(), Some("Example Recorder"));
}
