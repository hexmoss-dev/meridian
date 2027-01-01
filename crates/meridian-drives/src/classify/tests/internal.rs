use super::*;

fn fstab_config(dir: Option<&[u8]>, opts: Option<&[u8]>) -> OwnedVariant {
    let mut details = HashMap::<String, OwnedVariant>::new();
    if let Some(dir) = dir {
        details.insert(
            "dir".to_owned(),
            OwnedVariant::try_from(Variant::from(nul_bytes(dir))).unwrap(),
        );
    }
    if let Some(opts) = opts {
        details.insert(
            "opts".to_owned(),
            OwnedVariant::try_from(Variant::from(nul_bytes(opts))).unwrap(),
        );
    }
    OwnedVariant::try_from(Variant::from(vec![("fstab".to_owned(), details)])).unwrap()
}

fn insert_internal_fs(
    objects: &mut Objects,
    path: &str,
    drive: &OwnedObjectPath,
    label: &str,
    mounts: &[&[u8]],
    part_type: Option<&str>,
) {
    let mut ifaces = vec![
        (
            BLOCK_IFACE,
            props(&[
                ("Drive", Variant::from(drive.clone())),
                ("HintSystem", true.into()),
                ("IdLabel", label.into()),
            ]),
        ),
        (
            FILESYSTEM_IFACE,
            props(&[("MountPoints", mount_list(mounts))]),
        ),
    ];
    if let Some(kind) = part_type {
        ifaces.push((PARTITION_IFACE, props(&[("Type", kind.into())])));
    }
    insert_obj(objects, path, ifaces);
}

#[test]
fn internal_volumes_include_unmounted_hint_system_and_skip_external_and_firmware() {
    let mut objects = Objects::new();
    let nvme = path_val("/org/freedesktop/UDisks2/drives/nvme0");
    let usb = path_val("/org/freedesktop/UDisks2/drives/usb0");
    insert_obj(
        &mut objects,
        nvme.as_str(),
        vec![(DRIVE_IFACE, props(&[("ConnectionBus", "pci".into())]))],
    );
    insert_obj(
        &mut objects,
        usb.as_str(),
        vec![(
            DRIVE_IFACE,
            props(&[
                ("ConnectionBus", "usb".into()),
                ("CanPowerOff", true.into()),
            ]),
        )],
    );
    insert_internal_fs(
        &mut objects,
        "/org/freedesktop/UDisks2/block_devices/nvme0n1p4",
        &nvme,
        "OS A",
        &[],
        Some("ebd0a0a2-b9e5-4433-87c0-68b6b72699c7"),
    );
    insert_internal_fs(
        &mut objects,
        "/org/freedesktop/UDisks2/block_devices/nvme0n1p1",
        &nvme,
        "EFI",
        &[],
        Some("C12A7328-F81F-11D2-BA4B-00A0C93EC93B"),
    );
    let mut boot_props = props(&[
        ("Drive", Variant::from(nvme)),
        ("HintSystem", true.into()),
        ("IdLabel", "Boot".into()),
    ]);
    boot_props.insert(
        "Configuration".to_owned(),
        fstab_config(Some(b"/boot"), Some(b"noauto")),
    );
    insert_obj(
        &mut objects,
        "/org/freedesktop/UDisks2/block_devices/nvme0n1p2",
        vec![
            (BLOCK_IFACE, boot_props),
            (FILESYSTEM_IFACE, props(&[("MountPoints", mount_list(&[]))])),
        ],
    );
    insert_internal_fs(
        &mut objects,
        "/org/freedesktop/UDisks2/block_devices/sdb1",
        &usb,
        "Portable",
        &[],
        None,
    );

    let internal = internal_volumes_in(&objects);
    assert_eq!(internal.len(), 1, "{internal:?}");
    assert_eq!(internal[0].name, "OS A");
    assert!(!internal[0].removable);
    assert_eq!(internal[0].state, VolumeState::Unmounted);
    assert_eq!(internal[0].icon, "drive-harddisk");

    let external = external_volumes_in(&objects);
    assert_eq!(external.len(), 1);
    assert_eq!(external[0].name, "Portable");
}

#[test]
fn internal_volumes_prefer_root_and_filter_non_root_system_mounts() {
    let mut objects = Objects::new();
    let nvme = path_val("/org/freedesktop/UDisks2/drives/nvme0");
    insert_obj(
        &mut objects,
        nvme.as_str(),
        vec![(DRIVE_IFACE, props(&[("ConnectionBus", "pci".into())]))],
    );
    insert_internal_fs(
        &mut objects,
        "/org/freedesktop/UDisks2/block_devices/nvme0n1p3",
        &nvme,
        "Home",
        &[b"/home"],
        None,
    );
    insert_internal_fs(
        &mut objects,
        "/org/freedesktop/UDisks2/block_devices/nvme0n1p5",
        &nvme,
        "Core Linux",
        &[b"/home", b"/", b"/mnt/top"],
        None,
    );
    insert_internal_fs(
        &mut objects,
        "/org/freedesktop/UDisks2/block_devices/nvme0n1p6",
        &nvme,
        "Games",
        &[b"/run/media/alice/Games"],
        None,
    );

    let internal = internal_volumes_in(&objects);
    let names: Vec<&str> = internal.iter().map(|vol| vol.name.as_str()).collect();
    assert_eq!(names, vec!["Core Linux", "Games"], "{internal:?}");
    assert_eq!(internal[0].mount_point(), Some(Path::new("/")));
    assert_eq!(
        internal[1].mount_point(),
        Some(Path::new("/run/media/alice/Games"))
    );
}

