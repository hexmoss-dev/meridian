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
