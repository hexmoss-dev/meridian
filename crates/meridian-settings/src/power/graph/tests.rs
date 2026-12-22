use super::*;

#[test]
fn sanitize_filters_sentinels_and_non_finite_and_clamps_percentages() {
    let now = 100_000;
    let raw = vec![
        (99_900, 120.0, STATE_CHARGING),
        (99_600, f64::NAN, 2),
        (99_500, f64::INFINITY, 2),
        (97_000, 0.0, STATE_UNKNOWN),
        (96_300, -5.0, 2),
        (96_000, 50.0, 2),
    ];

    let history = sanitize(raw, HistoryRange::Day, now, None);
    assert_eq!(history.runs().len(), 2);
    assert_eq!(history.runs()[0].len(), 2);
    assert!((history.runs()[0][0].percentage - 50.0).abs() < f32::EPSILON);
    assert!(history.runs()[0][1].percentage.abs() < f32::EPSILON);
    assert!(!history.runs()[0][1].charging);

    assert_eq!(history.runs()[1].len(), 1);
    assert!((history.runs()[1][0].percentage - 100.0).abs() < f32::EPSILON);
    assert!(history.runs()[1][0].charging);
}

#[test]
fn sanitize_splits_runs_across_time_gaps() {
    let now = 300_000;
    let raw = vec![
        (220_000, 80.0, 2),
        (220_600, 78.0, 2),
        // 20-hour powered-off gap exceeds DAY_MAX_GAP_SECS (18 h).
        (292_600, 76.0, 2),
        (293_200, 74.0, 2),
    ];

    let history = sanitize(raw, HistoryRange::Day, now, None);
    assert_eq!(history.runs().len(), 2);
    assert_eq!(history.runs()[0].len(), 2);
    assert_eq!(history.runs()[1].len(), 2);

    let week_now = 1_000_000;
    let week_raw = vec![
        (600_000, 90.0, 2),
        (603_600, 88.0, 2),
        // 40-hour powered-off gap exceeds WEEK_MAX_GAP_SECS (36 h).
        (747_600, 85.0, 2),
        (751_200, 83.0, 2),
    ];
    let week_history = sanitize(week_raw, HistoryRange::Week, week_now, None);
    assert_eq!(week_history.runs().len(), 2);
}

#[test]
fn sanitize_day_history_keeps_standby_gaps_and_same_second_restart_continuous() {
    let now = 1_797_340_561;
    let raw = vec![
        (1_797_340_561, 77.0, 2),
        (1_797_340_082, 78.0, 2),
        (1_797_331_851, 79.0, 2),
        (1_797_331_606, 80.0, 1),
        (1_797_331_556, 79.0, 1),
        (1_797_331_441, 78.0, 1),
        (1_797_331_345, 77.0, 1),
        (1_797_331_273, 76.0, 1),
        (1_797_331_219, 75.0, 1),
        (1_797_331_146, 74.0, 1),
        (1_797_330_772, 73.0, 2),
        (1_797_330_338, 74.0, 2),
        (1_797_329_940, 75.0, 2),
        (1_797_329_573, 76.0, 2),
        (1_797_329_073, 77.0, 2),
        (1_797_328_734, 78.0, 2),
        (1_797_316_305, 79.0, 2),
        (1_797_315_229, 80.0, 2),
        (1_797_315_103, 79.0, 2),
        (1_797_315_103, 0.0, 0),
        (1_797_314_492, 77.0, 2),
        (1_797_314_362, 78.0, 2),
        (1_797_282_566, 79.0, 2),
        (1_797_282_373, 80.0, 1),
        (1_797_282_331, 79.0, 1),
        (1_797_282_205, 78.0, 1),
        (1_797_282_121, 77.0, 1),
        (1_797_282_037, 76.0, 1),
        (1_797_281_953, 75.0, 1),
        (1_797_281_881, 74.0, 1),
        (1_797_281_787, 73.0, 1),
        (1_797_281_713, 72.0, 1),
        (1_797_281_617, 71.0, 1),
        (1_797_281_533, 70.0, 1),
        (1_797_281_449, 69.0, 1),
        (1_797_281_365, 68.0, 1),
        (1_797_281_280, 67.0, 1),
        (1_797_281_197, 66.0, 1),
        (1_797_281_082, 65.0, 1),
        (1_797_281_029, 64.0, 1),
        (1_797_280_915, 63.0, 1),
        (1_797_280_860, 62.0, 1),
        (1_797_280_747, 61.0, 1),
        (1_797_280_692, 60.0, 1),
        (1_797_280_579, 59.0, 1),
        (1_797_280_482, 58.0, 1),
        (1_797_280_410, 57.0, 1),
        (1_797_280_314, 56.0, 1),
        (1_797_280_241, 55.0, 1),
        (1_797_280_145, 54.0, 1),
        (1_797_280_062, 53.0, 1),
        (1_797_279_977, 52.0, 1),
        (1_797_279_882, 51.0, 1),
        (1_797_279_850, 50.0, 1),
        (1_797_278_170, 49.0, 2),
        (1_797_277_939, 50.0, 2),
        (1_797_277_347, 51.0, 2),
        (1_797_275_104, 52.0, 2),
        (1_797_266_468, 53.0, 2),
        (1_797_266_010, 54.0, 2),
        (1_797_265_754, 55.0, 2),
        (1_797_265_457, 56.0, 2),
        (1_797_265_223, 57.0, 2),
        (1_797_264_961, 58.0, 2),
        (1_797_264_639, 59.0, 2),
        (1_797_264_395, 60.0, 2),
        (1_797_264_105, 61.0, 2),
        (1_797_263_750, 62.0, 2),
        (1_797_263_296, 63.0, 2),
        (1_797_263_196, 64.0, 2),
    ];

    let history = sanitize(raw, HistoryRange::Day, now, None);
    assert_eq!(history.runs().len(), 1);
    assert_eq!(history.point_count(), 69);
    assert_eq!(history.runs()[0].first().unwrap().time, 1_797_263_196);
    assert_eq!(history.runs()[0].last().unwrap().time, 1_797_340_561);
    assert_eq!(styled_polylines(&history).len(), 5);
}

