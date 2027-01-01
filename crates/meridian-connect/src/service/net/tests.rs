use std::net::{IpAddr, Ipv4Addr};

use super::*;

#[test]
fn pending_handshakes_enforces_per_ip_and_global_caps_and_cleans_up_on_drop() {
    let pending = PendingHandshakes::default();
    let ip_a = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 10));
    let ip_b = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 11));

    let mut guards_a = Vec::new();
    for _ in 0..MAX_PENDING_HANDSHAKES_PER_BUCKET {
        guards_a.push(
            pending
                .try_acquire(ip_a)
                .expect("slot within per-bucket limit"),
        );
    }
    assert!(
        pending.try_acquire(ip_a).is_none(),
        "exceeding MAX_PENDING_HANDSHAKES_PER_BUCKET must be rejected"
    );

    // A second IP can still acquire slots while ip_a is saturated.
    let mut guards_b = Vec::new();
    for _ in 0..MAX_PENDING_HANDSHAKES_PER_BUCKET {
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
        for _ in 0..MAX_PENDING_HANDSHAKES_PER_BUCKET {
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
        assert!(!counts.per_bucket.contains_key(&PeerBucket::from_ip(ip_a)));
        assert_eq!(
            counts.total,
            MAX_PENDING_HANDSHAKES - MAX_PENDING_HANDSHAKES_PER_BUCKET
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
    assert!(counts.per_bucket.is_empty());
}

#[test]
fn forged_mdns_srv_port_does_not_override_saved_lan_tailscale_or_hostname_ports() {
    use meridian_config::groups::Connectivity;
    use meridian_paired::{DeviceKind, PairedDevice, PairedStore};

    use crate::{
        identity::Identity,
        mdns::{LocalAnnouncement, RECORD_TTL_SECS, build_announcement_packet},
        service::{ServiceOptions, build_service_inner},
    };

    let root = tempfile::tempdir().expect("tempdir");
    let peer_root = tempfile::tempdir().expect("peer tempdir");
    let store = PairedStore::in_directory(root.path().join("paired"));
    let peer_id = Identity::load(&PairedStore::in_directory(peer_root.path().join("paired")))
        .expect("peer identity");
    let mut device = PairedDevice::new(peer_id.public_key(), "Workstation", DeviceKind::Desktop);
    device.lan_addresses = vec!["192.168.1.106".to_owned(), "workstation.local".to_owned()];
    device.tailscale_addresses = vec!["100.64.0.42".to_owned()];
    store.save(&device).expect("save peer");

    let inner = Arc::new(Mutex::new(
        build_service_inner(ServiceOptions {
            store,
            config: Connectivity {
                enabled: true,
                device_name: "Tablet".to_owned(),
                ..Connectivity::default()
            },
            device_kind: DeviceKind::Tablet,
            bind_addr: SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)),
            enable_mdns: false,
            enable_tailscale_probe: false,
        })
        .expect("inner"),
    ));

    let spoofed = build_announcement_packet(
        &LocalAnnouncement {
            device_id: device.id.clone(),
            device_name: "Spoof".to_owned(),
            device_kind: DeviceKind::Desktop,
            port: 65_535,
            addresses: vec![Ipv4Addr::new(192, 168, 1, 200)],
        },
        RECORD_TTL_SECS,
    );
    {
        let mut guard = inner.lock().unwrap();
        let local_id = guard.identity.device_id().to_owned();
        guard.known_ports.insert(device.id.clone(), 48_123);
        guard.discovery.apply_packet_from(
            &local_id,
            &spoofed,
            Some(Ipv4Addr::new(192, 168, 1, 200)),
            Instant::now(),
        );
    }

    let (_, direct, hostnames, host_port) =
        collect_peer_targets(&inner, &device.id).expect("targets");
    assert_eq!(host_port, 48_123);
    assert_eq!(hostnames, vec!["workstation.local".to_owned()]);
    assert!(
        direct.contains(&SocketAddr::V4(SocketAddrV4::new(
            Ipv4Addr::new(192, 168, 1, 200),
            65_535
        ))),
        "discovered address keeps discovered port: {direct:?}"
    );
    assert!(
        direct.contains(&SocketAddr::V4(SocketAddrV4::new(
            Ipv4Addr::new(192, 168, 1, 106),
            48_123
        ))),
        "saved LAN address must keep known port instead of forged mDNS port: {direct:?}"
    );
    assert!(
        direct.contains(&SocketAddr::V4(SocketAddrV4::new(
            Ipv4Addr::new(100, 64, 0, 42),
            48_123
        ))),
        "saved Tailscale address must keep known port instead of forged mDNS port: {direct:?}"
    );
}

