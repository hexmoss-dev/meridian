use super::{
    commit::{
        connector_link_status_reset, crtc_color_resets, plane_rotation_reset, signal_needs_modeset,
        try_vrr_modeset_fallback,
    },
    cursor::{
        CursorFit, FitResult, cursor_cache_matches, cursor_hold_active, cursor_in_bounds,
        cursor_moved_in_bounds, cursor_plane_allowed, cursor_size_for, cursor_sizes,
        fit_cursor_state, unheld_cursor_moved,
    },
    direct::{DirectChanges, DirectMode, direct_source_rect, submit_direct_commit},
    frame::{AheadCheck, AheadCommitCheck, CompositedChanges, composited_queue_outcome},
    swapchain::{CandidateError, raw_damage_bounds, select_swapchain},
    *,
};
use crate::geometry::Buffer;

#[test]
fn a_cursor_plane_has_the_smallest_buffers_holding_the_cursor() {
    let sizes = cursor_sizes((512, 512));
    assert_eq!(sizes, [(64, 64), (128, 128), (256, 256), (512, 512)]);
    assert_eq!(cursor_sizes((64, 64)), [(64, 64)]);
    assert_eq!(cursor_sizes((256, 128)), [(64, 64), (256, 128)]);
    let area = |w, h| Size::<i32, Physical>::from((w, h));
    assert_eq!(
        cursor_size_for(&sizes, area(48, 48), Transform::_270),
        Some((64, 64))
    );
    assert_eq!(
        cursor_size_for(&sizes, area(65, 30), Transform::Normal),
        Some((128, 128))
    );
    assert_eq!(
        cursor_size_for(&sizes, area(600, 10), Transform::Normal),
        None
    );
    // A size the card turned down is left out.
    let kept = [(128, 128), (512, 512)];
    assert_eq!(
        cursor_size_for(&kept, area(48, 48), Transform::Normal),
        Some((128, 128))
    );
    // The card's own size, not square, held turned.
    let wide = [(256, 128)];
    assert_eq!(
        cursor_size_for(&wide, area(100, 200), Transform::_90),
        Some((256, 128))
    );
    assert_eq!(
        cursor_size_for(&wide, area(100, 200), Transform::Normal),
        None
    );
}

#[test]
fn a_cursor_is_where_a_turned_display_shows_the_pixels_drawn_into_it() {
    let panel = Size::<i32, Physical>::from((1800, 2880));
    let side = Size::<i32, Physical>::from((64, 48));
    let turns = [
        Transform::Normal,
        Transform::_90,
        Transform::_180,
        Transform::_270,
        Transform::Flipped,
        Transform::Flipped90,
        Transform::Flipped180,
        Transform::Flipped270,
    ];
    for turn in turns {
        let shown = turn.transform_size(panel);
        let drawn = turn.transform_size(side);
        for at in [(-6, -2), (0, 0), (700, 300), (shown.w - 10, shown.h - 5)] {
            let at = Point::<i32, Physical>::from(at);
            let placed = on_panel(at, drawn, turn, panel);
            for corner in [(0, 0), (drawn.w, 0), (0, drawn.h), (drawn.w, drawn.h)] {
                let corner = Point::<i32, Physical>::from(corner);
                let whole = turn.invert().transform_point_in(at + corner, &shown);
                let within = turn.invert().transform_point_in(corner, &drawn);
                assert_eq!(
                    whole,
                    placed + within,
                    "{turn:?} at {at:?}, corner {corner:?}"
                );
            }
        }
    }
}

#[test]
fn a_window_on_a_plane_of_a_turned_display_is_where_the_panel_shows_it() {
    let panel = Size::<i32, Physical>::from((1800, 2880));
    // A 16:9 picture filling the width of the display, held landscape.
    let letterboxed = Rectangle::<i32, Physical>::new((0, 90).into(), (2880, 1620).into());
    for turn in [Transform::_90, Transform::_270] {
        assert_eq!(
            on_panel_area(letterboxed, turn, panel),
            Rectangle::new((90, 0).into(), (1620, 2880).into()),
            "{turn:?}"
        );
    }
    let window = Rectangle::<i32, Physical>::new((700, 300).into(), (640, 360).into());
    for turn in [
        Transform::Normal,
        Transform::_90,
        Transform::_180,
        Transform::_270,
    ] {
        let placed = on_panel_area(window, turn, panel);
        assert_eq!(placed.loc, on_panel(window.loc, window.size, turn, panel));
        assert_eq!(placed.size, turn.transform_size(window.size));
    }
}

#[test]
fn a_cursor_on_a_display_not_turned_is_where_it_is_drawn() {
    let at = Point::<i32, Physical>::from((-6, 40));
    let side = Size::from((64, 64));
    assert_eq!(
        on_panel(at, side, Transform::Normal, Size::from((2880, 1800))),
        at
    );
}

