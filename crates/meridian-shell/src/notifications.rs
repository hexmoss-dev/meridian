//! The desktop's notification server, org.freedesktop.Notifications: each
//! notification shows as a banner at the top right, under the bar, for a
//! few seconds, or until it is clicked when it is critical, and stays in
//! the list at the bottom of the Control Center until it is dismissed
//! there, kept for when the shell starts again. Do Not Disturb keeps all
//! but critical ones out of the banners and quiet, and can be on a
//! schedule. Each app's
//! own settings can keep its notifications out, or out of the banners, or
//! quiet. The lock screen is told how many wait from each app, of those it
//! may show, over `org.hexmoss.meridian.Notifications`.

mod dbus;
mod markup;
mod pictures;
mod store;

use meridian_locale::tr;
use std::{
    cell::{Cell, RefCell, RefMut},
    collections::HashMap,
    ops::Range,
    path::PathBuf,
    rc::Rc,
    time::Duration,
};
#[cfg(test)]
use std::{fs, path::Path};

use meridian_config::groups;
use meridian_desktop::access::Lookups;
use meridian_loop::bus::{Outbox, get};
use meridian_toolkit::Haptic;
use zbus::{Message, fdo::DBusProxy};

use self::{
    dbus::{IconChoice, LOCK_SCREEN, Notify, Poster},
    markup::{code_of, markup_of, places_of, plain},
    pictures::{Image, forget_picture},
    store::{by_app, take_matching_ids},
};
#[cfg(test)]
use self::{
    markup::linked,
    pictures::{png_of, stage_shared_icon, write_picture_in},
    store::{Kept, decode_kept, encode_kept},
};
use crate::{
    config,
    control_center::alerts,
    schedule::{Hours, Schedule},
};

const INLINE_REPLY: &str = "inline-reply";

const MAX_ACTIONS: usize = 16;
/// The longest key an action is kept with: one cut short would never
/// match when sent back.
const MAX_ACTION_KEY_BYTES: usize = 1024;
const RING_BUZZ_EVERY: std::time::Duration = std::time::Duration::from_secs(3);
/// The most notifications listed: past them the oldest go, as each is
/// kept on disk and drawn in the list.
const MAX_KEPT: usize = 100;
/// The most of a summary and of a body kept, past which they are cut, so
/// reading, shaping and laying them out stays bounded whatever an app
/// sends.
const MAX_SUMMARY_BYTES: usize = 1024;
const MAX_BODY_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy)]
enum Reason {
    Expired = 1,
    Dismissed = 2,
    Closed = 3,
}

#[derive(Clone)]
struct Notification {
    id: u32,
    owner: Option<Poster>,
    poster: Option<String>,
    app: String,
    entry: String,
    settings: String,
    summary: String,
    body: String,
    icon: String,
    png: Option<Vec<u8>>,
    picture: Option<PathBuf>,
    actions: Vec<(String, String)>,
    default_action: String,
    critical: bool,
    low: bool,
    transient: bool,
    resident: bool,
    timeout: i32,
    reply_placeholder: String,
    /// When it came, in microseconds since the epoch.
    time: i64,
}

impl Notification {
    fn offers(&self, action: &str) -> bool {
        self.actions.iter().any(|(key, _)| key == action)
    }

    fn fill_from_entry(&mut self, entry: &str) {
        let Some(info) = (!entry.is_empty())
            .then(|| crate::apps::find(entry))
            .flatten()
        else {
            return;
        };
        if self.app.is_empty() {
            self.app = info.name();
        }
        if self.icon.is_empty()
            && let Some(meridian_desktop::Icon::Named(name)) = info.icon()
        {
            self.icon = name;
        }
    }
}

/// App target to bring up when activating a notification with no live
/// poster handling the action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Activated {
    Entry(String),
    EntryAction { entry: String, action: String },
    App(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Activation {
    Poster,
    Fallback(Option<Activated>),
}

/// A notification as a list shows it: its body as plain text with where
/// its links are in it and what each goes to, the first links to places
/// of their own with the place, what it offers besides a click on it,
/// whether it offers that, and a code it carries to copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub id: u32,
    pub app: String,
    pub summary: String,
    pub body: String,
    pub body_links: Vec<(Range<usize>, String)>,
    pub links: Vec<(String, String)>,
    pub icon: String,
    /// Where its image is written, as PNG.
    pub image: Option<PathBuf>,
    pub actions: Vec<(String, String)>,
    pub code: Option<String>,
    pub time: i64,
    pub stays: Stay,
    /// What answers it in place, by the button's label and what the field
    /// shows while empty, when it can be.
    pub reply: Option<(String, String)>,
}

