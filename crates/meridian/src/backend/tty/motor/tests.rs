use std::collections::HashMap;

use super::*;

fn bitmap(bits: &[u16]) -> String {
    let width = usize::BITS as usize;
    let mut words = vec![0u64; 2 + 0x7f / width];
    for &bit in bits {
        let bit = usize::from(bit);
        words[bit / width] |= 1 << (bit % width);
    }
    while words.len() > 1 && words.last() == Some(&0) {
        words.pop();
    }
    let written: Vec<String> = words.iter().rev().map(|word| format!("{word:x}")).collect();
    written.join(" ")
}

struct Sysfs {
    _root: tempfile::TempDir,
    class: PathBuf,
}

impl Sysfs {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let class = root.path().join("class/input");
        fs::create_dir_all(&class).unwrap();
        Self { _root: root, class }
    }

    fn device(&self, node: &str, name: &str, events: &[u16], feedback: &[u16]) -> PathBuf {
        let device = self.class.join(node).join("device");
        fs::create_dir_all(device.join("capabilities")).unwrap();
        fs::write(device.join("name"), format!("{name}\n")).unwrap();
        fs::write(device.join("capabilities/ev"), bitmap(events)).unwrap();
        fs::write(device.join("capabilities/ff"), bitmap(feedback)).unwrap();
        device
    }

    fn found(&self, properties: &[(&str, &str)]) -> Option<(PathBuf, Drive, bool)> {
        let properties: HashMap<&str, &str> = properties.iter().copied().collect();
        found(&self.class, |_, key| {
            properties.get(key).map(|value| (*value).to_owned())
        })
    }
}

#[test]
fn a_capability_bitmap_is_read_word_by_word() {
    let feedback = bitmap(&[FF_RUMBLE, FF_PERIODIC, FF_SINE, FF_GAIN]);
    assert!(has(&feedback, 0x50));
    assert!(has(&feedback, 0x51));
    assert!(!has(&feedback, 0x52));
    assert!(!has(&feedback, 0x00));
    assert!(has("200001", 0x15));
    assert!(has("200001", 0));
    assert!(!has("200001", 1));
    assert!(!has("", 0));
}

#[test]
fn the_motor_does_force_feedback_and_is_no_gamepad() {
    let sysfs = Sysfs::new();
    let rumble = [FF_RUMBLE];
    sysfs.device("event3", "Gamepad", &[0, 1, 3, EV_FF], &rumble);
    assert_eq!(sysfs.found(&[]), None);
    // Synchronization and force feedback, and another kind beside them.
    sysfs.device("event7", "pm8xxx-vibrator", &[0, 4, EV_FF], &rumble);
    assert_eq!(
        sysfs.found(&[]),
        Some((
            PathBuf::from("/dev/input/event7"),
            Drive::Pulses(Wave::Rumble),
            false
        ))
    );
    sysfs.device(
        "event7",
        "pm8xxx-vibrator",
        &[0, EV_FF],
        &[FF_RUMBLE, FF_GAIN],
    );
    assert_eq!(sysfs.found(&[]).map(|(_, _, gain)| gain), Some(true));
}

#[test]
fn a_pulse_is_a_sine_else_a_constant_force_else_a_rumble() {
    let all = bitmap(&[FF_RUMBLE, FF_PERIODIC, FF_SINE, FF_CONSTANT]);
    assert_eq!(wave(&all), Some(Wave::Periodic));
    // A periodic effect is taken only in the waveforms the driver has.
    let no_sine = bitmap(&[FF_RUMBLE, FF_PERIODIC, FF_CONSTANT]);
    assert_eq!(wave(&no_sine), Some(Wave::Constant));
    assert_eq!(wave(&bitmap(&[FF_RUMBLE])), Some(Wave::Rumble));
    assert_eq!(wave(&bitmap(&[FF_GAIN])), None);
}