#[test]
fn direct_scanout_crops_fractional_scale_one_pixel_overshoot_for_1_to_1() {
    let whole_1440 = Rectangle::<i32, Physical>::from_size((2560, 1440).into());
    let buf_1440 = Size::<i32, Buffer>::from((2561, 1440));
    assert_eq!(
        direct_source_rect(
            Rectangle::from_size((2561, 1440).into()),
            whole_1440,
            Rectangle::from_size(buf_1440.to_f64()),
            buf_1440,
            Transform::Normal,
        ),
        Some([0, 0, 2560 << 16, 1440 << 16]),
        "2560x1440 @ 1.5 fractional overshoot must crop to 2560x1440"
    );

    let whole_2880 = Rectangle::<i32, Physical>::from_size((2880, 1800).into());
    let buf_2880_normal = Size::<i32, Buffer>::from((2881, 1801));
    assert_eq!(
        direct_source_rect(
            Rectangle::from_size((2881, 1801).into()),
            whole_2880,
            Rectangle::from_size(buf_2880_normal.to_f64()),
            buf_2880_normal,
            Transform::Normal,
        ),
        Some([0, 0, 2880 << 16, 1800 << 16]),
        "2880x1800 @ 1.75 unturned overshoot must crop to 2880x1800"
    );

    let buf_2880_turned = Size::<i32, Buffer>::from((1801, 2881));
    assert_eq!(
        direct_source_rect(
            Rectangle::from_size((2881, 1801).into()),
            whole_2880,
            Rectangle::from_size(buf_2880_turned.to_f64()),
            buf_2880_turned,
            Transform::_270,
        ),
        Some([1 << 16, 0, 1800 << 16, 2880 << 16]),
        "2880x1800 @ 1.75 turned 270 overshoot must crop the bottom row at bx=0"
    );

    // Exact match keeps scaled fullscreen buffers working unchanged.
    let buf_720 = Size::<i32, Buffer>::from((1280, 720));
    assert_eq!(
        direct_source_rect(
            whole_1440,
            whole_1440,
            Rectangle::from_size(buf_720.to_f64()),
            buf_720,
            Transform::Normal,
        ),
        Some([0, 0, 1280 << 16, 720 << 16]),
    );

    // Larger overshoot, offset origin, undersized geometry, or cropped src are rejected.
    assert_eq!(
        direct_source_rect(
            Rectangle::from_size((2562, 1440).into()),
            whole_1440,
            Rectangle::from_size((2562.0, 1440.0).into()),
            (2562, 1440).into(),
            Transform::Normal,
        ),
        None
    );
    assert_eq!(
        direct_source_rect(
            Rectangle::new((1, 0).into(), (2560, 1440).into()),
            whole_1440,
            Rectangle::from_size((2560.0, 1440.0).into()),
            (2560, 1440).into(),
            Transform::Normal,
        ),
        None
    );
    assert_eq!(
        direct_source_rect(
            Rectangle::from_size((2559, 1440).into()),
            whole_1440,
            Rectangle::from_size((2559.0, 1440.0).into()),
            (2559, 1440).into(),
            Transform::Normal,
        ),
        None
    );
}

#[test]
fn vrr_transition_resets_async_flip_refusal() {
    let fixed = Signal::default();
    let mut variable = fixed.clone();
    variable.vrr = true;
    assert!(!fixed.resets_async_refusal(&fixed));
    assert!(variable.resets_async_refusal(&fixed));
    assert!(fixed.resets_async_refusal(&variable));
}

#[test]
fn transient_kms_errors_are_not_treated_as_permanent_refusals() {
    let call = |errno| KmsError::Call("checking", std::io::Error::from_raw_os_error(errno));
    assert!(is_transient_kms_error(&call(libc::EBUSY), true));
    assert!(is_transient_kms_error(&call(libc::EAGAIN), true));
    assert!(is_transient_kms_error(&call(libc::EINTR), true));
    assert!(is_transient_kms_error(&call(libc::ENOMEM), true));
    assert!(!is_transient_kms_error(&call(libc::EINVAL), true));
    assert!(!is_transient_kms_error(&call(libc::ENOSPC), true));
    assert!(!is_transient_kms_error(&call(libc::EACCES), true));
    assert!(!is_transient_kms_error(&call(libc::EPERM), true));
    assert!(is_transient_kms_error(&call(libc::EACCES), false));
    assert!(is_transient_kms_error(&call(libc::EPERM), false));
    assert!(!is_transient_kms_error(
        &KmsError::Missing("modifier"),
        true
    ));
    assert!(!is_transient_kms_error(
        &KmsError::Missing("modifier"),
        false
    ));
}