/// Notices by app, as a list shows them.
pub type Listed = Rc<[(String, Rc<[Notice]>)]>;

/// How long a notification's banner stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stay {
    /// As long as banners saying nothing of it do.
    Usual,
    For(Duration),
    UntilDismissed,
}

/// A banner to show or let go, or all of them kept out of sight or shown
/// again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Banner {
    Came(u32),
    Updated(u32),
    Went(u32),
    Hidden(bool),
}

// Bounds non-critical expire_timeout values so apps cannot pin banners indefinitely.
const MAX_BANNER_TIMEOUT_MS: u64 = 60_000;

impl Notice {
    fn of(notification: &Notification) -> Self {
        let (markup, links) = markup_of(&notification.body);
        let (body, body_links) = plain(&markup);
        Self {
            id: notification.id,
            app: notification.app.clone(),
            summary: notification.summary.clone(),
            body,
            body_links,
            links: places_of(&links),
            icon: notification.icon.clone(),
            image: notification.picture.clone(),
            // Answered in place only in a banner: in a list it brings the
            // app up, as a click on it does.
            actions: (notification.actions.iter())
                .filter(|(key, _)| key != "default" && key != INLINE_REPLY)
                .cloned()
                .collect(),
            code: code_of(&notification.summary, &notification.body),
            time: notification.time,
            stays: if notification.critical {
                Stay::UntilDismissed
            } else {
                u64::try_from(notification.timeout)
                    .ok()
                    .filter(|&msec| msec > 0)
                    .map_or(Stay::Usual, |msec| {
                        Stay::For(Duration::from_millis(msec.min(MAX_BANNER_TIMEOUT_MS)))
                    })
            },
            reply: notification
                .actions
                .iter()
                .find(|(key, _)| key == INLINE_REPLY)
                .map(|(_, label)| {
                    let placeholder = if notification.reply_placeholder.is_empty() {
                        tr!("reply")
                    } else {
                        notification.reply_placeholder.clone()
                    };
                    (label.clone(), placeholder)
                }),
        }
    }
}

type BannerFollowers = RefCell<Vec<Box<dyn Fn(Banner)>>>;

pub struct Notifications {
    display: meridian_toolkit::Display,
    urgent: Cell<Option<(u32, u64)>>,
    urgent_generation: Cell<u64>,
    _quiet_hours: (Rc<Schedule>, config::Following),
    following: RefCell<Option<config::Following>>,
    outbox: RefCell<Option<Outbox>>,
    serving: RefCell<Vec<meridian_loop::Task>>,
    last_id: Cell<u32>,
    writing: Cell<bool>,
    stale: Cell<bool>,
    notifications: RefCell<Vec<Notification>>,
    listed: RefCell<Option<Listed>>,
    followers: RefCell<Vec<Box<dyn Fn()>>>,
    banner_followers: BannerFollowers,
    posters: RefCell<HashMap<String, Poster>>,
    held: RefCell<HashMap<String, Vec<Message>>>,
    looking_up: RefCell<Lookups>,
    lookup: RefCell<Option<DBusProxy<'static>>>,
    inflight_images: Rc<Cell<usize>>,
}

impl Notifications {
    pub fn new(display: &meridian_toolkit::Display) -> Rc<Self> {
        let notifications = Rc::new(Self {
            _quiet_hours: quiet_hours(),
            display: display.clone(),
            urgent: Cell::new(None),
            urgent_generation: Cell::new(0),
            following: RefCell::default(),
            outbox: RefCell::default(),
            serving: RefCell::default(),
            last_id: Cell::new(0),
            writing: Cell::new(false),
            stale: Cell::new(false),
            notifications: RefCell::default(),
            listed: RefCell::default(),
            followers: RefCell::default(),
            banner_followers: RefCell::default(),
            posters: RefCell::default(),
            held: RefCell::default(),
            looking_up: RefCell::default(),
            lookup: RefCell::default(),
            inflight_images: Rc::new(Cell::new(0)),
        });
        let weak = Rc::downgrade(&notifications);
        let following = config::follow::<groups::Notifications>(move |_| {
            if let Some(notifications) = weak.upgrade() {
                notifications.emit(LOCK_SCREEN, "Changed", &());
                notifications.changed();
            }
        });
        notifications.following.replace(Some(following));
        notifications.restore();
        notifications.serve();
        notifications
    }

