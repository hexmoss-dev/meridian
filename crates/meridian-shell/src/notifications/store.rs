use std::{fs, path::PathBuf, rc::Rc};

use zbus::zvariant::{self, Endian, serialized::Context};

use super::{Notification, Notifications};

pub(super) type Kept = (
    u32,
    String,
    String,
    String,
    String,
    String,
    Vec<u8>,
    i64,
    bool,
);

fn kept_path() -> PathBuf {
    meridian_dirs::state_home()
        .join("meridian")
        .join("notifications")
}

pub(super) fn encode_kept(kept: &[Kept]) -> Vec<u8> {
    let context = Context::new_dbus(Endian::Little, 0);
    zvariant::to_bytes(context, &kept)
        .map(|bytes| bytes.to_vec())
        .unwrap_or_default()
}

pub(super) fn decode_kept(bytes: &[u8]) -> Option<Vec<Kept>> {
    let context = Context::new_dbus(Endian::Little, 0);
    let data = zvariant::serialized::Data::new(bytes, context);
    data.deserialize::<Vec<Kept>>().ok().map(|(kept, _)| kept)
}

pub(super) fn take_matching_ids(
    notifications: &mut Vec<Notification>,
    ids: &[u32],
) -> Vec<Notification> {
    let mut gone = Vec::new();
    let mut kept = Vec::with_capacity(notifications.len());
    for notification in notifications.drain(..) {
        if ids.contains(&notification.id) {
            gone.push(notification);
        } else {
            kept.push(notification);
        }
    }
    *notifications = kept;
    gone
}

pub(super) fn by_app(notifications: &[Notification]) -> Vec<(String, Vec<Notification>)> {
    let mut groups: Vec<(String, Vec<Notification>)> = Vec::new();
    for notification in notifications
        .iter()
        .rev()
        .filter(|notification| !notification.transient)
    {
        match groups.iter_mut().find(|(app, _)| *app == notification.app) {
            Some((_, group)) => group.push(notification.clone()),
            None => groups.push((notification.app.clone(), vec![notification.clone()])),
        }
    }
    groups
}

impl Notifications {
    pub(super) fn keep(self: &Rc<Self>) {
        self.stale.set(true);
        if self.writing.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        meridian_loop::spawn(async move {
            loop {
                let Some(notifications) = weak.upgrade() else {
                    return;
                };
                if !notifications.stale.replace(false) {
                    notifications.writing.set(false);
                    return;
                }
                let kept = encode_kept(&notifications.kept());
                drop(notifications);
                let path = kept_path();
                let written = meridian_loop::off_thread(move || {
                    meridian_files::write_whole(
                        &path,
                        &kept,
                        meridian_files::WriteOptions::PRIVATE_SYNCED,
                    )
                    .map_err(|error| format!("{}: {error}", path.display()))
                })
                .await;
                if let Ok(Err(error)) = written {
                    tracing::warn!("the notifications were not kept in {error}");
                }
            }
        });
    }

    fn kept(&self) -> Vec<Kept> {
        self.notifications
            .borrow()
            .iter()
            .filter(|notification| !notification.transient)
            .map(|notification| {
                (
                    notification.id,
                    notification.app.clone(),
                    notification.settings.clone(),
                    notification.summary.clone(),
                    notification.body.clone(),
                    notification.icon.clone(),
                    notification.png.clone().unwrap_or_default(),
                    notification.time,
                    notification.low,
                )
            })
            .collect()
    }

    pub(super) fn restore(self: &Rc<Self>) {
        let Ok(data) = fs::read(kept_path()) else {
            return;
        };
        let Some(kept) = decode_kept(&data) else {
            return;
        };
        let restored: Vec<Notification> = kept
            .into_iter()
            .map(
                |(id, app, settings, summary, body, icon, image, time, low)| {
                    let png = (!image.is_empty()).then_some(image);
                    Notification {
                        id,
                        owner: None,
                        poster: None,
                        app,
                        entry: String::new(),
                        settings,
                        summary,
                        body,
                        icon,
                        png,
                        actions: Vec::new(),
                        default_action: String::new(),
                        critical: false,
                        low,
                        transient: false,
                        resident: false,
                        timeout: 0,
                        reply_placeholder: String::new(),
                        time,
                        picture: None,
                    }
                },
            )
            .collect();
        self.last_id.set(
            restored
                .iter()
                .map(|notification| notification.id)
                .max()
                .unwrap_or(0),
        );
        let pictures: Vec<(u32, i64, Vec<u8>)> = restored
            .iter()
            .filter_map(|notification| {
                notification
                    .png
                    .as_ref()
                    .map(|png| (notification.id, notification.time, png.clone()))
            })
            .collect();
        *self.notifications_mut() = restored;
        for (id, time, png) in pictures {
            self.stage_png(id, time, png);
        }
        self.changed();
    }
}
