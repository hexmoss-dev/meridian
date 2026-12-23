//! External and removable drives in the dock before the Trash: mounted
//! volumes appear at full strength and open directly, unmounted volumes appear
//! dimmed and mount on click, and locked encrypted volumes open a passphrase
//! prompt to unlock and mount.

mod actions;
mod presentation;
mod prompts;
mod state;

use meridian_drives::Volume;
#[cfg(test)]
use meridian_drives::{DriveError, LockOutcome, RemoveOutcome, VolumeState};
#[cfg(test)]
use meridian_locale::tr;

pub(super) use self::presentation::{DeviceMenuEntry, keys, menu_entries, shown};
pub(super) use self::state::{
    BusyDevices, DeviceMessage, DevicePrompts, DeviceWatch, PendingRemovals, watch,
};
#[cfg(test)]
use self::{
    actions::{ClickAction, click_action_for, click_action_for_mtp, dispatch_mtp_click},
    presentation::{
        FALLBACK_LOCK_BADGE, drive_icon_names, menu_entries_for, menu_entries_for_mtp,
        mtp_icon_names, shown_for, shown_for_mtp, shown_for_with_encrypted_icon,
    },
    prompts::{
        DriveEffect, UnlockEffect, active_transfers_question, lock_effect, mtp_unmount_effect,
        remove_effect, unlock_effect, unlock_question,
    },
    state::{
        BusyAction, DeviceOp, PendingDecision, PendingReason, PendingRemoval, PendingRequest,
        PendingTarget,
    },
};
use crate::{Shell, mtp::MtpDevice};
#[cfg(test)]
use crate::{
    apps::Face,
    mtp::{MtpError, MtpState},
    question::{Answer, Question, Typed},
    transfers::{Transfer, TransferKey, TransferState},
};

/// Prefix before a volume's `UDisks2` block object path in its dock item key.
pub(super) const DEVICE_KEY: &str = "device:";
const MTP_KEY_PREFIX: &str = "mtp:";
pub(super) const MTP_DEVICE_KEY: &str = "device:mtp:";

fn volume_of(shell: &Shell, key: &str) -> Option<Volume> {
    shell.drives.find(key.strip_prefix(DEVICE_KEY)?)
}

fn mtp_busy_path(id: &str) -> String {
    format!("{MTP_KEY_PREFIX}{id}")
}

fn mtp_of(shell: &Shell, key: &str) -> Option<MtpDevice> {
    shell.mtp.find(key.strip_prefix(MTP_DEVICE_KEY)?)
}

fn mtp_by_busy_path(shell: &Shell, path: &str) -> Option<MtpDevice> {
    shell.mtp.find(path.strip_prefix(MTP_KEY_PREFIX)?)
}

#[cfg(test)]
mod tests;
