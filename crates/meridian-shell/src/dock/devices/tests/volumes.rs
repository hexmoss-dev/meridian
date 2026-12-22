use std::path::PathBuf;

use zbus::zvariant::OwnedObjectPath;

use super::super::*;
use super::sample_volume;

#[test]
fn shown_dims_unmounted_and_locked_drives_and_keeps_mounted_bright() {
    let mounted = sample_volume(
        VolumeState::Mounted {
            mount_point: PathBuf::from("/run/media/alice/USB"),
            mount_points: vec![PathBuf::from("/run/media/alice/USB")],
        },
        true,
    );
    let unmounted = sample_volume(VolumeState::Unmounted, true);
    let locked = sample_volume(VolumeState::Locked, true);

    assert!(!shown_for(&mounted, None).dimmed);
    assert!(shown_for(&unmounted, None).dimmed);
    assert!(shown_for(&locked, None).dimmed);
}

#[test]
fn shown_displays_spinner_across_all_active_drive_operations() {
    let locked = sample_volume(VolumeState::Locked, true);
    let unmounted = sample_volume(VolumeState::Unmounted, true);

    let idle = shown_for_with_encrypted_icon(&locked, false, None);
    assert!(!idle.spinning);
    assert!(idle.badge.is_some());

    let unlocking = shown_for_with_encrypted_icon(&locked, false, Some(DeviceOp::Unlocking));
    assert!(unlocking.spinning);
    assert!(unlocking.badge.is_none());

    let mounting = shown_for_with_encrypted_icon(&unmounted, true, Some(DeviceOp::Mounting));
    assert!(mounting.spinning);
    assert!(mounting.dimmed);

    let waiting =
        shown_for_with_encrypted_icon(&unmounted, true, Some(DeviceOp::WaitingForTransfers));
    assert!(waiting.spinning);
    assert!(!waiting.dimmed);
    assert_eq!(
        waiting.name,
        tr!("drive-waiting-for-transfers", drive = "USB")
    );

    let syncing = shown_for_with_encrypted_icon(&unmounted, true, Some(DeviceOp::Syncing));
    assert!(syncing.spinning);
    assert!(!syncing.dimmed);
    assert_eq!(syncing.name, tr!("drive-syncing", drive = "USB"));

    let locking = shown_for_with_encrypted_icon(&unmounted, true, Some(DeviceOp::Locking));
    assert!(locking.spinning);
    assert!(!locking.dimmed);
    assert_eq!(locking.name, tr!("drive-locking", drive = "USB"));

    let ejecting = shown_for_with_encrypted_icon(&unmounted, true, Some(DeviceOp::Ejecting));
    assert!(ejecting.spinning);
    assert!(!ejecting.dimmed);
    assert_eq!(ejecting.name, tr!("drive-ejecting", drive = "USB"));
}

#[test]
fn busy_devices_blocks_duplicate_operations_and_transitions_cleanly() {
    let mut busy = BusyDevices::default();
    let path = "/org/freedesktop/UDisks2/block_devices/sdb1";

    let token = busy.start(path, DeviceOp::Mounting).expect("starts op");
    assert!(busy.start(path, DeviceOp::Mounting).is_none());
    assert!(busy.start(path, DeviceOp::Ejecting).is_none());
    assert_eq!(busy.op(path), Some(DeviceOp::Mounting));
    assert!(busy.is_busy(path));

    // A stale token does not clear the active operation.
    busy.apply(path.to_owned(), token.wrapping_add(1), None);
    assert_eq!(busy.op(path), Some(DeviceOp::Mounting));

    busy.apply(path.to_owned(), token, None);
    assert_eq!(busy.op(path), None);
    assert!(!busy.is_busy(path));
    assert!(busy.start(path, DeviceOp::Unlocking).is_some());
}