    /// Has `changed` told each time the notifications change.
    pub fn follow(&self, changed: impl Fn() + 'static) {
        self.followers.borrow_mut().push(Box::new(changed));
    }

    fn changed(&self) {
        self.emit(LOCK_SCREEN, "Changed", &());
        for changed in self.followers.borrow().iter() {
            changed();
        }
    }

    /// The notifications as a list shows them, by app, the app with the
    /// newest first, each app's newest first.
    pub fn notices(&self) -> Listed {
        let mut listed = self.listed.borrow_mut();
        let listed = listed.get_or_insert_with(|| {
            by_app(&self.notifications.borrow())
                .into_iter()
                .map(|(app, group)| (app, group.iter().map(Notice::of).collect()))
                .collect()
        });
        Rc::clone(listed)
    }

    fn notifications_mut(&self) -> RefMut<'_, Vec<Notification>> {
        self.listed.take();
        self.notifications.borrow_mut()
    }

    /// Dismisses the notification `id` from the list.
    pub fn dismiss(self: &Rc<Self>, id: u32) {
        self.close(id, Reason::Dismissed);
    }

    /// Does what the notification `id` offers as `action`, its app handed
    /// `token` first to bring a window forward with. When no live poster
    /// handles `action` (or "default" is not offered), returns the desktop
    /// entry, app action, or app name to bring up instead.
    pub fn activate(
        self: &Rc<Self>,
        id: u32,
        action: &str,
        token: Option<String>,
    ) -> Option<Activated> {
        let notification = self.find(id)?;
        match resolve_activation(&notification, action) {
            Activation::Poster => {
                if let Some(token) = token {
                    self.tell_poster(&notification, "ActivationToken", &(id, token));
                }
                self.tell_poster(&notification, "ActionInvoked", &(id, action));
                self.acted_on(&notification);
                None
            }
            Activation::Fallback(activated) => {
                self.acted_on(&notification);
                activated
            }
        }
    }

    fn take_in(self: &Rc<Self>, notification: &mut Notification, replaces: u32, poster: &Poster) {
        let replacing = replaces != 0
            && self.notifications.borrow().iter().any(|kept| {
                kept.id == replaces
                    && kept
                        .owner
                        .as_ref()
                        .is_some_and(|owner| poster.may_change(owner))
            });
        notification.id = if replacing {
            replaces
        } else {
            self.last_id.get() + 1
        };
        if replacing {
            self.calm(replaces);
            self.tell(Banner::Went(replaces));
            if let Some(kept) = self
                .notifications_mut()
                .iter_mut()
                .find(|kept| kept.id == replaces)
            {
                if notification.time <= kept.time {
                    notification.time = kept.time + 1;
                }
                forget_picture(kept);
                *kept = notification.clone();
            }
        } else {
            self.last_id.set(notification.id);
            self.notifications_mut().push(notification.clone());
            let oldest = eviction_ids(&self.notifications.borrow(), Some(poster), MAX_KEPT);
            for id in oldest {
                self.close(id, Reason::Expired);
            }
        }
        if let Some(png) = notification.png.clone() {
            self.stage_png(notification.id, notification.time, png);
        }
    }

    fn notify(self: &Rc<Self>, notify: Notify, sender: Option<&str>, poster: &Poster) -> u32 {
        let (app, replaces, icon, summary, body, actions, hints, timeout) = notify;
        let app = cut(app, MAX_SUMMARY_BYTES);
        let text = |name: &str, alternative: &str| {
            get::<String>(&hints, name)
                .or_else(|| get::<String>(&hints, alternative))
                .unwrap_or_default()
        };
        let flag = |name: &str| get::<bool>(&hints, name).unwrap_or(false);
        let entry = poster.entry(text("desktop-entry", "desktop_entry"), &app);
        let (chosen_icon, shared_icon) = match poster.icon(text("image-path", "image_path")) {
            IconChoice::Direct(name) if !name.is_empty() => (name, None),
            IconChoice::Shared { app, path } => (String::new(), Some((app, path))),
            _ => match poster.icon(icon) {
                IconChoice::Direct(name) => (name, None),
                IconChoice::Shared { app, path } => (String::new(), Some((app, path))),
                IconChoice::Dropped => (String::new(), None),
            },
        };
        let mut notification = Notification {
            id: 0,
            owner: Some(poster.clone()),
            poster: sender.map(ToOwned::to_owned),
            settings: poster.settings(&entry, &app),
            entry: entry.trim_end_matches(".desktop").to_owned(),
            app,
            summary: cut(summary, MAX_SUMMARY_BYTES),
            body: cut(body, MAX_BODY_BYTES),
            icon: chosen_icon,
            png: None,
            actions: actions_of(actions),
            default_action: cut(
                get(&hints, "default-action").unwrap_or_default(),
                MAX_ACTION_KEY_BYTES,
            ),
            critical: get::<u8>(&hints, "urgency") == Some(2),
            low: get::<u8>(&hints, "urgency") == Some(0),
            reply_placeholder: cut(
                get(&hints, "x-kde-reply-placeholder-text").unwrap_or_default(),
                MAX_SUMMARY_BYTES,
            ),
            transient: flag("transient"),
            resident: flag("resident"),
            timeout,
            time: jiff::Timestamp::now().as_microsecond(),
            picture: None,
        };
        let allowed = if notification.settings.is_empty() {
            alerts::Allowed::default()
        } else {
            alerts::allowed(&entry, &notification.app)
        };
        if !allowed.shown {
            // Taken, with an id as any, but kept from sight.
            let id = self.last_id.get() + 1;
            self.last_id.set(id);
            return id;
        }
        notification.fill_from_entry(&entry);
        let image_data =
            get::<Image>(&hints, "image-data").or_else(|| get::<Image>(&hints, "image_data"));

        self.take_in(&mut notification, replaces, poster);
        if let Some(image) = image_data {
            self.encode_image_data(notification.id, notification.time, image, shared_icon);
        } else if notification.png.is_none()
            && notification.picture.is_none()
            && let Some((app, path)) = shared_icon
        {
            self.load_shared_icon(notification.id, notification.time, app, path);
        }
        self.keep();
        let quiet = config::get::<groups::Toggles>().do_not_disturb && !notification.critical;
        if !quiet && (allowed.banners || notification.critical) {
            self.tell(Banner::Came(notification.id));
        }
        // A call's ring is its sound, played by whoever rings: it makes
        // none here, and buzzes all the same.
        let rings = notification.critical && text("category", "category") == "call.incoming";
        if !quiet && allowed.sound && (alerts::play(&hints, poster.allows_sound_file()) || rings) {
            self.buzz(&notification, rings);
        }
        self.changed();
        notification.id
    }

    fn buzz(self: &Rc<Self>, notification: &Notification, rings: bool) {
        let off = config::get::<groups::Notifications>()
            .apps_without_vibration
            .contains(&notification.settings);
        if off {
            return;
        }
        if notification.critical {
            let id = notification.id;
            let generation = self.urgent_generation.get().wrapping_add(1);
            self.urgent_generation.set(generation);
            self.urgent.set(Some((id, generation)));
            self.display.feel(Haptic::Urgent);
            if rings {
                let weak = Rc::downgrade(self);
                meridian_loop::spawn(async move {
                    loop {
                        meridian_loop::sleep(RING_BUZZ_EVERY).await;
                        let Some(notifications) = weak.upgrade() else {
                            return;
                        };
                        if notifications.urgent.get() != Some((id, generation)) {
                            return;
                        }
                        notifications.display.feel(Haptic::Urgent);
                    }
                });
            }
        } else {
            self.display.feel(Haptic::Notification);
        }
    }

    pub fn calm(&self, id: u32) {
        if self.urgent.get().is_some_and(|(active, _)| active == id) {
            self.urgent.set(None);
            self.display.stop_feeling();
        }
    }

    fn find(&self, id: u32) -> Option<Notification> {
        self.notifications
            .borrow()
            .iter()
            .find(|notification| notification.id == id)
            .cloned()
    }

    fn close(self: &Rc<Self>, id: u32, reason: Reason) {
        let removed = {
            let mut notifications = self.notifications_mut();
            let at = notifications
                .iter()
                .position(|notification| notification.id == id);
            at.map(|at| notifications.remove(at))
        };
        let Some(removed) = removed else {
            return;
        };
        forget_picture(&removed);
        self.calm(id);
        self.tell(Banner::Went(id));
        self.keep();
        self.changed();
        self.tell_poster(&removed, "NotificationClosed", &(id, reason as u32));
    }

    /// Closes the notifications whose ids are listed, leaving any newer ones
    /// untouched.
    pub fn clear_ids(self: &Rc<Self>, ids: &[u32]) {
        if ids.is_empty() {
            return;
        }
        let gone = take_matching_ids(&mut self.notifications_mut(), ids);
        if gone.is_empty() {
            return;
        }
        for notification in &gone {
            forget_picture(notification);
            self.calm(notification.id);
            self.tell(Banner::Went(notification.id));
        }
        self.keep();
        self.changed();
        for notification in &gone {
            let closed = (notification.id, Reason::Dismissed as u32);
            self.tell_poster(notification, "NotificationClosed", &closed);
        }
    }

    fn acted_on(self: &Rc<Self>, notification: &Notification) {
        if notification.resident {
            self.calm(notification.id);
            self.tell(Banner::Went(notification.id));
        } else {
            self.close(notification.id, Reason::Dismissed);
        }
    }

    /// Keeps the banners out of sight while the list is, which they would
    /// cover.
    pub fn hide_banners(&self, hidden: bool) {
        self.tell(Banner::Hidden(hidden));
    }

    /// Has `told` hear of each banner to show or let go.
    pub fn follow_banners(&self, told: impl Fn(Banner) + 'static) {
        self.banner_followers.borrow_mut().push(Box::new(told));
    }

    fn tell(&self, banner: Banner) {
        for told in self.banner_followers.borrow().iter() {
            told(banner);
        }
    }

    /// The notification `id`, while there is one.
    pub fn notice(&self, id: u32) -> Option<Notice> {
        self.find(id).as_ref().map(Notice::of)
    }

    /// Answers the notification `id` in place with `answer`, which closes
    /// it.
    pub fn reply(self: &Rc<Self>, id: u32, answer: &str) {
        if answer.trim().is_empty() {
            return;
        }
        let Some(notification) = self.find(id) else {
            return;
        };
        self.tell_poster(&notification, "NotificationReplied", &(id, answer));
        self.close(id, Reason::Dismissed);
    }

    /// The banner of the notification `id` stayed its while: one passing
    /// aside goes with it.
    pub fn expire(self: &Rc<Self>, id: u32) {
        if self
            .find(id)
            .is_some_and(|notification| notification.transient)
        {
            self.close(id, Reason::Expired);
        }
    }
}

