use super::*;

#[test]
fn superfloppy_usb_stick_and_unmounted_partition_are_discovered() {
    let mut objects = Objects::new();
    let drive = path_val("/org/freedesktop/UDisks2/drives/usb_stick");
    insert_obj(
        &mut objects,
        drive.as_str(),
        vec![(
            DRIVE_IFACE,
            props(&[
                ("Removable", true.into()),
                ("Ejectable", false.into()),
                ("CanPowerOff", true.into()),
                ("ConnectionBus", "usb".into()),
                ("Media", "thumb".into()),
                ("Vendor", "Acme ".into()),
                ("Model", "Flash".into()),
            ]),
        )],
    );
    // Superfloppy: Filesystem directly on /dev/sdb without Partition interface.
    insert_obj(
        &mut objects,
        "/org/freedesktop/UDisks2/block_devices/sdb",
        vec![
            (
                BLOCK_IFACE,
                props(&[
                    ("Drive", Variant::from(drive.clone())),
                    ("Device", Variant::from(nul_bytes(b"/dev/sdb"))),
                    ("IdLabel", "".into()),
                ]),
            ),
            (FILESYSTEM_IFACE, props(&[("MountPoints", mount_list(&[]))])),
        ],
    );

    let found = external_volumes_in(&objects);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name, "Acme Flash");
    assert_eq!(found[0].icon, "drive-removable-media");
    assert_eq!(found[0].state, VolumeState::Unmounted);
    assert!(found[0].can_power_off);
    assert!(!found[0].ejectable);
    assert!(found[0].can_safely_remove());
    assert_eq!(removable_drives_in(&objects), vec![drive]);
}

#[test]
fn usb_ssd_with_hint_system_allowed_unless_mounted_on_system_path() {
    let mut objects = Objects::new();
    let ssd = path_val("/org/freedesktop/UDisks2/drives/usb_ssd");
    let internal = path_val("/org/freedesktop/UDisks2/drives/nvme0");
    insert_obj(
        &mut objects,
        ssd.as_str(),
        vec![(
            DRIVE_IFACE,
            props(&[
                ("Removable", false.into()),
                ("Ejectable", false.into()),
                ("CanPowerOff", false.into()),
                ("ConnectionBus", "usb".into()),
                ("Model", "FastSSD".into()),
            ]),
        )],
    );
    insert_obj(
        &mut objects,
        internal.as_str(),
        vec![(
            DRIVE_IFACE,
            props(&[
                ("Removable", false.into()),
                ("Ejectable", false.into()),
                ("CanPowerOff", false.into()),
                ("ConnectionBus", "pci".into()),
            ]),
        )],
    );
    insert_obj(
        &mut objects,
        "/org/freedesktop/UDisks2/block_devices/sdc1",
        vec![
            (
                BLOCK_IFACE,
                props(&[
                    ("Drive", Variant::from(ssd.clone())),
                    ("HintSystem", true.into()),
                    ("IdLabel", "Projects".into()),
                ]),
            ),
            (
                FILESYSTEM_IFACE,
                props(&[("MountPoints", mount_list(&[b"/run/media/alice/Projects"]))]),
            ),
        ],
    );
    // Same USB SSD but mounted on /boot must be excluded.
    insert_obj(
        &mut objects,
        "/org/freedesktop/UDisks2/block_devices/sdc2",
        vec![
            (
                BLOCK_IFACE,
                props(&[
                    ("Drive", Variant::from(ssd)),
                    ("HintSystem", true.into()),
                    ("IdLabel", "Boot".into()),
                ]),
            ),
            (
                FILESYSTEM_IFACE,
                props(&[("MountPoints", mount_list(&[b"/boot/efi"]))]),
            ),
        ],
    );
    // Internal NVMe disk must be excluded even when unmounted.
    insert_obj(
        &mut objects,
        "/org/freedesktop/UDisks2/block_devices/nvme0n1p1",
        vec![
            (
                BLOCK_IFACE,
                props(&[
                    ("Drive", Variant::from(internal)),
                    ("HintSystem", true.into()),
                    ("IdLabel", "Root".into()),
                ]),
            ),
            (FILESYSTEM_IFACE, props(&[("MountPoints", mount_list(&[]))])),
        ],
    );

    let found = external_volumes_in(&objects);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].name, "Projects");
    assert_eq!(
        found[0].mount_point(),
        Some(Path::new("/run/media/alice/Projects"))
    );
}

