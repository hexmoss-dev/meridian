use std::path::PathBuf;

use super::super::*;

fn sample_mtp(state: MtpState, icon_name: &str) -> MtpDevice {
    MtpDevice {
        id: "pixel-8".to_owned(),
        uri: "mtp://pixel-8/".to_owned(),
        name: "Pixel 8".to_owned(),
        icon_name: icon_name.to_owned(),
        state,
    }
}

#[test]
fn mtp_icon_names_strips_symbolic_and_never_falls_back_to_blank_or_folder() {
    assert_eq!(
        mtp_icon_names("phone-symbolic"),
        vec!["phone", "multimedia-player", "drive-removable-media"]
    );
    assert_eq!(
        mtp_icon_names("camera-photo-symbolic"),
        vec![
            "camera-photo",
            "phone",
            "multimedia-player",
            "drive-removable-media"
        ]
    );
    assert_eq!(
        mtp_icon_names(""),
        vec!["phone", "multimedia-player", "drive-removable-media"]
    );
    assert_eq!(
        mtp_icon_names("folder-remote-symbolic"),
        vec!["phone", "multimedia-player", "drive-removable-media"]
    );
    assert_eq!(
        mtp_icon_names("folder"),
        vec!["phone", "multimedia-player", "drive-removable-media"]
    );
}

#[test]
fn mtp_shown_dims_discovered_and_shows_spinner_while_mounting_or_unmounting() {
    let mounted = sample_mtp(
        MtpState::Mounted {
            mount_id: "pixel-8".to_owned(),
            mount_path: PathBuf::from("/run/user/1000/spiral-vfs/mtp-pixel-8"),
        },
        "phone-symbolic",
    );
    let discovered = sample_mtp(MtpState::Discovered, "phone-symbolic");

    let shown_mounted = shown_for_mtp(&mounted, None);
    assert!(!shown_mounted.dimmed);
    assert!(!shown_mounted.spinning);

    let shown_unmounting = shown_for_mtp(&mounted, Some(DeviceOp::Ejecting));
    assert!(shown_unmounting.spinning);

    let shown_discovered = shown_for_mtp(&discovered, None);
    assert!(shown_discovered.dimmed);
    assert!(!shown_discovered.spinning);

    let shown_mounting = shown_for_mtp(&discovered, Some(DeviceOp::Mounting));
    assert!(shown_mounting.spinning);
}

#[test]
fn mtp_click_actions_and_menu_entries_match_mounted_and_discovered_states() {
    let mount_path = PathBuf::from("/run/user/1000/spiral-vfs/mtp-pixel-8");
    let mounted = sample_mtp(
        MtpState::Mounted {
            mount_id: "pixel-8".to_owned(),
            mount_path: mount_path.clone(),
        },
        "phone-symbolic",
    );
    let discovered = sample_mtp(MtpState::Discovered, "phone-symbolic");

    assert_eq!(
        click_action_for_mtp(&mounted, false),
        ClickAction::OpenPath(mount_path)
    );
    assert_eq!(
        click_action_for_mtp(&mounted, true),
        ClickAction::IgnoreBusy
    );
    assert_eq!(
        click_action_for_mtp(&discovered, false),
        ClickAction::MountAndOpen
    );
    assert_eq!(
        click_action_for_mtp(&discovered, true),
        ClickAction::IgnoreBusy
    );

    assert_eq!(
        menu_entries_for_mtp(&mounted),
        vec![DeviceMenuEntry::Open, DeviceMenuEntry::Unmount]
    );
    assert_eq!(
        menu_entries_for_mtp(&discovered),
        vec![DeviceMenuEntry::Mount]
    );
}