#[test]
fn a_motor_that_only_rumbles_gets_ticks_long_enough_to_spin_up() {
    let rumble = Drive::Pulses(Wave::Rumble);
    let constant = Drive::Pulses(Wave::Constant);
    for feel in [Feel::Key, Feel::Press, Feel::Edge, Feel::Control] {
        assert_eq!(
            spec(&rumble, feel),
            Spec::Pulse(Wave::Rumble, RUMBLE_SHORTEST)
        );
        let Spec::Pulse(_, length) = spec(&constant, feel) else {
            panic!("no pulse for {feel:?}");
        };
        assert!((12..RUMBLE_SHORTEST).contains(&length), "{feel:?}");
    }
    assert_eq!(spec(&rumble, Feel::Urgent), Spec::Pulse(Wave::Rumble, 400));
}

const QCOM: &[u16] = &[FF_RUMBLE, FF_PERIODIC, FF_CONSTANT, FF_CUSTOM, FF_GAIN];

#[test]
fn a_profiled_driver_clicks_for_ticks_and_buzzes_for_the_rest() {
    let sysfs = Sysfs::new();
    sysfs.device("event2", "qcom-spmi-haptics", &[0, EV_FF], QCOM);
    let (_, drive, gain) = sysfs.found(&[]).expect("the motor");
    assert!(gain);
    let Drive::Clicks { buzz, clicks } = &drive else {
        panic!("no clicks: {drive:?}");
    };
    assert_eq!(*buzz, Wave::Constant);
    assert_eq!(clicks.rate, 9);
    assert_eq!(clicks.millivolts, [3600, 5000, 6000]);
    let millivolts = |feel| match spec(&drive, feel) {
        Spec::Click { millivolts, .. } => millivolts,
        Spec::Pulse(..) => panic!("{feel:?} buzzes"),
    };
    assert_eq!(millivolts(Feel::Key), 3600);
    assert_eq!(millivolts(Feel::Control), 5000);
    assert_eq!(millivolts(Feel::Edge), 5000);
    assert_eq!(millivolts(Feel::Press), 6000);
    assert_eq!(
        spec(&drive, Feel::Notification),
        Spec::Pulse(Wave::Constant, 150)
    );
    // Without custom effects, the driver plays what any driver does.
    sysfs.device(
        "event2",
        "qcom-spmi-haptics",
        &[0, EV_FF],
        &[FF_RUMBLE, FF_PERIODIC, FF_CONSTANT, FF_GAIN],
    );
    let (_, drive, _) = sysfs.found(&[]).expect("the motor");
    assert_eq!(drive, Drive::Pulses(Wave::Constant));
}

#[test]
fn custom_effects_go_only_to_a_driver_with_a_profile() {
    let sysfs = Sysfs::new();
    sysfs.device("event2", "cs40l50", &[0, EV_FF], QCOM);
    let (_, drive, _) = sysfs.found(&[]).expect("the motor");
    assert_eq!(drive, Drive::Pulses(Wave::Constant));
    for feel in Feel::ALL {
        assert!(matches!(spec(&drive, feel), Spec::Pulse(..)), "{feel:?}");
    }
}

#[test]
fn a_board_tunes_its_clicks_the_device_tree_first() {
    let sysfs = Sysfs::new();
    let device = sysfs.device("event2", "qcom-spmi-haptics", &[0, EV_FF], QCOM);
    let clicks = |properties: &[(&str, &str)]| match sysfs.found(properties) {
        Some((_, Drive::Clicks { clicks, .. }, _)) => clicks,
        other => panic!("no clicks: {other:?}"),
    };
    // 165 Hz by the profile, 290 samples at 16 kHz.
    assert_eq!(clicks(&[]).samples.len(), 290);
    let tuned = [
        ("MERIDIAN_HAPTICS_RESONANCE_HZ", "200"),
        ("MERIDIAN_HAPTICS_SOFT_MV", "4000"),
        ("MERIDIAN_HAPTICS_STRONG_MV", "nine"),
        ("MERIDIAN_HAPTICS_BRAKE", "0.5"),
    ];
    let by_udev = clicks(&tuned);
    assert_eq!(by_udev.samples, click(200.0, 16_000.0, 0.5));
    assert_eq!(by_udev.millivolts, [4000, 5000, 6000]);
    // The board's own period, 5880 us, over the property.
    let of_node = device.join("device/of_node");
    fs::create_dir_all(&of_node).unwrap();
    fs::write(of_node.join("qcom,lra-period-us"), 5880u32.to_be_bytes()).unwrap();
    let by_tree = clicks(&tuned);
    assert_eq!(by_tree.samples, click(1e6 / 5880.0, 16_000.0, 0.5));
    // One past what a motor rings at is left for the next.
    fs::write(of_node.join("qcom,lra-period-us"), 100u32.to_be_bytes()).unwrap();
    assert_eq!(clicks(&tuned).samples, by_udev.samples);
}

