use super::*;

#[test]
fn the_processor_is_as_busy_as_its_ticks_not_idle() {
    let before = cpu_ticks("cpu  100 0 100 700 100 0 0 0 0 0\ncpu0 50 0 50 350 50 0 0 0 0 0\n");
    let now =
        cpu_ticks("cpu  200 0 200 1300 300 0 0 0 0 0\ncpu0 150 0 50 400 50 0 0 0 0 0\nintr 1");
    assert_eq!(now.len(), 2);
    assert!((busy_share(before[0], now[0]) - 0.2).abs() < 1e-9);
    assert!((busy_share(before[1], now[1]) - 100.0 / 150.0).abs() < 1e-9);
}

#[test]
fn memory_available_counts_as_free() {
    let (memory, swap) = memory(
        "MemTotal:       16000000 kB\nMemFree:  1000 kB\nMemAvailable:   12000000 kB\n\
             SwapTotal:  0 kB\nSwapFree: 0 kB\n",
    );
    assert_eq!(
        memory,
        Some(Used {
            used: 4_000_000 * 1024,
            total: 16_000_000 * 1024
        })
    );
    assert_eq!(swap, None);
}

#[test]
fn the_network_leaves_loopback_out() {
    let dev = "Inter-|   Receive |  Transmit\n face |bytes packets errs drop fifo frame compressed multicast|bytes\n\
                   lo: 500 5 0 0 0 0 0 0 500 5 0 0 0 0 0 0\n\
                   enp4s0: 1000 10 0 0 0 0 0 0 300 3 0 0 0 0 0 0\n\
                   wlan0: 24 1 0 0 0 0 0 0 6 1 0 0 0 0 0 0\n";
    assert_eq!(network_bytes(dev), (1024, 306));
}

#[test]
fn graphics_card_detects_non_amd_gpu_and_skips_firmware_framebuffer() {
    let dir = tempfile::tempdir().expect("tempdir");
    let drm = dir.path().join("drm");

    let fb_dev = drm.join("card0/device");
    fs::create_dir_all(fb_dev.join("hwmon/hwmon0")).expect("fb hwmon");
    fs::write(fb_dev.join("hwmon/hwmon0/temp1_input"), "40000\n").expect("fb temp");
    std::os::unix::fs::symlink(
        "/sys/bus/platform/drivers/simple-framebuffer",
        fb_dev.join("driver"),
    )
    .expect("fb driver");

    let gpu_dev = drm.join("card1/device");
    fs::create_dir_all(gpu_dev.join("hwmon/hwmon1")).expect("gpu hwmon");
    fs::write(gpu_dev.join("hwmon/hwmon1/temp1_input"), "52500\n").expect("gpu temp");
    std::os::unix::fs::symlink("/sys/bus/pci/drivers/xe", gpu_dev.join("driver"))
        .expect("gpu driver");

    let chosen = graphics_card_in(&drm).expect("non-amd GPU card must be detected");
    assert_eq!(chosen, gpu_dev);
    let temp = sensors_of(&chosen.join("hwmon"))
        .into_iter()
        .find_map(|sensor| temperature(&sensor, &["junction", "edge"]));
    assert_eq!(temp, Some(52.5));

    let dgpu_dev = drm.join("card2/device");
    fs::create_dir_all(&dgpu_dev).expect("dgpu");
    fs::write(dgpu_dev.join("gpu_busy_percent"), "15\n").expect("busy");
    fs::write(dgpu_dev.join("mem_info_vram_total"), "8589934592\n").expect("vram");
    assert_eq!(graphics_card_in(&drm), Some(dgpu_dev));
}

#[test]
fn cpu_temperature_reads_arm_hwmon_and_falls_back_to_thermal_zones() {
    let dir = tempfile::tempdir().expect("tempdir");
    let hwmon = dir.path().join("hwmon");
    let thermal = dir.path().join("thermal");
    fs::create_dir_all(hwmon.join("hwmon0")).expect("hwmon0");
    fs::create_dir_all(thermal.join("thermal_zone0")).expect("tz0");
    fs::create_dir_all(thermal.join("thermal_zone1")).expect("tz1");

    fs::write(hwmon.join("hwmon0/name"), "cpu-thermal\n").expect("name");
    fs::write(hwmon.join("hwmon0/temp1_input"), "48000\n").expect("temp");
    assert_eq!(cpu_temperature_in(&hwmon, &thermal), Some(48.0));

    fs::write(hwmon.join("hwmon0/name"), "unrelated_sensor\n").expect("other name");
    fs::write(thermal.join("thermal_zone0/type"), "gpu-thermal\n").expect("gpu tz");
    fs::write(thermal.join("thermal_zone0/temp"), "60000\n").expect("gpu temp");
    fs::write(thermal.join("thermal_zone1/type"), "cpu0-thermal\n").expect("cpu tz");
    fs::write(thermal.join("thermal_zone1/temp"), "45500\n").expect("cpu temp");
    assert_eq!(cpu_temperature_in(&hwmon, &thermal), Some(45.5));
}
