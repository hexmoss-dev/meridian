use std::fs;

use meridian_config::{
    Group, Store,
    groups::{Dock, Sound},
};
use meridian_locale::tr;

use super::{ConfigCache, subtitle_of};

#[test]
fn subtitle_of_uses_admin_lock_notice_only_when_locked() {
    assert_eq!(subtitle_of(false, "Custom"), "Custom");
    assert_eq!(subtitle_of(true, "Custom"), tr!("set-by-the-administrator"));
}

#[test]
fn config_cache_reuses_parsed_groups_until_invalidated() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::at(dir.path());
    store
        .update::<Sound>(|sound| sound.event_sounds = false)
        .expect("write initial sound group");

    let mut cache = ConfigCache::default();
    assert!(!cache.get::<Sound>(&store).event_sounds);

    // Overwrite the file behind the cache's back; cached read stays unchanged.
    store
        .update::<Sound>(|sound| sound.event_sounds = true)
        .expect("update sound group on disk");
    assert!(!cache.get::<Sound>(&store).event_sounds);

    // Invalidating another group leaves Sound cached.
    cache.invalidate_group(Dock::NAME);
    assert!(!cache.get::<Sound>(&store).event_sounds);

    // Invalidating Sound reloads the updated file.
    cache.invalidate_group(Sound::NAME);
    assert!(cache.get::<Sound>(&store).event_sounds);
}

#[test]
fn config_cache_caches_admin_locks_and_reloads_on_invalidation() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::at(dir.path());
    let locked_dir = dir.path().join("system/locked");
    fs::create_dir_all(&locked_dir).expect("create locked dir");
    let locked_file = locked_dir.join(format!("{}.toml", Sound::NAME));
    fs::write(&locked_file, "event-sounds = false\n").expect("write locked file");

    let mut cache = ConfigCache::default();
    assert!(cache.is_locked::<Sound>(&store, "event-sounds", |sound| sound.event_sounds = true));
    assert!(!cache.is_locked::<Sound>(&store, "alert-volume", |sound| sound.alert_volume = 0.2));

    // Cache hit skips the closure completely until invalidated.
    let mut probed = false;
    assert!(cache.is_locked::<Sound>(&store, "event-sounds", |sound| {
        probed = true;
        sound.event_sounds = true;
    }));
    assert!(!probed, "cached lock check must not rerun change closure");

    // Removing the lock file does not take effect until the group is invalidated.
    fs::remove_file(&locked_file).expect("remove locked file");
    assert!(cache.is_locked::<Sound>(&store, "event-sounds", |sound| sound.event_sounds = true));

    cache.invalidate_group(Sound::NAME);
    assert!(!cache.is_locked::<Sound>(&store, "event-sounds", |sound| sound.event_sounds = true));
}

#[test]
fn live_sliders_pace_held_commits_and_flush_exact_release_value() {
    use std::{
        cell::RefCell,
        rc::Rc,
        time::{Duration, Instant},
    };

    use super::LiveSliders;

    let mut live = LiveSliders::default();
    let written: Rc<RefCell<Vec<f64>>> = Rc::default();
    let log = Rc::clone(&written);
    let commit: Rc<dyn Fn(f64)> = Rc::new(move |value| log.borrow_mut().push(value));
    let t0 = Instant::now();

    // First drag step dispatches immediately.
    assert_eq!(
        live.submit("clarity", 0.2, 0.2, true, Rc::clone(&commit), t0),
        None
    );
    assert_eq!(*written.borrow(), vec![0.2]);

    // Rapid drag within the pace window defers and coalesces to the latest value.
    let wait = live.submit(
        "clarity",
        0.5,
        0.5,
        true,
        Rc::clone(&commit),
        t0 + Duration::from_millis(5),
    );
    assert!(wait.is_some());
    let wait2 = live.submit(
        "clarity",
        0.7,
        0.7,
        true,
        Rc::clone(&commit),
        t0 + Duration::from_millis(10),
    );
    assert!(wait2.is_some());
    assert_eq!(*written.borrow(), vec![0.2]);

    // Flushing once the pace window elapses commits only the latest value (0.7).
    assert_eq!(live.flush_due(t0 + Duration::from_millis(40)), None);
    assert_eq!(*written.borrow(), vec![0.2, 0.7]);

    // Releasing at a distinct final value commits immediately.
    assert_eq!(
        live.submit(
            "clarity",
            0.75,
            0.75,
            false,
            Rc::clone(&commit),
            t0 + Duration::from_millis(45),
        ),
        None
    );
    assert_eq!(*written.borrow(), vec![0.2, 0.7, 0.75]);
}
