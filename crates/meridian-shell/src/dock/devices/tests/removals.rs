use std::path::PathBuf;

use super::super::*;
use super::sample_volume;

#[test]
fn ejecting_and_locking_show_spinner_and_stay_undimmed_while_in_flight() {
    let unmounted = sample_volume(VolumeState::Unmounted, true);
    let ejecting = shown_for_with_encrypted_icon(&unmounted, true, Some(DeviceOp::Ejecting));
    assert!(ejecting.spinning);
    assert!(!ejecting.dimmed);
    assert_ne!(ejecting.name, unmounted.name);

    let locking = shown_for_with_encrypted_icon(&unmounted, true, Some(DeviceOp::Locking));
    assert!(locking.spinning);
    assert!(!locking.dimmed);
    assert_ne!(locking.name, unmounted.name);
}

#[test]
fn remove_effect_replaces_slow_notice_with_safe_to_remove_and_stays_quiet_when_fast() {
    assert_eq!(
        remove_effect("USB", Ok(RemoveOutcome::Ejected), false, 0),
        DriveEffect::None
    );
    assert_eq!(
        remove_effect("USB", Ok(RemoveOutcome::Ejected), false, 42),
        DriveEffect::Notify {
            replaces: 42,
            summary: tr!("drive-safe-to-remove", drive = "USB"),
            body: String::new(),
        }
    );
    assert_eq!(
        remove_effect("USB", Ok(RemoveOutcome::Unmounted), false, 42),
        DriveEffect::Notify {
            replaces: 42,
            summary: tr!("drive-safe-to-remove", drive = "USB"),
            body: String::new(),
        }
    );
    assert_eq!(
        remove_effect("USB", Err(DriveError::Canceled), false, 42),
        DriveEffect::CloseNotice(42)
    );
    assert_eq!(
        remove_effect("USB", Err(DriveError::Busy(vec![99])), false, 42),
        DriveEffect::AskForce {
            close_notice: 42,
            pids: vec![99],
        }
    );
}

#[test]
fn busy_devices_update_phase_respects_active_token_only() {
    let mut busy = BusyDevices::default();
    let path = "/org/freedesktop/UDisks2/block_devices/sdb1";
    let token = busy.start(path, DeviceOp::Ejecting).expect("starts op");

    busy.update_phase(path, token.wrapping_add(1), DeviceOp::Syncing);
    assert_eq!(busy.op(path), Some(DeviceOp::Ejecting));

    busy.update_phase(path, token, DeviceOp::Syncing);
    assert_eq!(busy.op(path), Some(DeviceOp::Syncing));

    busy.apply(path.to_owned(), token, None);
    busy.update_phase(path, token, DeviceOp::Locking);
    assert_eq!(busy.op(path), None);
}

fn transfer_on(id: &str, state: TransferState, target: &str) -> Transfer {
    Transfer {
        key: TransferKey {
            sender: ":1.1".to_owned(),
            id: id.to_owned(),
        },
        title: format!("Copying item {id}"),
        detail: String::new(),
        progress: Some(0.5),
        state,
        pausable: true,
        cancellable: true,
        can_open: true,
        app_id: None,
        targets: vec![PathBuf::from(target)],
    }
}

fn pending_eject(reason: PendingReason, watched: &[&str]) -> PendingRemoval {
    let object_path = "/org/freedesktop/UDisks2/block_devices/sdb1".to_owned();
    PendingRemoval {
        request: PendingRequest {
            busy_path: object_path.clone(),
            dock_key: format!("{DEVICE_KEY}{object_path}"),
            drive_name: "USB".to_owned(),
            mounts: vec![PathBuf::from("/run/media/alice/USB")],
            target: PendingTarget::Volume {
                object_path,
                action: BusyAction::Eject,
            },
        },
        reason,
        watched: watched
            .iter()
            .map(|id| TransferKey {
                sender: ":1.1".to_owned(),
                id: (*id).to_owned(),
            })
            .collect(),
        token: 1,
    }
}

