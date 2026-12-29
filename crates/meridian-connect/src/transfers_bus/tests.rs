use std::path::PathBuf;

use super::*;
use crate::transfer::TransferKind;

fn sample_record(id: &str, state: TransferState) -> TransferRecord {
    TransferRecord {
        id: id.to_owned(),
        peer_id: "0123456789abcdef0123456789abcdef".to_owned(),
        peer_name: "Tablet".to_owned(),
        direction: TransferDirection::Incoming,
        kind: TransferKind::Files,
        title: "report.pdf".to_owned(),
        state,
        bytes_done: 512,
        bytes_total: 1024,
        files_done: 0,
        files_total: 1,
        speed_bps: 0,
        eta_secs: None,
        saved_paths: Vec::new(),
        link_url: None,
        link_text: None,
        error: None,
        created_at: 1,
        updated_at: 2,
    }
}

#[test]
fn cancel_match_rule_pins_shell_sender_and_transfers_member() {
    let rule = cancel_match_rule().unwrap();
    assert_eq!(
        rule.sender().map(zbus::names::BusName::as_str),
        Some("org.hexmoss.meridian.Shell")
    );
    assert_eq!(
        rule.interface().map(zbus::names::InterfaceName::as_str),
        Some("org.hexmoss.meridian.Transfers")
    );
    assert_eq!(
        rule.member().map(zbus::names::MemberName::as_str),
        Some("Cancel")
    );
    assert!(
        rule.to_string()
            .contains("path='/org/hexmoss/meridian/Transfers'")
    );
}

#[test]
fn active_reports_emits_only_active_states_and_removes_once_on_completion() {
    let mut tracker = ActiveReports::default();

    let waiting = tracker.plan_update(&sample_record("tx-1", TransferState::PendingApproval));
    let BridgeAction::Report(info) = waiting else {
        panic!("expected Report for PendingApproval, got {waiting:?}");
    };
    assert_eq!(info.get("state"), Some(&Variant::from("waiting")));
    assert_eq!(info.get("cancellable"), Some(&Variant::from(true)));
    assert_eq!(
        info.get("detail"),
        Some(&Variant::from("From Tablet (awaiting approval)"))
    );

    let running = tracker.plan_update(&sample_record("tx-1", TransferState::Running));
    let BridgeAction::Report(info) = running else {
        panic!("expected Report for Running, got {running:?}");
    };
    assert_eq!(info.get("state"), Some(&Variant::from("running")));
    assert_eq!(info.get("progress"), Some(&Variant::from(0.5_f64)));

    assert_eq!(
        tracker.plan_update(&sample_record("tx-1", TransferState::Done)),
        BridgeAction::Remove
    );
    assert_eq!(
        tracker.plan_update(&sample_record("tx-1", TransferState::Done)),
        BridgeAction::Skip
    );
    assert!(!tracker.plan_remove("tx-1"));
}

#[test]
fn active_reports_skips_terminal_states_never_reported_active() {
    let mut tracker = ActiveReports::default();
    for state in [
        TransferState::Done,
        TransferState::Declined,
        TransferState::Canceled,
        TransferState::Failed,
    ] {
        let id = format!("tx-{}", state.as_str());
        assert_eq!(
            tracker.plan_update(&sample_record(&id, state)),
            BridgeAction::Skip
        );
        assert!(!tracker.plan_remove(&id));
    }

    for state in [
        TransferState::Declined,
        TransferState::Canceled,
        TransferState::Failed,
    ] {
        let id = format!("tx-active-{}", state.as_str());
        assert!(matches!(
            tracker.plan_update(&sample_record(&id, TransferState::Running)),
            BridgeAction::Report(_)
        ));
        assert_eq!(
            tracker.plan_update(&sample_record(&id, state)),
            BridgeAction::Remove
        );
        assert_eq!(
            tracker.plan_update(&sample_record(&id, state)),
            BridgeAction::Skip
        );
    }

    let mut record = sample_record("tx-clear", TransferState::Running);
    record.title = "   ".to_owned();
    record.saved_paths = (0..25)
        .map(|index| PathBuf::from(format!("/tmp/file-{index}.bin")))
        .collect();
    let BridgeAction::Report(info) = tracker.plan_update(&record) else {
        panic!("expected Report for active transfer");
    };
    assert_eq!(info.get("title"), Some(&Variant::from("Transfer")));
    let expected_targets: Vec<String> = (0..MAX_TARGETS)
        .map(|index| format!("/tmp/file-{index}.bin"))
        .collect();
    assert_eq!(info.get("targets"), Some(&Variant::from(expected_targets)));
    assert!(tracker.plan_remove("tx-clear"));
    assert!(!tracker.plan_remove("tx-clear"));
    assert_eq!(
        tracker.plan_update(&sample_record("tx-clear", TransferState::Done)),
        BridgeAction::Skip
    );
}