#[test]
fn direct_scanout_accepts_pre_cropped_one_pixel_overshoot_source() {
    let whole_2880 = Rectangle::<i32, Physical>::from_size((2880, 1800).into());
    let buf = Size::<i32, Buffer>::from((2881, 1801));
    assert_eq!(
        direct_source_rect(
            whole_2880,
            whole_2880,
            Rectangle::from_size((2880.0, 1800.0).into()),
            buf,
            Transform::Normal,
        ),
        Some([0, 0, 2880 << 16, 1800 << 16]),
    );
    assert_eq!(
        direct_source_rect(
            whole_2880,
            whole_2880,
            Rectangle::from_size((2878.0, 1800.0).into()),
            buf,
            Transform::Normal,
        ),
        None,
    );
}

#[test]
fn atomic_test_only_is_skipped_only_when_proven_layout_is_unchanged() {
    let steady = LayoutCheck {
        proven: true,
        failing: false,
        modeset: false,
        cursor_changed: false,
        overlays_changed: false,
        signal_same: true,
        immediate_same: true,
        primary_proven: true,
    };
    assert!(steady.can_skip());
    assert!(
        !(LayoutCheck {
            proven: false,
            ..steady
        })
        .can_skip()
    );
    assert!(
        !(LayoutCheck {
            failing: true,
            ..steady
        })
        .can_skip()
    );
    assert!(
        !(LayoutCheck {
            modeset: true,
            ..steady
        })
        .can_skip()
    );
    assert!(
        !(LayoutCheck {
            cursor_changed: true,
            ..steady
        })
        .can_skip()
    );
    assert!(
        !(LayoutCheck {
            overlays_changed: true,
            ..steady
        })
        .can_skip()
    );
    assert!(
        !(LayoutCheck {
            signal_same: false,
            ..steady
        })
        .can_skip()
    );
    assert!(
        !(LayoutCheck {
            immediate_same: false,
            ..steady
        })
        .can_skip()
    );
    assert!(
        !(LayoutCheck {
            primary_proven: false,
            ..steady
        })
        .can_skip()
    );
}

#[test]
fn unheld_cursor_commit_records_timestamp_only_when_shown_and_moved() {
    let at = Instant::now();
    assert_eq!(unheld_cursor_moved(true, true, true, at), Some(at));
    assert_eq!(unheld_cursor_moved(false, true, true, at), None);
    assert_eq!(unheld_cursor_moved(true, false, true, at), None);
    assert_eq!(unheld_cursor_moved(true, true, false, at), None);
}

#[test]
fn pending_failure_action_classifies_transient_async_direct_and_layout_errors() {
    let make = |primary_only, immediate| Pending {
        at: Instant::now(),
        what: String::new(),
        fences: Vec::new(),
        serial: 1,
        primary_only,
        immediate,
    };
    let busy = KmsError::Call("commit", std::io::Error::from_raw_os_error(libc::EBUSY));
    let invalid = KmsError::Call("commit", std::io::Error::from_raw_os_error(libc::EINVAL));
    let denied = KmsError::Call("commit", std::io::Error::from_raw_os_error(libc::EACCES));
    let perm = KmsError::Call("commit", std::io::Error::from_raw_os_error(libc::EPERM));

    assert_eq!(
        make(true, true).failure_action(&busy, true),
        FailureAction::Transient
    );
    assert_eq!(
        make(true, false).failure_action(&busy, true),
        FailureAction::Transient
    );
    assert_eq!(
        make(true, true).failure_action(&invalid, true),
        FailureAction::RefuseAsync
    );
    assert_eq!(
        make(true, false).failure_action(&invalid, true),
        FailureAction::RefuseDirect
    );
    assert_eq!(
        make(false, false).failure_action(&invalid, true),
        FailureAction::RetryLayout
    );
    // Permission errors while inactive are transient and must not poison scanout or async state.
    assert_eq!(
        make(true, true).failure_action(&denied, false),
        FailureAction::Transient
    );
    assert_eq!(
        make(true, false).failure_action(&perm, false),
        FailureAction::Transient
    );
    assert_eq!(
        make(false, false).failure_action(&denied, false),
        FailureAction::Transient
    );
    // While active, permission errors still classify normally.
    assert_eq!(
        make(true, true).failure_action(&denied, true),
        FailureAction::RefuseAsync
    );
}

