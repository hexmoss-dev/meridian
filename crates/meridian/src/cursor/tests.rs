use std::{fs::File, sync::mpsc};

use calloop::EventLoop;

use super::{
    loader::{MAX_CURSOR_FILE_BYTES, raw_frames, read_cursor_file},
    *,
};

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
    let exact = frames_from_raw(raw_frames(vec![image.clone()], 24, 48), 2);
    assert_eq!(exact[0].size, Size::from((24.0, 24.0)));
    assert_eq!(exact[0].hotspot, Point::from((7.5, 4.5)));

    let scaled = frames_from_raw(raw_frames(vec![image], 32, 64), 2);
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
    let (tx, rx) = mpsc::channel();
    cursor.attach_loader(CursorLoader::from_sender(tx));
    while rx.try_recv().is_ok() {}

    cursor.set_theme("meridian-nonexistent-theme-test", 24);
    while rx.try_recv().is_ok() {}
    let generation = cursor.generation;

    cursor.set(CursorImage::Named(CursorIcon::Wait));
    let requested: Vec<_> = rx.try_iter().collect();
    assert_eq!(requested.len(), 1);
    assert!(cursor.apply_shape(generation, CursorIcon::Wait, None));
    assert!(
        cursor.shapes.contains_key(&CursorIcon::Wait),
        "missing cursor icons must be cached so repeated set_shape calls skip disk lookups"
    );
    assert!(!cursor.pending.contains(&CursorIcon::Wait));

    cursor.set(CursorImage::Named(CursorIcon::Wait));
    assert!(
        rx.try_recv().is_err(),
        "negatively cached cursor icon must not enqueue another load"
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

fn synthetic_raw_frame(hotspot: (f64, f64)) -> RawFrame {
    RawFrame {
        pixels_rgba: vec![0xFF; 16],
        width: 2,
        height: 2,
        logical_size: (24.0, 24.0),
        hotspot,
        delay: Duration::ZERO,
    }
}

fn xcursor_bytes(side: u32, hotspot: (u32, u32), argb: u32) -> Vec<u8> {
    const IMAGE: u32 = 0xFFFD_0002;
    let words = [
        16, 0x1_0000, 1, IMAGE, side, 28, 36, IMAGE, side, 1, side, side, hotspot.0, hotspot.1, 0,
    ]
    .into_iter()
    .chain(std::iter::repeat_n(argb, (side * side) as usize));
    let mut file = b"Xcur".to_vec();
    file.extend(words.flat_map(u32::to_le_bytes));
    file
}

fn write_test_theme(bytes: &[u8]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("cursor theme tempdir");
    let cursors = dir.path().join("cursors");
    std::fs::create_dir(&cursors).expect("create cursors dir");
    std::fs::write(cursors.join("default"), bytes).expect("write default cursor");
    dir
}

#[test]
fn pending_dedup_and_default_fallback_while_loading() {
    let mut cursor = Cursor::default();
    let (tx, rx) = mpsc::channel();
    cursor.attach_loader(CursorLoader::from_sender(tx));
    while rx.try_recv().is_ok() {}
    let current_generation = cursor.generation;

    assert!(cursor.apply_shape(
        current_generation,
        CursorIcon::Default,
        Some(vec![synthetic_raw_frame((3.0, 4.0))]),
    ));

    cursor.set(CursorImage::Named(CursorIcon::Wait));
    cursor.ensure_loaded(&CursorImage::Named(CursorIcon::Wait));
    cursor.hold(Some(CursorIcon::Wait));

    let requests: Vec<_> = rx.try_iter().collect();
    assert_eq!(
        requests.len(),
        1,
        "repeated requests for an in-flight icon must deduplicate via pending"
    );
    assert!(matches!(
        requests[0],
        LoadRequest::Shape {
            generation,
            icon: CursorIcon::Wait,
            ..
        } if generation == current_generation
    ));
    assert!(cursor.pending.contains(&CursorIcon::Wait));

    let pending_frame = cursor
        .frame(CursorIcon::Wait, Instant::now())
        .expect("default fallback while loading");
    assert_eq!(pending_frame.hotspot, Point::from((3.0, 4.0)));

    assert!(cursor.apply_shape(
        current_generation,
        CursorIcon::Wait,
        Some(vec![synthetic_raw_frame((9.0, 10.0))]),
    ));
    assert!(!cursor.pending.contains(&CursorIcon::Wait));
    let loaded_frame = cursor
        .frame(CursorIcon::Wait, Instant::now())
        .expect("loaded wait frame");
    assert_eq!(loaded_frame.hotspot, Point::from((9.0, 10.0)));

    cursor.set(CursorImage::Named(CursorIcon::Wait));
    assert!(
        rx.try_recv().is_err(),
        "cached cursor icon must not enqueue another load"
    );
}

#[test]
fn stale_generation_responses_are_discarded_on_theme_and_scale_change() {
    let mut cursor = Cursor::default();
    let (tx, rx) = mpsc::channel();
    cursor.attach_loader(CursorLoader::from_sender(tx));
    while rx.try_recv().is_ok() {}
    let gen0 = cursor.generation;

    assert!(cursor.apply_shape(
        gen0,
        CursorIcon::Default,
        Some(vec![synthetic_raw_frame((5.0, 6.0))]),
    ));
    cursor.set(CursorImage::Named(CursorIcon::Text));
    cursor.request_x11_default(1.0);
    let x11_gen0 = cursor.x11_generation;
    while rx.try_recv().is_ok() {}

    cursor.set_theme("meridian-theme-b", 32);
    let gen1 = cursor.generation;
    assert_ne!(gen1, gen0);
    assert_eq!(
        cursor
            .frame(CursorIcon::Default, Instant::now())
            .expect("retained default fallback on theme change")
            .hotspot,
        Point::from((5.0, 6.0))
    );
    let theme_reloads: Vec<_> = rx.try_iter().collect();
    assert_eq!(theme_reloads.len(), 2);

    assert!(
        !cursor.apply_shape(
            gen0,
            CursorIcon::Text,
            Some(vec![synthetic_raw_frame((11.0, 12.0))]),
        ),
        "stale theme-generation shape must be discarded"
    );
    assert!(!cursor.shapes.contains_key(&CursorIcon::Text));
    assert!(cursor.pending.contains(&CursorIcon::Text));
    assert!(
        cursor
            .take_x11_default(
                x11_gen0,
                Some(Asked::Cursor {
                    pixels: vec![0; 4],
                    width: 1,
                    height: 1,
                    hotspot: (0, 0),
                }),
            )
            .is_none(),
        "stale X11Default generation must be discarded after set_theme"
    );

    cursor.set_scale(2.0);
    let gen2 = cursor.generation;
    assert_ne!(gen2, gen1);
    assert_eq!(
        cursor
            .frame(CursorIcon::Default, Instant::now())
            .expect("retained default fallback on scale change")
            .hotspot,
        Point::from((5.0, 6.0))
    );
    while rx.try_recv().is_ok() {}

    assert!(
        !cursor.apply_shape(
            gen1,
            CursorIcon::Default,
            Some(vec![synthetic_raw_frame((13.0, 14.0))]),
        ),
        "stale scale-generation shape must be discarded"
    );
    assert!(cursor.apply_shape(
        gen2,
        CursorIcon::Default,
        Some(vec![synthetic_raw_frame((15.0, 16.0))]),
    ));
    assert_eq!(
        cursor
            .frame(CursorIcon::Default, Instant::now())
            .expect("new default frame")
            .hotspot,
        Point::from((15.0, 16.0))
    );
    assert!(cursor.fallback_default.is_none());
}

#[test]
fn bounded_cursor_file_cap_rejects_oversized_xcursor_for_shapes_and_x11() {
    let valid_bytes = xcursor_bytes(8, (3, 5), 0xFFFF_0000);
    let valid_theme = write_test_theme(&valid_bytes);

    let oversized_theme = write_test_theme(&valid_bytes);
    let oversized_file = File::options()
        .write(true)
        .open(oversized_theme.path().join("cursors/default"))
        .expect("open oversized cursor");
    oversized_file
        .set_len(MAX_CURSOR_FILE_BYTES + 1)
        .expect("extend cursor past 8 MiB cap");

    let (loader, replies) = CursorLoader::start().expect("start cursor loader");
    let mut event_loop: EventLoop<'static, Vec<LoadedCursor>> =
        EventLoop::try_new().expect("event loop");
    event_loop
        .handle()
        .insert_source(replies, |event, (), responses: &mut Vec<LoadedCursor>| {
            if let channel::Event::Msg(reply) = event {
                responses.push(reply);
            }
        })
        .expect("insert loaded channel");

    let oversized_name = oversized_theme.path().to_string_lossy().into_owned();
    let valid_name = valid_theme.path().to_string_lossy().into_owned();
    loader.request(LoadRequest::Shape {
        generation: 1,
        theme: oversized_name.clone(),
        size: 8,
        scale: 1,
        icon: CursorIcon::Default,
    });
    loader.request(LoadRequest::X11Default {
        generation: 2,
        theme: oversized_name,
        size: 8,
        scale: 1.0,
    });
    loader.request(LoadRequest::Shape {
        generation: 3,
        theme: valid_name.clone(),
        size: 8,
        scale: 1,
        icon: CursorIcon::Default,
    });
    loader.request(LoadRequest::X11Default {
        generation: 4,
        theme: valid_name,
        size: 8,
        scale: 1.0,
    });

    let mut responses = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(5);
    while responses.len() < 4 && Instant::now() < deadline {
        event_loop
            .dispatch(Some(Duration::from_millis(50)), &mut responses)
            .expect("dispatch loader loop");
    }
    assert_eq!(responses.len(), 4, "all 4 loader responses must arrive");
    assert!(matches!(
        responses[0],
        LoadedCursor::Shape {
            generation: 1,
            frames: None,
            ..
        }
    ));
    assert!(matches!(
        responses[1],
        LoadedCursor::X11Default {
            generation: 2,
            cursor: None,
        }
    ));
    assert!(matches!(
        responses[2],
        LoadedCursor::Shape {
            generation: 3,
            frames: Some(_),
            ..
        }
    ));
    assert!(matches!(
        responses[3],
        LoadedCursor::X11Default {
            generation: 4,
            cursor: Some(Asked::Cursor {
                width: 8,
                height: 8,
                hotspot: (3, 5),
                ..
            }),
        }
    ));
}

#[test]
fn x11_default_cursor_loads_off_thread_and_delivers_asked_cursor() {
    let theme = write_test_theme(&xcursor_bytes(8, (3, 5), 0xFFFF_0000));
    let theme_name = theme.path().to_string_lossy().into_owned();

    let (mut event_loop, mut state) = crate::shell::tests::headless_state((640, 480), None);
    let (asked_rx, _keep_client) = state.install_test_x11();

    state.shell.cursor.set_theme(&theme_name, 8);
    state.request_x11_cursor();
    assert!(
        asked_rx.try_recv().is_err(),
        "request_x11_cursor must not block or deliver synchronously on the main thread"
    );

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut delivered = None;
    while delivered.is_none() && Instant::now() < deadline {
        event_loop
            .dispatch(Some(Duration::from_millis(20)), &mut state)
            .expect("dispatch state loop");
        while let Ok(asked) = asked_rx.try_recv() {
            if matches!(asked, Asked::Cursor { .. }) {
                delivered = Some(asked);
            }
        }
    }

    let Some(Asked::Cursor {
        width,
        height,
        hotspot,
        pixels,
    }) = delivered
    else {
        panic!("expected off-thread Asked::Cursor delivery to X11");
    };
    assert_eq!((width, height), (8, 8));
    assert_eq!(hotspot, (3, 5));
    assert_eq!(pixels.len(), 8 * 8 * 4);
}
