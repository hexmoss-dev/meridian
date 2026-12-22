use super::super::*;
use super::at_one;

#[test]
fn another_accent_or_theme_counts_as_a_change_of_icons() {
    let icons = Icons::default();
    icons.prepare("Meridian");
    icons.set_accent(0x3584e4);
    let before = icons.changes();
    icons.set_accent(0x3584e4);
    icons.prepare("Meridian");
    assert_eq!(icons.changes(), before, "the same accent and theme");
    icons.set_accent(0xe62d42);
    assert!(icons.changes() > before, "another accent");
    let before = icons.changes();
    icons.prepare("Other");
    assert!(icons.changes() > before, "another theme");
}

#[test]
fn theme_reload_with_same_name_revalidates_in_place_without_blanking() {
    let icons = Icons::default();
    icons.prepare("Meridian");
    let names = vec![
        "org.example.DemoApp".to_owned(),
        "application-x-executable-symbolic".to_owned(),
    ];
    let drawing = at_one((64, 64));
    let key = (names.clone(), drawing);
    {
        let mut kept = icons.0.borrow_mut();
        let (used, revision) = (kept.generation, kept.theme_revision);
        kept.drawing = true;
        kept.loaded.insert(
            key.clone(),
            Loaded {
                icon: None,
                used,
                accented: false,
                revision,
                source: None,
            },
        );
        kept.coming.insert(names.clone(), drawing);
        #[cfg(debug_assertions)]
        kept.warned_missing.insert(names.clone());
        kept.wanted
            .asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .sizes
            .insert(("Meridian".to_owned(), names), drawing);
    }
    let before = icons.changes();
    simulate_reload(&icons);
    assert_eq!(icons.changes(), before);
    let kept = icons.0.borrow();
    assert!(kept.loaded.contains_key(&key));
    assert!(kept.coming.is_empty());
    assert!(kept.revalidating.contains(&key));
    #[cfg(debug_assertions)]
    assert!(kept.warned_missing.is_empty());
    let asked = kept
        .wanted
        .asked
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    assert!(asked.sizes.is_empty());
    assert!(asked.revalidate.contains_key(&("Meridian".to_owned(), key)));
}

#[test]
fn stale_revision_drawn_icon_is_discarded_by_take_up() {
    let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
    let icons = Icons::default();
    icons.prepare("Meridian");
    let stale_revision = icons.0.borrow().theme_revision.wrapping_sub(1);
    let key = (vec!["demo".to_owned()], at_one((16, 16)));
    icons
        .0
        .borrow()
        .sender
        .send(Drawn {
            theme: "Meridian".to_owned(),
            revision: stale_revision,
            key: key.clone(),
            outcome: Outcome::Missing,
            accent: None,
        })
        .expect("send stale drawn");
    assert_eq!(
        icons.take_up(&mut gpu.renderer, &mut Rasterizer::default()),
        (0, 0)
    );
    assert!(
        !icons.0.borrow().loaded.contains_key(&key),
        "stale-revision result must not enter cache"
    );
}

#[test]
fn icons_in_another_accent_go_and_the_rest_stay() {
    let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
    let icons = Icons::default();
    icons.prepare("Meridian");
    icons.set_accent(0x3584e4);
    let revision = icons.0.borrow().theme_revision;
    for (name, accented) in [("folder", true), ("text-x-generic", false)] {
        let texture = crate::gpu::texture(&mut gpu.renderer, "test", (8, 8)).expect("a texture");
        icons.0.borrow_mut().loaded.insert(
            (vec![name.to_owned()], at_one((8, 8))),
            Loaded {
                icon: Some(Icon {
                    texture,
                    symbolic: false,
                }),
                used: 0,
                accented,
                revision,
                source: None,
            },
        );
    }
    icons.set_accent(0x3584e4);
    assert_eq!(
        icons.0.borrow().loaded.len(),
        2,
        "the same accent keeps both"
    );
    icons.set_accent(0xe62d42);
    let kept = |name: &str| {
        icons
            .0
            .borrow()
            .loaded
            .contains_key(&(vec![name.to_owned()], at_one((8, 8))))
    };
    assert!(!kept("folder"), "drawn again in the new accent");
    assert!(kept("text-x-generic"), "no part in the accent");
}