fn eviction_ids(
    notifications: &[Notification],
    incoming_owner: Option<&Poster>,
    limit: usize,
) -> Vec<u32> {
    let over = notifications.len().saturating_sub(limit);
    if over == 0 {
        return Vec::new();
    }
    let same_owner = |notification: &Notification| {
        incoming_owner.is_some_and(|owner| notification.owner.as_ref() == Some(owner))
    };
    let mut ranked: Vec<(u8, usize, u32)> = notifications
        .iter()
        .enumerate()
        .map(|(index, notification)| {
            let tier = match (
                notification.critical,
                same_owner(notification),
                notification.low,
            ) {
                (false, true, true) => 0,
                (false, true, false) => 1,
                (false, false, true) => 2,
                (false, false, false) => 3,
                (true, true, _) => 4,
                (true, false, _) => 5,
            };
            (tier, index, notification.id)
        })
        .collect();
    if limit > 0 {
        ranked.pop();
    }
    ranked.sort_by_key(|&(tier, index, _)| (tier, index));
    ranked.into_iter().take(over).map(|(_, _, id)| id).collect()
}

fn clear_poster(notifications: &mut [Notification], name: &str) {
    for notification in notifications {
        if notification.poster.as_deref() == Some(name) {
            notification.poster = None;
        }
    }
}