#[test]
fn sdio_and_optical_drives_resolve_expected_icons() {
    let mut objects = Objects::new();
    let sd = path_val("/org/freedesktop/UDisks2/drives/sd0");
    let dvd = path_val("/org/freedesktop/UDisks2/drives/sr0");
    insert_obj(
        &mut objects,
        sd.as_str(),
        vec![(
            DRIVE_IFACE,
            props(&[
                ("ConnectionBus", "sdio".into()),
                ("Media", "flash_sd".into()),
            ]),
        )],
    );
    insert_obj(
        &mut objects,
        dvd.as_str(),
        vec![(
            DRIVE_IFACE,
            props(&[("Ejectable", true.into()), ("Media", "optical_dvd".into())]),
        )],
    );
    insert_obj(
        &mut objects,
        "/org/freedesktop/UDisks2/block_devices/mmcblk0p1",
        vec![
            (
                BLOCK_IFACE,
                props(&[
                    ("Drive", Variant::from(sd)),
                    ("IdLabel", "Camera SD".into()),
                ]),
            ),
            (FILESYSTEM_IFACE, props(&[("MountPoints", mount_list(&[]))])),
        ],
    );
    insert_obj(
        &mut objects,
        "/org/freedesktop/UDisks2/block_devices/sr0",
        vec![
            (
                BLOCK_IFACE,
                props(&[("Drive", Variant::from(dvd)), ("IdLabel", "Disc".into())]),
            ),
            (
                FILESYSTEM_IFACE,
                props(&[("MountPoints", mount_list(&[b"/run/media/alice/Disc"]))]),
            ),
        ],
    );

    let found = external_volumes_in(&objects);
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].name, "Camera SD");
    assert_eq!(found[0].icon, "media-flash");
    assert_eq!(found[1].name, "Disc");
    assert_eq!(found[1].icon, "media-optical");
    assert!(found[1].ejectable);
}

#[test]
fn luks_locked_and_unlocked_volumes_inherit_drive_without_duplicates() {
    let mut objects = Objects::new();
    let drive = path_val("/org/freedesktop/UDisks2/drives/vault_usb");
    insert_obj(
        &mut objects,
        drive.as_str(),
        vec![(
            DRIVE_IFACE,
            props(&[
                ("Removable", true.into()),
                ("CanPowerOff", true.into()),
                ("ConnectionBus", "usb".into()),
            ]),
        )],
    );
    // Locked LUKS partition.
    insert_obj(
        &mut objects,
        "/org/freedesktop/UDisks2/block_devices/sdb1",
        vec![
            (
                BLOCK_IFACE,
                props(&[
                    ("Drive", Variant::from(drive.clone())),
                    ("IdLabel", "Secret Locked".into()),
                ]),
            ),
            (
                ENCRYPTED_IFACE,
                props(&[("CleartextDevice", Variant::from(path_val("/")))]),
            ),
        ],
    );
    // Unlocked LUKS partition: outer sdb2 has CleartextDevice = dm_0.
    let dm0 = path_val("/org/freedesktop/UDisks2/block_devices/dm_0");
    let sdb2 = path_val("/org/freedesktop/UDisks2/block_devices/sdb2");
    insert_obj(
        &mut objects,
        sdb2.as_str(),
        vec![
            (
                BLOCK_IFACE,
                props(&[("Drive", Variant::from(drive.clone()))]),
            ),
            (
                ENCRYPTED_IFACE,
                props(&[("CleartextDevice", Variant::from(dm0.clone()))]),
            ),
        ],
    );
    insert_obj(
        &mut objects,
        dm0.as_str(),
        vec![
            (
                BLOCK_IFACE,
                props(&[
                    ("Drive", Variant::from(path_val("/"))),
                    ("CryptoBackingDevice", Variant::from(sdb2.clone())),
                    ("IdLabel", "Vault Open".into()),
                ]),
            ),
            (
                FILESYSTEM_IFACE,
                props(&[("MountPoints", mount_list(&[b"/run/media/alice/Vault"]))]),
            ),
        ],
    );

    let found = external_volumes_in(&objects);
    assert_eq!(found.len(), 2, "{found:?}");
    assert_eq!(found[0].name, "Secret Locked");
    assert_eq!(found[0].state, VolumeState::Locked);
    assert_eq!(found[0].icon, "drive-harddisk-encrypted");
    assert_eq!(
        found[0].encrypted,
        Some(path_val("/org/freedesktop/UDisks2/block_devices/sdb1"))
    );

    assert_eq!(found[1].name, "Vault Open");
    assert!(found[1].is_mounted());
    assert_eq!(found[1].drive, Some(drive));
    assert_eq!(found[1].encrypted, Some(sdb2));
    assert!(found[1].can_power_off);
}