#[test]
fn sanitize_week_history_keeps_nonzero_unknown_bucket_and_pending_charge() {
    let now = 1_797_340_561;
    let raw = vec![
        (1_797_340_561, 77.0, STATE_UNKNOWN),
        (1_797_340_082, 78.0, 2),
        (1_797_331_851, 79.0, 2),
        (1_797_331_369, 80.0, STATE_PENDING_CHARGE),
        (1_797_329_738, 75.5, 2),
        (1_797_316_305, 79.0, 2),
        (1_797_315_229, 80.0, 2),
        (1_797_315_103, 79.0, 2),
        (1_797_315_103, 0.0, STATE_UNKNOWN),
        (1_797_314_427, 77.5, 2),
        (1_797_282_566, 79.0, 2),
        (1_797_282_373, 80.0, STATE_CHARGING),
        (1_797_147_939, 91.5, 2),
        (1_797_105_925, 99.0, 2),
        (1_797_098_186, 100.0, STATE_CHARGING),
        (1_796_971_701, 69.5, 2),
        (1_796_895_446, 77.0, 2),
        (1_796_887_305, 78.0, 2),
        (1_796_885_453, 79.0, 2),
        (1_796_838_880, 84.0, 2),
        (1_796_807_371, 93.0, 2),
    ];

    let history = sanitize(raw, HistoryRange::Week, now, None);
    // The 11.7 h, 12.9 h, and 21.2 h standby gaps stay in one run; the 37.3 h gap splits.
    assert_eq!(history.runs().len(), 2);
    assert_eq!(history.runs()[0].len(), 9);
    assert_eq!(history.runs()[0].first().unwrap().time, 1_796_807_371);
    assert_eq!(history.runs()[0].last().unwrap().time, 1_797_147_939);

    let recent = &history.runs()[1];
    assert_eq!(recent.len(), 11);
    let newest = recent.last().unwrap();
    assert_eq!(newest.time, 1_797_340_561);
    assert!((newest.percentage - 77.0).abs() < f32::EPSILON);
    assert!(!newest.charging);
    let pending = recent.iter().find(|s| s.time == 1_797_331_369).unwrap();
    assert!(pending.charging);
}

#[test]
fn isolated_single_point_run_appends_dot_layer() {
    let now = 100_000;
    let raw = vec![
        (99_900, 80.0, STATE_CHARGING),
        (97_000, 0.0, STATE_UNKNOWN),
        (96_300, 60.0, 2),
        (96_000, 65.0, 2),
    ];
    let history = sanitize(raw, HistoryRange::Day, now, None);
    assert_eq!(history.runs().len(), 2);
    assert_eq!(history.runs()[1].len(), 1);
    let placed = Some(Placed {
        x: 0.0,
        y: 0.0,
        width: 400.0,
        height: PLOT_HEIGHT,
    });
    let mut layers = Vec::new();
    append_isolated_dots(&mut layers, &history, placed);
    assert_eq!(layers.len(), 1);
}

