use super::*;

#[test]
fn announcement_and_goodbye_round_trip_through_discovery_cache() {
    let local_id = "aa".repeat(32);
    let peer_id = "bb".repeat(32);
    let announcement = LocalAnnouncement {
        device_id: peer_id.clone(),
        device_name: "Tablet".to_owned(),
        device_kind: DeviceKind::Tablet,
        port: 47_992,
        addresses: vec![Ipv4Addr::new(192, 168, 1, 55)],
    };

    let packet = build_announcement_packet(&announcement, RECORD_TTL_SECS);
    let now = Instant::now();
    let mut cache = DiscoveryCache::default();
    assert!(cache.apply_packet(&local_id, &packet, now));

    let peers = cache.peers(now);
    assert_eq!(peers.len(), 1);
    assert_eq!(peers[0].id, peer_id);
    assert_eq!(peers[0].name, "Tablet");
    assert_eq!(peers[0].kind, DeviceKind::Tablet);
    assert_eq!(peers[0].address, Ipv4Addr::new(192, 168, 1, 55));
    assert_eq!(peers[0].port, 47_992);

    // Self announcements are ignored.
    assert!(!cache.apply_packet(&peer_id, &packet, now));

    // Goodbye (TTL=0) evicts peer immediately.
    let goodbye = build_announcement_packet(&announcement, 0);
    assert!(cache.apply_packet(&local_id, &goodbye, now));
    assert_eq!(cache.peers(now).len(), 0);
}

#[test]
fn query_packet_is_recognized_and_pointer_loops_are_rejected() {
    let query = build_query_packet();
    assert!(is_query_for_us(&query));

    // Craft a response containing a self-referential DNS compression pointer at offset 12.
    let mut malformed = vec![0_u8; 20];
    malformed[2] = 0x84; // response flag
    malformed[7] = 1; // 1 answer
    malformed[12] = 0xc0;
    malformed[13] = 12; // points back to itself
    let mut cache = DiscoveryCache::default();
    assert!(!cache.apply_packet(&"aa".repeat(32), &malformed, Instant::now()));
}

#[test]
fn expired_peers_are_pruned() {
    let local_id = "aa".repeat(32);
    let peer_id = "cc".repeat(32);
    let packet = build_announcement_packet(
        &LocalAnnouncement {
            device_id: peer_id,
            device_name: "Desktop".to_owned(),
            device_kind: DeviceKind::Desktop,
            port: 47_992,
            addresses: vec![Ipv4Addr::new(10, 0, 0, 5)],
        },
        5,
    );
    let start = Instant::now();
    let mut cache = DiscoveryCache::default();
    assert!(cache.apply_packet(&local_id, &packet, start));
    assert_eq!(cache.peers(start + Duration::from_secs(2)).len(), 1);
    assert!(cache.prune_expired(start + Duration::from_secs(10)));
    assert_eq!(cache.peers(start + Duration::from_secs(10)).len(), 0);
}

#[test]
fn non_lan_ip_records_are_rejected_to_prevent_mdns_ssrf() {
    let local_id = "aa".repeat(32);
    let peer_id = "dd".repeat(32);
    let mut cache = DiscoveryCache::default();
    for bad_ip in [
        Ipv4Addr::LOCALHOST,
        Ipv4Addr::BROADCAST,
        Ipv4Addr::new(8, 8, 8, 8),
    ] {
        let packet = build_announcement_packet(
            &LocalAnnouncement {
                device_id: peer_id.clone(),
                device_name: "Spoof".to_owned(),
                device_kind: DeviceKind::Desktop,
                port: 47_992,
                addresses: vec![bad_ip],
            },
            60,
        );
        assert!(!cache.apply_packet(&local_id, &packet, Instant::now()));
    }
    assert_eq!(cache.peers(Instant::now()).len(), 0);
}
