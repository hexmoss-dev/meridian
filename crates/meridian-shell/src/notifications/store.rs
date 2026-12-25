use std::{
    cell::Cell,
    fs::OpenOptions,
    io::{self, Read as _},
    os::unix::fs::OpenOptionsExt as _,
    path::{Path, PathBuf},
    rc::Rc,
};

use zbus::zvariant::{self, Endian, serialized::Context};

use super::{MAX_KEPT, Notification, Notifications};

/// Caps the persisted notification store read at startup: 100 kept
/// notifications with 256 px PNG thumbnails and 64 KiB bodies fit within
/// 16 MiB while blocking corrupt or oversized files.
const MAX_STORE_BYTES: u64 = 16 * 1024 * 1024;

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
    if bytes.len() as u64 > MAX_STORE_BYTES {
        return None;
    }
    let context = Context::new_dbus(Endian::Little, 0);
    let data = zvariant::serialized::Data::new(bytes, context);
    let (mut kept, _) = data.deserialize::<Vec<Kept>>().ok()?;
    if kept.len() > MAX_KEPT {
        let excess = kept.len() - MAX_KEPT;
        kept.drain(..excess);
    }
    Some(kept)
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

fn read_kept_bytes(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    // O_NONBLOCK prevents FIFOs from blocking a worker thread in open(2).
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NONBLOCK.bits().cast_signed())
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "notification store is not a regular file",
        ));
    }
    if metadata.len() > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "notification store exceeds size limit",
        ));
    }
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "notification store exceeds size limit",
        ));
    }
    Ok(bytes)
}

fn load_kept(path: &Path, limit: u64) -> Option<Vec<Kept>> {
    let data = match read_kept_bytes(path, limit) {
        Ok(data) => data,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return None,
        Err(error) => {
            tracing::warn!(
                "kept notifications were not read from {}: {error}",
                path.display()
            );
            return None;
        }
    };
    decode_kept(&data)
}

fn notification_from_kept(
    (id, app, settings, summary, body, icon, image, time, low): Kept,
) -> Notification {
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
}

fn merge_restored(
    live: &mut Vec<Notification>,
    last_id: &Cell<u32>,
    mut restored: Vec<Notification>,
) -> Vec<Notification> {
    let restored_max = restored
        .iter()
        .map(|notification| notification.id)
        .max()
        .unwrap_or(0);
    let mut next_id = last_id.get().max(restored_max);
    let keep_restored = MAX_KEPT.saturating_sub(live.len());
    if restored.len() > keep_restored {
        let excess = restored.len() - keep_restored;
        restored.drain(..excess);
    }
    if !live.is_empty() {
        for item in &mut restored {
            if live.iter().any(|existing| existing.id == item.id) {
                next_id = next_id.saturating_add(1);
                item.id = next_id;
            }
        }
    }
    last_id.set(next_id);
    let mut merged = Vec::with_capacity(restored.len() + live.len());
    merged.extend(restored.iter().cloned());
    merged.append(live);
    *live = merged;
    restored
}

fn spawn_restore(path: PathBuf, apply: impl FnOnce(Vec<Kept>) + 'static) {
    meridian_loop::spawn(async move {
        let Ok(Some(kept)) =
            meridian_loop::off_thread(move || load_kept(&path, MAX_STORE_BYTES)).await
        else {
            return;
        };
        apply(kept);
    });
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
        let weak = Rc::downgrade(self);
        spawn_restore(kept_path(), move |kept| {
            if let Some(notifications) = weak.upgrade() {
                notifications.apply_restored(kept);
            }
        });
    }

    fn apply_restored(self: &Rc<Self>, kept: Vec<Kept>) {
        let restored: Vec<Notification> = kept.into_iter().map(notification_from_kept).collect();
        if restored.is_empty() {
            return;
        }
        let had_live = !self.notifications.borrow().is_empty();
        let kept_restored = merge_restored(&mut self.notifications_mut(), &self.last_id, restored);
        if kept_restored.is_empty() {
            return;
        }
        for notification in &kept_restored {
            if let Some(png) = notification.png.as_ref() {
                self.stage_png(notification.id, notification.time, png.clone());
            }
        }
        if had_live {
            self.keep();
        }
        self.changed();
    }
}

#[cfg(test)]
mod tests;
