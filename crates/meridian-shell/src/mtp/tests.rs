use std::cell::Cell;

use zbus::zvariant::{LE, serialized::Context, to_bytes};

use super::*;

fn sample_mount(id: &str, uri: &str, is_removable: bool) -> MountInfo {
    MountInfo {
        id: id.to_owned(),
        uri: uri.to_owned(),
        mount_path: format!("/run/user/1000/spiral-vfs/{id}"),
        display_name: "Pixel 8".to_owned(),
        icon_name: "phone-symbolic".to_owned(),
        protocol_tag: if is_removable { "MTP" } else { "SMB" }.to_owned(),
        is_removable,
        can_copy_range: false,
        has_random_write: false,
        has_xattrs: false,
    }
}

fn sample_discovered(id: &str, uri: &str, is_removable: bool) -> DiscoveredEntry {
    DiscoveredEntry {
        id: id.to_owned(),
        uri: uri.to_owned(),
        display_name: "Pixel 8".to_owned(),
        icon_name: "phone-symbolic".to_owned(),
        protocol_tag: if is_removable { "MTP" } else { "SMB" }.to_owned(),
        is_removable,
        bus_device: "001:002".to_owned(),
    }
}

#[test]
fn wire_dtos_roundtrip_in_dbus_format_with_expected_signatures() {
    assert_eq!(MountInfo::SIGNATURE.to_string(), "(ssssssbbbb)");
    assert_eq!(DiscoveredEntry::SIGNATURE.to_string(), "(sssssbs)");

    let context = Context::new_dbus(LE, 0);
    let mount = sample_mount("abcd1234", "mtp://usb-001-002/", true);
    let encoded = to_bytes(context, &mount).expect("encode MountInfo");
    let (decoded, _): (MountInfo, usize) = encoded.deserialize().expect("decode MountInfo");
    assert_eq!(decoded, mount);

    let discovered = sample_discovered("abcd1234", "mtp://usb-001-002/", true);
    let encoded = to_bytes(context, &discovered).expect("encode DiscoveredEntry");
    let (decoded, _): (DiscoveredEntry, usize) =
        encoded.deserialize().expect("decode DiscoveredEntry");
    assert_eq!(decoded, discovered);
}

#[test]
fn merge_devices_includes_mtp_excludes_network_and_deduplicates() {
    let mounts = vec![
        sample_mount("mtp-1", "mtp://pixel-serial/", true),
        sample_mount("smb-1", "smb://nas.local/media", false),
        sample_mount("sftp-1", "sftp://box.local/", false),
        sample_mount("dav-1", "davs://cloud.local/", false),
        sample_mount("nfs-1", "nfs://server.local/export", false),
    ];
    let discovered = vec![
        sample_discovered("mtp-1", "mtp://pixel-serial/", true),
        sample_discovered("other-id", "MTP://PIXEL-SERIAL", true),
        sample_discovered("mtp-2", "mtp://usb-001-009/", true),
        sample_discovered("mdns-smb", "smb://nas.local/", false),
        sample_discovered("mdns-sftp", "sftp://box.local/", false),
        sample_discovered("mdns-dav", "dav://web.local/", false),
        sample_discovered("mdns-nfs", "nfs://files.local/", false),
    ];

    let merged = merge_devices(&mounts, &discovered);
    assert_eq!(merged.len(), 2);
    assert_eq!(merged[0].id, "mtp-1");
    assert!(merged[0].is_mounted());
    assert_eq!(
        merged[0].mount_path(),
        Some(Path::new("/run/user/1000/spiral-vfs/mtp-1"))
    );
    assert_eq!(merged[0].mount_id(), Some("mtp-1"));

    assert_eq!(merged[1].id, "mtp-2");
    assert!(!merged[1].is_mounted());
    assert_eq!(merged[1].mount_path(), None);
    assert_eq!(merged[1].mount_id(), None);
}

