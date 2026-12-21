//! Meridian's settings files, as the pages show and change them.
//!
//! A change is written on a thread of its own, in order, so the window
//! goes on drawing while the disk syncs it. Until its last write is made a
//! group shows as changed; once it is, or if it failed, as its file has it.

use meridian_locale::tr;
use std::{
    any::Any,
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};

use meridian_config::{Device, Group, Store, Written, groups::DeviceSettings};
use meridian_loop::SettingsWriter;
use meridian_services::audio::{PaceAction, SliderPace};
use meridian_toolkit::{
    Sender, Steps, View, Widget, WidgetInput, combo_row, list_row, slider, spin_row, switch_row,
};

use crate::window::{Message, Ui};

#[derive(Default)]
struct ConfigCache {
    groups: HashMap<&'static str, Rc<dyn Any>>,
    locked: HashMap<(&'static str, &'static str), bool>,
}

impl ConfigCache {
    fn get<G: Group>(&mut self, store: &Store) -> G {
        if let Some(group) = self
            .groups
            .get(G::NAME)
            .and_then(|kept| Rc::clone(kept).downcast::<G>().ok())
        {
            return G::clone(&group);
        }
        let group: G = store.get();
        self.groups.insert(G::NAME, Rc::new(group.clone()));
        group
    }

    fn is_locked<G: Group>(
        &mut self,
        store: &Store,
        key: &'static str,
        change: impl FnOnce(&mut G),
    ) -> bool {
        if G::STATE {
            return false;
        }
        let cache_key = (G::NAME, key);
        if let Some(&locked) = self.locked.get(&cache_key) {
            return locked;
        }
        let was = self.get::<G>(store);
        let mut now = was.clone();
        change(&mut now);
        if now == was {
            return false;
        }
        let locked = store.is_locked(|group| *group = now);
        self.locked.insert(cache_key, locked);
        locked
    }

    fn invalidate_group(&mut self, name: &str) {
        self.groups.remove(name);
        self.locked.retain(|(group, _), _| *group != name);
    }

    fn invalidate_all(&mut self) {
        self.groups.clear();
        self.locked.clear();
    }

    fn invalidate_written(&mut self, changed: &Written) -> bool {
        if changed.is_every() || changed.includes(DeviceSettings::NAME) {
            self.invalidate_all();
            return true;
        }
        for name in changed.names() {
            self.invalidate_group(name);
        }
        false
    }
}

type LiveCommit = Rc<dyn Fn(f64)>;

/// Paces live visual slider commits while dragged and flushes the exact value
/// once released or when the pace window elapses.
#[derive(Default)]
pub struct LiveSliders {
    pace: SliderPace<&'static str>,
    commits: HashMap<&'static str, (f64, LiveCommit)>,
}

impl LiveSliders {
    pub fn submit(
        &mut self,
        key: &'static str,
        share: f64,
        value: f64,
        held: bool,
        commit: Rc<dyn Fn(f64)>,
        now: Instant,
    ) -> Option<Duration> {
        match self.pace.submit(key, share, held, now) {
            PaceAction::SendNow(_) => {
                self.commits.remove(&key);
                commit(value);
                None
            }
            PaceAction::Defer(after) => {
                self.commits.insert(key, (value, commit));
                Some(after)
            }
            PaceAction::Skip => {
                if !held {
                    self.commits.remove(&key);
                }
                None
            }
        }
    }

    pub fn flush_due(&mut self, now: Instant) -> Option<Duration> {
        let (ready, next) = self.pace.flush_due(now);
        for (key, _) in ready {
            if let Some((value, commit)) = self.commits.remove(&key) {
                commit(value);
            }
        }
        next
    }
}

thread_local! {
    static DEVICE: Cell<Option<Device>> = const { Cell::new(None) };
    static CACHE: RefCell<ConfigCache> = RefCell::new(ConfigCache::default());
    static WRITER: RefCell<Option<SettingsWriter>> = const { RefCell::new(None) };
    static REFRESH: RefCell<Option<Sender<Message>>> = const { RefCell::new(None) };
}

fn device() -> Device {
    DEVICE.get().unwrap_or_else(|| {
        let device = meridian_device::current();
        DEVICE.set(Some(device));
        device
    })
}

fn invalidate_written(changed: &Written) {
    let reset_device = CACHE.with_borrow_mut(|cache| cache.invalidate_written(changed));
    if reset_device {
        meridian_device::forget();
        DEVICE.set(None);
    }
}

fn invalidate_group(name: &str) {
    if name == DeviceSettings::NAME {
        meridian_device::forget();
        DEVICE.set(None);
        CACHE.with_borrow_mut(ConfigCache::invalidate_all);
    } else {
        CACHE.with_borrow_mut(|cache| cache.invalidate_group(name));
    }
}

