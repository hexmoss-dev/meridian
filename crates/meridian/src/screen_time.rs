//! How long the screen is in use each day, and each app in front, while
//! the user keeps it: counted while a display is lit and the session is
//! unlocked, and kept in a keyfile, a group to a day, four weeks back.
//! Turned off, what was kept is forgotten.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use calloop::{
    RegistrationToken,
    timer::{TimeoutAction, Timer},
};
use meridian_desktop::KeyFile;

use crate::{disk::Disk, state::State, window::Window};

/// The key a day's time in all is kept under, beside its apps' ids.
pub const TOTAL: &str = "total";
/// How often the time counted is written down while it counts: each time
/// is a file synced to disk, which costs more than the few bytes in it.
pub const SAVE_EVERY: Duration = Duration::from_mins(10);
/// How long after it was last written down it is written down again as
/// it stops counting.
const SAVE_AGAIN: Duration = Duration::from_secs(1);
const KEPT_DAYS: i32 = 28;
/// Caps distinct app entries per day so clients changing `app_id` cannot grow
/// memory or the persisted `screen-time` file without bound.
const MAX_APPS_PER_DAY: usize = 512;

#[derive(Debug, Default)]
pub struct ScreenTime {
    file: Option<PathBuf>,
    days: BTreeMap<String, BTreeMap<String, f64>>,
    counting: Option<(Instant, Option<String>)>,
    saved: Option<Instant>,
    save_timer: Option<RegistrationToken>,
}

impl ScreenTime {
    pub fn load(file: Option<PathBuf>) -> Self {
        let days = file.as_deref().map(read).unwrap_or_default();
        Self {
            file,
            days,
            ..Self::default()
        }
    }

    /// Adds the time since it last counted to `day`, and to the app that
    /// was in front; then counts on from `now` with `front` in front, unless
    /// `counting` is false.
    pub fn count(&mut self, now: Instant, day: &str, counting: bool, front: Option<String>) {
        if let Some((since, app)) = self.counting.take() {
            let seconds = now.saturating_duration_since(since).as_secs_f64();
            let times = self.days.entry(day.to_owned()).or_default();
            *times.entry(TOTAL.to_owned()).or_default() += seconds;
            if let Some(app) = app.filter(|app| keyable(app)) {
                let tracked_apps = times.len() - usize::from(times.contains_key(TOTAL));
                if times.contains_key(&app) || tracked_apps < MAX_APPS_PER_DAY {
                    *times.entry(app).or_default() += seconds;
                }
            }
        }
        self.counting = counting.then_some((now, front));
    }

    fn counts_as(&self, counting: bool, front: Option<&str>) -> bool {
        match &self.counting {
            Some((_, app)) => counting && app.as_deref() == front,
            None => !counting,
        }
    }

    pub fn forget(&mut self, disk: &mut Disk) {
        self.days.clear();
        self.counting = None;
        if let Some(file) = &self.file {
            disk.remove(file, "screen time");
        }
    }

    fn save(&mut self, now: Instant, today: jiff::civil::Date, disk: &mut Disk) {
        if self
            .saved
            .is_some_and(|saved| now.saturating_duration_since(saved) < SAVE_AGAIN)
        {
            return;
        }
        self.saved = Some(now);
        if let Ok(first) = today.checked_add(jiff::Span::new().days(-KEPT_DAYS)) {
            let first = first.to_string();
            self.days.retain(|day, _| day.as_str() >= first.as_str());
        }
        let Some(file) = &self.file else {
            return;
        };
        let mut keyfile = KeyFile::new();
        for (day, times) in &self.days {
            for (app, seconds) in times {
                keyfile.set_uint64(day, app, *seconds as u64);
            }
        }
        disk.save(file, keyfile.to_string().as_bytes(), "screen time");
    }
}

fn keyable(app: &str) -> bool {
    crate::window_sizes::valid_group_name(app)
        && app != TOTAL
        && !app.starts_with(' ')
        && !app.contains('=')
}

fn read(file: &Path) -> BTreeMap<String, BTreeMap<String, f64>> {
    let keyfile = match KeyFile::load(file) {
        Ok(keyfile) => keyfile,
        Err(error) => {
            if error.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!("cannot read screen time from {}: {error}", file.display());
            }
            return BTreeMap::new();
        }
    };
    keyfile
        .groups()
        .map(|day| {
            let mut times = BTreeMap::new();
            let mut apps = 0usize;
            for app in keyfile.keys(day) {
                let Some(seconds) = keyfile.uint64(day, app) else {
                    continue;
                };
                if app == TOTAL {
                    times.insert(app.to_owned(), seconds as f64);
                } else if apps < MAX_APPS_PER_DAY {
                    times.insert(app.to_owned(), seconds as f64);
                    apps += 1;
                }
            }
            (day.to_owned(), times)
        })
        .collect()
}

impl State {
    /// Counts the time since it last did, as things were, and on from now
    /// as they are, once the app in front changed or it stopped or started;
    /// writes it down once it stops.
    pub(crate) fn count_screen_time(&mut self) {
        self.screen_time_as_now(false);
    }

    /// Counts and writes down the time since it last did, whatever changed.
    pub(crate) fn keep_screen_time(&mut self) {
        self.screen_time_as_now(true);
    }

    fn screen_time_as_now(&mut self, always: bool) {
        let counting = self.shell.desktop.behaviour.screen_time
            && !self.locked()
            && self.shell.outputs.iter().any(|output| self.lit(output));
        let front = self
            .focused()
            .and_then(|id| self.shell.window(id))
            .map(Window::app_id);
        let screen_time = &mut self.shell.screen_time;
        let due = always && counting;
        if due || !screen_time.counts_as(counting, front.as_deref()) {
            let (today, now) = (meridian_time::now().date(), Instant::now());
            let day = today.to_string();
            let counted = screen_time.counting.is_some();
            screen_time.count(now, &day, counting, front);
            if counted && (always || !counting) {
                screen_time.save(now, today, &mut self.shell.disk);
            }
        }
        self.sync_screen_time_timer();
    }

    fn sync_screen_time_timer(&mut self) {
        let active = self.shell.screen_time.counting.is_some();
        match (active, self.shell.screen_time.save_timer) {
            (true, None) => {
                let inserted = self.loop_handle.insert_source(
                    Timer::from_duration(SAVE_EVERY),
                    |_, (), state| {
                        state.keep_screen_time();
                        if state.shell.screen_time.counting.is_some() {
                            TimeoutAction::ToDuration(SAVE_EVERY)
                        } else {
                            state.shell.screen_time.save_timer = None;
                            TimeoutAction::Drop
                        }
                    },
                );
                match inserted {
                    Ok(token) => self.shell.screen_time.save_timer = Some(token),
                    Err(error) => tracing::warn!("starting the screen time clock: {error}"),
                }
            }
            (false, Some(token)) => {
                self.loop_handle.remove(token);
                self.shell.screen_time.save_timer = None;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;