#[test]
fn owner_disappearance_clears_mtp_devices_and_notifies_followers() {
    let mtp = Mtp::detached();
    let notifications = Rc::new(Cell::new(0usize));
    let counter = Rc::clone(&notifications);
    let id = mtp.connect(move || counter.set(counter.get() + 1));

    let discovered = vec![sample_discovered("mtp-1", "mtp://usb-001-002/", true)];
    mtp.apply_snapshot(&[], &discovered);
    assert_eq!(mtp.devices().len(), 1);
    assert_eq!(notifications.get(), 1);

    // Identical snapshot does not spuriously notify.
    mtp.apply_snapshot(&[], &discovered);
    assert_eq!(notifications.get(), 1);

    // Owner disappearing clears all MTP devices cleanly and notifies once.
    mtp.handle_owner_lost();
    assert_eq!(mtp.devices(), Vec::new());
    assert_eq!(notifications.get(), 2);

    // Repeated owner loss when already empty does not notify again.
    mtp.handle_owner_lost();
    assert_eq!(notifications.get(), 2);

    mtp.disconnect(id);
}

#[test]
fn merge_devices_prefers_discovered_display_name_for_mounted_device() {
    let mut raw_mount = sample_mount("mtp-1", "mtp://usb-001-002/", true);
    raw_mount.display_name = "usb-001-002".to_owned();

    let mut uri_only_mount = sample_mount("mtp-2", "mtp://usb-001-003/", true);
    uri_only_mount.display_name = "usb-001-003".to_owned();

    let mut fallback_mount = sample_mount("mtp-3", "mtp://usb-001-004/", true);
    fallback_mount.display_name = "Camera".to_owned();

    let mut friendly_by_id = sample_discovered("mtp-1", "mtp://usb-001-002/", true);
    friendly_by_id.display_name = "Google Pixel 8".to_owned();

    let mut friendly_by_uri = sample_discovered("other-id", "MTP://USB-001-003", true);
    friendly_by_uri.display_name = "Galaxy Tab".to_owned();

    let mut empty_name = sample_discovered("mtp-3", "mtp://usb-001-004/", true);
    empty_name.display_name = String::new();

    let merged = merge_devices(
        &[raw_mount, uri_only_mount, fallback_mount],
        &[friendly_by_id, friendly_by_uri, empty_name],
    );

    assert_eq!(merged.len(), 3);
    assert_eq!(merged[0].name, "Google Pixel 8");
    assert_eq!(merged[1].name, "Galaxy Tab");
    assert_eq!(merged[2].name, "Camera");
}

#[test]
fn mtp_error_matches_explicit_device_busy_names_before_message_fallback() {
    let dummy_msg = zbus::Message::method_call("/org/hexmoss/Spiral/Vfs1", "Unmount")
        .expect("method call builder")
        .build(&())
        .expect("build dummy message");

    let method_err = |name: &str, detail: Option<&str>| {
        MtpError::from_zbus(zbus::Error::MethodError(
            zbus::names::OwnedErrorName::try_from(name).expect("valid error name"),
            detail.map(str::to_owned),
            dummy_msg.clone(),
        ))
    };

    assert_eq!(
        method_err(DEVICE_BUSY_ERROR, Some("Устройство занято")),
        MtpError::Busy("Устройство занято".to_owned())
    );
    assert_eq!(
        method_err(
            "org.freedesktop.UDisks2.Error.DeviceBusy",
            Some("target in use"),
        ),
        MtpError::Busy("target in use".to_owned())
    );
    assert_eq!(
        method_err(
            "org.freedesktop.DBus.Error.Failed",
            Some("fusermount3: Device or resource BUSY"),
        ),
        MtpError::Busy("fusermount3: Device or resource BUSY".to_owned())
    );
    assert_eq!(
        method_err(
            "org.freedesktop.DBus.Error.Failed",
            Some("permission denied"),
        ),
        MtpError::Call("permission denied".to_owned())
    );
}