#[test]
fn fit_cursor_validates_candidate_before_replacing_or_retiring() {
    let mut sizes = vec![(64, 64), (128, 128), (256, 256)];
    let mut swapchain = (64_u32, 64_u32);
    let mut targets = 1_usize;
    let mut retired = Vec::new();
    let mut checked = true;

    // Transient check error leaves current swapchain and retired untouched.
    let mut fit = CursorFit {
        sizes: &mut sizes,
        swapchain: &mut swapchain,
        targets: &mut targets,
        retired: &mut retired,
        checked: &mut checked,
    };
    let result = fit_cursor_state(
        &mut fit,
        (Size::from((100, 100)), Transform::Normal, true),
        |&size| size,
        |size| Some((size, 2)),
        |_| None,
    );
    assert_eq!(result, FitResult::Unavailable);
    assert_eq!(swapchain, (64, 64));
    assert_eq!(retired, []);
    assert!(checked);

    // Rejected 128x128 is dropped without retiring, then accepted 256x256 replaces 64x64 once.
    let mut fit = CursorFit {
        sizes: &mut sizes,
        swapchain: &mut swapchain,
        targets: &mut targets,
        retired: &mut retired,
        checked: &mut checked,
    };
    let result = fit_cursor_state(
        &mut fit,
        (Size::from((100, 100)), Transform::Normal, true),
        |&size| size,
        |size| Some((size, 3)),
        |&size| Some(size != (128, 128)),
    );
    assert_eq!(result, FitResult::Replaced);
    assert_eq!(swapchain, (256, 256));
    assert_eq!(retired, vec![((64, 64), 1)]);
    assert_eq!(sizes, vec![(64, 64), (256, 256)]);
    assert!(checked);
}

#[test]
fn software_swapchain_damage_is_inverse_transformed_into_raw_buffer_coordinates() {
    let raw = (1800_u32, 2880_u32);
    let damage = [Rectangle::<i32, Physical>::new(
        (2000, 200).into(),
        (800, 400).into(),
    )];
    assert_eq!(
        raw_damage_bounds(&damage, raw, Transform::_270),
        Some(Rectangle::<i32, Physical>::new(
            (1200, 2000).into(),
            (400, 800).into(),
        ))
    );
    for transform in Transform::ALL {
        let raw_size = Size::<i32, Physical>::from((1800, 2880));
        let shown = transform.transform_size(raw_size);
        let rect = Rectangle::<i32, Physical>::new((100, 50).into(), (300, 200).into());
        let expected = transform.invert().transform_rect_in(rect, &shown);
        assert_eq!(
            raw_damage_bounds(&[rect], raw, transform),
            Some(expected),
            "{transform:?}"
        );
    }
}

#[test]
fn wake_reset_restores_configured_mode_and_gates_seamless_probe() {
    let m120 = refresh::fake_mode(1800, 2880, 120);
    let m60 = refresh::fake_mode(1800, 2880, 60);
    let m30 = refresh::fake_mode(1800, 2880, 30);

    let mut policy = refresh::Policy::new(m120);
    policy.set_probed_for_test(vec![m60, m30]);
    let t0 = Instant::now();
    assert!(policy.note_idle(t0));

    let mut dark = true;
    let mut wanted = Signal {
        mode: Some(m30),
        ..Signal::default()
    };
    reset_for_wake(&mut dark, &mut wanted, &mut policy);

    assert!(
        !dark,
        "resync must clear dark so unlit outputs turn off again"
    );
    assert_eq!(wanted.mode, Some(m120));
    assert!(!policy.probed());
    assert_eq!(policy.idle_remaining(t0), None);
    assert_eq!(policy.seamless_lower_millihertz(), Vec::<i32>::new());

    let committed_stepped = Signal {
        mode: Some(m30),
        ..Signal::default()
    };
    let committed_configured = Signal {
        mode: Some(m120),
        ..Signal::default()
    };
    assert!(!can_probe_seamless(false, None, &policy));
    assert!(!can_probe_seamless(
        false,
        Some(&committed_stepped),
        &policy
    ));
    assert!(!can_probe_seamless(
        true,
        Some(&committed_configured),
        &policy
    ));
    assert!(can_probe_seamless(
        false,
        Some(&committed_configured),
        &policy
    ));
}

#[test]
fn failed_mode_switch_while_stepped_down_preserves_configured_mode() {
    let m120 = refresh::fake_mode(1800, 2880, 120);
    let m60 = refresh::fake_mode(1800, 2880, 60);
    let bad = refresh::fake_mode(3840, 2160, 60);

    let mut policy = refresh::Policy::new(m120);
    policy.set_probed_for_test(vec![m60]);
    let mut wanted = Signal {
        mode: Some(m60),
        ..Signal::default()
    };

    let before = wanted.mode;
    wanted.mode = Some(bad);
    finish_mode_change(&mut wanted, &mut policy, before, bad, false);

    assert_eq!(wanted.mode, Some(m60));
    assert_eq!(policy.configured(), m120);
    assert!(policy.probed());
    assert_eq!(
        policy.target_mode(refresh::TargetInputs {
            power_saver: false,
            adaptive_enabled: false,
            following: false,
            animating: false,
            app_cap_hz: None,
            now: Instant::now(),
        }),
        m120
    );

    let m90 = refresh::fake_mode(1800, 2880, 90);
    let before_ok = wanted.mode;
    wanted.mode = Some(m90);
    finish_mode_change(&mut wanted, &mut policy, before_ok, m90, true);
    assert_eq!(wanted.mode, Some(m90));
    assert_eq!(policy.configured(), m90);
    assert!(!policy.probed());
}

