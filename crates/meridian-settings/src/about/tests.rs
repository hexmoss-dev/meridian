use super::*;

fn root(files: &[(&str, &str)]) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let root = std::env::temp_dir().join(format!(
        "meridian-about-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    fs::create_dir_all(&root).expect("the root made");
    for (path, text) in files {
        let file = root.join(path);
        fs::create_dir_all(file.parent().expect("a folder")).expect("a folder made");
        fs::write(file, text).expect("a file written");
    }
    root
}

const X86: &str = "processor\t: 0\nvendor_id\t: AuthenticAMD\n\
                   model name\t: AMD Ryzen 7 5800X  8-Core Processor\n\n\
                   processor\t: 1\nmodel name\t: AMD Ryzen 7 5800X  8-Core Processor\n";

fn arm(cores: &[(u32, u32)]) -> String {
    let mut cpuinfo = String::new();
    for (at, (implementer, part)) in cores.iter().enumerate() {
        let _ = write!(
            cpuinfo,
            "processor\t: {at}\nCPU implementer\t: {implementer:#x}\nCPU part\t: {part:#x}\n\n"
        );
    }
    cpuinfo
}

#[test]
fn a_processor_is_named_by_its_model_its_chip_or_its_cores() {
    assert_eq!(
        processor(X86, None).as_deref(),
        Some("AMD Ryzen 7 5800X 8-Core Processor × 2")
    );
    let phone = arm(&[(0x51, 0x805), (0x51, 0x805), (ARM, 0xd0d), (ARM, 0xd0d)]);
    assert_eq!(
        processor(&phone, Some("Snapdragon SM8250".to_owned())).as_deref(),
        Some("Snapdragon SM8250 × 4")
    );
    let board = arm(&[
        (ARM, 0xd0b),
        (ARM, 0xd0b),
        (ARM, 0xd05),
        (ARM, 0xd05),
        (ARM, 0xd05),
    ]);
    assert_eq!(
        processor(&board, None).as_deref(),
        Some("Cortex-A76 × 2, Cortex-A55 × 3")
    );
    assert_eq!(
        processor(&phone, None),
        Some(format!("{} × 4", std::env::consts::ARCH)),
        "cores not known"
    );
    assert_eq!(processor("", None), None);
}

#[test]
fn a_device_reads_what_the_kernel_shows_of_it() {
    let root = root(&[
        ("proc/sys/kernel/ostype", "Linux\n"),
        ("proc/sys/kernel/osrelease", "7.3.3-142.aarch64\n"),
        ("proc/cpuinfo", X86),
        (
            "proc/meminfo",
            "MemTotal:        7706400 kB\nMemFree: 1 kB\n",
        ),
        ("sys/firmware/devicetree/base/model", "Xiaomi Pad 6\0"),
        ("sys/block/sda/device/vendor", "UFS"),
        ("sys/block/sda/removable", "0\n"),
        ("sys/block/sda/size", "495042560\n"),
        ("sys/block/sdb/device/vendor", "UFS"),
        ("sys/block/sdb/removable", "0\n"),
        ("sys/block/sdb/size", "32768\n"),
        ("sys/block/sr0/device/vendor", "DVD"),
        ("sys/block/sr0/removable", "1\n"),
        ("sys/block/sr0/size", "1000000\n"),
        ("sys/block/mmcblk0boot0/device/type", "MMC"),
        ("sys/block/mmcblk0boot0/size", "8192\n"),
        ("sys/block/zram0/size", "16000000\n"),
    ]);
    let device = Device::read(&root);
    fs::remove_dir_all(&root).expect("the root removed");
    assert_eq!(
        device,
        Device {
            system: None,
            kernel: Some("Linux 7.3.3-142.aarch64".to_owned()),
            model: Some("Xiaomi Pad 6".to_owned()),
            processor: Some("AMD Ryzen 7 5800X 8-Core Processor × 2".to_owned()),
            memory: Some("7.3\u{a0}GiB".to_owned()),
            storage: Some("253.5\u{a0}GB".to_owned()),
        }
    );
}

#[test]
fn a_model_left_unfilled_by_the_maker_is_the_boards() {
    let dmi = |files: &[(&str, &str)]| {
        let files: Vec<(String, &str)> = files
            .iter()
            .map(|(name, text)| (format!("sys/class/dmi/id/{name}"), *text))
            .collect();
        let files: Vec<(&str, &str)> = files
            .iter()
            .map(|(name, text)| (name.as_str(), *text))
            .collect();
        let root = root(&files);
        let model = model(&root);
        fs::remove_dir_all(&root).expect("the root removed");
        model
    };
    assert_eq!(
        dmi(&[
            ("sys_vendor", "Dell Inc.\n"),
            ("product_name", "XPS 13 9310\n")
        ])
        .as_deref(),
        Some("Dell Inc. XPS 13 9310")
    );
    assert_eq!(
        dmi(&[
            ("sys_vendor", "HP\n"),
            ("product_name", "HP EliteBook 840 G8\n")
        ])
        .as_deref(),
        Some("HP EliteBook 840 G8")
    );
    assert_eq!(
        dmi(&[
            ("sys_vendor", "LENOVO\n"),
            ("product_name", "20XW0055GE\n"),
            ("product_version", "ThinkPad X1 Carbon Gen 9\n"),
        ])
        .as_deref(),
        Some("LENOVO ThinkPad X1 Carbon Gen 9")
    );
    assert_eq!(
        dmi(&[
            ("sys_vendor", "To Be Filled By O.E.M.\n"),
            ("product_name", "To Be Filled By O.E.M.\n"),
            ("board_vendor", "ASRock\n"),
            ("board_name", "B550M Steel Legend\n"),
        ])
        .as_deref(),
        Some("ASRock B550M Steel Legend")
    );
    assert_eq!(dmi(&[]), None);
}

#[test]
fn a_name_for_the_network_keeps_letters_and_digits() {
    assert_eq!(network_name("Studio PC"), "studio-pc");
    assert_eq!(network_name("Олена's  Laptop!"), "s-laptop");
    assert_eq!(network_name("  --  "), "");
    assert_eq!(network_name(&"a".repeat(70)).len(), 63);
}