#[test]
fn clicking_unmounted_mtp_device_mounts_and_opens_after_mount() {
    let mount_path = PathBuf::from("/run/user/1000/spiral-vfs/mtp-pixel-8");
    let discovered = sample_mtp(MtpState::Discovered, "phone-symbolic");
    let mut opened = None;
    let mut mounted = None;
    assert!(dispatch_mtp_click(
        discovered.clone(),
        false,
        |path| opened = Some(path),
        |device, open_after| mounted = Some((device.id, open_after)),
    ));
    assert_eq!(opened, None);
    assert_eq!(mounted, Some(("pixel-8".to_owned(), true)));

    let mut busy_opened = false;
    let mut busy_mounted = false;
    assert!(!dispatch_mtp_click(
        discovered,
        true,
        |_| busy_opened = true,
        |_, _| busy_mounted = true,
    ));
    assert!(!busy_opened);
    assert!(!busy_mounted);

    let mounted_device = sample_mtp(
        MtpState::Mounted {
            mount_id: "pixel-8".to_owned(),
            mount_path: mount_path.clone(),
        },
        "phone-symbolic",
    );
    let mut opened_path = None;
    let mut mounted_again = false;
    assert!(dispatch_mtp_click(
        mounted_device,
        false,
        |path| opened_path = Some(path),
        |_, _| mounted_again = true,
    ));
    assert_eq!(opened_path, Some(mount_path));
    assert!(!mounted_again);
}

#[test]
fn mtp_unmount_effect_prompts_force_when_busy_and_notifies_on_failure() {
    assert_eq!(
        mtp_unmount_effect("Pixel 8", Ok(()), false, 0),
        DriveEffect::None
    );
    assert_eq!(
        mtp_unmount_effect("Pixel 8", Ok(()), false, 11),
        DriveEffect::Notify {
            replaces: 11,
            summary: tr!("drive-safe-to-remove", drive = "Pixel 8"),
            body: String::new(),
        }
    );
    assert_eq!(
        mtp_unmount_effect(
            "Pixel 8",
            Err(MtpError::Busy("target is busy".to_owned())),
            false,
            4
        ),
        DriveEffect::AskForce {
            close_notice: 4,
            pids: Vec::new(),
        }
    );
    assert_eq!(
        mtp_unmount_effect(
            "Pixel 8",
            Err(MtpError::Busy("target is busy".to_owned())),
            true,
            0
        ),
        DriveEffect::Notify {
            replaces: 0,
            summary: tr!("drive-was-not-taken-out", drive = "Pixel 8"),
            body: tr!("apps-still-use-it"),
        }
    );
    assert_eq!(
        mtp_unmount_effect(
            "Pixel 8",
            Err(MtpError::Call("io error".to_owned())),
            false,
            0
        ),
        DriveEffect::Notify {
            replaces: 0,
            summary: tr!("drive-was-not-taken-out", drive = "Pixel 8"),
            body: "io error".to_owned(),
        }
    );
}

#[test]
fn unplug_prunes_mtp_busy_state_and_prompts() {
    use std::{cell::Cell, rc::Rc};

    let device = sample_mtp(MtpState::Discovered, "phone-symbolic");
    let path = mtp_busy_path(&device.id);
    let mut busy = BusyDevices::default();
    let token = busy.start(&path, DeviceOp::Mounting).expect("starts op");
    assert!(busy.is_busy(&path));
    assert_eq!(
        busy.prune(&[], std::slice::from_ref(&device)),
        Vec::<String>::new()
    );
    assert_eq!(busy.prune(&[], &[]), vec![path.clone()]);
    assert!(!busy.is_busy(&path));
    // Stale completion does not resurrect or interfere.
    busy.apply(path.clone(), token, None);
    assert!(!busy.is_busy(&path));

    let mut questions = crate::question::TestQuestions::new();
    let mut prompts = DevicePrompts::default();
    let dismissed = Rc::new(Cell::new(false));
    let dismissed_cb = Rc::clone(&dismissed);
    let asked = questions.ask(
        Question {
            heading: "Pixel 8 is in use".to_owned(),
            body: "Apps still use it".to_owned(),
            answer: "Eject Anyway".to_owned(),
            kind: Answer::Destructive,
            answer_by_default: false,
            typed: Typed::Nothing,
        },
        move || dismissed_cb.set(true),
    );
    prompts.insert_busy(path, asked, true);
    prompts.prune(&[], &[device]);
    questions.settle();
    assert_eq!(questions.count(), 1);
    assert!(!dismissed.get());

    prompts.prune(&[], &[]);
    questions.settle();
    assert_eq!(questions.count(), 0);
    assert!(dismissed.get());
}