/// Has the window shown again as any settings file changes, by Settings
/// or anything else.
pub fn follow(sender: &Sender<Message>) {
    REFRESH.set(Some(sender.clone()));
    let sender = sender.clone();
    let following = meridian_loop::follow_every(&Store::desktop(), move |changed| {
        invalidate_written(changed);
        sender.send(Message::Refresh);
    });
    if let Some(following) = following {
        following.keep();
    }
}

/// The settings files, with the defaults of the device the session is on.
pub fn store() -> Store {
    Store::desktop().on(device())
}

/// Group `G` as it is, or as the writes on their way leave it.
pub fn get<G: Group>() -> G {
    if let Some(pending) =
        WRITER.with_borrow(|writer| writer.as_ref().and_then(SettingsWriter::pending::<G>))
    {
        return pending;
    }
    let store = store();
    CACHE.with_borrow_mut(|cache| cache.get::<G>(&store))
}

/// Changes group `G` as `change` does, after the writes asked for before.
pub fn change<G: Group + Send>(change: impl FnOnce(&mut G) + Clone + Send + 'static) {
    let was = get::<G>();
    let queued = WRITER.with_borrow_mut(|slot| {
        let writer = match slot.as_ref() {
            Some(writer) => writer,
            None => match SettingsWriter::start(|name, last| {
                if !last {
                    return;
                }
                invalidate_group(name);
                REFRESH.with_borrow(|refresh| {
                    if let Some(refresh) = refresh {
                        refresh.send(Message::Refresh);
                    }
                });
            }) {
                Ok(writer) => slot.insert(writer),
                Err(error) => {
                    tracing::warn!("the settings writer's thread did not start: {error}");
                    return false;
                }
            },
        };
        writer.change(store(), &was, change).is_some()
    });
    if queued {
        invalidate_group(G::NAME);
    }
}

/// A message changing group `G` as `change` does, as a row tells it.
pub fn changing<G: Group + Send>(change: impl Fn(&mut G) + Clone + Send + 'static) -> Message {
    Message::Choose(Rc::new(move || self::change::<G>(change.clone())))
}

/// Whether the administrator locked what `change` changes for `key` in group
/// `G`, so that a row over it cannot change it.
pub fn locked<G: Group>(key: &'static str, change: impl FnOnce(&mut G)) -> bool {
    let store = store();
    CACHE.with_borrow_mut(|cache| cache.is_locked::<G>(&store, key, change))
}

/// A row's `subtitle`, or, while it is `locked`, why it cannot be changed.
pub fn subtitle_of(locked: bool, subtitle: impl Into<String>) -> String {
    if locked {
        tr!("set-by-the-administrator")
    } else {
        subtitle.into()
    }
}

/// A switch row over the flag `field` of group `G`, flipping it as it is
/// pressed; `key` names the row on its page.
pub fn switch<G: Group + Send>(
    field: fn(&mut G) -> &mut bool,
    key: &'static str,
    title: impl Into<String>,
    subtitle: impl Into<String>,
) -> View<Message> {
    let on = *field(&mut get::<G>());
    let locked = locked::<G>(key, |group| *field(group) = !on);
    switch_row(title, on, changing::<G>(move |group| *field(group) = !on))
        .subtitle(subtitle_of(locked, subtitle))
        .key(key)
        .enabled(!locked)
        .into()
}

/// A spin row over the number `field` of group `G`, kept within `steps`.
pub fn spin<G: Group + Send>(
    field: fn(&mut G) -> &mut u32,
    key: &'static str,
    title: impl Into<String>,
    subtitle: impl Into<String>,
    steps: Steps,
) -> View<Message> {
    let set = *field(&mut get::<G>());
    let locked = locked::<G>(key, |group| *field(group) = set.wrapping_add(1));
    spin_row(title, f64::from(set), steps, move |value| {
        let value = value.round().max(0.0) as u32;
        changing::<G>(move |group| *field(group) = value)
    })
    .subtitle(subtitle_of(locked, subtitle))
    .key(key)
    .enabled(!locked)
    .into()
}

/// A number a slider sets.
pub trait Number: Copy + Send + 'static {
    fn to_f64(self) -> f64;
    fn from_f64(value: f64) -> Self;
}

impl Number for f64 {
    fn to_f64(self) -> f64 {
        self
    }

    fn from_f64(value: f64) -> Self {
        value
    }
}

impl Number for u32 {
    fn to_f64(self) -> f64 {
        f64::from(self)
    }

    fn from_f64(value: f64) -> Self {
        value.round().max(0.0) as u32
    }
}

/// A row with its `title`, `subtitle` and a slider over the number `field`
/// of group `G`, from `lower` to `upper`. It is written as the slider is let go:
/// each write of a file is kept as the version before the next.
pub fn scale<G: Group + Send, T: Number>(
    ui: &Ui,
    field: fn(&mut G) -> &mut T,
    key: &'static str,
    title: impl Into<String>,
    subtitle: impl Into<String>,
    bounds: (f64, f64),
) -> View<Message> {
    scale_row(ui, field, key, title, subtitle, bounds, false)
}