#[test]
fn ipv6_same_slash64_shares_bucket_limit_and_cannot_exhaust_global_slots() {
    let pending = PendingHandshakes::default();
    let v6_a = IpAddr::V6("fd00:1234:5678:9abc::1".parse::<Ipv6Addr>().unwrap());
    let v6_b = IpAddr::V6("fd00:1234:5678:9abc::2".parse::<Ipv6Addr>().unwrap());
    let v6_other = IpAddr::V6("fd00:1234:5678:9abd::1".parse::<Ipv6Addr>().unwrap());

    assert_eq!(
        PeerBucket::from_ip(IpAddr::V6(Ipv6Addr::LOCALHOST)),
        PeerBucket::V6Loopback
    );
    assert_eq!(
        PeerBucket::from_ip(IpAddr::V6("::ffff:192.168.1.10".parse().unwrap())),
        PeerBucket::V4(Ipv4Addr::new(192, 168, 1, 10))
    );

    let mut held = Vec::new();
    for _ in 0..MAX_PENDING_HANDSHAKES_PER_BUCKET {
        held.push(pending.try_acquire(v6_a).expect("slot in /64 bucket"));
    }
    assert!(
        pending.try_acquire(v6_b).is_none(),
        "second IPv6 address in the same /64 must share the same per-bucket cap"
    );
    assert!(
        pending.try_acquire(v6_other).is_some(),
        "distinct /64 prefix must still acquire slots"
    );
    drop(held);
}

#[test]
fn pairing_and_lan_caps_do_not_exhaust_session_or_tailscale_slots() {
    let pending = PendingHandshakes::default();

    // Pairing cap limits concurrent MODE_PAIR/MODE_PAIR_REQUEST slots across distinct peers,
    // leaving remaining LAN slots available for MODE_SESSION.
    let mut pair_guards = Vec::new();
    for oct in 1..=MAX_PENDING_PAIR_HANDSHAKES {
        let mut slot = pending
            .try_acquire(IpAddr::V4(Ipv4Addr::new(192, 168, 2, oct as u8)))
            .expect("lan slot");
        assert!(slot.enter_pairing(), "pairing slot {oct} within cap");
        pair_guards.push(slot);
    }
    let mut overflow_pair = pending
        .try_acquire(IpAddr::V4(Ipv4Addr::new(192, 168, 2, 50)))
        .expect("session slot still available");
    assert!(
        !overflow_pair.enter_pairing(),
        "pairing cap must reject excess unauthenticated pairing handshakes"
    );
    drop(overflow_pair);
    drop(pair_guards);

    // Saturate all 16 LAN slots across 4 subnets and confirm Tailscale still has dedicated slots.
    let mut lan_guards = Vec::new();
    for subnet in 1..=4_u8 {
        let ip = IpAddr::V4(Ipv4Addr::new(192, 168, subnet, 10));
        for _ in 0..MAX_PENDING_HANDSHAKES_PER_BUCKET {
            lan_guards.push(pending.try_acquire(ip).expect("lan slot"));
        }
    }
    assert!(
        pending
            .try_acquire(IpAddr::V4(Ipv4Addr::new(192, 168, 99, 1)))
            .is_none(),
        "LAN pool is saturated"
    );
    let ts_v4 = pending.try_acquire(IpAddr::V4(Ipv4Addr::new(100, 64, 0, 7)));
    let ts_v6 = pending.try_acquire(IpAddr::V6("fd7a:115c:a1e0::1".parse().unwrap()));
    assert!(
        ts_v4.is_some() && ts_v6.is_some(),
        "Tailscale peers must keep dedicated handshake slots while LAN pool is saturated"
    );
}