#[test]
fn cursor_hold_disengages_after_pointer_stops_moving() {
    let t0 = Instant::now();
    assert!(!cursor_hold_active(None, t0));
    assert!(cursor_hold_active(Some(t0), t0));
    assert!(cursor_hold_active(
        Some(t0),
        t0 + Duration::from_millis(250)
    ));
    assert!(!cursor_hold_active(
        Some(t0),
        t0 + Duration::from_millis(251)
    ));
}

#[test]
fn in_bounds_same_slot_cursor_move_can_skip_atomic_check() {
    let mode = (1800_u16, 2880_u16);
    let size = (64_u32, 64_u32);
    let inside_a = CursorShown::At(0, Point::from((100, 200)));
    let inside_b = CursorShown::At(0, Point::from((120, 210)));
    let other_slot = CursorShown::At(1, Point::from((120, 210)));
    let negative = CursorShown::At(0, Point::from((-4, 200)));
    let clipped = CursorShown::At(0, Point::from((1750, 200)));

    assert!(cursor_moved_in_bounds(inside_a, inside_b, size, mode));
    assert!(!cursor_moved_in_bounds(inside_a, other_slot, size, mode));
    assert!(!cursor_moved_in_bounds(
        CursorShown::Off,
        inside_b,
        size,
        mode
    ));
    assert!(!cursor_moved_in_bounds(
        inside_a,
        CursorShown::Off,
        size,
        mode
    ));
    assert!(!cursor_moved_in_bounds(inside_a, negative, size, mode));
    assert!(!cursor_moved_in_bounds(negative, inside_b, size, mode));
    assert!(!cursor_moved_in_bounds(inside_a, clipped, size, mode));
}

#[test]
fn swapchain_retries_remaining_modifiers_of_ten_bit_format_before_eight_bit() {
    let xr30 = u32::from_le_bytes(*b"XR30");
    let xr24 = u32::from_le_bytes(*b"XR24");
    let mod_dcc = 0x0200_0000_0000_0001_u64;
    let mod_tiled = 0x0200_0000_0000_0002_u64;
    let mod_linear = 0_u64;
    let mut plane_formats = vec![
        Format {
            fourcc: xr30,
            modifier: mod_dcc,
        },
        Format {
            fourcc: xr30,
            modifier: mod_tiled,
        },
        Format {
            fourcc: xr24,
            modifier: mod_linear,
        },
    ];
    plane_formats.sort_unstable();
    let drawn = plane_formats.clone();

    let mut refused = Vec::new();
    let mut attempts = Vec::new();
    let chosen = select_swapchain(
        "DP-1",
        &plane_formats,
        &drawn,
        &mut refused,
        &[xr30, xr24],
        |fourcc, modifiers| {
            let mods = modifiers.map(<[u64]>::to_vec);
            attempts.push((fourcc, mods.clone()));
            let picked = modifiers
                .and_then(|list| list.first().copied())
                .expect("modifier");
            let format = Format {
                fourcc,
                modifier: picked,
            };
            if format
                == (Format {
                    fourcc: xr30,
                    modifier: mod_dcc,
                })
            {
                return Err(CandidateError::Refused(
                    format,
                    anyhow::anyhow!("modifier refused"),
                ));
            }
            Ok(format)
        },
    )
    .expect("remaining XR30 modifier succeeds");

    assert_eq!(
        chosen,
        Format {
            fourcc: xr30,
            modifier: mod_tiled,
        }
    );
    assert_eq!(
        refused,
        vec![Format {
            fourcc: xr30,
            modifier: mod_dcc,
        }]
    );
    assert_eq!(
        attempts,
        vec![
            (xr30, Some(vec![mod_dcc, mod_tiled])),
            (xr30, Some(vec![mod_tiled])),
        ]
    );

    // A driver returning an unlisted modifier stops retrying instead of looping forever.
    let mut refused_unknown = Vec::new();
    let mut calls = 0_usize;
    let failed = select_swapchain::<Format>(
        "DP-1",
        &plane_formats,
        &drawn,
        &mut refused_unknown,
        &[xr30],
        |fourcc, _| {
            calls += 1;
            Err(CandidateError::Refused(
                Format {
                    fourcc,
                    modifier: 0xdead_beef,
                },
                anyhow::anyhow!("unlisted modifier refused"),
            ))
        },
    );
    assert!(failed.is_err());
    assert_eq!(calls, 1);
}

#[test]
fn hardware_cursor_plane_works_in_hdr_and_invalidates_cache_on_target_change() {
    let hdr_427 = Target::of(Description::hdr(0.013, 427.0, 203.0));
    let hdr_1000 = Target::of(Description::hdr(0.013, 1000.0, 203.0));

    assert!(cursor_plane_allowed(false, None));
    assert!(cursor_plane_allowed(false, Some(false)));
    assert!(!cursor_plane_allowed(false, Some(true)));
    assert!(!cursor_plane_allowed(true, None));

    assert!(cursor_cache_matches(
        Transform::Normal,
        Transform::Normal,
        hdr_427,
        hdr_427
    ));
    assert!(!cursor_cache_matches(
        Transform::Normal,
        Transform::Normal,
        Target::SDR,
        hdr_427
    ));
    assert!(!cursor_cache_matches(
        Transform::Normal,
        Transform::Normal,
        hdr_427,
        hdr_1000
    ));
    assert!(!cursor_cache_matches(
        Transform::Normal,
        Transform::_90,
        hdr_427,
        hdr_427
    ));
}