#[test]
fn normalized_curve_stays_within_gridlines_at_extremes() {
    let history = History::empty(HistoryRange::Day, 100_000);
    let (_, y_full) = history.normalized(Sample {
        time: 100_000,
        percentage: 100.0,
        charging: true,
    });
    let (_, y_mid) = history.normalized(Sample {
        time: 50_000,
        percentage: 50.0,
        charging: false,
    });
    let (_, y_empty) = history.normalized(Sample {
        time: 13_600,
        percentage: 0.0,
        charging: false,
    });
    let half_stroke = (STROKE_WIDTH / 2.0) / PLOT_HEIGHT;
    assert!(y_full - half_stroke >= GRID_TOP_Y - 1e-6);
    assert!((y_mid - 0.5).abs() < 1e-6);
    assert!(y_empty + half_stroke <= GRID_BOT_Y + 1e-6);
}

#[test]
fn week_axis_lists_seven_consecutive_weekdays_without_skipping() {
    let tz = jiff::tz::TimeZone::get("UTC").unwrap();
    // Tuesday, 2026-12-15 13:34:00 UTC -> 7 prior days Tue..Mon + Today.
    let labels = week_axis_labels(1_797_341_640, &tz);
    assert_eq!(labels.len(), 8);
    assert_eq!(labels.last().unwrap(), &tr!("today"));
    let weekdays = &labels[..7];
    let unique: std::collections::HashSet<&String> = weekdays.iter().collect();
    assert_eq!(
        unique.len(),
        7,
        "weekdays must not skip or repeat: {weekdays:?}"
    );

    // Crosses the 2026-03-08 spring-forward DST boundary in America/New_York.
    let dst_tz = jiff::tz::TimeZone::get("America/New_York").unwrap();
    let dst_labels = week_axis_labels(1_773_169_200, &dst_tz);
    assert_eq!(dst_labels.len(), 8);
    let dst_unique: std::collections::HashSet<&String> = dst_labels[..7].iter().collect();
    assert_eq!(
        dst_unique.len(),
        7,
        "DST boundary must not skip or repeat weekdays: {:?}",
        &dst_labels[..7]
    );
}

#[test]
fn sanitize_bounds_oversized_input_to_max_samples() {
    let now = 500_000;
    let raw: Vec<(u32, f64, u32)> = (0..(MAX_HISTORY_SAMPLES + 500))
        .map(|i| ((now as u32).saturating_sub((i as u32) * 10), 65.0, 2))
        .collect();

    let history = sanitize(raw, HistoryRange::Day, now, None);
    assert!(history.point_count() <= MAX_HISTORY_SAMPLES);
    assert_eq!(history.point_count(), MAX_HISTORY_SAMPLES);
}

#[test]
fn styled_polylines_separate_charging_and_discharging_continuously() {
    let now = 100_000;
    let raw = vec![
        (96_000, 60.0, 2),
        (96_600, 50.0, 2),
        (97_200, 70.0, STATE_CHARGING),
        (97_800, 100.0, STATE_FULLY_CHARGED),
        (98_400, 95.0, 2),
    ];

    let history = sanitize(raw, HistoryRange::Day, now, None);
    let lines = styled_polylines(&history);
    assert_eq!(lines.len(), 3);
    assert!(!lines[0].charging);
    assert_eq!(lines[0].points.len(), 2);
    assert!(lines[1].charging);
    assert_eq!(lines[1].points.len(), 3);
    assert!(!lines[2].charging);
    assert_eq!(lines[2].points.len(), 2);
    // Shared boundary points keep transitions continuous without visual breaks.
    assert_eq!(lines[0].points.last(), lines[1].points.first());
    assert_eq!(lines[1].points.last(), lines[2].points.first());
}

#[test]
fn nearest_returns_closest_sample_in_window() {
    let now = 100_000;
    let raw = vec![
        (13_600, 20.0, 2),
        (56_800, 60.0, STATE_CHARGING),
        (100_000, 95.0, 2),
    ];
    let history = sanitize(raw, HistoryRange::Day, now, None);

    let mid = history.nearest(0.5).expect("middle sample");
    assert_eq!(mid.time, 56_800);
    assert!((mid.percentage - 60.0).abs() < f32::EPSILON);
    assert!(mid.charging);
}

#[test]
fn sanitize_keeps_short_sentinel_continuous() {
    let now = 100_000;
    let raw = vec![
        (99_000, 70.0, 2),
        (99_120, 0.0, STATE_UNKNOWN),
        (99_125, 69.0, 2),
        (99_600, 68.0, 2),
    ];

    let history = sanitize(raw, HistoryRange::Day, now, None);
    assert_eq!(history.runs().len(), 1);
    assert_eq!(history.point_count(), 3);
}

