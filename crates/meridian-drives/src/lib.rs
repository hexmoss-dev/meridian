//! Shared `UDisks2` external and internal volume discovery, classification,
//! mounting, safe removal, and `/proc` busy-holder inspection.

mod classify;
mod ops;

use std::path::{Path, PathBuf};

use zbus::zvariant::OwnedObjectPath;

pub use self::{
    classify::{
        external_volumes_in, has_active_siblings, internal_volumes_in, is_external_drive,
        is_system_mount, pick_mount_point, removable_drives_in,
    },
    ops::{
        holders, holders_of, lock, lock_with, mount, remove, remove_with, sync, unlock,
        unlock_and_mount,
    },
};

pub const UDISKS_SERVICE: &str = "org.freedesktop.UDisks2";
pub const UDISKS_ROOT: &str = "/org/freedesktop/UDisks2";
pub const BLOCK_IFACE: &str = "org.freedesktop.UDisks2.Block";
pub const FILESYSTEM_IFACE: &str = "org.freedesktop.UDisks2.Filesystem";
pub const DRIVE_IFACE: &str = "org.freedesktop.UDisks2.Drive";
pub const ENCRYPTED_IFACE: &str = "org.freedesktop.UDisks2.Encrypted";
pub const PARTITION_IFACE: &str = "org.freedesktop.UDisks2.Partition";
pub const DEVICE_BUSY_ERROR: &str = "org.freedesktop.UDisks2.Error.DeviceBusy";
pub const CANCELLED_ERROR: &str = "org.freedesktop.UDisks2.Error.Cancelled";
pub const NOT_AUTHORIZED_ERROR: &str = "org.freedesktop.UDisks2.Error.NotAuthorized";
pub const NOT_AUTHORIZED_CAN_OBTAIN_ERROR: &str =
    "org.freedesktop.UDisks2.Error.NotAuthorizedCanObtain";
pub const NOT_AUTHORIZED_DISMISSED_ERROR: &str =
    "org.freedesktop.UDisks2.Error.NotAuthorizedDismissed";
pub const ALREADY_MOUNTED_ERROR: &str = "org.freedesktop.UDisks2.Error.AlreadyMounted";
pub const NOT_MOUNTED_ERROR: &str = "org.freedesktop.UDisks2.Error.NotMounted";
pub const FAILED_ERROR: &str = "org.freedesktop.UDisks2.Error.Failed";

/// Mount and unlock state of a discovered volume.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VolumeState {
    Mounted {
        mount_point: PathBuf,
        mount_points: Vec<PathBuf>,
    },
    Unmounted,
    Locked,
}

/// A discovered `UDisks2` volume (filesystem or locked encrypted container).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Volume {
    /// `UDisks2` object path of this block device (filesystem or locked encrypted block).
    pub object_path: OwnedObjectPath,
    /// Decoded block device node path (for example `/dev/sdb1`).
    pub device: PathBuf,
    pub uuid: String,
    pub label: String,
    pub fs_type: String,
    pub size: u64,
    pub name: String,
    pub icon: String,
    pub state: VolumeState,
    /// Backing `UDisks2.Drive` object path, resolved through `CryptoBackingDevice` when encrypted.
    pub drive: Option<OwnedObjectPath>,
    /// Backing `UDisks2.Encrypted` object path for unlocked or locked encrypted volumes.
    pub encrypted: Option<OwnedObjectPath>,
    pub removable: bool,
    pub ejectable: bool,
    pub can_power_off: bool,
    pub read_only: bool,
}

impl Volume {
    /// Primary user-facing mount point, if currently mounted.
    pub fn mount_point(&self) -> Option<&Path> {
        match &self.state {
            VolumeState::Mounted { mount_point, .. } => Some(mount_point.as_path()),
            VolumeState::Unmounted | VolumeState::Locked => None,
        }
    }

    /// All active mount points of the volume, empty when unmounted or locked.
    pub fn mount_points(&self) -> &[PathBuf] {
        match &self.state {
            VolumeState::Mounted { mount_points, .. } => mount_points.as_slice(),
            VolumeState::Unmounted | VolumeState::Locked => &[],
        }
    }

    /// Whether the volume currently has at least one active mount point.
    pub fn is_mounted(&self) -> bool {
        matches!(self.state, VolumeState::Mounted { .. })
    }

    /// Whether the volume is a locked encrypted container.
    pub fn is_locked(&self) -> bool {
        matches!(self.state, VolumeState::Locked)
    }

    /// Whether the volume is an unlocked encrypted volume that can be locked.
    pub fn is_unlocked_encrypted(&self) -> bool {
        self.encrypted.is_some() && !self.is_locked()
    }

    /// Whether the underlying drive supports `Drive.Eject` or `Drive.PowerOff`.
    pub fn can_safely_remove(&self) -> bool {
        self.ejectable || self.can_power_off
    }
}

/// Stage reported while a safe-removal or lock operation runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpPhase {
    /// Flushing dirty kernel buffers to the device before unmounting.
    Syncing,
    /// Detaching mounted filesystems via `UDisks2.Filesystem.Unmount`.
    Unmounting,
    /// Locking the backing encrypted container via `UDisks2.Encrypted.Lock`.
    Locking,
    /// Ejecting or powering off the physical drive.
    Ejecting,
}

/// Outcome of a safe-removal operation on a [`Volume`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoveOutcome {
    /// Unmounted (and locked if encrypted) and ejected or powered off the drive.
    Ejected,
    /// Unmounted (and locked if encrypted); the drive has no eject or power-off capability.
    Unmounted,
    /// Unmounted (and locked if encrypted), while sibling partitions on the same drive stay active.
    UnmountedSiblingsRemain,
}

/// Outcome of locking an encrypted [`Volume`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockOutcome {
    /// Unmounted (if mounted) and locked the encrypted container; the drive stays connected.
    Locked,
    /// The encrypted container was already locked.
    AlreadyLocked,
}

/// Outcome of unlocking an encrypted [`Volume`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnlockOutcome {
    /// Unlocked the encrypted container, yielding its cleartext block object path.
    Unlocked(OwnedObjectPath),
    /// The encrypted container was already unlocked, yielding its cleartext block object path.
    AlreadyUnlocked(OwnedObjectPath),
}

impl UnlockOutcome {
    /// `UDisks2` object path of the unlocked cleartext block device.
    #[must_use]
    pub fn cleartext_path(&self) -> &OwnedObjectPath {
        match self {
            Self::Unlocked(path) | Self::AlreadyUnlocked(path) => path,
        }
    }
}

/// Errors returned by `UDisks2` mount, unlock, lock, and safe-removal operations.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DriveError {
    #[error("volume is in use by running processes")]
    Busy(Vec<u32>),
    #[error("volume is locked and must be unlocked before mounting")]
    Locked,
    #[error("volume is not an encrypted container")]
    NotEncrypted,
    #[error("incorrect passphrase")]
    WrongPassphrase,
    #[error("operation was canceled")]
    Canceled,
    #[error("authorization failed: {0}")]
    NotAuthorized(String),
    #[error("UDisks2 call failed: {0}")]
    Call(String),
}
