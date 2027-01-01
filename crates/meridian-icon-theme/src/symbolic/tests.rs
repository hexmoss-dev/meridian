use std::collections::HashSet;

use resvg::usvg;

use crate::draw::tests::{assert_gpu_paintable, assert_no_unused_defs, ink_bounds};

use super::*;

#[test]
fn symbolic_drawings_have_unique_names_no_rects_and_keep_margin() {
    let mut canonical: HashSet<(&str, &str)> = HashSet::new();
    for (widget, context) in WIDGETS {
        let base = widget
            .strip_suffix("-symbolic")
            .expect("widget icon ends in -symbolic");
        canonical.insert((context, base));
    }

    for (context, name, body) in ICONS.iter().chain(OWN) {
        assert!(
            canonical.insert((context, name)),
            "duplicate symbolic icon `{context}/{name}`"
        );
        for (size_label, raw) in [
            ("symbolic", (*body).to_owned()),
            (
                "symbolic-24",
                if *name == "view-app-grid" {
                    APP_GRID_24.to_owned()
                } else {
                    thinned(body)
                },
            ),
        ] {
            let label = format!("{size_label}/{context}/{name}-symbolic");
            let doc = icon(&label, &raw);
            assert!(
                !doc.contains("<rect"),
                "{label} must use superellipse <path> instead of <rect>"
            );
            assert!(!doc.contains("<text"), "{label} must not emit <text>");
            assert!(!doc.contains("var(--"), "{label} must not emit CSS vars");
            assert_no_unused_defs(&label, &doc);
            let tree = usvg::Tree::from_str(&doc, &usvg::Options::default())
                .unwrap_or_else(|err| panic!("{label} failed usvg parse: {err}"));
            assert_gpu_paintable(&label, &tree);
            let bounds = ink_bounds(tree.root())
                .unwrap_or_else(|| panic!("{label} draws no visible geometry"));
            let margin = bounds
                .left()
                .min(bounds.top())
                .min(16.0 - bounds.right())
                .min(16.0 - bounds.bottom());
            assert!(
                margin >= 0.49,
                "{label} violates 0.5-unit margin (got {margin:.2}, bounds {:.2},{:.2}..{:.2},{:.2})",
                bounds.left(),
                bounds.top(),
                bounds.right(),
                bounds.bottom()
            );
        }
    }

    for (name, body) in APPS {
        let label = format!("apps/{name}-symbolic");
        let doc = icon(&label, body);
        assert!(!doc.contains("<rect"), "{label} must not emit <rect>");
        let tree = usvg::Tree::from_str(&doc, &usvg::Options::default())
            .unwrap_or_else(|err| panic!("{label} failed usvg parse: {err}"));
        assert_gpu_paintable(&label, &tree);
    }
}

#[test]
fn symbolic_links_resolve_and_cover_required_workspace_and_app_icons() {
    let mut canonical: HashSet<(&str, &str)> = HashSet::new();
    for (widget, context) in WIDGETS {
        let base = widget
            .strip_suffix("-symbolic")
            .expect("widget icon ends in -symbolic");
        canonical.insert((context, base));
    }
    for (context, name, _) in ICONS.iter().chain(OWN) {
        canonical.insert((context, name));
    }

    let mut linked: HashSet<(&str, &str)> = HashSet::new();
    for &(context, name, target) in LINKS {
        assert!(
            linked.insert((context, name)),
            "duplicate symbolic link `{context}/{name}`"
        );
        assert!(
            !canonical.contains(&(context, name)),
            "symbolic link `{context}/{name}` collides with a canonical icon"
        );
        let (target_ctx, target_name) = if let Some(rest) = target.strip_prefix("../") {
            rest.split_once('/')
                .unwrap_or_else(|| panic!("malformed relative symbolic link target `{target}`"))
        } else {
            (context, target)
        };
        assert!(
            canonical.contains(&(target_ctx, target_name)),
            "symbolic link `{context}/{name}` points to missing `{target_ctx}/{target_name}`"
        );
    }

    let all_names: HashSet<&str> = canonical
        .iter()
        .chain(linked.iter())
        .map(|(_, name)| *name)
        .collect();
    for required in [
        "emblem-synchronizing",
        "action-unavailable",
        "process-stop",
        "edit-find",
        "audio-card",
        "preferences-desktop-display",
        "preferences-desktop-wallpaper",
        "document-open",
        "view-restore",
        "edit-find-replace",
        "media-eject",
        "dialog-password",
        "document-new",
        "document-open-recent",
        "edit-cut",
        "folder-new",
        "go-jump",
        "media-view-subtitles",
        "network-offline",
        "non-starred",
        "starred",
        "zoom-in",
        "zoom-out",
        "battery-empty-charging",
        "battery-caution-charging",
        "battery-low-charging",
        "battery-good-charging",
        "battery-full-charging",
        "applications-games",
        "applications-system",
        "applications-utilities",
        "alarm",
        "application-exit",
        "channel-secure",
        "dialog-question",
        "user-available",
        "radio",
        "document-properties",
        "edit-clear-all",
        "go-bottom",
        "system-software-install",
        "window-new",
        "format-justify-left",
        "view-sort-ascending",
        "view-sort-descending",
        "control-center",
        "web-browser",
        "internet-web-browser",
    ] {
        assert!(
            all_names.contains(required),
            "required symbolic icon `{required}-symbolic` is missing"
        );
    }
}

#[test]
fn battery_levels_render_unfilled_track_at_thirty_percent() {
    for name in [
        "battery-empty",
        "battery-caution",
        "battery-low",
        "battery-good",
        "battery-empty-charging",
        "battery-caution-charging",
        "battery-low-charging",
        "battery-good-charging",
    ] {
        let (_, _, body) = ICONS
            .iter()
            .find(|(_, icon_name, _)| *icon_name == name)
            .unwrap_or_else(|| panic!("missing `{name}`"));
        let doc = icon(name, body);
        assert!(
            doc.contains(r#"fill-opacity="0.3""#),
            "{name} must draw unfilled charge track at 30% ink"
        );
    }
}
