use super::{Availability, Needs, PAGES, Target, page, resolve};

fn pages(text: &str) -> Vec<&'static str> {
    PAGES
        .iter()
        .filter(|page| page.matches(text))
        .map(|page| page.name)
        .collect()
}

#[test]
fn a_page_is_found_by_the_start_of_a_word_not_by_letters_inside_one() {
    assert_eq!(pages("wifi"), ["wifi"]);
    assert!(pages("night light").contains(&"displays"));
    // "color" and "clock" hold it, and neither starts with it.
    assert!(!pages("lo").contains(&"appearance"));
    assert!(!pages("lo").contains(&"panel"));
}

#[test]
fn a_row_is_found_by_its_title_on_its_page() {
    let displays = page("displays").expect("the Displays page");
    let found: Vec<&str> = displays.rows_found("night").map(|row| row.key).collect();
    assert_eq!(found, ["night-light"]);
    assert!(pages("volume step").contains(&"sound"));
    assert!(pages("suspend").contains(&"power"));
}

#[test]
fn every_page_has_a_name_of_its_own() {
    for (at, page) in PAGES.iter().enumerate() {
        assert!(
            PAGES[..at].iter().all(|before| before.name != page.name),
            "{} twice",
            page.name
        );
    }
}

#[test]
fn privacy_search_matches_keyring_passwords_and_ssh() {
    for query in ["keyring", "passwords", "ssh"] {
        assert!(
            pages(query).contains(&"privacy"),
            "query {query:?} should match privacy page"
        );
    }
}

#[test]
fn appearance_search_matches_density_and_submenus() {
    for query in ["density", "compact", "comfortable", "submenus"] {
        assert!(
            pages(query).contains(&"appearance"),
            "query {query:?} should match appearance page"
        );
    }
    let appearance = page("appearance").expect("the Appearance page");
    let density_rows: Vec<&str> = appearance.rows_found("density").map(|r| r.key).collect();
    assert_eq!(density_rows, ["density"]);
    let submenu_rows: Vec<&str> = appearance.rows_found("submenus").map(|r| r.key).collect();
    assert_eq!(submenu_rows, ["submenus"]);
    assert!(pages("translucent").contains(&"appearance"));
    let app_glass_rows: Vec<&str> = appearance.rows_found("app glass").map(|r| r.key).collect();
    assert_eq!(app_glass_rows, ["glass-apps"]);
    let app_clarity_rows: Vec<&str> = appearance
        .rows_found("app clarity")
        .map(|r| r.key)
        .collect();
    assert_eq!(app_clarity_rows, ["glass-apps-clarity"]);
    let removed_rows: Vec<&str> = appearance
        .rows_found("refraction")
        .chain(appearance.rows_found("bend outward"))
        .map(|r| r.key)
        .collect();
    assert_eq!(removed_rows, [] as [&str; 0]);
    let translucent_rows: Vec<&str> = appearance
        .rows_found("translucent")
        .map(|r| r.key)
        .collect();
    assert_eq!(translucent_rows, [] as [&str; 0]);
    assert!(pages("colored").contains(&"appearance"));
    let colored_rows: Vec<&str> = appearance
        .rows_found("colored window buttons")
        .map(|r| r.key)
        .collect();
    assert_eq!(colored_rows, ["colored-window-buttons"]);
}

#[test]
fn indexed_rows_resolve_to_their_pages_and_keys() {
    let cases = [
        ("date-time", "time zone", "zone"),
        ("date-time", "time format", "clock-format"),
        ("panel", "weekday", "clock-show-weekday"),
        ("multitasking", "snap", "snap-layouts"),
        ("multitasking", "hot corner", "hot-corner"),
        ("multitasking", "hide panel", "overview-hides-top-bar"),
        ("multitasking", "hide dock", "overview-hides-dock"),
        ("multitasking", "touch gestures", "touch-gestures"),
        (
            "multitasking",
            "one finger from the bottom",
            "bottom-edge-gestures",
        ),
        ("behaviour", "num lock", "num-lock-at-start"),
        ("displays", "variable refresh", "variable-refresh-rate"),
        ("displays", "hdr", "hdr"),
        ("appearance", "clarity", "glass-clarity"),
        ("appearance", "tint strength", "glass-tint-strength"),
        (
            "appearance",
            "surface tint strength",
            "surface-tint-strength",
        ),
    ];
    for (page_name, query, expected_key) in cases {
        assert!(
            pages(query).contains(&page_name),
            "query {query:?} should match {page_name}"
        );
        let found: Vec<&str> = page(page_name)
            .expect("indexed page")
            .rows_found(query)
            .map(|row| row.key)
            .collect();
        assert!(
            found.contains(&expected_key),
            "query {query:?} on {page_name} returned {found:?}, expected {expected_key:?}"
        );
    }
    assert!(pages("vrr").contains(&"displays"));
    assert!(pages("force quit").contains(&"dock"));
    assert!(pages("bottom edge").contains(&"multitasking"));
}

#[test]
fn every_subpage_id_is_unique_and_every_row_subpage_exists() {
    for page in PAGES {
        for (at, sub) in page.subpages.iter().enumerate() {
            assert!(
                page.subpages[..at].iter().all(|before| before.id != sub.id),
                "{}: duplicate subpage {}",
                page.name,
                sub.id
            );
        }
        for row in page.rows {
            if let Some(sub_id) = row.subpage {
                assert!(
                    page.subpage(sub_id).is_some(),
                    "{}: row {} references missing subpage {sub_id}",
                    page.name,
                    row.key
                );
            }
        }
    }
}