#[test]
fn nominal_period_prefers_committed_mode_over_pending_seamless_mode() {
    let m60 = refresh::fake_mode(1800, 2880, 60);
    let m120 = refresh::fake_mode(1800, 2880, 120);
    let p60 = Duration::from_nanos(1_000_000_000_000 / 60_000);
    let p120 = Duration::from_nanos(1_000_000_000_000 / 120_000);

    assert_eq!(nominal_period_for(Some(m60), Some(m120), FRAME), p60);
    assert_eq!(nominal_period_for(None, Some(m120), FRAME), p120);
    assert_eq!(nominal_period_for(None, None, FRAME), FRAME);
}

#[test]
fn vrr_toggle_requires_modeset_once_cached_for_crtc() {
    let mode = refresh::fake_mode(1920, 1080, 144);
    let committed = Signal {
        mode: Some(mode),
        vrr: false,
        ..Signal::default()
    };
    let wanted = Signal {
        mode: Some(mode),
        vrr: true,
        ..Signal::default()
    };
    assert!(!signal_needs_modeset(&committed, &wanted, false, |_| true));
    assert!(signal_needs_modeset(&committed, &wanted, true, |_| true));
    assert!(!signal_needs_modeset(&wanted, &wanted, true, |_| true));
}

#[test]
fn rotated_panel_edge_cursor_detects_negative_crtc_coordinates() {
    let panel = Size::<i32, Physical>::from((1800, 2880));
    let side = Size::<i32, Physical>::from((64, 64));
    // Visible cursor near right edge of 2880x1800 landscape (Transform::_90) yields negative CRTC_Y.
    let at_right = on_panel(Point::from((2850, 200)), side, Transform::_90, panel);
    assert!(at_right.y < 0);
    assert!(!cursor_in_bounds(at_right, (64, 64), (1800, 2880)));

    let centered = on_panel(Point::from((1000, 500)), side, Transform::_90, panel);
    assert!(cursor_in_bounds(centered, (64, 64), (1800, 2880)));
}

#[test]
fn modeset_resets_mutable_plane_rotation_and_crtc_color_properties() {
    use meridian_kms::{
        Prop, Props,
        drm::control::{from_u32, property},
    };

    let prop = |id, name: &str, kind, mutable| Prop {
        name: name.to_owned(),
        handle: from_u32(id).expect("prop handle"),
        value: 0,
        kind,
        mutable,
    };
    let mutable_rot = Props::from(vec![prop(
        1,
        "rotation",
        property::ValueType::Bitmask,
        true,
    )]);
    let immutable_rot = Props::from(vec![prop(
        2,
        "rotation",
        property::ValueType::Bitmask,
        false,
    )]);
    assert_eq!(plane_rotation_reset(&mutable_rot), Some(1));
    assert_eq!(plane_rotation_reset(&immutable_rot), None);

    let crtc_props = Props::from(vec![
        prop(3, "CTM", property::ValueType::Blob, true),
        prop(4, "DEGAMMA_LUT", property::ValueType::Blob, false),
    ]);
    assert_eq!(crtc_color_resets(&crtc_props), vec!["CTM"]);
}

#[test]
fn signal_only_direct_scanout_commit_reports_queued_flip() {
    let signal_only = DirectChanges {
        same_buffer: true,
        signal_changed: true,
        cursor_changed: false,
        overlays_changed: false,
    };
    let mut torn = true;
    let mut async_refused = false;
    let mut commits = Vec::new();
    let queued = submit_direct_commit(
        signal_only,
        DirectMode {
            tearing: true,
            can_immediate: true,
        },
        &mut torn,
        &mut async_refused,
        "DP-1",
        |immediate| {
            commits.push(immediate);
            Ok(())
        },
    )
    .expect("signal-only direct commit succeeds");
    assert_eq!(commits, vec![false]);
    assert!(!torn);
    assert!(
        queued,
        "signal-only direct-scanout KMS commit must report a queued flip"
    );

    let unchanged = DirectChanges {
        same_buffer: true,
        signal_changed: false,
        cursor_changed: false,
        overlays_changed: false,
    };
    let mut skipped_commits = 0;
    let mut still_torn = true;
    let skipped = submit_direct_commit(
        unchanged,
        DirectMode {
            tearing: false,
            can_immediate: true,
        },
        &mut still_torn,
        &mut async_refused,
        "DP-1",
        |_| {
            skipped_commits += 1;
            Ok(())
        },
    )
    .expect("unchanged direct check succeeds");
    assert_eq!(skipped_commits, 0);
    assert!(!skipped);
    assert!(!still_torn);
}