#[test]
fn active_transfers_question_lists_jobs_and_warns_when_paused() {
    let running = vec![transfer_on(
        "1",
        TransferState::Running,
        "/run/media/alice/USB/a",
    )];
    let eject_q = active_transfers_question("USB", BusyAction::Eject, &running);
    assert_eq!(eject_q.choices.len(), 2);
    assert_eq!(eject_q.choices[0].label, tr!("eject-when-finished"));
    assert_eq!(eject_q.choices[1].label, tr!("cancel-transfers-and-eject"));
    assert_eq!(eject_q.cancel, tr!("keep-copying"));
    assert!(eject_q.body.contains("Copying item 1"));
    assert!(!eject_q.body.contains(&tr!("paused-transfers-warning")));

    let paused = vec![transfer_on(
        "2",
        TransferState::Paused,
        "/run/media/alice/USB/b",
    )];
    let lock_q = active_transfers_question("Vault", BusyAction::Lock, &paused);
    assert_eq!(lock_q.choices[0].label, tr!("lock-when-finished"));
    assert_eq!(lock_q.choices[1].label, tr!("cancel-transfers-and-lock"));
    assert!(lock_q.body.contains(&tr!("paused-transfers-warning")));
}

#[test]
fn pending_removals_proceeds_on_clean_completion_and_aborts_on_failure_or_disconnect() {
    let mut pending = PendingRemovals::default();
    pending.insert(pending_eject(PendingReason::WhenFinished, &["1", "2"]));

    // First transfer finishes while second is still running; even after the
    // first is removed post-Done, pending waits cleanly for the second.
    let step1 = vec![
        transfer_on("1", TransferState::Done, "/run/media/alice/USB/a"),
        transfer_on("2", TransferState::Running, "/run/media/alice/USB/b"),
    ];
    assert_eq!(pending.take_resolved(&step1), Vec::new());

    let step2 = vec![
        transfer_on("2", TransferState::Paused, "/run/media/alice/USB/b"),
        transfer_on("3", TransferState::Running, "/run/media/alice/USB/c"),
    ];
    assert_eq!(pending.take_resolved(&step2), Vec::new());

    let step3 = vec![
        transfer_on("2", TransferState::Done, "/run/media/alice/USB/b"),
        transfer_on("3", TransferState::Done, "/run/media/alice/USB/c"),
    ];
    let resolved = pending.take_resolved(&step3);
    assert_eq!(resolved.len(), 1);
    assert_eq!(resolved[0].1, PendingDecision::Proceed);

    // Failure aborts queued eject.
    pending.insert(pending_eject(PendingReason::WhenFinished, &["4"]));
    let failed = vec![transfer_on(
        "4",
        TransferState::Failed,
        "/run/media/alice/USB/d",
    )];
    let resolved = pending.take_resolved(&failed);
    assert_eq!(resolved.len(), 1);
    assert_eq!(resolved[0].1, PendingDecision::AbortFailed);

    // Manual cancellation aborts WhenFinished without error notice.
    pending.insert(pending_eject(PendingReason::WhenFinished, &["5"]));
    let canceled = vec![transfer_on(
        "5",
        TransferState::Cancelled,
        "/run/media/alice/USB/e",
    )];
    let resolved = pending.take_resolved(&canceled);
    assert_eq!(resolved.len(), 1);
    assert_eq!(resolved[0].1, PendingDecision::AbortCanceled);

    // Sender disconnect while still running aborts as failed.
    pending.insert(pending_eject(PendingReason::WhenFinished, &["6"]));
    let resolved = pending.take_resolved(&[]);
    assert_eq!(resolved.len(), 1);
    assert_eq!(resolved[0].1, PendingDecision::AbortFailed);

    // AfterCancel waits until active transfers drain, then proceeds.
    pending.insert(pending_eject(PendingReason::AfterCancel, &["7"]));
    let still_stopping = vec![transfer_on(
        "7",
        TransferState::Running,
        "/run/media/alice/USB/f",
    )];
    assert_eq!(pending.take_resolved(&still_stopping), Vec::new());
    let drained = vec![transfer_on(
        "7",
        TransferState::Cancelled,
        "/run/media/alice/USB/f",
    )];
    let resolved = pending.take_resolved(&drained);
    assert_eq!(resolved.len(), 1);
    assert_eq!(resolved[0].1, PendingDecision::Proceed);
}