#[test]
fn luks_unlocked_volume_inherits_backing_hint_ignore() {
    let mut objects = Objects::new();
    let drive = path_val("/org/freedesktop/UDisks2/drives/vault_usb");
    let dm1 = path_val("/org/freedesktop/UDisks2/block_devices/dm_1");
    let sdb3 = path_val("/org/freedesktop/UDisks2/block_devices/sdb3");
    insert_obj(
        &mut objects,
        drive.as_str(),
        vec![(DRIVE_IFACE, props(&[("ConnectionBus", "usb".into())]))],
    );
    insert_obj(
        &mut objects,
        sdb3.as_str(),
        vec![
            (
                BLOCK_IFACE,
                props(&[("Drive", Variant::from(drive)), ("HintIgnore", true.into())]),
            ),
            (
                ENCRYPTED_IFACE,
                props(&[("CleartextDevice", Variant::from(dm1.clone()))]),
            ),
        ],
    );
    insert_obj(
        &mut objects,
        dm1.as_str(),
        vec![
            (
                BLOCK_IFACE,
                props(&[
                    ("Drive", Variant::from(path_val("/"))),
                    ("CryptoBackingDevice", Variant::from(sdb3)),
                    ("IdLabel", "Hidden Vault".into()),
                ]),
            ),
            (
                FILESYSTEM_IFACE,
                props(&[("MountPoints", mount_list(&[b"/run/media/alice/Hidden"]))]),
            ),
        ],
    );

    assert_eq!(external_volumes_in(&objects), []);
}

#[test]
fn multi_mount_btrfs_selects_user_facing_non_utf8_mount_point() {
    let mut objects = Objects::new();
    let drive = path_val("/org/freedesktop/UDisks2/drives/btrfs_usb");
    insert_obj(
        &mut objects,
        drive.as_str(),
        vec![(DRIVE_IFACE, props(&[("ConnectionBus", "usb".into())]))],
    );
    let non_utf8_media = b"/run/media/alice/disk-\xff";
    insert_obj(
        &mut objects,
        "/org/freedesktop/UDisks2/block_devices/sdd1",
        vec![
            (
                BLOCK_IFACE,
                props(&[
                    ("Drive", Variant::from(drive)),
                    ("IdLabel", "Backup".into()),
                ]),
            ),
            (
                FILESYSTEM_IFACE,
                props(&[("MountPoints", mount_list(&[b"/mnt/subvol", non_utf8_media]))]),
            ),
        ],
    );

    let found = external_volumes_in(&objects);
    assert_eq!(found.len(), 1);
    assert_eq!(
        found[0].mount_point().unwrap().as_os_str().as_bytes(),
        non_utf8_media
    );
}

#[test]
fn hint_ignore_and_gvfs_hide_exclude_volumes() {
    let mut objects = Objects::new();
    let drive = path_val("/org/freedesktop/UDisks2/drives/usb0");
    insert_obj(
        &mut objects,
        drive.as_str(),
        vec![(DRIVE_IFACE, props(&[("Removable", true.into())]))],
    );
    insert_obj(
        &mut objects,
        "/org/freedesktop/UDisks2/block_devices/sde1",
        vec![
            (
                BLOCK_IFACE,
                props(&[
                    ("Drive", Variant::from(drive.clone())),
                    ("HintIgnore", true.into()),
                ]),
            ),
            (FILESYSTEM_IFACE, props(&[("MountPoints", mount_list(&[]))])),
        ],
    );
    let mut fstab_details = HashMap::<String, OwnedVariant>::new();
    fstab_details.insert(
        "opts".to_owned(),
        OwnedVariant::try_from(Variant::from(nul_bytes(b"defaults,noauto,x-gvfs-hide"))).unwrap(),
    );
    let config_entry = vec![("fstab".to_owned(), fstab_details)];
    let mut block_props = props(&[("Drive", Variant::from(drive))]);
    block_props.insert(
        "Configuration".to_owned(),
        OwnedVariant::try_from(Variant::from(config_entry)).unwrap(),
    );
    insert_obj(
        &mut objects,
        "/org/freedesktop/UDisks2/block_devices/sde2",
        vec![
            (BLOCK_IFACE, block_props),
            (FILESYSTEM_IFACE, props(&[("MountPoints", mount_list(&[]))])),
        ],
    );

    assert_eq!(external_volumes_in(&objects), []);
}