#[test]
fn unplug_prunes_busy_devices_and_dismisses_busy_prompts() {
    use std::{cell::Cell, rc::Rc};

    let volume = sample_volume(VolumeState::Unmounted, true);
    let path = volume.object_path.as_str().to_owned();

    // Busy state is pruned on unplug so replugging on the same path starts clean,
    // and the stale op completion does not clear the replugged drive's new op.
    let mut busy = BusyDevices::default();
    let stale_token = busy.start(&path, DeviceOp::Mounting).expect("first op");
    assert!(busy.is_busy(&path));
    assert_eq!(busy.prune(&[], &[]), vec![path.clone()]);
    assert!(!busy.is_busy(&path));

    let fresh_token = busy.start(&path, DeviceOp::Mounting).expect("replugged op");
    assert_ne!(stale_token, fresh_token);
    busy.apply(path.clone(), stale_token, None);
    assert_eq!(busy.op(&path), Some(DeviceOp::Mounting));
    busy.apply(path.clone(), fresh_token, None);
    assert!(!busy.is_busy(&path));

    // Force-eject / force-lock prompts are dismissed when the drive unplugs.
    let mut questions = crate::question::TestQuestions::new();
    let mut prompts = DevicePrompts::default();
    let dismissed = Rc::new(Cell::new(false));
    let dismissed_cb = Rc::clone(&dismissed);
    let asked = questions.ask(
        Question {
            heading: "Drive is in use".to_owned(),
            body: "Apps still have files open".to_owned(),
            answer: "Eject Anyway".to_owned(),
            kind: Answer::Destructive,
            answer_by_default: false,
            typed: Typed::Nothing,
        },
        move || dismissed_cb.set(true),
    );
    prompts.insert_busy(path.clone(), asked, true);
    assert_eq!(questions.count(), 1);

    // Present volume keeps the prompt open.
    prompts.prune(&[volume], &[]);
    questions.settle();
    assert_eq!(questions.count(), 1);
    assert!(!dismissed.get());

    // Unplugging removes the volume and dismisses the prompt cleanly.
    prompts.prune(&[], &[]);
    questions.settle();
    assert_eq!(questions.count(), 0);
    assert!(dismissed.get());

    // A late BusyPromptOpened arriving after unplug is dismissed immediately.
    let late_dismissed = Rc::new(Cell::new(false));
    let late_cb = Rc::clone(&late_dismissed);
    let late = questions.ask(
        Question {
            heading: "Drive is in use".to_owned(),
            body: "Apps still have files open".to_owned(),
            answer: "Lock Anyway".to_owned(),
            kind: Answer::Destructive,
            answer_by_default: false,
            typed: Typed::Nothing,
        },
        move || late_cb.set(true),
    );
    prompts.insert_busy(path, late, false);
    questions.settle();
    assert_eq!(questions.count(), 0);
    assert!(late_dismissed.get());
}

#[test]
fn locked_drive_click_requests_unlock_modal_and_ignores_clicks_while_busy() {
    let locked = sample_volume(VolumeState::Locked, true);
    assert_eq!(click_action_for(&locked, false), ClickAction::PromptUnlock);
    assert_eq!(click_action_for(&locked, true), ClickAction::IgnoreBusy);

    let question = unlock_question(&locked);
    assert_eq!(question.typed, Typed::Password);
    assert!(question.answer_by_default);
    assert_eq!(question.kind, Answer::Suggested);
    assert!(question.heading.contains("USB"));
    assert!(question.body.contains("USB"));

    let unmounted = sample_volume(VolumeState::Unmounted, true);
    assert_eq!(
        click_action_for(&unmounted, false),
        ClickAction::MountAndOpen
    );
    assert_eq!(click_action_for(&unmounted, true), ClickAction::IgnoreBusy);
}

#[test]
fn unlock_effect_retries_inline_on_wrong_passphrase_and_opens_on_success() {
    assert_eq!(
        unlock_effect("Vault", Ok(PathBuf::from("/run/media/alice/Vault"))),
        UnlockEffect::OpenPath(PathBuf::from("/run/media/alice/Vault"))
    );
    assert_eq!(
        unlock_effect("Vault", Err(DriveError::WrongPassphrase)),
        UnlockEffect::RetryInline(tr!("incorrect-passphrase"))
    );
    assert_eq!(
        unlock_effect("Vault", Err(DriveError::Canceled)),
        UnlockEffect::Close
    );
    assert_eq!(
        unlock_effect("Vault", Err(DriveError::Call("io error".to_owned()))),
        UnlockEffect::NotifyError {
            summary: tr!("drive-was-not-unlocked", drive = "Vault"),
            body: DriveError::Call("io error".to_owned()).to_string(),
        }
    );
}

#[test]
fn lock_effect_dispatches_notification_on_locked_and_prompts_force_when_busy() {
    assert_eq!(
        lock_effect("Vault", Ok(LockOutcome::Locked), false, 0),
        DriveEffect::Notify {
            replaces: 0,
            summary: tr!("drive-locked", drive = "Vault"),
            body: String::new(),
        }
    );
    assert_eq!(
        lock_effect("Vault", Ok(LockOutcome::Locked), false, 9),
        DriveEffect::Notify {
            replaces: 9,
            summary: tr!("drive-locked", drive = "Vault"),
            body: String::new(),
        }
    );
    assert_eq!(
        lock_effect("Vault", Ok(LockOutcome::AlreadyLocked), false, 0),
        DriveEffect::None
    );
    assert_eq!(
        lock_effect("Vault", Ok(LockOutcome::AlreadyLocked), false, 7),
        DriveEffect::CloseNotice(7)
    );
    assert_eq!(
        lock_effect("Vault", Err(DriveError::Busy(vec![42])), false, 5),
        DriveEffect::AskForce {
            close_notice: 5,
            pids: vec![42],
        }
    );
    assert_eq!(
        lock_effect("Vault", Err(DriveError::Busy(vec![42])), true, 0),
        DriveEffect::Notify {
            replaces: 0,
            summary: tr!("drive-was-not-locked", drive = "Vault"),
            body: tr!("apps-still-use-it"),
        }
    );
}

