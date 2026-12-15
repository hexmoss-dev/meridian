//! Live `UDisks2` external volume watcher for the shell dock and plug-in
//! sounds, delegating discovery, classification, and safe removal to
//! [`meridian_drives`].

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use futures_util::StreamExt;
use meridian_drives::{UDISKS_ROOT, UDISKS_SERVICE, Volume};
use meridian_loop::bus::{self, Objects};

type Changed = Rc<dyn Fn(&Objects, &Objects)>;

/// `UDisks2`'s objects, followed for as long as this is kept.
pub struct Drives {
    objects: RefCell<Objects>,
    followers: RefCell<Vec<(u64, Changed)>>,
    next: Cell<u64>,
    following: RefCell<Option<meridian_loop::Task>>,
}

impl Drives {
    pub fn follow() -> Rc<Self> {
        let drives = Rc::new(Self {
            objects: RefCell::default(),
            followers: RefCell::default(),
            next: Cell::new(0),
            following: RefCell::default(),
        });
        let weak = Rc::downgrade(&drives);
        let following = meridian_loop::Task::start(async move {
            let watched = match bus::system().await {
                Ok(system) => bus::watch_objects(&system, UDISKS_SERVICE, UDISKS_ROOT, true).await,
                Err(error) => Err(error),
            };
            let mut changes = match watched {
                Ok(changes) => Box::pin(changes),
                Err(error) => {
                    tracing::warn!("drives are not followed: {error}");
                    return;
                }
            };
            while let Some(now) = changes.next().await {
                let Some(drives) = weak.upgrade() else {
                    return;
                };
                let before = drives.objects.replace(now.clone());
                let followers: Vec<Changed> = (drives.followers.borrow().iter())
                    .map(|(_, changed)| Rc::clone(changed))
                    .collect();
                for changed in followers {
                    changed(&before, &now);
                }
            }
        });
        drives.following.replace(Some(following));
        drives
    }

    /// Runs `changed` with the objects as they were and as they are, each
    /// time they change, until disconnected by what this gives.
    pub fn connect(&self, changed: impl Fn(&Objects, &Objects) + 'static) -> u64 {
        let id = self.next.get();
        self.next.set(id + 1);
        self.followers.borrow_mut().push((id, Rc::new(changed)));
        id
    }

    pub fn disconnect(&self, id: u64) {
        self.followers
            .borrow_mut()
            .retain(|(known, _)| *known != id);
    }

    /// External and removable volumes currently reported by `UDisks2`,
    /// including mounted, unmounted, and locked encrypted volumes.
    pub fn volumes(&self) -> Vec<Volume> {
        meridian_drives::external_volumes_in(&self.objects.borrow())
    }

    /// Finds the external volume whose `UDisks2` block object path is `key`.
    pub fn find(&self, key: &str) -> Option<Volume> {
        self.volumes()
            .into_iter()
            .find(|volume| volume.object_path.as_str() == key)
    }

    /// Clones the latest `UDisks2` managed-objects snapshot.
    pub fn objects_snapshot(&self) -> Objects {
        self.objects.borrow().clone()
    }

    /// Whether another mounted filesystem or unlocked encrypted container
    /// remains active on `volume`'s physical drive.
    pub fn has_active_siblings(&self, volume: &Volume) -> bool {
        volume.drive.as_ref().is_some_and(|drive| {
            meridian_drives::has_active_siblings(
                &self.objects.borrow(),
                drive,
                &volume.object_path,
                volume.encrypted.as_ref(),
            )
        })
    }
}