#[test]
fn signal_only_composited_commit_reports_queued_flip() {
    let signal_only = CompositedChanges {
        changed: false,
        cursor_moves: false,
        overlays_changed: false,
        from_client: false,
        signal_changed: true,
    };
    let mut committed = false;
    let queued = composited_queue_outcome(signal_only, || {
        committed = true;
        Ok(())
    })
    .expect("signal-only composited commit succeeds");
    assert!(committed);
    assert!(
        queued,
        "signal-only composited KMS commit must report a queued flip"
    );

    let unchanged = CompositedChanges {
        changed: false,
        cursor_moves: false,
        overlays_changed: false,
        from_client: false,
        signal_changed: false,
    };
    let mut skipped_commit = false;
    let skipped = composited_queue_outcome(unchanged, || {
        skipped_commit = true;
        Ok(())
    })
    .expect("unchanged composited check succeeds");
    assert!(!skipped_commit);
    assert!(!skipped);
}

#[test]
fn vrr_modeset_revert_records_rejected_target_on_permanent_failure() {
    struct MockVrr {
        wanted: bool,
        needs_modeset: bool,
        rejected: Option<bool>,
    }

    let invalid = || KmsError::Call("commit", std::io::Error::from_raw_os_error(libc::EINVAL));
    let busy = || KmsError::Call("commit", std::io::Error::from_raw_os_error(libc::EBUSY));

    let mut permanent = MockVrr {
        wanted: true,
        needs_modeset: false,
        rejected: None,
    };
    let mut attempts = Vec::new();
    let recovered = try_vrr_modeset_fallback(
        &mut permanent,
        Some(false),
        |state| &mut state.wanted,
        |state| &mut state.needs_modeset,
        |state| &mut state.rejected,
        |state, modeset| {
            attempts.push((modeset, state.wanted));
            if modeset { Err(invalid()) } else { Ok(()) }
        },
    );
    assert!(recovered);
    assert!(!permanent.wanted);
    assert!(!permanent.needs_modeset);
    assert_eq!(attempts, vec![(true, true), (false, false)]);
    assert_eq!(
        permanent.rejected,
        Some(true),
        "permanent modeset rejection must record rejected VRR target"
    );

    let mut transient = MockVrr {
        wanted: true,
        needs_modeset: false,
        rejected: None,
    };
    let recovered_transient = try_vrr_modeset_fallback(
        &mut transient,
        Some(false),
        |state| &mut state.wanted,
        |state| &mut state.needs_modeset,
        |state| &mut state.rejected,
        |_, modeset| if modeset { Err(busy()) } else { Ok(()) },
    );
    assert!(recovered_transient);
    assert!(!transient.wanted);
    assert_eq!(
        transient.rejected, None,
        "transient modeset error must allow later retry"
    );
}

#[test]
fn modeset_resets_mutable_link_status_to_good_and_skips_immutable() {
    use meridian_kms::{
        Prop, Props,
        drm::control::{from_u32, property},
    };

    let make = |value, mutable| {
        Props::from(vec![Prop {
            name: "link-status".to_owned(),
            handle: from_u32(7).expect("prop handle"),
            value,
            kind: property::ValueType::UnsignedRange(0, 1),
            mutable,
        }])
    };
    assert_eq!(connector_link_status_reset(&make(1, true)), Some(0));
    assert_eq!(connector_link_status_reset(&make(0, true)), Some(0));
    assert_eq!(connector_link_status_reset(&make(1, false)), None);
    assert_eq!(connector_link_status_reset(&Props::from(Vec::new())), None);
}

#[test]
fn lock_presentation_requires_pageflip_completion_for_lit_outputs() {
    let mut state = LockPresentation::default();
    assert!(!state.presented(7, false));
    assert!(state.presented(7, true));
    assert!(state.needs_commit(7));

    state.queue(Some(7));
    assert!(!state.presented(7, false));
    assert!(!state.needs_commit(7));

    state.shown();
    assert!(state.presented(7, false));
    assert!(!state.needs_commit(7));

    // A second lock generation requires its own pageflip even via draw-ahead.
    assert!(!state.presented(8, false));
    assert!(state.needs_commit(8));
    state.queue_ahead(Some(8));
    assert!(!state.presented(8, false));
    assert!(!state.needs_commit(8));
    state.commit_ahead();
    assert!(!state.presented(8, false));
    state.shown();
    assert!(state.presented(8, false));

    // Losing a queued flip clears pending presentation and requires another commit.
    state.queue(Some(9));
    state.forget_queued();
    assert!(!state.presented(9, false));
    assert!(state.needs_commit(9));

    // Waking a dark output clears prior shown lock presentation.
    state.clear_shown();
    assert!(!state.presented(8, false));
    assert!(state.needs_commit(8));
}