#[test]
fn has_active_siblings_detects_mounted_and_unlocked_partitions_on_same_drive() {
    let mut objects = Objects::new();
    let drive = path_val("/org/freedesktop/UDisks2/drives/multi");
    let p1 = path_val("/org/freedesktop/UDisks2/block_devices/sdf1");
    let p2 = path_val("/org/freedesktop/UDisks2/block_devices/sdf2");
    insert_obj(
        &mut objects,
        drive.as_str(),
        vec![(DRIVE_IFACE, props(&[("CanPowerOff", true.into())]))],
    );
    insert_obj(
        &mut objects,
        p1.as_str(),
        vec![
            (
                BLOCK_IFACE,
                props(&[("Drive", Variant::from(drive.clone()))]),
            ),
            (
                FILESYSTEM_IFACE,
                props(&[("MountPoints", mount_list(&[b"/run/media/alice/Part1"]))]),
            ),
        ],
    );
    insert_obj(
        &mut objects,
        p2.as_str(),
        vec![
            (
                BLOCK_IFACE,
                props(&[("Drive", Variant::from(drive.clone()))]),
            ),
            (
                FILESYSTEM_IFACE,
                props(&[("MountPoints", mount_list(&[b"/run/media/alice/Part2"]))]),
            ),
        ],
    );

    assert!(has_active_siblings(&objects, &drive, &p1, None));

    // Unmount p2 -> no active siblings remain for p1.
    insert_obj(
        &mut objects,
        p2.as_str(),
        vec![
            (
                BLOCK_IFACE,
                props(&[("Drive", Variant::from(drive.clone()))]),
            ),
            (FILESYSTEM_IFACE, props(&[("MountPoints", mount_list(&[]))])),
        ],
    );
    assert!(!has_active_siblings(&objects, &drive, &p1, None));
}

#[test]
fn system_mount_classification_allows_user_mounts_under_home_and_media() {
    assert!(is_system_mount(Path::new("/")));
    assert!(is_system_mount(Path::new("/boot")));
    assert!(is_system_mount(Path::new("/boot/efi")));
    assert!(is_system_mount(Path::new("/var/lib")));
    assert!(is_system_mount(Path::new("/usr/local")));
    assert!(is_system_mount(Path::new("/home")));
    assert!(is_system_mount(Path::new("/tmp")));
    assert!(is_system_mount(Path::new("/nix/store")));
    assert!(!is_system_mount(Path::new("/tmp/session/media/USB")));
    assert!(!is_system_mount(Path::new("/home/alice/usb")));
    assert!(!is_system_mount(Path::new("/run/media/alice/USB")));
    assert!(!is_system_mount(Path::new("/media/usb")));
}

#[test]
fn volume_name_strips_control_and_bidi_characters_and_caps_length() {
    let mut objects = Objects::new();
    let drive = path_val("/org/freedesktop/UDisks2/drives/usb_label");
    insert_obj(
        &mut objects,
        drive.as_str(),
        vec![(
            DRIVE_IFACE,
            props(&[
                ("Removable", true.into()),
                ("ConnectionBus", "usb".into()),
                ("Vendor", "Acme".into()),
                ("Model", "Stick".into()),
            ]),
        )],
    );
    insert_obj(
        &mut objects,
        "/org/freedesktop/UDisks2/block_devices/sde1",
        vec![
            (
                BLOCK_IFACE,
                props(&[
                    ("Drive", Variant::from(drive.clone())),
                    ("Device", Variant::from(nul_bytes(b"/dev/sde1"))),
                    ("IdLabel", "Backup\n\x1b[31m\u{202e}fdp.exe\0".into()),
                ]),
            ),
            (FILESYSTEM_IFACE, props(&[("MountPoints", mount_list(&[]))])),
        ],
    );
    insert_obj(
        &mut objects,
        "/org/freedesktop/UDisks2/block_devices/sde2",
        vec![
            (
                BLOCK_IFACE,
                props(&[
                    ("Drive", Variant::from(drive.clone())),
                    ("Device", Variant::from(nul_bytes(b"/dev/sde2"))),
                    ("IdLabel", Variant::from("A".repeat(300))),
                ]),
            ),
            (FILESYSTEM_IFACE, props(&[("MountPoints", mount_list(&[]))])),
        ],
    );
    insert_obj(
        &mut objects,
        "/org/freedesktop/UDisks2/block_devices/sde3",
        vec![
            (
                BLOCK_IFACE,
                props(&[
                    ("Drive", Variant::from(drive)),
                    ("Device", Variant::from(nul_bytes(b"/dev/sde3"))),
                    ("IdLabel", "\n\u{202e}\x00".into()),
                ]),
            ),
            (FILESYSTEM_IFACE, props(&[("MountPoints", mount_list(&[]))])),
        ],
    );

    let found = external_volumes_in(&objects);
    let by_dev = |dev: &str| {
        found
            .iter()
            .find(|volume| volume.device == Path::new(dev))
            .expect("volume found")
            .name
            .as_str()
    };
    assert_eq!(by_dev("/dev/sde1"), "Backup[31mfdp.exe");
    assert_eq!(by_dev("/dev/sde2").chars().count(), 128);
    assert_eq!(by_dev("/dev/sde3"), "Acme Stick");
}
