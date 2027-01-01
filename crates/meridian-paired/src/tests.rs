use super::*;

#[test]
fn a_machine_kept_reads_back_as_it_was() {
    let directory = tempfile::tempdir().unwrap();
    let mut machine = Machine::new(
        file_of(directory.path(), List::Pcs, "ab12"),
        "Desk\u{7}top",
        "pc.lan",
    );
    machine.size = Size::ThreeQuarters;
    machine.millihertz = Some(90_000);
    machine.quality = Quality::Faster;
    machine.qualities = Some(true);
    machine.keep().unwrap();
    assert_eq!(machine.name, "Desktop");
    assert_eq!(machines_in(directory.path(), List::Pcs), [machine.clone()]);
    assert_eq!(machine.key(), "ab12");
    let mode = fs::metadata(&machine.file).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn a_file_from_before_any_choice_reads_as_automatic() {
    let directory = tempfile::tempdir().unwrap();
    let file = file_of(directory.path(), List::Devices, "cd34");
    make_private_directory(file.parent().unwrap()).unwrap();
    fs::write(&file, "Tablet\n").unwrap();
    let machine = Machine::read(file).unwrap();
    assert_eq!(machine.name, "Tablet");
    assert_eq!(machine.size, Size::Automatic);
    assert_eq!(machine.quality, Quality::Automatic);
    assert_eq!((machine.millihertz, machine.qualities), (None, None));
}

#[test]
fn automatic_goes_from_the_largest_down() {
    assert_eq!(Size::parse("auto").unwrap().parts()[0], (1, 1));
    assert_eq!(Size::parse("half").unwrap().parts(), &[(1, 2)]);
    assert!(Size::parse("huge").is_err());
}

#[test]
fn parts_are_multiples_of_four() {
    assert_eq!(part_of(1921, (1, 1)), 1920);
    assert_eq!(part_of(1800, (3, 4)), 1348);
    assert_eq!(part_of(1438, (1, 2)), 716);
}

#[test]
fn machines_come_by_name_whatever_their_case() {
    let directory = tempfile::tempdir().unwrap();
    for (key, name) in [("1", "zeta"), ("2", "Alpha"), ("3", "beta")] {
        Machine::new(file_of(directory.path(), List::Pcs, key), name, "")
            .keep()
            .unwrap();
    }
    let names: Vec<String> = machines_in(directory.path(), List::Pcs)
        .into_iter()
        .map(|machine| machine.name)
        .collect();
    assert_eq!(names, ["Alpha", "beta", "zeta"]);
}

#[test]
fn machine_address_strips_newlines_and_control_characters() {
    let directory = tempfile::tempdir().unwrap();
    let file = file_of(directory.path(), List::Pcs, "ef56");
    let machine = Machine::new(file.clone(), "Host", "10.0.0.1\n1920x1080\n60000");
    machine.keep().unwrap();
    let read_back = Machine::read(file).unwrap();
    assert!(!read_back.address.contains('\n'));
    assert_eq!(read_back.size, Size::Automatic);
    assert_eq!(read_back.millihertz, None);
}

#[test]
fn machine_read_rejects_oversized_file() {
    let directory = tempfile::tempdir().unwrap();
    let file = file_of(directory.path(), List::Pcs, "ff99");
    make_private_directory(file.parent().unwrap()).unwrap();
    let mut oversized = "Host\n10.0.0.1\nauto\n\nauto\n\n".to_owned();
    oversized.push_str(&"x".repeat(20 * 1024));
    fs::write(&file, oversized).unwrap();
    assert_eq!(Machine::read(file), None);
}

#[test]
fn machines_in_skips_dotfiles_and_temp_staging_files() {
    let directory = tempfile::tempdir().unwrap();
    let kept = Machine::new(
        file_of(directory.path(), List::Pcs, "deadbeef"),
        "Workstation",
        "10.0.0.2",
    );
    kept.keep().unwrap();
    let pcs_dir = directory.path().join(List::Pcs.directory());
    fs::write(
        pcs_dir.join(".deadbeef.1234.0.tmp"),
        "Workstation\n10.0.0.2\n",
    )
    .unwrap();
    fs::write(pcs_dir.join("stale.tmp"), "Stale\n10.0.0.3\n").unwrap();

    let found = machines_in(directory.path(), List::Pcs);
    assert_eq!(found, [kept]);
}

#[test]
fn machine_read_sanitizes_control_characters_in_name_and_address() {
    let directory = tempfile::tempdir().unwrap();
    let file = file_of(directory.path(), List::Pcs, "beef");
    make_private_directory(file.parent().unwrap()).unwrap();
    let long_prefix = "A".repeat(NAME_LENGTH + 20);
    fs::write(&file, format!("{long_prefix}\x07\x1b\n 10.0.0.9\x07 \n")).unwrap();

    let read_back = Machine::read(file).unwrap();
    assert_eq!(read_back.name.chars().count(), NAME_LENGTH);
    assert!(read_back.name.chars().all(|ch| !ch.is_control()));
    assert_eq!(read_back.address, "10.0.0.9");
}

#[test]
fn paired_store_saves_reads_and_enforces_private_modes() {
    let dir = tempfile::tempdir().unwrap();
    let store = PairedStore::in_directory(dir.path().to_path_buf());
    let key = [0x42_u8; 32];
    let saved = store
        .upsert_paired(
            key,
            "Studio\u{7} Laptop",
            DeviceKind::Laptop,
            Some("192.168.1.44"),
            1_700_000_000,
        )
        .unwrap();

    assert_eq!(saved.id, device_id_for_key(&key));
    assert_eq!(saved.name, "Studio Laptop");
    assert_eq!(saved.kind, DeviceKind::Laptop);
    assert_eq!(saved.file_sharing, FileSharePolicy::Ask);
    assert_eq!(saved.clipboard, ClipboardPolicy::Off);
    assert!(!saved.allow_streaming);
    assert_eq!(saved.lan_addresses, ["192.168.1.44"]);
    assert_eq!(saved.tailscale_addresses.len(), 0);

    let peer_file = store.peers_dir().join(format!("{}.toml", saved.id));
    assert_eq!(
        fs::metadata(store.root()).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(
        fs::metadata(store.peers_dir())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    assert_eq!(
        fs::metadata(&peer_file).unwrap().permissions().mode() & 0o777,
        0o600
    );

    let mut updated = saved.clone();
    updated.file_sharing = FileSharePolicy::AutoAccept;
    updated.clipboard = ClipboardPolicy::Both;
    updated.allow_streaming = true;
    updated.record_address("100.100.12.34");
    updated.record_address("workstation.tail1234.ts.net");
    updated.stream_size = Size::ThreeQuarters;
    updated.stream_millihertz = Some(120_000);
    updated.stream_quality = Quality::Sharper;
    updated.stream_qualities = Some(true);
    store.save(&updated).unwrap();

    let reloaded = store.get_by_public_key(&key).unwrap();
    assert_eq!(reloaded, updated);
    assert_eq!(
        reloaded.tailscale_addresses,
        ["100.100.12.34", "workstation.tail1234.ts.net"]
    );

    // Re-pairing preserves existing capabilities instead of resetting them.
    let repaired = store
        .upsert_paired(
            key,
            "Studio Pro",
            DeviceKind::Desktop,
            Some("192.168.1.45"),
            1_700_000_500,
        )
        .unwrap();
    assert_eq!(repaired.name, "Studio Pro");
    assert_eq!(repaired.file_sharing, FileSharePolicy::AutoAccept);
    assert_eq!(repaired.clipboard, ClipboardPolicy::Both);
    assert!(repaired.allow_streaming);
    assert_eq!(repaired.lan_addresses, ["192.168.1.44", "192.168.1.45"]);
}

#[test]
fn paired_store_reads_legacy_stream_entries_and_forgets_both() {
    let dir = tempfile::tempdir().unwrap();
    let key = [0xab_u8; 32];
    let id = device_id_for_key(&key);

    let mut pc = Machine::new(
        file_of(dir.path(), List::Pcs, &id),
        "Living Room PC",
        "100.88.1.2",
    );
    pc.size = Size::Half;
    pc.millihertz = Some(60_000);
    pc.quality = Quality::Faster;
    pc.qualities = Some(false);
    pc.keep().unwrap();

    let dev = Machine::new(
        file_of(dir.path(), List::Devices, &id),
        "Living Room PC",
        "",
    );
    dev.keep().unwrap();

    let store = PairedStore::in_directory(dir.path().to_path_buf());
    let listed = store.list();
    assert_eq!(listed.len(), 1);
    let device = &listed[0];
    assert_eq!(device.id, id);
    assert_eq!(device.name, "Living Room PC");
    assert_eq!(device.file_sharing, FileSharePolicy::Ask);
    assert_eq!(device.clipboard, ClipboardPolicy::Off);
    assert!(device.allow_streaming);
    assert_eq!(device.tailscale_addresses, ["100.88.1.2"]);
    assert_eq!(device.stream_size, Size::Half);
    assert_eq!(device.stream_millihertz, Some(60_000));
    assert_eq!(device.stream_quality, Quality::Faster);
    assert_eq!(device.stream_qualities, Some(false));

    assert!(store.forget(&id).unwrap());
    assert_eq!(store.list().len(), 0);
    assert_eq!(machines_in(dir.path(), List::Pcs).len(), 0);
    assert_eq!(machines_in(dir.path(), List::Devices).len(), 0);
}

#[test]
fn paired_store_rejects_invalid_and_traversal_ids() {
    let dir = tempfile::tempdir().unwrap();
    let store = PairedStore::in_directory(dir.path().to_path_buf());
    assert_eq!(parse_device_id("../etc/passwd"), None);
    assert_eq!(parse_device_id("ABCD"), None);
    assert_eq!(store.get("../escape"), None);
    assert!(!store.forget("../escape").unwrap());
}

#[test]
fn tailscale_address_classification_handles_cgnat_ula_and_ts_net() {
    assert!(is_tailscale_address("100.64.0.1"));
    assert!(is_tailscale_address("100.127.255.254:47992"));
    assert!(is_tailscale_address("fd7a:115c:a1e0::1"));
    assert!(is_tailscale_address("[fd7a:115c:a1e0::1]:47992"));
    assert!(is_tailscale_address("desktop.tail1a2b.ts.net"));
    assert!(!is_tailscale_address("100.63.255.255"));
    assert!(!is_tailscale_address("100.128.0.1"));
    assert!(!is_tailscale_address("192.168.1.10"));
    assert!(!is_tailscale_address("example.com"));
}

#[test]
fn policy_and_kind_parsers_cover_all_variants_and_reject_unknown() {
    assert_eq!(DeviceKind::parse("tablet").unwrap(), DeviceKind::Tablet);
    assert_eq!(DeviceKind::parse("phone").unwrap(), DeviceKind::Phone);
    assert!(DeviceKind::parse("watch").is_err());

    assert_eq!(
        FileSharePolicy::parse("auto-accept").unwrap(),
        FileSharePolicy::AutoAccept
    );
    assert_eq!(FileSharePolicy::parse("off").unwrap(), FileSharePolicy::Off);
    assert!(FileSharePolicy::parse("always").is_err());

    assert!(ClipboardPolicy::Both.can_send());
    assert!(ClipboardPolicy::Both.can_receive());
    assert!(ClipboardPolicy::Send.can_send());
    assert!(!ClipboardPolicy::Send.can_receive());
    assert!(!ClipboardPolicy::Receive.can_send());
    assert!(ClipboardPolicy::Receive.can_receive());
    assert!(!ClipboardPolicy::Off.can_send());
    assert!(!ClipboardPolicy::Off.can_receive());
    assert!(ClipboardPolicy::parse("mirror").is_err());
}

#[test]
fn device_kind_icon_name_covers_all_variants() {
    assert_eq!(DeviceKind::Desktop.icon_name(), "video-display-symbolic");
    assert_eq!(DeviceKind::Laptop.icon_name(), "computer-symbolic");
    assert_eq!(DeviceKind::Tablet.icon_name(), "tablet-symbolic");
    assert_eq!(DeviceKind::Phone.icon_name(), "phone-symbolic");
}