#[test]
fn ahead_check_allows_pipelining_without_immediate_captures_and_blocks_guards() {
    let base = AheadCheck {
        queued: true,
        has_ahead: false,
        ahead_tried: false,
        dark: false,
        following: false,
        pace_allows: true,
        signal_matched: true,
        client_primary_queued: false,
        direct_shown: false,
        overlays_off: true,
        captures_empty: true,
        hardware_swapchain: true,
    };
    assert!(base.allows());
    assert!(
        !AheadCheck {
            captures_empty: false,
            ..base
        }
        .allows(),
        "pending immediate captures on this render pass must block draw-ahead"
    );
    for blocked in [
        AheadCheck {
            queued: false,
            ..base
        },
        AheadCheck {
            has_ahead: true,
            ..base
        },
        AheadCheck {
            ahead_tried: true,
            ..base
        },
        AheadCheck { dark: true, ..base },
        AheadCheck {
            following: true,
            ..base
        },
        AheadCheck {
            pace_allows: false,
            ..base
        },
        AheadCheck {
            signal_matched: false,
            ..base
        },
        AheadCheck {
            client_primary_queued: true,
            ..base
        },
        AheadCheck {
            direct_shown: true,
            ..base
        },
        AheadCheck {
            overlays_off: false,
            ..base
        },
        AheadCheck {
            hardware_swapchain: false,
            ..base
        },
    ] {
        assert!(!blocked.allows());
    }
}

#[test]
fn ahead_commit_allowed_rejects_stale_capture_cursor_mode_changes() {
    let base = AheadCommitCheck {
        queued: false,
        dark: false,
        signal_matched: true,
        transform_matched: true,
        captured_matched: true,
    };
    assert!(base.allows());
    for blocked in [
        AheadCommitCheck {
            captured_matched: false,
            ..base
        },
        AheadCommitCheck {
            queued: true,
            ..base
        },
        AheadCommitCheck { dark: true, ..base },
        AheadCommitCheck {
            signal_matched: false,
            ..base
        },
        AheadCommitCheck {
            transform_matched: false,
            ..base
        },
    ] {
        assert!(!blocked.allows());
    }
}

#[test]
fn deferred_cursor_parts_preserve_drawn_frame_consistency_until_ahead_commit() {
    use crate::{
        backend::{Gpu, gpu::Frames},
        cursor::{CursorIcon, CursorImage},
        outputs::{Mode, PhysicalProperties, Subpixel},
        render::{glass::Panes, target::Target},
        renderer,
        settings::Desktop,
        state::Shell,
    };

    let mut gpu = Gpu::vulkan(None).expect("software Vulkan GPU");
    let output = Output::new(
        "HEAD-1".to_owned(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: String::new(),
            model: String::new(),
            serial_number: String::new(),
        },
    );
    output.change_current_state(
        Some(Mode {
            size: (128, 128).into(),
            refresh: 60_000,
        }),
        Some(Transform::Normal),
        None,
        None,
    );
    let now = Instant::now();
    let mut shell = Shell::new(Desktop::default());
    shell.cursor.set(CursorImage::Named(CursorIcon::Default));
    shell.pointer = (20.0, 20.0).into();
    let mut panes = Panes::default();
    let mut frames = Frames::default();

    let painted_first =
        gpu.output_elements(&output, &Target::SDR, &mut shell, now, true, &mut panes);
    let parts_first = Frames::cursor_parts_of(&painted_first);
    assert!(frames.note_cursor_parts(parts_first));
    let serial_first = frames.cursor_serial();
    let tex_first =
        renderer::texture(&mut gpu.renderer, "primary-1", (128, 128)).expect("primary 1");
    frames.drawn(&tex_first, now, None, Some(false), Transform::Normal);

    // Drawing Frame 2 ahead inspects cursor_differs without mutating frames.cursor_serial.
    shell.pointer = (84.0, 72.0).into();
    let painted_ahead =
        gpu.output_elements(&output, &Target::SDR, &mut shell, now, true, &mut panes);
    let parts_ahead = Frames::cursor_parts_of(&painted_ahead);
    assert!(frames.cursor_differs(&parts_ahead));
    assert_eq!(
        frames.cursor_serial(),
        serial_first,
        "queue_ahead must not mutate committed Frames cursor_serial before commit_ahead"
    );

    // When Frame 2 commits in commit_ahead, cursor_serial and frames.drawn advance together.
    assert!(frames.note_cursor_parts(parts_ahead));
    let serial_second = frames.cursor_serial();
    assert_ne!(serial_second, serial_first);
    let tex_second =
        renderer::texture(&mut gpu.renderer, "primary-2", (128, 128)).expect("primary 2");
    frames.drawn(&tex_second, now, None, Some(false), Transform::Normal);
    assert!(frames.newest().expect("second frame") > 1);
}
