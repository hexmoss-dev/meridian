use super::*;

#[test]
fn wrapped_heights_updates_incrementally_and_avoids_vbar_rescan() {
    let text = (0..120)
        .map(|i| format!("line {i:03} with enough text to wrap cleanly across the viewport"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut buffer = CodeBuffer::from_str(&text);
    let mut cache = LineLayoutCache::default();
    let mut typesetter = Typesetter::default();
    let font = Font::MONOSPACE;

    let initial =
        cache.sync_font_and_viewport(&font, &buffer, (260.0, 200.0), true, true, &mut typesetter);
    assert!(cache.vbar_reserved(), "tall wrapped document reserves vbar");
    assert!(initial.total_height > 200.0);

    let before_syncs = cache.wrapped.full_syncs;
    let before_unreserved = cache.wrapped_unreserved.full_syncs;
    buffer.set_cursor(50, 0);
    for _ in 0..5 {
        buffer.insert("x");
        let metrics = cache.sync_font_and_viewport(
            &font,
            &buffer,
            (260.0, 200.0),
            true,
            true,
            &mut typesetter,
        );
        assert!(metrics.total_height > 200.0);
    }
    assert_eq!(
        cache.wrapped.full_syncs, before_syncs,
        "single-line edits with active scrollbar must not trigger full document rescans"
    );
    assert_eq!(
        cache.wrapped_unreserved.full_syncs, before_unreserved,
        "tall documents skip unreserved wrapped height scans altogether"
    );

    // Long single-line insert that increases wrapped rows matches a fresh full sync.
    buffer.insert(&"longword ".repeat(30));
    let incremental =
        cache.sync_font_and_viewport(&font, &buffer, (260.0, 200.0), true, true, &mut typesetter);
    assert_eq!(cache.wrapped.full_syncs, before_syncs);
    let mut fresh = LineLayoutCache::default();
    let expected =
        fresh.sync_font_and_viewport(&font, &buffer, (260.0, 200.0), true, true, &mut typesetter);
    assert!((incremental.total_height - expected.total_height).abs() < 1e-3);
    assert!(
        (cache.line_top(&buffer, 51, true, incremental.text_width)
            - fresh.line_top(&buffer, 51, true, expected.text_width))
        .abs()
            < 1e-3
    );

    // Short-wrapping document whose unwrapped height fits in the viewport still
    // updates wrapped_unreserved incrementally after its initial sync.
    let short_doc = (0..5)
        .map(|i| format!("line {i} {}", "wrapped_segment ".repeat(14)))
        .collect::<Vec<_>>()
        .join("\n");
    let mut short_buf = CodeBuffer::from_str(&short_doc);
    let mut short_cache = LineLayoutCache::default();
    let _ = short_cache.sync_font_and_viewport(
        &font,
        &short_buf,
        (260.0, 200.0),
        true,
        true,
        &mut typesetter,
    );
    assert!(short_cache.vbar_reserved());
    let short_unreserved_before = short_cache.wrapped_unreserved.full_syncs;
    short_buf.set_cursor(2, 0);
    for _ in 0..4 {
        short_buf.insert("z");
        let _ = short_cache.sync_font_and_viewport(
            &font,
            &short_buf,
            (260.0, 200.0),
            true,
            true,
            &mut typesetter,
        );
    }
    assert_eq!(
        short_cache.wrapped_unreserved.full_syncs,
        short_unreserved_before + 1
    );
}

#[test]
fn wrapped_heights_block_sums_match_linear_prefix_across_block_boundaries() {
    let count = HEIGHT_BLOCK * 2 + 44;
    let doc = (0..count)
        .map(|i| format!("line {i:03} {}", "abcde ".repeat((i % 7) + 1)))
        .collect::<Vec<_>>()
        .join("\n");
    let buffer = CodeBuffer::from_str(&doc);
    let mut wrapped = WrappedHeights::default();
    wrapped.sync(&buffer, 240.0, 18.0, 8.0, None);

    // Apply exact height overrides spanning block 0, block 1 boundary, and block 2.
    for (line, height) in [
        (0, 36.5_f32),
        (HEIGHT_BLOCK - 1, 54.25),
        (HEIGHT_BLOCK, 18.75),
        (HEIGHT_BLOCK + 1, 72.5),
        (HEIGHT_BLOCK * 2 - 1, 37.25),
        (HEIGHT_BLOCK * 2, 90.5),
        (count - 1, 54.75),
    ] {
        assert!(wrapped.set_exact(line, height));
    }
    assert!(!wrapped.set_exact(HEIGHT_BLOCK, 18.75));

    let mut oracle_tops = Vec::with_capacity(count + 1);
    let mut acc = f64::from(PAD_Y);
    oracle_tops.push(acc);
    for &h in &wrapped.heights {
        acc += f64::from(h);
        oracle_tops.push(acc);
    }

    assert!((wrapped.total_height() - (oracle_tops[count] + f64::from(PAD_Y)) as f32).abs() < 1e-3);
    for (idx, &oracle) in oracle_tops.iter().enumerate() {
        let got = wrapped.line_top(idx);
        let expected = oracle as f32;
        assert!(
            (got - expected).abs() < 1e-3,
            "line_top({idx}): got={got}, expected={expected}"
        );
    }

    let probe_ys = [
        0.0_f32,
        PAD_Y,
        PAD_Y + 0.1,
        oracle_tops[HEIGHT_BLOCK - 1] as f32,
        oracle_tops[HEIGHT_BLOCK] as f32 - 0.01,
        oracle_tops[HEIGHT_BLOCK] as f32,
        oracle_tops[HEIGHT_BLOCK] as f32 + 0.01,
        oracle_tops[HEIGHT_BLOCK * 2] as f32,
        oracle_tops[count] as f32 - 0.01,
        oracle_tops[count] as f32 + 500.0,
    ];
    for y in probe_ys {
        let expected_line = if y <= PAD_Y {
            0
        } else {
            oracle_tops[1..=count]
                .partition_point(|&bottom| bottom <= f64::from(y))
                .min(count - 1)
        };
        assert_eq!(wrapped.line_at_y(y), expected_line, "line_at_y({y})");

        let viewport_h = 220.0_f32;
        let expected_first =
            oracle_tops[1..=count].partition_point(|&bottom| bottom < f64::from(y));
        let expected_last =
            oracle_tops[..count].partition_point(|&top| top <= f64::from(y + viewport_h));
        let expected_range = expected_first.saturating_sub(OVERSCAN_LINES)
            ..expected_last.saturating_add(OVERSCAN_LINES).min(count);
        assert_eq!(
            wrapped.visible_range(y, viewport_h),
            expected_range,
            "visible_range({y}, {viewport_h})"
        );
    }
}

#[test]
fn estimate_display_cols_matches_char_count_for_ascii_tabs_and_utf8() {
    assert_eq!(estimate_display_cols("", 4), 0);
    assert_eq!(estimate_display_cols("plain ascii 123", 4), 15);
    assert_eq!(estimate_display_cols("\tabc", 4), 7);
    assert_eq!(estimate_display_cols("a\tb", 4), 5);
    assert_eq!(estimate_display_cols("café\t🚀", 4), 9);
}

#[test]
fn estimate_wrapped_rows_accounts_for_word_boundaries() {
    // Eight 7-char words separated by spaces (63 chars) at 20 cols/row:
    // "aaaaaaa bbbbbbb" (15) -> "ccccccc ddddddd" (15) -> "eeeeeee fffffff" (15)
    // -> "ggggggg hhhhhhh" (15) = 4 rows (raw char division gives 4; at 14 cols/row
    // only 1 word fits per row -> 8 rows vs raw division 5).
    let line = "aaaaaaa bbbbbbb ccccccc ddddddd eeeeeee fffffff ggggggg hhhhhhh";
    assert_eq!(estimate_wrapped_rows(line, 14, 4), 8);
    assert_eq!(estimate_wrapped_rows(line, 20, 4), 4);
    assert_eq!(estimate_wrapped_rows("", 20, 4), 1);
}

#[test]
fn tab_width_change_updates_vbar_reservation_and_update_spec_layout_changed() {
    let doc = (0..6)
        .map(|i| format!("\t\t\tline_{i} alpha beta gamma delta"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut buffer = CodeBuffer::from_str(&doc);
    let font = Font::MONOSPACE;
    let mut typesetter = Typesetter::default();
    let width = 240.0;

    buffer.set_tab_width(2);
    let mut probe_small = LineLayoutCache::default();
    let h_small = probe_small
        .sync_font_and_viewport(&font, &buffer, (width, 1000.0), true, true, &mut typesetter)
        .total_height;

    buffer.set_tab_width(8);
    let mut probe_large = LineLayoutCache::default();
    let h_large = probe_large
        .sync_font_and_viewport(&font, &buffer, (width, 1000.0), true, true, &mut typesetter)
        .total_height;
    assert!(
        h_large > h_small + 4.0,
        "wider tab_width must increase wrapped height: small={h_small}, large={h_large}"
    );

    let viewport_h = f32::midpoint(h_small, h_large).floor();
    buffer.set_tab_width(2);
    let mut cache = LineLayoutCache::default();
    let m_small = cache.sync_font_and_viewport(
        &font,
        &buffer,
        (width, viewport_h),
        true,
        true,
        &mut typesetter,
    );
    assert!(!cache.vbar_reserved());

    buffer.set_tab_width(8);
    let m_large = cache.sync_font_and_viewport(
        &font,
        &buffer,
        (width, viewport_h),
        true,
        true,
        &mut typesetter,
    );
    assert!(
        cache.vbar_reserved(),
        "increasing tab_width under word_wrap must re-evaluate vbar_reserved"
    );
    assert!(
        m_large.text_width < m_small.text_width,
        "reserving vertical scrollbar must narrow wrap text_width"
    );

    buffer.set_tab_width(2);
    let m_restored = cache.sync_font_and_viewport(
        &font,
        &buffer,
        (width, viewport_h),
        true,
        true,
        &mut typesetter,
    );
    assert!(
        !cache.vbar_reserved(),
        "decreasing tab_width under word_wrap must release vbar_reserved"
    );
    assert!((m_restored.text_width - m_small.text_width).abs() < 1e-3);

    let handle = crate::code_editor::CodeEditorHandle::from_str(&doc);
    let style = meridian_style::Style::new(meridian_style::Choices::default());
    let build_spec = |tw: usize| {
        let mut view: crate::view::View<()> = crate::code_editor::code_editor(&handle)
            .word_wrap(true)
            .tab_width(tw)
            .into();
        view.in_style(&style);
        match view.kind {
            crate::view::Kind::CodeEditor(spec) => *spec,
            _ => panic!("expected CodeEditor"),
        }
    };
    let mut editor = crate::code_editor::CodeEditorNode::new(build_spec(2));
    assert_eq!(
        editor.update_spec(build_spec(8)),
        (true, true),
        "changing tab_width must mark layout_changed"
    );
}