fn quarter_budget_size(renderer: &mut Renderer) -> (i32, i32) {
    for height in (512..=1024).rev().step_by(32) {
        let size = (1024, height);
        let texture =
            crate::gpu::texture_of(renderer, "test", DrmFourcc::Abgr8888, size).expect("a texture");
        let bytes = texture.bytes();
        if bytes * 4 <= MAX_BYTES && bytes * 5 > MAX_BYTES {
            return size;
        }
    }
    panic!("no test texture size sits between 1/5 and 1/4 of {MAX_BYTES}");
}

#[test]
fn icons_not_drawn_lately_go_once_there_are_too_many() {
    let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
    let icons = Icons::default();
    icons.prepare("Adwaita");
    // Five textures each just under a quarter of MAX_BYTES: four fit, five evict.
    let size = quarter_budget_size(&mut gpu.renderer);
    let revision = icons.0.borrow().theme_revision;
    for (name, used) in [
        ("older", 0),
        ("old", 1),
        ("lately", 2),
        ("now", 3),
        ("too", 3),
    ] {
        let texture = crate::gpu::texture_of(&mut gpu.renderer, "test", DrmFourcc::Abgr8888, size)
            .expect("a texture");
        icons.0.borrow_mut().loaded.insert(
            (vec![name.to_owned()], at_one((8, 8))),
            Loaded {
                icon: Some(Icon {
                    texture,
                    symbolic: false,
                }),
                used,
                accented: false,
                revision,
                source: None,
            },
        );
    }
    icons.0.borrow_mut().generation = 2;
    icons.prepare("Adwaita");
    let kept = |name: &str| {
        icons
            .0
            .borrow()
            .loaded
            .contains_key(&(vec![name.to_owned()], at_one((8, 8))))
    };
    assert!(!kept("older"), "the least lately drawn goes");
    assert!(
        ["old", "lately", "now", "too"].into_iter().all(kept),
        "the rest fit"
    );
    icons.prepare("AdwaitaLegacy");
    assert!(
        icons.0.borrow().loaded.is_empty(),
        "another theme starts over"
    );
}

#[test]
fn icon_cache_budget_counts_actual_texture_bytes() {
    let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
    let icons = Icons::default();
    icons.prepare("Adwaita");
    let revision = icons.0.borrow().theme_revision;
    // Five 8-byte-per-pixel 720x720 textures: raw w*h*4 would be ~9.9 MiB
    // (under 16 MiB), whereas actual GPU memory is ~19.8 MiB (over 16 MiB).
    let side = 720;
    for (index, name) in ["a", "b", "c", "d", "e"].into_iter().enumerate() {
        let texture = crate::gpu::texture_of(
            &mut gpu.renderer,
            "test",
            DrmFourcc::Abgr16161616f,
            (side, side),
        )
        .expect("a texture");
        icons.0.borrow_mut().loaded.insert(
            (vec![name.to_owned()], at_one((8, 8))),
            Loaded {
                icon: Some(Icon {
                    texture,
                    symbolic: false,
                }),
                used: index as u64,
                accented: false,
                revision,
                source: None,
            },
        );
    }
    icons.0.borrow_mut().generation = 3;
    icons.prepare("Adwaita");
    assert!(
        !icons
            .0
            .borrow()
            .loaded
            .contains_key(&(vec!["a".to_owned()], at_one((8, 8)))),
        "eviction must use actual texture.bytes() rather than width * height * 4"
    );
}

#[test]
fn icons_the_last_frame_drew_stay_however_many_there_are() {
    let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
    let icons = Icons::default();
    icons.prepare("Adwaita");
    let revision = icons.0.borrow().theme_revision;
    for name in ["one", "two", "three", "four", "five"] {
        let texture =
            crate::gpu::texture_of(&mut gpu.renderer, "test", DrmFourcc::Abgr8888, (960, 960))
                .expect("a texture");
        icons.0.borrow_mut().loaded.insert(
            (vec![name.to_owned()], at_one((8, 8))),
            Loaded {
                icon: Some(Icon {
                    texture,
                    symbolic: false,
                }),
                used: 1,
                accented: false,
                revision,
                source: None,
            },
        );
    }
    // A frame not yet shown may still draw them.
    icons.prepare("Adwaita");
    assert_eq!(icons.0.borrow().loaded.len(), 5);
}

