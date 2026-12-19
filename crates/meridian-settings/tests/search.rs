use super::*;

#[test]
fn search_finding_only_apps() {
    let settings = Settings::standard();
    settings.open(Page::Search);
    let finds = || {
        settings
            .session
            .config()
            .get::<meridian_config::groups::Search>()
    };
    settings.click_on(Role::ToggleButton, "Calculator");
    wait_until("sums not found", || !finds().sums);
    settings.click_on(Role::ToggleButton, "Open Windows");
    wait_until("windows not found", || !finds().open_windows);
    settings.click_on(Role::ToggleButton, "Settings");
    wait_until("settings not found", || !finds().settings_pages);
    assert!(
        !finds().sort_by_most_used,
        "sort by most used off by default"
    );
    settings.click_on(Role::ToggleButton, "Sort Apps by Most Used");
    wait_until("sort by most used turned on", || finds().sort_by_most_used);
    settings.click_on(Role::ToggleButton, "Sort Apps by Most Used");
    wait_until("sort by most used turned off", || {
        !finds().sort_by_most_used
    });
}