#[test]
fn a_click_drives_two_and_a_half_cycles_and_brakes_against_the_swing() {
    let samples = click(165.0, 16_000.0, 0.6);
    assert_eq!(samples.len(), 290);
    let (driven, brake) = samples.split_at(242);
    assert_eq!(driven[0], 0);
    // Rising from 0.7 to all of the most over the first half-cycle.
    let first_peak = driven[..48].iter().copied().max().unwrap();
    assert!((100..=112).contains(&first_peak), "{first_peak}");
    assert_eq!(driven.iter().copied().max(), Some(127));
    assert_eq!(driven.iter().copied().min(), Some(-127));
    // The last half-cycle driven went up, so the brake pushes up too
    // against the swing down that follows, at 0.6 of the most.
    assert!(driven[242 - 24] > 100, "{}", driven[242 - 24]);
    assert!(brake.iter().all(|&sample| sample >= 0));
    assert_eq!(brake.iter().copied().max(), Some(76));
    assert!(samples.iter().all(|sample| (-127..=127).contains(sample)));
}

#[test]
fn effects_are_laid_out_as_the_kernel_reads_them() {
    let effect = pulse(Wave::Rumble, 0xc000, 400);
    assert_eq!(effect.type_, FF_RUMBLE);
    assert_eq!(effect.id, -1);
    assert_eq!((effect.replay.delay, effect.replay.length), (0, 400));
    let first = effect.u[0].to_ne_bytes();
    assert_eq!(first[0..2], 0xc000u16.to_ne_bytes());
    assert_eq!(first[2..4], 0xc000u16.to_ne_bytes());
    let size = libc::Ioctl::try_from(size_of::<libc::ff_effect>()).unwrap();
    assert_eq!((EVIOCSFF >> 16) & 0x3fff, size);

    let data = [9i16, 3600, 0, 40, -40];
    let effect = custom(&data);
    assert_eq!((effect.type_, effect.replay.length), (FF_PERIODIC, 0));
    let bytes: Vec<u8> = effect
        .u
        .iter()
        .flat_map(|word| word.to_ne_bytes())
        .collect();
    assert_eq!(bytes[0..2], FF_CUSTOM.to_ne_bytes());
    assert_eq!(bytes[20..24], 5u32.to_ne_bytes());
    let pointer = usize::from_ne_bytes(bytes[24..24 + size_of::<usize>()].try_into().unwrap());
    assert_eq!(pointer, data.as_ptr().addr());
}

#[test]
fn feels_share_effects_within_a_driver_s_room() {
    let sysfs = Sysfs::new();
    sysfs.device("event2", "qcom-spmi-haptics", &[0, EV_FF], QCOM);
    let (_, clicks, _) = sysfs.found(&[]).expect("the motor");
    for drive in [
        clicks,
        Drive::Pulses(Wave::Rumble),
        Drive::Pulses(Wave::Periodic),
    ] {
        let mut specs: Vec<Spec> = Vec::new();
        for feel in Feel::ALL {
            let spec = spec(&drive, feel);
            if !specs.contains(&spec) {
                specs.push(spec);
            }
        }
        // Drivers have as few as eight effects for the whole device.
        assert!(specs.len() <= 5, "{drive:?}: {specs:?}");
    }
}