fn seed_icon(gpu: &mut crate::gpu::testing::Gpu, name: &str) -> (Icons, Key, Texture) {
    let icons = Icons::default();
    icons.prepare("Meridian");
    let key = (vec![name.to_owned()], at_one((16, 16)));
    let original = crate::gpu::texture(&mut gpu.renderer, "test", (16, 16)).expect("a texture");
    {
        let mut kept = icons.0.borrow_mut();
        let used = kept.generation;
        let revision = kept.theme_revision;
        kept.drawing = true;
        kept.loaded.insert(
            key.clone(),
            Loaded {
                icon: Some(Icon {
                    texture: original.clone(),
                    symbolic: false,
                }),
                used,
                accented: false,
                revision,
                source: None,
            },
        );
    }
    (icons, key, original)
}

fn simulate_reload(icons: &Icons) -> u64 {
    {
        let mut kept = icons.0.borrow_mut();
        kept.theme_revision = kept.theme_revision.wrapping_sub(1);
    }
    icons.prepare("Meridian");
    icons.0.borrow().theme_revision
}

fn send_outcome(icons: &Icons, revision: u64, key: Key, outcome: Outcome) {
    icons
        .0
        .borrow()
        .sender
        .send(Drawn {
            theme: "Meridian".to_owned(),
            revision,
            key,
            outcome,
            accent: None,
        })
        .expect("send drawn outcome");
}

#[test]
fn theme_reload_keeps_unchanged_and_transiently_errored_icons_without_redraw() {
    let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
    let (icons, key, original) = seed_icon(&mut gpu, "org.example.DemoApp");
    let (names, drawing) = (&key.0, key.1);
    let changes_before = icons.changes();
    let taken_before = icons.taken();

    let rev = simulate_reload(&icons);
    assert!(icons.coming(), "revalidation should be in flight");
    assert!(icons.want("Meridian", names, drawing));
    assert!(icons.icon(names, drawing).unwrap().texture.same(&original));
    assert_eq!(icons.changes(), changes_before);

    send_outcome(
        &icons,
        rev,
        key.clone(),
        Outcome::Unchanged { source: None },
    );
    assert_eq!(
        icons.take_up(&mut gpu.renderer, &mut Rasterizer::default()),
        (0, 0)
    );
    assert!(!icons.coming());
    assert_eq!(icons.changes(), changes_before, "unchanged skips redraw");
    assert_eq!(icons.taken(), taken_before, "unchanged skips upload");
    assert!(icons.icon(names, drawing).unwrap().texture.same(&original));

    let rev = simulate_reload(&icons);
    send_outcome(&icons, rev, key.clone(), Outcome::KeepPrevious);
    assert_eq!(
        icons.take_up(&mut gpu.renderer, &mut Rasterizer::default()),
        (0, 0)
    );
    assert!(icons.icon(names, drawing).unwrap().texture.same(&original));
    assert_eq!(icons.changes(), changes_before);
}

#[test]
fn theme_reload_swaps_updated_icon_atomically_and_removes_confirmed_missing() {
    let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
    let (icons, key, original) = seed_icon(&mut gpu, "org.example.DemoApp");
    let (names, drawing) = (&key.0, key.1);
    let changes_before = icons.changes();
    let taken_before = icons.taken();

    let rev = simulate_reload(&icons);
    assert!(icons.icon(names, drawing).unwrap().texture.same(&original));
    let replacement = Pixmap::new(16, 16).expect("pixmap");
    send_outcome(
        &icons,
        rev,
        key.clone(),
        Outcome::Loaded {
            picture: Picture::Pixels(replacement),
            symbolic: false,
            source: None,
        },
    );
    assert_eq!(
        icons.take_up(&mut gpu.renderer, &mut Rasterizer::default()),
        (1, 0)
    );
    let updated = icons.icon(names, drawing).expect("updated icon");
    assert!(!updated.texture.same(&original));
    assert_eq!(icons.changes(), changes_before + 1);
    assert_eq!(icons.taken(), taken_before + 1);

    let rev = simulate_reload(&icons);
    send_outcome(&icons, rev, key.clone(), Outcome::Missing);
    assert_eq!(
        icons.take_up(&mut gpu.renderer, &mut Rasterizer::default()),
        (1, 0)
    );
    assert!(icons.icon(names, drawing).is_none());
    assert_eq!(icons.changes(), changes_before + 2);
}

