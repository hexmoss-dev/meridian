use super::*;

#[test]
fn rapid_track_skip_retains_previous_cover_and_discards_stale_completions() {
    let mut slot = CoverSlot::<&str>::default();

    let CoverDecision::Load {
        generation: gen_a, ..
    } = slot.sync("p1", "app", "https://ex/a.jpg", "t1", 560, 96)
    else {
        panic!("expected load for track A");
    };
    assert!(slot.finish_load(gen_a, 560, Some(("cover-a", Some([0.2, 0.3, 0.4, 1.0])))));
    assert_eq!(slot.active().map(|c| c.payload), Some("cover-a"));

    // Skip rapidly B -> C while B has not finished yet.
    let CoverDecision::Load {
        generation: gen_b, ..
    } = slot.sync("p1", "app", "https://ex/b.jpg", "t2", 560, 96)
    else {
        panic!("expected load for track B");
    };
    // Previous cover stays displayed smoothly while B loads.
    assert_eq!(slot.active().map(|c| c.payload), Some("cover-a"));

    let CoverDecision::Load {
        generation: gen_c, ..
    } = slot.sync("p1", "app", "https://ex/c.jpg", "t3", 560, 96)
    else {
        panic!("expected load for track C");
    };
    assert_eq!(slot.active().map(|c| c.payload), Some("cover-a"));

    // Out-of-order completion from B must be discarded.
    assert!(!slot.finish_load(gen_b, 560, Some(("cover-b", None))));
    assert_eq!(slot.active().map(|c| c.payload), Some("cover-a"));

    // Even skipping back to A rejects an older A generation.
    assert!(!slot.finish_load(gen_a, 560, Some(("stale-a", None))));

    // Current track C completion swaps in cleanly.
    assert!(slot.finish_load(gen_c, 560, Some(("cover-c", None))));
    assert_eq!(slot.active().map(|c| c.payload), Some("cover-c"));
}

#[test]
fn transient_empty_art_retains_cover_until_grace_expires_or_next_cover_arrives() {
    let mut slot = CoverSlot::<&str>::default();
    let CoverDecision::Load { generation: g1, .. } =
        slot.sync("p1", "app", "file:///tmp/1.png", "t1", 280, 48)
    else {
        panic!("expected load");
    };
    slot.finish_load(g1, 280, Some(("img-1", None)));

    // Same player briefly emits empty artUrl during track switch -> retain img-1.
    let CoverDecision::ScheduleClear {
        generation: clear_gen,
    } = slot.sync("p1", "app", "", "t2", 280, 48)
    else {
        panic!("expected deferred clear");
    };
    assert_eq!(slot.active().map(|c| c.payload), Some("img-1"));

    // New cover arrives before grace fires -> old clear becomes a no-op.
    let CoverDecision::Load { generation: g2, .. } =
        slot.sync("p1", "app", "file:///tmp/2.png", "t2", 280, 48)
    else {
        panic!("expected load");
    };
    assert!(!slot.finish_clear(clear_gen));
    assert_eq!(slot.active().map(|c| c.payload), Some("img-1"));
    slot.finish_load(g2, 280, Some(("img-2", None)));
    assert_eq!(slot.active().map(|c| c.payload), Some("img-2"));

    // Switching to a different player with no art clears immediately.
    assert_eq!(
        slot.sync("p2", "other", "", "t3", 280, 48),
        CoverDecision::Cleared
    );
    assert!(slot.active().is_none());
}

#[test]
fn scale_increase_and_reused_file_url_trigger_reload_without_blanking() {
    let mut slot = CoverSlot::<&str>::default();
    let CoverDecision::Load { generation: g1, .. } =
        slot.sync("p1", "app", "file:///tmp/cover.png", "t1", 280, 48)
    else {
        panic!("expected load");
    };
    slot.finish_load(g1, 280, Some(("1x-cover", None)));

    // Moving to 2x HiDPI triggers re-decode while retaining 1x cover.
    let CoverDecision::Load {
        generation: g2,
        card_px,
        small_px,
        ..
    } = slot.on_scale_changed(560, 96)
    else {
        panic!("expected 2x reload");
    };
    assert_eq!((card_px, small_px), (560, 96));
    assert_eq!(slot.active().map(|c| c.payload), Some("1x-cover"));
    slot.finish_load(g2, 560, Some(("2x-cover", None)));
    assert_eq!(slot.active().map(|c| c.payload), Some("2x-cover"));

    // Same file:// URL on a new track reloads in place.
    assert!(matches!(
        slot.sync("p1", "app", "file:///tmp/cover.png", "t2", 560, 96),
        CoverDecision::Load { .. }
    ));
}
