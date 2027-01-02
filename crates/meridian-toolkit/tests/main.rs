mod app;
mod app_window;
mod button_layout;
mod desktop_settings;
mod dialogs;
mod driving;
mod dynamic_glass;
mod entry;
mod files;
mod global_shortcuts;
mod hig;
mod inline_submenu;
mod levels;
mod looping;
mod navigation;
mod notifications;
mod pointer_lock;
mod program;
mod secrets;
mod surface;
mod table;
#[cfg(feature = "video")]
mod video_streaming;
mod wallpaper;

#[test]
fn published_sources_do_not_import_workspace_only_testing_crate() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut stack = vec![root];
    let mut offenders = Vec::new();
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).expect("read src dir") {
            let path = entry.expect("dir entry").path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let text = std::fs::read_to_string(&path).expect("read rs file");
                if text.contains("meridian_testing") {
                    offenders.push(path.display().to_string());
                }
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "published src/ must not import stripped workspace-only meridian_testing: {offenders:?}"
    );
}
