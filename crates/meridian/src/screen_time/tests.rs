use super::*;

const DAY: &str = "2026-09-27";

impl ScreenTime {
    fn seconds(&self, day: &str, app: &str) -> u64 {
        self.days
            .get(day)
            .and_then(|times| times.get(app))
            .map_or(0, |&seconds| seconds as u64)
    }
}

#[test]
fn time_goes_to_the_app_that_was_in_front() {
    let mut kept = ScreenTime::default();
    let start = Instant::now();
    kept.count(start, DAY, true, Some("org.example.Mail".into()));
    let switched = start + Duration::from_secs(90);
    kept.count(switched, DAY, true, Some("org.example.Web".into()));
    kept.count(switched + Duration::from_secs(30), DAY, true, None);
    assert_eq!(kept.seconds(DAY, "org.example.Mail"), 90);
    assert_eq!(kept.seconds(DAY, "org.example.Web"), 30);
    assert_eq!(kept.seconds(DAY, TOTAL), 120);
}

#[test]
fn nothing_counts_while_it_is_stopped() {
    let mut kept = ScreenTime::default();
    let start = Instant::now();
    kept.count(start, DAY, true, Some("org.example.Mail".into()));
    let locked = start + Duration::from_secs(10);
    kept.count(locked, DAY, false, Some("org.example.Mail".into()));
    let unlocked = locked + Duration::from_mins(10);
    kept.count(unlocked, DAY, true, Some("org.example.Mail".into()));
    kept.count(unlocked + Duration::from_secs(5), DAY, true, None);
    assert_eq!(kept.seconds(DAY, "org.example.Mail"), 15);
}

#[test]
fn an_app_whose_id_cannot_be_a_key_counts_in_all_only() {
    let mut kept = ScreenTime::default();
    let start = Instant::now();
    kept.count(start, DAY, true, Some("odd=app".into()));
    kept.count(start + Duration::from_secs(10), DAY, true, None);
    assert_eq!(kept.seconds(DAY, "odd=app"), 0);
    assert_eq!(kept.seconds(DAY, TOTAL), 10);
}

#[test]
fn screen_time_reads_a_saved_keyfile() {
    let mut written = KeyFile::new();
    written.set_uint64(DAY, TOTAL, 420);
    written.set_uint64(DAY, "org.example.Mail", 120);
    written.set_uint64(DAY, "org.example.Web", 300);

    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("screen-time");
    written.save(&path).expect("keyfile saved");

    let loaded = ScreenTime::load(Some(path));
    assert_eq!(loaded.seconds(DAY, TOTAL), 420);
    assert_eq!(loaded.seconds(DAY, "org.example.Mail"), 120);
    assert_eq!(loaded.seconds(DAY, "org.example.Web"), 300);
}

#[test]
fn screen_time_caps_distinct_apps_per_day_while_keeping_total() {
    let mut kept = ScreenTime::default();
    let mut now = Instant::now();
    for i in 0..(MAX_APPS_PER_DAY + 20) {
        kept.count(now, DAY, true, Some(format!("org.example.App{i}")));
        now += Duration::from_secs(1);
    }
    kept.count(now, DAY, true, Some("org.example.App0".into()));
    now += Duration::from_secs(5);
    kept.count(now, DAY, false, None);

    let times = kept.days.get(DAY).unwrap();
    let tracked_apps = times.len() - usize::from(times.contains_key(TOTAL));
    assert_eq!(tracked_apps, MAX_APPS_PER_DAY);
    assert_eq!(kept.seconds(DAY, "org.example.App0"), 6);
    assert_eq!(
        kept.seconds(DAY, &format!("org.example.App{MAX_APPS_PER_DAY}")),
        0
    );
    assert_eq!(kept.seconds(DAY, TOTAL), (MAX_APPS_PER_DAY + 25) as u64);
}

#[test]
fn save_timer_arms_only_while_enabled_unlocked_and_lit() {
    let (_event_loop, mut state, output) = crate::state::tests::headless_state();
    assert!(
        state.shell.screen_time.save_timer.is_none(),
        "disabled screen time must not arm a periodic save timer"
    );

    state.shell.desktop.behaviour.screen_time = true;
    state.count_screen_time();
    assert!(
        state.shell.screen_time.save_timer.is_some(),
        "enabled screen time on lit unlocked session must arm save timer"
    );

    state.shell.unlit.push(output.clone());
    state.count_screen_time();
    assert!(
        state.shell.screen_time.save_timer.is_none(),
        "blanking all displays must disarm save timer"
    );

    state.shell.unlit.retain(|unlit| unlit != &output);
    state.count_screen_time();
    assert!(state.shell.screen_time.save_timer.is_some());

    state.shell.desktop.behaviour.screen_time = false;
    state.count_screen_time();
    assert!(
        state.shell.screen_time.save_timer.is_none(),
        "disabling screen time must disarm save timer"
    );
}