fn strip_button_prefix(action: &str) -> Option<&str> {
    let rest = action.strip_prefix("btn:")?;
    let (index, tail) = rest.split_once(':')?;
    (!index.is_empty() && index.bytes().all(|byte| byte.is_ascii_digit())).then_some(tail)
}

fn app_action_name(action: &str) -> Option<&str> {
    if action == "default" || action == INLINE_REPLY {
        return None;
    }
    let stripped = strip_button_prefix(action).unwrap_or(action);
    let name = stripped.strip_prefix("app.").unwrap_or(stripped);
    (!name.is_empty() && name != "default" && name != INLINE_REPLY).then_some(name)
}

fn fallback_entry_or_app(notification: &Notification) -> Option<Activated> {
    if !notification.entry.is_empty() {
        Some(Activated::Entry(notification.entry.clone()))
    } else if !notification.app.is_empty() {
        Some(Activated::App(notification.app.clone()))
    } else {
        None
    }
}

fn resolve_activation(notification: &Notification, action: &str) -> Activation {
    if action == "default" {
        if notification.poster.is_some() && notification.offers(action) {
            return Activation::Poster;
        }
        if !notification.entry.is_empty()
            && let Some(name) = app_action_name(&notification.default_action)
        {
            return Activation::Fallback(Some(Activated::EntryAction {
                entry: notification.entry.clone(),
                action: name.to_owned(),
            }));
        }
        return Activation::Fallback(fallback_entry_or_app(notification));
    }
    if notification.poster.is_some() {
        return Activation::Poster;
    }
    if notification.entry.is_empty() {
        return Activation::Fallback(None);
    }
    let activated = match app_action_name(action) {
        Some(name) => Activated::EntryAction {
            entry: notification.entry.clone(),
            action: name.to_owned(),
        },
        None => Activated::Entry(notification.entry.clone()),
    };
    Activation::Fallback(Some(activated))
}

