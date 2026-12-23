use super::starting_scale;

#[test]
fn dense_displays_start_at_twice_and_others_as_they_are() {
    // A tablet, a 4K laptop, a 4K 27-inch monitor and a 1080p laptop.
    assert_eq!(starting_scale((1800, 2880).into(), (148, 237).into()), 2.0);
    assert_eq!(starting_scale((3840, 2160).into(), (344, 194).into()), 2.0);
    assert_eq!(starting_scale((3840, 2160).into(), (597, 336).into()), 1.0);
    assert_eq!(starting_scale((1920, 1080).into(), (294, 165).into()), 1.0);
}

#[test]
fn a_display_of_unknown_or_shape_only_size_starts_as_it_is() {
    assert_eq!(starting_scale((3840, 2160).into(), (0, 0).into()), 1.0);
    assert_eq!(starting_scale((3840, 2160).into(), (160, 90).into()), 1.0);
}

#[test]
fn a_small_dense_display_keeps_its_room() {
    assert_eq!(starting_scale((1080, 1920).into(), (62, 110).into()), 1.0);
}

#[test]
fn configure_outputs_test_only_checks_backend_modes() {
    use calloop::EventLoop;

    use super::{
        Change, ConfigureError, Head, Mode, Output, PhysicalProperties, Setting, Subpixel,
    };
    use crate::{
        config::{BackendKind, Config, SettingsSource},
        geometry::Size,
        state::State,
    };

    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from((64, 48))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
    let missing = Output::new(
        "GHOST-1".to_owned(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: String::new(),
            model: String::new(),
            serial_number: String::new(),
        },
    );
    state.heads.push(Head {
        output: missing.clone(),
        variable_refresh_rate: false,
        refresh_following: false,
    });
    let err = state
        .configure_outputs(
            vec![(
                missing,
                Setting::Enabled(Change {
                    mode: Some(Mode {
                        size: (128, 96).into(),
                        refresh: 60_000,
                    }),
                    ..Change::default()
                }),
            )],
            true,
        )
        .expect_err("test_only must validate backend mode support");
    assert!(matches!(err, ConfigureError::Mode { .. }));
}

#[test]
fn configure_outputs_rolls_back_on_mid_loop_set_mode_failure() {
    use calloop::EventLoop;

    use super::{Change, ConfigureError, Mode, Setting};
    use crate::{
        config::{BackendKind, Config, SettingsSource},
        geometry::Size,
        state::State,
    };

    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 2 },
        output_size: Some(Size::from((64, 48))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
    let first = state.shell.outputs[0].clone();
    let second = state.shell.outputs[1].clone();
    let initial_mode = first.current_mode().expect("initial mode");
    let invalid_gpu_mode = Mode {
        size: (1_000_000, 1_000_000).into(),
        refresh: 60_000,
    };

    // Earlier disable must not stick if a later output's set_mode fails.
    let err = state
        .configure_outputs(
            vec![
                (first.clone(), Setting::Disabled),
                (
                    second.clone(),
                    Setting::Enabled(Change {
                        mode: Some(invalid_gpu_mode),
                        ..Change::default()
                    }),
                ),
            ],
            false,
        )
        .expect_err("oversized mode must fail");
    assert!(matches!(err, ConfigureError::Mode { .. }));
    assert!(state.enabled(&first));
    assert!(state.enabled(&second));

    // Earlier mode change must roll back on both output state and backend images.
    let err = state
        .configure_outputs(
            vec![
                (
                    first.clone(),
                    Setting::Enabled(Change {
                        mode: Some(Mode {
                            size: (128, 96).into(),
                            refresh: 60_000,
                        }),
                        ..Change::default()
                    }),
                ),
                (
                    second.clone(),
                    Setting::Enabled(Change {
                        mode: Some(invalid_gpu_mode),
                        ..Change::default()
                    }),
                ),
            ],
            false,
        )
        .expect_err("second oversized mode must fail");
    assert!(matches!(err, ConfigureError::Mode { .. }));
    assert_eq!(first.current_mode(), Some(initial_mode));
    state.frame();
    let crate::backend::Backend::Headless(headless) = &mut state.backend else {
        panic!("expected headless backend");
    };
    let drawn = headless
        .drawn_image(&first)
        .expect("first output image still valid");
    assert_eq!((drawn.width, drawn.height), (64, 48));
}

#[test]
fn switch_hdr_off_succeeds_even_if_restoring_eight_bit_fails() {
    let mut called_eight_bit = false;
    let outcome = super::apply_hdr_switch(
        &mut called_eight_bit,
        "DP-1",
        false,
        true,
        |_, on| {
            assert!(!on);
            Ok(())
        },
        |called, on| {
            assert!(!on);
            *called = true;
            Err(anyhow::anyhow!("8-bit swapchain refused"))
        },
    );
    assert!(called_eight_bit);
    assert!(outcome.is_ok());

    let mut unused = ();
    let failed_hdr = super::apply_hdr_switch(
        &mut unused,
        "DP-1",
        true,
        false,
        |(), _| Err(anyhow::anyhow!("HDR modeset refused")),
        |(), _| unreachable!("10-bit restore should not run on HDR enable"),
    );
    assert!(failed_hdr.is_err());
}