#[test]
fn internal_volumes_handle_luks_and_lvm() {
    let mut objects = Objects::new();
    let nvme = path_val("/org/freedesktop/UDisks2/drives/nvme0");
    let root_ref = path_val("/");
    insert_obj(
        &mut objects,
        nvme.as_str(),
        vec![(DRIVE_IFACE, props(&[("ConnectionBus", "pci".into())]))],
    );
    let locked_path = path_val("/org/freedesktop/UDisks2/block_devices/nvme0n1p7");
    insert_obj(
        &mut objects,
        locked_path.as_str(),
        vec![
            (
                BLOCK_IFACE,
                props(&[
                    ("Drive", Variant::from(nvme.clone())),
                    ("HintSystem", true.into()),
                    ("IdLabel", "Internal Vault".into()),
                ]),
            ),
            (
                ENCRYPTED_IFACE,
                props(&[("CleartextDevice", Variant::from(root_ref.clone()))]),
            ),
        ],
    );
    let enc_outer = path_val("/org/freedesktop/UDisks2/block_devices/nvme0n1p8");
    let enc_inner = path_val("/org/freedesktop/UDisks2/block_devices/dm_0");
    insert_obj(
        &mut objects,
        enc_outer.as_str(),
        vec![
            (
                BLOCK_IFACE,
                props(&[
                    ("Drive", Variant::from(nvme.clone())),
                    ("HintSystem", true.into()),
                ]),
            ),
            (
                ENCRYPTED_IFACE,
                props(&[("CleartextDevice", Variant::from(enc_inner.clone()))]),
            ),
        ],
    );
    insert_obj(
        &mut objects,
        enc_inner.as_str(),
        vec![
            (
                BLOCK_IFACE,
                props(&[
                    ("Drive", Variant::from(root_ref.clone())),
                    ("CryptoBackingDevice", Variant::from(enc_outer.clone())),
                    ("IdLabel", "Open Archive".into()),
                ]),
            ),
            (FILESYSTEM_IFACE, props(&[("MountPoints", mount_list(&[]))])),
        ],
    );
    insert_internal_fs(
        &mut objects,
        "/org/freedesktop/UDisks2/block_devices/dm_1",
        &root_ref,
        "LVM Data",
        &[],
        None,
    );

    let internal = internal_volumes_in(&objects);
    let names: Vec<&str> = internal.iter().map(|vol| vol.name.as_str()).collect();
    assert_eq!(names, vec!["Internal Vault", "LVM Data", "Open Archive"]);
    assert_eq!(internal[0].state, VolumeState::Locked);
    assert_eq!(internal[0].icon, "drive-harddisk-encrypted");
    assert_eq!(internal[0].encrypted, Some(locked_path));
    assert_eq!(internal[1].drive, None);
    assert_eq!(internal[1].icon, "drive-harddisk");
    assert_eq!(internal[2].drive, Some(nvme));
    assert_eq!(internal[2].encrypted, Some(enc_outer));
}

#[test]
fn internal_volumes_honor_gvfs_show_and_hide() {
    let mut objects = Objects::new();
    let nvme = path_val("/org/freedesktop/UDisks2/drives/nvme0");
    insert_obj(
        &mut objects,
        nvme.as_str(),
        vec![(DRIVE_IFACE, props(&[("ConnectionBus", "pci".into())]))],
    );
    let mut shown_boot = props(&[
        ("Drive", Variant::from(nvme.clone())),
        ("HintSystem", true.into()),
        ("IdLabel", "Shown Boot".into()),
    ]);
    shown_boot.insert(
        "Configuration".to_owned(),
        fstab_config(Some(b"/boot"), Some(b"noauto,x-gvfs-show")),
    );
    insert_obj(
        &mut objects,
        "/org/freedesktop/UDisks2/block_devices/nvme0n1p9",
        vec![
            (BLOCK_IFACE, shown_boot),
            (FILESYSTEM_IFACE, props(&[("MountPoints", mount_list(&[]))])),
        ],
    );
    let mut hidden_data = props(&[
        ("Drive", Variant::from(nvme)),
        ("HintSystem", true.into()),
        ("IdLabel", "Hidden Data".into()),
    ]);
    hidden_data.insert(
        "Configuration".to_owned(),
        fstab_config(Some(b"/mnt/secret"), Some(b"noauto,x-gvfs-hide")),
    );
    insert_obj(
        &mut objects,
        "/org/freedesktop/UDisks2/block_devices/nvme0n1p10",
        vec![
            (BLOCK_IFACE, hidden_data),
            (FILESYSTEM_IFACE, props(&[("MountPoints", mount_list(&[]))])),
        ],
    );

    let internal = internal_volumes_in(&objects);
    assert_eq!(internal.len(), 1, "{internal:?}");
    assert_eq!(internal[0].name, "Shown Boot");
    assert_eq!(internal[0].state, VolumeState::Unmounted);
}
