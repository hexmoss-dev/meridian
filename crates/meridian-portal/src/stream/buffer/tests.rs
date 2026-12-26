use super::{
    Damage, FallbackAction, MAX_FRAME_DAMAGE, TimelineMetaUpdate, TimelineState,
    gpu_fallback_action, push_damage,
};
use crate::stream::format::Memory;

#[test]
fn metadata_only_roundtrip_preserves_pending_sync_timeline_release() {
    let mut state = TimelineState::default();

    let first = state.describe(false, true);
    assert_eq!(
        first,
        TimelineMetaUpdate {
            acquire_point: 1,
            release_point: 1,
            signal_acquire: Some(1),
        }
    );
    assert_eq!(state.point, 1);
    assert_eq!(state.awaiting_release, Some(1));

    // Consumer imports the real frame with explicit sync (UNSCHEDULED_RELEASE == 0),
    // then a pointer update reuses the buffer as metadata-only.
    let pointer = state.describe(true, false);
    assert_eq!(
        pointer,
        TimelineMetaUpdate {
            acquire_point: 0,
            release_point: 0,
            signal_acquire: None,
        }
    );
    assert_eq!(state.point, 1);
    assert_eq!(state.awaiting_release, Some(1));
    assert!(state.last_was_metadata);

    // Consumer skips the zero-sized image and leaves UNSCHEDULED_RELEASE set.
    // Another pointer move and the next real frame capture must still wait on release 1.
    let second_pointer = state.describe(true, true);
    assert_eq!(second_pointer.signal_acquire, None);
    assert_eq!(state.pending_release(true), Some(1));

    state.release_signaled();
    assert_eq!(state.pending_release(true), None);

    let second = state.describe(false, true);
    assert_eq!(
        second,
        TimelineMetaUpdate {
            acquire_point: 2,
            release_point: 2,
            signal_acquire: Some(2),
        }
    );
}

#[test]
fn unscheduled_real_frame_clears_pending_release_before_metadata_only() {
    let mut state = TimelineState::default();
    let _ = state.describe(false, true);

    // Consumer ignored explicit sync on the real frame (UNSCHEDULED_RELEASE == 1).
    let pointer = state.describe(true, true);
    assert_eq!(pointer.signal_acquire, None);
    assert_eq!(state.awaiting_release, None);
    assert_eq!(state.pending_release(true), None);
}

#[test]
fn gpu_fallback_reannounces_once_and_ends_without_shm() {
    let mut gpu_failed = false;
    assert_eq!(
        gpu_fallback_action(Memory::Gpu { modifier: 0 }, true, &mut gpu_failed),
        FallbackAction::ReannounceShm
    );
    assert!(gpu_failed);
    assert_eq!(
        gpu_fallback_action(Memory::Gpu { modifier: 0 }, true, &mut gpu_failed),
        FallbackAction::WaitPendingFallback
    );

    let mut no_shm_failed = false;
    assert_eq!(
        gpu_fallback_action(Memory::Gpu { modifier: 0 }, false, &mut no_shm_failed),
        FallbackAction::EndStream
    );
    assert_eq!(
        gpu_fallback_action(Memory::Shared, true, &mut no_shm_failed),
        FallbackAction::EndStream
    );
}

#[test]
fn damage_from_rect_and_size_saturate_without_overflow() {
    let saturated = Damage::from_rect(i32::MAX - 10, i32::MAX - 5, 100, 100);
    assert_eq!(saturated.x2, i32::MAX);
    assert_eq!(saturated.y2, i32::MAX);
    assert_eq!(saturated.size(), (10, 5));

    let wide = Damage {
        x1: -10,
        y1: i32::MIN,
        x2: i32::MAX,
        y2: i32::MAX,
    };
    assert_eq!(wide.size(), (i32::MAX as u32 + 10, u32::MAX));

    assert!(Damage::from_rect(5, 5, -10, 10).empty());
}

#[test]
fn push_damage_collapses_into_bounding_box_past_limit() {
    let mut damage = Vec::new();
    for i in 0..=MAX_FRAME_DAMAGE {
        let x = i32::try_from(i).expect("index fits i32") * 2;
        push_damage(&mut damage, Damage::from_rect(x, 0, 1, 10));
    }
    assert_eq!(damage.len(), 1);
    assert_eq!(
        damage[0],
        Damage {
            x1: 0,
            y1: 0,
            x2: i32::try_from(MAX_FRAME_DAMAGE).expect("limit fits i32") * 2 + 1,
            y2: 10,
        }
    );
}
