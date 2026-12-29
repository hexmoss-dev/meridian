use super::*;

#[test]
fn the_arrow_drawn_without_a_theme_is_white_edged_in_black() {
    let arrow = drawn_arrow(48);
    let pixel = |x: u32, y: u32| arrow.pixel(x, y).expect("in the arrow's square");
    let inside = pixel(8, 16);
    assert_eq!(
        [inside.red(), inside.green(), inside.blue(), inside.alpha()],
        [255; 4]
    );
    let edge = pixel(2, 20);
    assert_eq!((edge.red(), edge.alpha()), (0, 255));
    assert_eq!(pixel(40, 8).alpha(), 0, "nothing beside it");
}

#[test]
fn xcursor_frames_preserve_fractional_hotspot_and_scale_to_target_size() {
    let image = xcursor::parser::Image {
        size: 48,
        width: 48,
        height: 48,
        xhot: 15,
        yhot: 9,
        delay: 0,
        pixels_rgba: vec![0; 48 * 48 * 4],
        pixels_argb: Vec::new(),
    };
    let exact = frames(std::slice::from_ref(&image), 24, 48, 2);
    assert_eq!(exact[0].size, Size::from((24.0, 24.0)));
    assert_eq!(exact[0].hotspot, Point::from((7.5, 4.5)));

    let scaled = frames(std::slice::from_ref(&image), 32, 64, 2);
    assert_eq!(scaled[0].size, Size::from((32.0, 32.0)));
    assert_eq!(scaled[0].hotspot, Point::from((10.0, 6.0)));
}

#[test]
fn extreme_cursor_size_and_scale_clamp_without_overflow() {
    let mut cursor = Cursor::default();
    cursor.set_theme("meridian-nonexistent-theme-test", u32::MAX);
    assert!(cursor.theme().1 <= 256);
    cursor.set_scale(2.0);
    assert!(cursor.frame(CursorIcon::Default, Instant::now()).is_some());
}

#[test]
fn missing_cursor_icon_is_negatively_cached() {
    let mut cursor = Cursor::default();
    cursor.set_theme("meridian-nonexistent-theme-test", 24);
    cursor.set(CursorImage::Named(CursorIcon::Wait));
    assert!(
        cursor.shapes.contains_key(&CursorIcon::Wait),
        "missing cursor icons must be cached so repeated set_shape calls skip disk lookups"
    );
    assert!(cursor.frame(CursorIcon::Wait, Instant::now()).is_some());
}

#[test]
fn read_cursor_file_bounds_regular_files_and_rejects_fifos() {
    let dir = tempfile::tempdir().expect("tempdir");

    let small = dir.path().join("small");
    std::fs::write(&small, b"Xcur").expect("write small");
    assert_eq!(read_cursor_file(&small), Some(b"Xcur".to_vec()));

    let oversized = dir.path().join("oversized");
    let file = File::create(&oversized).expect("create oversized");
    file.set_len(MAX_CURSOR_FILE_BYTES + 1)
        .expect("set sparse length");
    assert!(
        read_cursor_file(&oversized).is_none(),
        "oversized cursor file must be rejected without reading"
    );

    let fifo = dir.path().join("fifo");
    rustix::fs::mknodat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
        0,
    )
    .expect("create fifo");
    assert!(
        read_cursor_file(&fifo).is_none(),
        "FIFO cursor entry must fail fast without blocking"
    );
}

fn synthetic_frame(delay_ms: u64, hotspot_x: f64) -> Frame {
    Frame {
        buffer: Pixels::new(vec![0; 16], DrmFourcc::Argb8888 as u32, (2, 2), 1),
        size: Size::from((24.0, 24.0)),
        hotspot: Point::from((hotspot_x, 0.0)),
        delay: Duration::from_millis(delay_ms),
    }
}

