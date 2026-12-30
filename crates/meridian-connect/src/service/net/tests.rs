use std::net::{IpAddr, Ipv4Addr};

use super::*;

#[test]
fn pending_handshakes_enforces_per_ip_and_global_caps_and_cleans_up_on_drop() {
    let pending = PendingHandshakes::default();
    let ip_a = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 10));
    let ip_b = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 11));

    let mut guards_a = Vec::new();
    for _ in 0..MAX_PENDING_HANDSHAKES_PER_IP {
        guards_a.push(pending.try_acquire(ip_a).expect("slot within per-IP limit"));
    }
    assert!(
        pending.try_acquire(ip_a).is_none(),
        "exceeding MAX_PENDING_HANDSHAKES_PER_IP must be rejected"
    );

    // A second IP can still acquire slots while ip_a is saturated.
    let mut guards_b = Vec::new();
    for _ in 0..MAX_PENDING_HANDSHAKES_PER_IP {
        guards_b.push(
            pending
                .try_acquire(ip_b)
                .expect("distinct IP must acquire slots independently"),
        );
    }

    // Fill the remaining global slots from two additional IPs.
    let mut other_guards = Vec::new();
    for oct in 12..14_u8 {
        let ip = IpAddr::V4(Ipv4Addr::new(192, 168, 1, oct));
        for _ in 0..MAX_PENDING_HANDSHAKES_PER_IP {
            other_guards.push(pending.try_acquire(ip).expect("global slot"));
        }
    }
    let ip_extra = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20));
    assert!(
        pending.try_acquire(ip_extra).is_none(),
        "exceeding MAX_PENDING_HANDSHAKES must reject even a fresh IP"
    );

    // Dropping all guards from ip_a frees slots and removes the zero-count key.
    drop(guards_a);
    {
        let counts = pending
            .counts
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        assert!(!counts.per_ip.contains_key(&ip_a));
        assert_eq!(
            counts.total,
            MAX_PENDING_HANDSHAKES - MAX_PENDING_HANDSHAKES_PER_IP
        );
    }
    assert!(pending.try_acquire(ip_a).is_some());
    assert!(pending.try_acquire(ip_extra).is_some());

    drop(guards_b);
    drop(other_guards);
    let counts = pending
        .counts
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    assert_eq!(counts.total, 0);
    assert!(counts.per_ip.is_empty());
}