/// Like [`scale`], pacing live commits while the slider is dragged so visual
/// changes respond under the hand without queuing redundant disk syncs.
pub fn live_scale<G: Group + Send, T: Number>(
    ui: &Ui,
    field: fn(&mut G) -> &mut T,
    key: &'static str,
    title: impl Into<String>,
    subtitle: impl Into<String>,
    bounds: (f64, f64),
) -> View<Message> {
    scale_row(ui, field, key, title, subtitle, bounds, true)
}

fn scale_row<G: Group + Send, T: Number>(
    ui: &Ui,
    field: fn(&mut G) -> &mut T,
    key: &'static str,
    title: impl Into<String>,
    subtitle: impl Into<String>,
    (lower, upper): (f64, f64),
    live: bool,
) -> View<Message> {
    let set = field(&mut get::<G>()).to_f64();
    // The farther end, which is never the value set.
    let other = T::from_f64(if (set - lower).abs() < (upper - set).abs() {
        upper
    } else {
        lower
    });
    let locked = locked::<G>(key, |group| *field(group) = other);
    let value = (ui.sliding(key)).unwrap_or(set);
    let share = ((value - lower) / (upper - lower)) as f32;
    let commit: Option<Rc<dyn Fn(f64)>> = live.then(|| {
        Rc::new(move |value| {
            let typed = T::from_f64(value);
            change::<G>(move |group| *field(group) = typed);
        }) as Rc<dyn Fn(f64)>
    });
    list_row(title)
        .in_form()
        .suffixes([slider(share, move |share, held| {
            let share = f64::from(share);
            let value = lower + share * (upper - lower);
            if let Some(commit) = &commit {
                return Message::LiveSlide {
                    key,
                    share,
                    value,
                    held,
                    commit: Rc::clone(commit),
                };
            }
            if held {
                Message::Sliding(key, Some(value))
            } else {
                Message::Both(Rc::from([
                    Message::Sliding(key, None),
                    changing::<G>(move |group| *field(group) = T::from_f64(value)),
                ]))
            }
        })])
        .subtitle(subtitle_of(locked, subtitle))
        .key(key)
        .enabled(!locked)
        .into()
}

/// A combo row over the number `field` of group `G`, offering each of
/// `offered` as `label` writes it. A value set elsewhere that is not among
/// them is offered too, since the row always shows what is set.
pub fn number_choices<G: Group + Send>(
    field: fn(&mut G) -> &mut u32,
    key: &'static str,
    title: impl Into<String>,
    subtitle: impl Into<String>,
    offered: &[u32],
    label: fn(u32) -> String,
) -> View<Message> {
    let set = *field(&mut get::<G>());
    let mut values = offered.to_vec();
    if !values.contains(&set) {
        values.push(set);
    }
    let labelled = values
        .into_iter()
        .map(|value| (value, label(value)))
        .collect();
    choices(field, key, title, subtitle, labelled)
}

/// A combo row over `field` of group `G`, which takes one of `choices`,
/// each with its label.
pub fn choices<G: Group + Send, T: PartialEq + Clone + Send + 'static>(
    field: fn(&mut G) -> &mut T,
    key: &'static str,
    title: impl Into<String>,
    subtitle: impl Into<String>,
    choices: Vec<(T, String)>,
) -> View<Message> {
    let chosen = field(&mut get::<G>()).clone();
    let (values, labels): (Vec<T>, Vec<String>) = choices.into_iter().unzip();
    let locked = (values.iter().find(|value| **value != chosen).cloned())
        .is_some_and(|other| locked::<G>(key, |group| *field(group) = other));
    let at = values
        .iter()
        .position(|value| *value == chosen)
        .unwrap_or_default();
    let values = Rc::new(values);
    combo_row(title, &labels, at, move |at| {
        let value = values[at].clone();
        changing::<G>(move |group| *field(group) = value.clone())
    })
    .subtitle(subtitle_of(locked, subtitle))
    .key(key)
    .enabled(!locked)
    .into()
}

#[cfg(test)]
mod tests {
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
        assert!(
            cache.is_locked::<Sound>(&store, "event-sounds", |sound| sound.event_sounds = true)
        );
        assert!(
            !cache.is_locked::<Sound>(&store, "alert-volume", |sound| sound.alert_volume = 0.2)
        );

        // Cache hit skips the closure completely until invalidated.
        let mut probed = false;
        assert!(cache.is_locked::<Sound>(&store, "event-sounds", |sound| {
            probed = true;
            sound.event_sounds = true;
        }));
        assert!(!probed, "cached lock check must not rerun change closure");

        // Removing the lock file does not take effect until the group is invalidated.
        fs::remove_file(&locked_file).expect("remove locked file");
        assert!(
            cache.is_locked::<Sound>(&store, "event-sounds", |sound| sound.event_sounds = true)
        );

        cache.invalidate_group(Sound::NAME);
        assert!(
            !cache.is_locked::<Sound>(&store, "event-sounds", |sound| sound.event_sounds = true)
        );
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
}