fn quiet_hours() -> (Rc<Schedule>, config::Following) {
    let hours: Hours = Box::new(|| {
        let settings = config::get::<groups::Notifications>();
        settings
            .do_not_disturb_scheduled
            .then_some((settings.do_not_disturb_from, settings.do_not_disturb_until))
    });
    let schedule = Schedule::watch(hours, move |quiet| {
        config::change(move |toggles: &mut groups::Toggles| toggles.do_not_disturb = quiet);
    });
    let weak = Rc::downgrade(&schedule);
    let following = config::follow::<groups::Notifications>(move |_| {
        if let Some(schedule) = weak.upgrade() {
            schedule.look();
        }
    });
    (schedule, following)
}

fn actions_of(actions: Vec<String>) -> Vec<(String, String)> {
    let mut kept: Vec<(String, String)> = Vec::new();
    let mut others = 0;
    let mut actions = actions.into_iter();
    while let (Some(key), Some(label)) = (actions.next(), actions.next()) {
        if key.len() > MAX_ACTION_KEY_BYTES {
            continue;
        }
        if key == "default" || key == INLINE_REPLY {
            if kept.iter().any(|(held, _)| *held == key) {
                continue;
            }
        } else if others == MAX_ACTIONS {
            continue;
        } else {
            others += 1;
        }
        kept.push((key, cut(label, MAX_SUMMARY_BYTES)));
    }
    kept
}

pub(crate) fn cut(mut text: String, most: usize) -> String {
    text.truncate(text.floor_char_boundary(most));
    text
}

pub fn ago(time: i64) -> String {
    let minutes = (jiff::Timestamp::now().as_microsecond() - time) / 60_000_000;
    match minutes {
        ..1 => tr!("now"),
        1..60 => tr!("minutes-min", minutes = &minutes.to_string()),
        60..1440 => tr!("hours-h", hours = &(minutes / 60).to_string()),
        _ => jiff::Timestamp::from_microsecond(time)
            .map(|then| {
                let day = then.to_zoned_datetime(jiff::tz::TimeZone::system()).date();
                meridian_time::date(day, meridian_time::Written::ShortDayMonth)
            })
            .unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests;