#[test]
fn resolve_file_skips_unchanged_and_preserves_previous_on_transient_error() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("app.svg");
    let red = r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="#ff0000"/></svg>"##;
    let blue = r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="#0000ff"/></svg>"##;
    std::fs::write(&file, red).expect("write initial svg");

    let drawing = at_one((16, 16));
    let (first, _) = resolve_file(&file, false, drawing, 0, None).expect("initial load");
    let Outcome::Loaded { source, .. } = first else {
        panic!("expected initial load");
    };
    let prev = Revalidate {
        source,
        has_icon: true,
    };

    // Untouched file hits the metadata fast path.
    let (same_stamp, _) = resolve_file(&file, false, drawing, 0, Some(&prev)).expect("same stamp");
    assert!(matches!(same_stamp, Outcome::Unchanged { .. }));

    // Reinstalled file (new inode via atomic rename, identical bytes) stays unchanged.
    let tmp = dir.path().join("app.svg.new");
    std::fs::write(&tmp, red).expect("write identical replacement");
    std::fs::rename(&tmp, &file).expect("atomic replace");
    let (same_bytes, _) = resolve_file(&file, false, drawing, 0, Some(&prev)).expect("same bytes");
    assert!(matches!(same_bytes, Outcome::Unchanged { .. }));

    // Half-written / corrupt file mid-transaction preserves previous icon instead of blanking.
    std::fs::write(&file, b"<svg").expect("write truncated svg");
    let (corrupt, _) = resolve_file(&file, false, drawing, 0, Some(&prev)).expect("corrupt svg");
    assert!(matches!(corrupt, Outcome::KeepPrevious));

    // Actual content change produces a new decoded icon.
    std::fs::write(&file, blue).expect("write updated svg");
    let (changed, _) = resolve_file(&file, false, drawing, 0, Some(&prev)).expect("updated svg");
    assert!(matches!(changed, Outcome::Loaded { .. }));
}

#[test]
fn revalidation_coalesces_wakes_for_unchanged_and_burst_updates() {
    use std::sync::atomic::AtomicUsize;

    const COUNT: usize = 24;

    let wanted = Wanted::default();
    let (sender, receiver) = mpsc::channel();
    let wakes = Arc::new(AtomicUsize::new(0));
    let wake_counter = Arc::clone(&wakes);
    let wake: Wake = Arc::new(move || {
        wake_counter.fetch_add(1, Ordering::SeqCst);
    });

    // Queue 24 cached icons for revalidation.
    {
        let mut asked = wanted.asked.lock().unwrap();
        for i in 0..COUNT {
            asked.revalidate.insert(
                (
                    "Meridian".to_owned(),
                    (vec![format!("icon-{i}")], at_one((16, 16))),
                ),
                Revalidate {
                    source: None,
                    has_icon: true,
                },
            );
        }
    }

    // First 23 unchanged outcomes must not wake the main loop; final one wakes once.
    for i in 0..COUNT {
        let job = next_job(&wanted).expect("queued revalidation job");
        assert!(job.previous.is_some());
        assert!(deliver_drawn(
            &wanted,
            &sender,
            Some(&wake),
            Drawn {
                theme: job.theme,
                revision: 1,
                key: job.key,
                outcome: Outcome::Unchanged { source: None },
                accent: None,
            },
            true,
        ));
        let expected_wakes = usize::from(i + 1 == COUNT);
        assert_eq!(wakes.load(Ordering::SeqCst), expected_wakes);
    }
    assert_eq!(receiver.try_iter().count(), COUNT);

    // Clearing wake_pending (as take_up does) re-arms coalesced waking for changed bursts.
    wanted.wake_pending.store(false, Ordering::SeqCst);
    {
        let mut asked = wanted.asked.lock().unwrap();
        for i in 0..5 {
            asked.revalidate.insert(
                (
                    "Meridian".to_owned(),
                    (vec![format!("changed-{i}")], at_one((16, 16))),
                ),
                Revalidate {
                    source: None,
                    has_icon: true,
                },
            );
        }
    }
    for _ in 0..5 {
        let job = next_job(&wanted).expect("changed revalidation job");
        assert!(deliver_drawn(
            &wanted,
            &sender,
            Some(&wake),
            Drawn {
                theme: job.theme,
                revision: 2,
                key: job.key,
                outcome: Outcome::Missing,
                accent: None,
            },
            true,
        ));
    }
    assert_eq!(
        wakes.load(Ordering::SeqCst),
        2,
        "5 changed icons before take_up must coalesce to a single wake"
    );
    assert_eq!(receiver.try_iter().count(), 5);
}
