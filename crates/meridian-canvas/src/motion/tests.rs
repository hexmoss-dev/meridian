use super::*;
use crate::{Animation, Channel, Curve};

#[test]
fn follow_guards_non_finite_and_negative_ago() {
    let now = Instant::now();
    for ago in [f32::NAN, f32::INFINITY, -1.0] {
        let follow = Animation {
            node: crate::NodeId(std::num::NonZeroU32::new(1).expect("non-zero")),
            channel: Channel::Translation,
            target: [10.0, 0.0, 0.0, 0.0],
            velocity: None,
            curve: Curve::Follow { ago },
            cookie: 0,
        };
        let mut motion = Motion::new(&follow, [0.0; 4], [0.0; 4], now, 1.0);
        assert!(motion.amend(&follow, now));
    }
}

#[test]
fn follow_hand_collapses_duplicate_timestamps_and_stays_finite() {
    let t0 = Instant::now();
    let t1 = t0 + Duration::from_millis(16);
    let mut hand = Hand::new(t0, [0.0, 0.0, 0.0, 0.0]);
    hand.push(t1, [160.0, 0.0, 0.0, 0.0]);
    hand.push(t1, [160.0, 0.0, 0.0, 0.0]);

    assert_eq!(hand.count, 2, "duplicate timestamp must replace in place");
    assert!(
        hand.velocity()[0] > 1000.0,
        "duplicate timestamp must not zero out velocity: {:?}",
        hand.velocity()
    );
    let sampled = hand
        .at(t1 + Duration::from_millis(4))
        .expect("follow sample remains active");
    assert!(
        sampled.iter().all(|v| v.is_finite()),
        "sampled channels must be finite: {sampled:?}"
    );
}