#[test]
fn resolve_maps_legacy_aliases_and_subpage_paths() {
    assert_eq!(
        resolve("streaming"),
        Some(Target {
            page: "connectivity",
            subpage: Some("streaming"),
            row: None,
        })
    );
    assert_eq!(
        resolve("passwords"),
        Some(Target {
            page: "privacy",
            subpage: Some("keyrings"),
            row: None,
        })
    );
    assert_eq!(
        resolve("connectivity"),
        Some(Target {
            page: "connectivity",
            subpage: None,
            row: None,
        })
    );
    assert_eq!(
        resolve("connectivity/file-sharing"),
        Some(Target {
            page: "connectivity",
            subpage: Some("file-sharing"),
            row: None,
        })
    );
    assert_eq!(
        resolve("appearance/glass"),
        Some(Target {
            page: "appearance",
            subpage: Some("glass"),
            row: None,
        })
    );
    assert_eq!(resolve("appearance/nonexistent"), None);
    assert_eq!(resolve("nonexistent"), None);
}

#[test]
fn subpage_rows_carry_their_subpage_id_for_search_deep_linking() {
    let cases = [
        ("appearance", "app glass", Some("glass"), "glass-apps"),
        ("appearance", "density", None, "density"),
        ("appearance", "corner size", Some("corners"), "corner-size"),
        (
            "appearance",
            "colored window buttons",
            Some("window-controls"),
            "colored-window-buttons",
        ),
        (
            "appearance",
            "window borders",
            Some("window-borders"),
            "window-borders",
        ),
        (
            "appearance",
            "minimize effect",
            Some("animations"),
            "minimize-effect",
        ),
        ("privacy", "lock delay", Some("screen-lock"), "lock-delay"),
        ("privacy", "saved passwords", Some("keyrings"), "saved"),
        ("privacy", "ssh keys", Some("ssh-keys"), "keys"),
        ("privacy", "clipboard history", None, "clipboard-history"),
        ("power", "blank screen", Some("screen-sleep"), "idle-delay"),
        ("power", "power button", Some("buttons-lid"), "power-button"),
        ("power", "power mode", None, "mode"),
        ("panel", "weekday", Some("clock"), "clock-show-weekday"),
        ("panel", "applets", Some("applets"), "applets"),
        ("dock", "landscape", Some("layout"), "edge-landscape"),
        ("dock", "folders", Some("folders"), "folders"),
        ("dock", "icon size", None, "icon-size"),
        (
            "connectivity",
            "destination folder",
            Some("file-sharing"),
            "file-sharing-destination",
        ),
        (
            "connectivity",
            "clipboard sync",
            Some("clipboard"),
            "clipboard-sync",
        ),
        (
            "connectivity",
            "top-edge hover",
            Some("shelf"),
            "shelf-on-hover",
        ),
        (
            "connectivity",
            "hover delay",
            Some("shelf"),
            "shelf-dwell-ms",
        ),
        (
            "connectivity",
            "ask here each time",
            Some("streaming"),
            "confirm-connections",
        ),
    ];
    for (page_name, query, expected_subpage, expected_key) in cases {
        let found = page(page_name)
            .expect("indexed page")
            .rows_found(query)
            .find(|row| row.key == expected_key)
            .unwrap_or_else(|| {
                panic!("query {query:?} did not find {expected_key} on {page_name}")
            });
        assert_eq!(
            found.subpage, expected_subpage,
            "query {query:?} on {page_name} key {expected_key}"
        );
    }
}

#[test]
fn streaming_availability_gates_only_the_streaming_subpage_under_connectivity() {
    let connectivity = page("connectivity").expect("connectivity page");
    assert_eq!(connectivity.needs(), Needs::Nothing);
    assert_eq!(connectivity.subpage_needs("streaming"), Needs::Streaming);
    assert_eq!(connectivity.subpage_needs("file-sharing"), Needs::Nothing);

    let none = Availability::none();
    assert!(connectivity.matches_with("connectivity", none, false));
    assert!(connectivity.matches_with("file sharing", none, false));
    assert!(connectivity.matches_with("clipboard", none, false));
    assert!(connectivity.matches_with("shelf", none, false));
    assert!(
        !connectivity.matches_with("streaming", none, false),
        "streaming query must not match Connectivity when meridian-stream is absent"
    );
    assert!(
        !connectivity.matches_with("ask here each time", none, false),
        "streaming rows must not match when meridian-stream is absent"
    );
    assert_eq!(
        connectivity
            .rows_found_with("ask here", none, false)
            .count(),
        0
    );
    assert_eq!(
        connectivity
            .subpages_found_with("streaming", none, false)
            .count(),
        0
    );

    let all = Availability::all();
    assert!(connectivity.matches_with("streaming", all, false));
    assert_eq!(
        connectivity
            .subpages_found_with("streaming", all, false)
            .map(|sub| sub.id)
            .collect::<Vec<_>>(),
        ["streaming"]
    );
    assert_eq!(
        connectivity
            .rows_found_with("ask here", all, false)
            .map(|row| (row.subpage, row.key))
            .collect::<Vec<_>>(),
        [(Some("streaming"), "confirm-connections")]
    );
}
