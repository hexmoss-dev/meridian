use super::*;

#[test]
fn output_audible_rejects_muted_zero_volume_and_missing_default_sink() {
    let mut sound = Sound::default();
    assert!(!output_audible(&sound), "no default output");

    sound.default_output = Some("alsa_output.speakers".to_owned());
    sound.volume = 0.0;
    assert!(!output_audible(&sound), "zero volume");

    sound.volume = 0.5;
    sound.muted = true;
    assert!(!output_audible(&sound), "muted output");

    sound.muted = false;
    assert!(output_audible(&sound), "unmuted positive volume");
}

#[test]
fn available_property_excludes_virtual_auto_null_dummy_sink() {
    let mut state = AudioState::default();
    assert_eq!(bool::try_from(value_of(&state, "Available")), Ok(false));

    state.sound.default_output = Some("auto_null".to_owned());
    assert_eq!(bool::try_from(value_of(&state, "Available")), Ok(false));

    state.sound.default_output = Some("alsa_output.pci-0000_00_1f.3.analog-stereo".to_owned());
    assert_eq!(bool::try_from(value_of(&state, "Available")), Ok(true));
}

fn at(ms: u64) -> Instant {
    thread_local!(static START: Instant = Instant::now());
    START.with(|start| *start + Duration::from_millis(ms))
}

#[test]
fn volume_pacer_applies_first_immediately_coalesces_bursts_and_defers_route_saves() {
    let mut pacer = VolumePacer::default();
    assert_eq!(
        pacer.submit(VolumeTarget::Output, 0.50, at(1_000)),
        VolumeAction::ApplyNow {
            value: 0.50,
            save: true,
        }
    );
    // Calls inside VOLUME_PACE coalesce to the latest value.
    assert_eq!(
        pacer.submit(VolumeTarget::Output, 0.55, at(1_008)),
        VolumeAction::Defer(VOLUME_PACE.saturating_sub(Duration::from_millis(8)))
    );
    assert_eq!(
        pacer.submit(VolumeTarget::Output, 0.62, at(1_016)),
        VolumeAction::Defer(VOLUME_PACE.saturating_sub(Duration::from_millis(16)))
    );
    assert_eq!(
        pacer.flush_due(at(1_000) + VOLUME_PACE),
        (vec![(VolumeTarget::Output, 0.62)], None)
    );
    // Follow-up inside ROUTE_SAVE_DELAY applies immediately without repeating route save.
    assert_eq!(
        pacer.submit(
            VolumeTarget::Output,
            0.70,
            at(1_000) + VOLUME_PACE * 2 + Duration::from_millis(10)
        ),
        VolumeAction::ApplyNow {
            value: 0.70,
            save: false,
        }
    );
    // After ROUTE_SAVE_DELAY of quiet, a single write saves immediately again.
    assert_eq!(
        pacer.submit(
            VolumeTarget::Output,
            0.75,
            at(1_000) + VOLUME_PACE * 2 + Duration::from_millis(10) + ROUTE_SAVE_DELAY
        ),
        VolumeAction::ApplyNow {
            value: 0.75,
            save: true,
        }
    );
}

#[test]
fn volume_pacer_flushes_unsaved_route_before_switching_device_or_profile() {
    let mut pacer = VolumePacer::default();
    assert_eq!(
        pacer.submit(VolumeTarget::Output, 0.40, at(1_000)),
        VolumeAction::ApplyNow {
            value: 0.40,
            save: true,
        }
    );
    assert_eq!(
        pacer.submit(
            VolumeTarget::Output,
            0.65,
            at(1_000) + VOLUME_PACE + Duration::from_millis(10)
        ),
        VolumeAction::ApplyNow {
            value: 0.65,
            save: false,
        }
    );
    assert!(pacer.mark_unsaved(VolumeTarget::Output));
    assert!(pacer.drop_output_for_switch());
    assert!(!pacer.drop_output_for_switch());

    assert!(pacer.mark_unsaved(VolumeTarget::Input));
    assert!(pacer.drop_input_for_switch());
    assert!(!pacer.drop_input_for_switch());
}

#[test]
fn levels_caps_distinct_watchers_and_keeps_existing_watcher_idempotent() {
    let _running = meridian_loop::Loop::new().expect("event loop");
    let mut levels = Levels::default();
    for slot in 0..MAX_LEVEL_WATCHERS {
        let sender = format!(":1.{slot}");
        assert!(levels.may_watch(&sender));
        levels
            .watchers
            .insert(sender, Task::start(std::future::pending()));
    }
    assert!(
        levels.may_watch(":1.0"),
        "existing watcher must remain idempotent at the cap"
    );
    assert!(
        !levels.may_watch(":1.999"),
        "distinct watcher past MAX_LEVEL_WATCHERS must be rejected"
    );
    levels.watchers.remove(":1.0");
    assert!(levels.may_watch(":1.999"));
}