#[test]
fn sanitize_keeps_newest_samples_when_ascending_input_exceeds_limit() {
    let now = 500_000;
    let count = MAX_HISTORY_SAMPLES + 500;
    let start = (now as u32) - (count as u32 - 1) * 10;
    let raw: Vec<(u32, f64, u32)> = (0..count)
        .map(|i| (start + (i as u32) * 10, 65.0, 2))
        .collect();

    let history = sanitize(raw, HistoryRange::Day, now, None);
    assert_eq!(history.point_count(), MAX_HISTORY_SAMPLES);
    assert_eq!(
        history
            .runs()
            .last()
            .and_then(|run| run.last())
            .unwrap()
            .time,
        now
    );
}

#[test]
fn sanitize_keeps_twelve_hour_standby_continuous_in_day_view() {
    let now = 1_797_414_048;
    let raw = vec![
        (1_797_363_486, 45.0, 2),
        (1_797_363_727, 44.0, 2),
        // 12 h 12 min overnight standby drop of 2% with no sentinel.
        (1_797_407_641, 42.0, 2),
        (1_797_407_715, 41.0, 2),
    ];

    let history = sanitize(raw, HistoryRange::Day, now, None);
    assert_eq!(history.runs().len(), 1);
    assert_eq!(history.point_count(), 4);
}

#[test]
fn sanitize_anchors_left_edge_from_pre_window_sample() {
    let now = 200_000;
    let window_start = now - DAY_SECS;
    let raw = vec![
        ((window_start - 3_600) as u32, 80.0, 2),
        ((window_start + 3_600) as u32, 70.0, 2),
        ((window_start + 7_200) as u32, 65.0, 2),
    ];

    let history = sanitize(raw, HistoryRange::Day, now, None);
    assert_eq!(history.runs().len(), 1);
    let first = history.runs()[0].first().expect("left-edge anchor");
    assert_eq!(first.time, window_start);
    assert!((first.percentage - 75.0).abs() < 0.01);
    assert!(!first.charging);
}

#[test]
fn sanitize_does_not_anchor_left_edge_across_powered_off_sentinel() {
    let now = 200_000;
    let window_start = now - DAY_SECS;
    let raw = vec![
        ((window_start - 3_600) as u32, 80.0, 2),
        ((window_start - 600) as u32, 0.0, STATE_UNKNOWN),
        ((window_start + 3_600) as u32, 70.0, 2),
        ((window_start + 7_200) as u32, 65.0, 2),
    ];

    let history = sanitize(raw, HistoryRange::Day, now, None);
    assert_eq!(history.runs().len(), 1);
    assert_eq!(history.runs()[0][0].time, window_start + 3_600);
}

#[test]
fn sanitize_extends_right_edge_to_now_with_live_charge() {
    let now = 200_000;
    let raw = vec![
        ((now - 14_400) as u32, 75.0, STATE_CHARGING),
        ((now - 10_800) as u32, 80.0, STATE_PENDING_CHARGE),
    ];

    let history = sanitize(
        raw,
        HistoryRange::Day,
        now,
        Some((80.0, STATE_PENDING_CHARGE)),
    );
    assert_eq!(history.runs().len(), 1);
    assert_eq!(history.runs()[0].len(), 3);
    let last = history.runs()[0].last().expect("live trailing sample");
    assert_eq!(last.time, now);
    assert!((last.percentage - 80.0).abs() < f32::EPSILON);
    assert!(last.charging);
}

#[test]
fn sanitize_ignores_live_charge_when_history_is_empty() {
    let now = 200_000;
    let history = sanitize(Vec::new(), HistoryRange::Day, now, Some((80.0, 2)));
    assert!(!history.has_data());
    assert_eq!(history.point_count(), 0);
}

#[test]
fn sanitize_week_sentinel_splits_only_above_threshold() {
    let now = 1_000_000;
    let short_raw = vec![
        (900_000, 80.0, 2),
        (901_800, 0.0, STATE_UNKNOWN),
        (903_600, 78.0, 2),
    ];
    let short = sanitize(short_raw, HistoryRange::Week, now, None);
    assert_eq!(short.runs().len(), 1);

    let long_raw = vec![
        (900_000, 80.0, 2),
        (905_000, 0.0, STATE_UNKNOWN),
        (910_800, 78.0, 2),
    ];
    let long = sanitize(long_raw, HistoryRange::Week, now, None);
    assert_eq!(long.runs().len(), 2);
}