#[test]
fn startup_cursor_precedence_and_reduced_motion_static_frame() {
    let mut cursor = Cursor::default();
    cursor.shapes.insert(
        CursorIcon::Progress,
        Some(Shape {
            frames: vec![synthetic_frame(50, 1.0), synthetic_frame(50, 2.0)],
        }),
    );

    assert_eq!(cursor.shown(), CursorImage::Named(CursorIcon::Default));
    assert!(cursor.set_startup(true));
    assert!(!cursor.set_startup(true), "idempotent activation");
    assert_eq!(cursor.shown(), CursorImage::Named(CursorIcon::Progress));
    assert!(cursor.animated(), "animated progress cursor drives frames");

    let start = cursor.started;
    let first = cursor
        .frame(CursorIcon::Progress, start + Duration::from_millis(10))
        .expect("frame 0");
    let second = cursor
        .frame(CursorIcon::Progress, start + Duration::from_millis(60))
        .expect("frame 1");
    assert_eq!(first.hotspot.x, 1.0);
    assert_eq!(second.hotspot.x, 2.0);

    cursor.set_reduced_motion(true);
    assert!(
        !cursor.animated(),
        "reduced motion disables cursor frame ticking"
    );
    let frozen = cursor
        .frame(CursorIcon::Progress, start + Duration::from_millis(60))
        .expect("static first frame");
    assert_eq!(frozen.hotspot.x, 1.0);

    // Held overrides (resize edges, color picker) always take priority over startup progress.
    cursor.hold(Some(CursorIcon::NwResize));
    assert_eq!(cursor.shown(), CursorImage::Named(CursorIcon::NwResize));
    cursor.hold(None);
    assert_eq!(cursor.shown(), CursorImage::Named(CursorIcon::Progress));

    // Hidden client status, pointer away, and resting stay hidden.
    cursor.set(CursorImage::Hidden);
    assert_eq!(cursor.shown(), CursorImage::Hidden);
    cursor.set(CursorImage::Named(CursorIcon::Text));
    assert_eq!(cursor.shown(), CursorImage::Named(CursorIcon::Progress));
    cursor.set_away(true);
    assert_eq!(cursor.shown(), CursorImage::Hidden);
    cursor.set_away(false);
    cursor.rest();
    assert_eq!(cursor.shown(), CursorImage::Hidden);
    cursor.used(Instant::now());
    assert_eq!(cursor.shown(), CursorImage::Named(CursorIcon::Progress));

    assert!(cursor.set_startup(false));
    assert_eq!(cursor.shown(), CursorImage::Named(CursorIcon::Text));
}

#[test]
fn startup_launches_honor_grace_delay_matching_timeout_and_bounds() {
    let t0 = Instant::now();
    let mut launches = StartupLaunches::default();

    // Fast app completing inside the 120 ms grace window never activates Progress.
    let (fast_id, _) = launches.begin(Some("tok-fast".into()), Some("org.example.Fast".into()), t0);
    assert!(!launches.should_show(t0));
    assert!(!launches.should_show(t0 + STARTUP_GRACE.saturating_sub(Duration::from_millis(1))));
    assert_eq!(launches.next_deadline(t0), Some(t0 + STARTUP_GRACE));
    launches.complete_by_token("tok-fast", t0 + Duration::from_millis(40));
    assert!(!launches.contains(fast_id));
    assert!(!launches.should_show(t0 + STARTUP_GRACE));
    assert_eq!(launches.next_deadline(t0 + Duration::from_millis(40)), None);

    // Concurrent launches: one typed xdg-activation token and one spawner launch.
    let (tok_a, _) = launches.begin(Some("tok-a".into()), Some("org.example.Alpha".into()), t0);
    let (spawn_b, _) = launches.begin(None, Some("beta".into()), t0 + Duration::from_millis(20));
    let at_grace = t0 + STARTUP_GRACE;
    assert!(launches.should_show(at_grace));
    assert_eq!(launches.next_deadline(at_grace), Some(t0 + STARTUP_TIMEOUT));

    // Mapping an app matching Beta clears only Beta, leaving Alpha pending.
    launches.complete_on_map("org.example.Beta", at_grace);
    assert!(!launches.contains(spawn_b));
    assert!(launches.contains(tok_a));
    assert!(launches.should_show(at_grace));

    // An unrelated app mapping does not clear a typed activation token launch.
    launches.complete_on_map("org.example.Unrelated", at_grace);
    assert!(launches.contains(tok_a));

    // Timeout expiry clears the remaining launch and drops the deadline.
    let after_timeout = t0 + STARTUP_TIMEOUT;
    assert!(!launches.should_show(after_timeout));
    assert_eq!(launches.next_deadline(after_timeout), None);
    launches.prune_expired(after_timeout);
    assert_eq!(launches.len(), 0);

    // Token-less spawns fall back to clearing on any mapped toplevel when names differ.
    let (spawn_c, _) = launches.begin(None, Some("custom-wrapper".into()), t0);
    launches.complete_on_map("org.example.ActualWindow", t0 + STARTUP_GRACE);
    assert!(!launches.contains(spawn_c));

    // Queue remains strictly bounded even under bursts of launches.
    for index in 0..48 {
        launches.begin(
            Some(format!("burst-{index}")),
            None,
            t0 + Duration::from_millis(index),
        );
    }
    assert_eq!(launches.len(), 32);
}
