use super::*;

fn key(id: u32) -> PublishedKey {
    PublishedKey {
        window: WindowId(id),
        metadata_generation: 0,
        activated: false,
        maximized: false,
        minimized: false,
        fullscreen: false,
        parent: None,
        outputs_mask: 1,
    }
}

#[test]
fn publish_gate_skips_unchanged_frames_and_triggers_on_mutations() {
    let mut gate = PublishGate::default();
    let initial = [key(1), key(2)];
    assert!(!gate.matches(1, initial.iter().copied()));
    gate.record(1, initial.iter().copied());
    assert!(gate.matches(1, initial.iter().copied()));

    // Metadata generation bump (title/app_id/parent change) triggers republish.
    let mut retitled = initial;
    retitled[0].metadata_generation = 1;
    assert!(!gate.matches(1, retitled.iter().copied()));

    // Output overlap change triggers republish.
    let mut moved = initial;
    moved[1].outputs_mask = 0b10;
    assert!(!gate.matches(1, moved.iter().copied()));

    // Late wl_output binding triggers republish.
    assert!(!gate.matches(2, initial.iter().copied()));

    // New subscriber binding triggers republish.
    gate.mark_subscribers_changed();
    assert!(!gate.matches(1, initial.iter().copied()));
}