#[test]
fn menu_actions_match_mounted_unmounted_locked_and_sibling_states() {
    let mounted = sample_volume(
        VolumeState::Mounted {
            mount_point: PathBuf::from("/run/media/alice/USB"),
            mount_points: vec![PathBuf::from("/run/media/alice/USB")],
        },
        true,
    );
    assert_eq!(
        menu_entries_for(&mounted, false),
        vec![DeviceMenuEntry::Open, DeviceMenuEntry::Eject]
    );
    assert_eq!(
        menu_entries_for(&mounted, true),
        vec![DeviceMenuEntry::Open, DeviceMenuEntry::Unmount]
    );

    let unmounted = sample_volume(VolumeState::Unmounted, true);
    assert_eq!(
        menu_entries_for(&unmounted, false),
        vec![DeviceMenuEntry::Mount, DeviceMenuEntry::Eject]
    );
    assert_eq!(
        menu_entries_for(&unmounted, true),
        vec![DeviceMenuEntry::Mount]
    );

    let locked = sample_volume(VolumeState::Locked, true);
    assert_eq!(
        menu_entries_for(&locked, false),
        vec![DeviceMenuEntry::Unlock, DeviceMenuEntry::Eject]
    );
    assert_eq!(
        menu_entries_for(&locked, true),
        vec![DeviceMenuEntry::Unlock]
    );

    let no_power_off = sample_volume(VolumeState::Unmounted, false);
    assert_eq!(
        menu_entries_for(&no_power_off, false),
        vec![DeviceMenuEntry::Mount]
    );
}

#[test]
fn menu_actions_offer_lock_for_unlocked_encrypted_volumes_only() {
    let enc_path =
        OwnedObjectPath::try_from("/org/freedesktop/UDisks2/block_devices/sdb1".to_owned())
            .unwrap();

    let mut mounted_luks = sample_volume(
        VolumeState::Mounted {
            mount_point: PathBuf::from("/run/media/alice/Vault"),
            mount_points: vec![PathBuf::from("/run/media/alice/Vault")],
        },
        true,
    );
    mounted_luks.encrypted = Some(enc_path.clone());
    assert_eq!(
        menu_entries_for(&mounted_luks, false),
        vec![
            DeviceMenuEntry::Open,
            DeviceMenuEntry::Lock,
            DeviceMenuEntry::Eject,
        ]
    );
    assert_eq!(
        menu_entries_for(&mounted_luks, true),
        vec![
            DeviceMenuEntry::Open,
            DeviceMenuEntry::Lock,
            DeviceMenuEntry::Unmount,
        ]
    );

    let mut unmounted_luks = sample_volume(VolumeState::Unmounted, true);
    unmounted_luks.encrypted = Some(enc_path.clone());
    assert_eq!(
        menu_entries_for(&unmounted_luks, false),
        vec![
            DeviceMenuEntry::Mount,
            DeviceMenuEntry::Lock,
            DeviceMenuEntry::Eject,
        ]
    );

    let mut locked_luks = sample_volume(VolumeState::Locked, true);
    locked_luks.encrypted = Some(enc_path);
    assert_eq!(
        menu_entries_for(&locked_luks, false),
        vec![DeviceMenuEntry::Unlock, DeviceMenuEntry::Eject]
    );
}

#[test]
fn drive_icon_names_always_fall_back_to_drive_icons_and_badge_missing_locked_icon() {
    let mut locked_usb = sample_volume(VolumeState::Locked, true);
    locked_usb.icon = "drive-harddisk-encrypted".to_owned();
    assert_eq!(
        drive_icon_names(&locked_usb),
        vec![
            "drive-removable-media-encrypted",
            "drive-harddisk-encrypted",
            "drive-removable-media",
            "drive-harddisk",
        ]
    );

    let with_icon = shown_for_with_encrypted_icon(&locked_usb, true, None);
    assert!(with_icon.badge.is_none());
    assert!(with_icon.dimmed);

    let without_icon = shown_for_with_encrypted_icon(&locked_usb, false, None);
    assert!(matches!(
        without_icon.badge,
        Some(Face::Named(ref name)) if name == FALLBACK_LOCK_BADGE
    ));

    let mut locked_hdd = sample_volume(VolumeState::Locked, true);
    locked_hdd.removable = false;
    locked_hdd.icon = "drive-harddisk-encrypted".to_owned();
    assert_eq!(
        drive_icon_names(&locked_hdd),
        vec![
            "drive-harddisk-encrypted",
            "drive-harddisk",
            "drive-removable-media",
        ]
    );
}
