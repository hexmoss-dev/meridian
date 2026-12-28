use super::*;

fn test_entry(id: &str, icon: &str) -> meridian_desktop::DesktopEntry {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join(id);
    std::fs::write(
        &path,
        format!("[Desktop Entry]\nType=Application\nName=App\nIcon={icon}\nExec=app\n"),
    )
    .expect("write desktop entry");
    meridian_desktop::DesktopEntry::load(id.to_owned(), &path).expect("load desktop entry")
}

#[test]
fn running_window_keeps_app_identity_on_transient_desktop_absence() {
    let entry = test_entry("org.example.Browser.desktop", "web-browser");
    let mut item = Item::new(Kind::App, entry.id().to_owned());
    item.app = Some(entry.clone());
    item.windows = vec![42];
    item.coming = false;

    let kept = resolve_window_app(None, &[item], 42).expect("running app preserved");
    assert_eq!(kept.id(), entry.id());
    assert_eq!(kept.icon(), entry.icon());
}

#[test]
fn pinned_app_stays_while_settling_and_drops_once_settled() {
    let entry = test_entry("org.example.Pinned.desktop", "starred");
    let mut item = Item::new(Kind::App, entry.id().to_owned());
    item.app = Some(entry.clone());
    item.pinned = true;
    item.coming = false;
    let row = [item];

    let during_burst = resolve_pinned_app(None, &row, entry.id(), true);
    assert_eq!(
        during_burst
            .as_ref()
            .map(meridian_desktop::DesktopEntry::id),
        Some(entry.id()),
        "pinned item must stay while app catalog burst is still settling"
    );
    let after_settled = resolve_pinned_app(None, &row, entry.id(), false);
    assert_eq!(
        after_settled, None,
        "removed pinned app must drop once catalog has settled"
    );
}

#[test]
fn reclaiming_returning_item_clears_leaving_without_retriggering_enter() {
    let mut item = Item::new(Kind::App, "org.example.App.desktop".to_owned());
    item.coming = false;
    item.leaving = true;
    let mut shown = HashMap::from([(item.key.clone(), item)]);

    let reclaimed = reclaim_item(
        &mut shown,
        "org.example.App.desktop".to_owned(),
        Kind::App,
        true,
    );
    assert!(!reclaimed.leaving, "returning item must not remain leaving");
    assert!(
        !reclaimed.coming,
        "existing item must not replay fade-in animation"
    );
}

#[test]
fn close_delay_uses_full_swift_settle_and_zero_when_animations_off() {
    let normal = meridian_config::groups::Motion::default();
    let wait = close_delay_for(&normal);
    assert_eq!(
        wait,
        crate::motion::settles_for(&normal, meridian_toolkit::Spring::SWIFT)
    );
    assert!(wait > crate::motion::lingers_for(&normal, meridian_toolkit::Spring::QUICK));

    let off = meridian_config::groups::Motion {
        animations: false,
        ..meridian_config::groups::Motion::default()
    };
    assert_eq!(close_delay_for(&off), Duration::ZERO);
}

#[test]
fn menu_anchor_is_absent_when_missing_or_leaving() {
    let mut live = Item::new(Kind::App, "org.example.Live.desktop".to_owned());
    live.leaving = false;
    let mut leaving = Item::new(Kind::App, "org.example.Leaving.desktop".to_owned());
    leaving.leaving = true;
    let row = [live, leaving];

    assert!(has_live_menu_anchor(&row, "org.example.Live.desktop"));
    assert!(!has_live_menu_anchor(&row, "org.example.Leaving.desktop"));
    assert!(!has_live_menu_anchor(&row, "org.example.Gone.desktop"));
}
