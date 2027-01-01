use meridian_config::groups::Connectivity;
use meridian_paired::{DeviceKind, PairedDevice, PairedStore};

use super::*;
use crate::{
    identity::Identity,
    service::{
        ServiceOptions, build_service_inner,
        net::{DialReservation, reserve_dial},
    },
};

fn make_inner_with_peer() -> (
    tempfile::TempDir,
    tempfile::TempDir,
    Arc<Mutex<ServiceInner>>,
    PairedDevice,
) {
    let root = tempfile::tempdir().expect("tempdir");
    let peer_root = tempfile::tempdir().expect("peer tempdir");
    let store = PairedStore::in_directory(root.path().join("paired"));
    let peer_identity = Identity::load(&PairedStore::in_directory(peer_root.path().join("paired")))
        .expect("peer identity");
    let mut peer_device = PairedDevice::new(
        peer_identity.public_key(),
        "Workstation",
        DeviceKind::Desktop,
    );
    peer_device.lan_addresses = vec!["192.168.1.106".to_owned()];
    store.save(&peer_device).expect("save peer");

    let options = ServiceOptions {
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
    };
    let inner = Arc::new(Mutex::new(build_service_inner(options).expect("inner")));
    (root, peer_root, inner, peer_device)
}

#[test]
fn reconnect_backoff_grows_exponentially_and_caps() {
    let start = Instant::now();
    let mut current = None;
    let expected_secs = [2, 4, 8, 16, 32, 60, 60];
    for secs in expected_secs {
        let next = PeerBackoff::advance(current, start);
        assert_eq!(next.delay, Duration::from_secs(secs));
        assert_eq!(next.next_attempt_at, start + Duration::from_secs(secs));
        current = Some(next);
    }
}

#[test]
fn mdns_packet_for_paired_peer_prefers_source_ip_and_respects_backoff() {
    let (_root, _peer_root, inner, peer_device) = make_inner_with_peer();
    let (wake_tx, wake_rx) = async_channel::bounded(1);
    let now = Instant::now();
    {
        let mut guard = inner.lock().unwrap();
        guard.reconnect_wake = Some(wake_tx);
        guard.reconnect_backoff.insert(
            peer_device.id.clone(),
            PeerBackoff {
                next_attempt_at: now + Duration::from_secs(60),
                delay: Duration::from_secs(60),
            },
        );
    }

    let announcement = LocalAnnouncement {
        device_id: peer_device.id.clone(),
        device_name: "Workstation".to_owned(),
        device_kind: DeviceKind::Desktop,
        port: 47_992,
        addresses: vec![Ipv4Addr::new(10, 57, 75, 1)],
    };
    let packet = mdns::build_announcement_packet(&announcement, RECORD_TTL_SECS);
    apply_mdns_response(&inner, &packet, Some(Ipv4Addr::new(192, 168, 1, 106)), now);

    {
        let mut guard = inner.lock().unwrap();
        let discovered = guard
            .discovery
            .get(&peer_device.id, now)
            .expect("discovered");
        assert_eq!(discovered.address, Ipv4Addr::new(192, 168, 1, 106));
        assert_eq!(
            discovered.addresses,
            vec![
                Ipv4Addr::new(192, 168, 1, 106),
                Ipv4Addr::new(10, 57, 75, 1),
            ]
        );
        assert!(
            !guard.reconnect_backoff.contains_key(&peer_device.id),
            "new mDNS discovery should clear stale reconnect backoff"
        );
        assert!(
            wake_rx.try_recv().is_ok(),
            "paired peer discovery should wake the reconnect loop immediately"
        );
        // Re-arm a future backoff window and deliver an unchanged re-announcement.
        guard.reconnect_backoff.insert(
            peer_device.id.clone(),
            PeerBackoff {
                next_attempt_at: now + Duration::from_secs(30),
                delay: Duration::from_secs(30),
            },
        );
    }

    apply_mdns_response(&inner, &packet, Some(Ipv4Addr::new(192, 168, 1, 106)), now);
    assert!(
        wake_rx.try_recv().is_err(),
        "unchanged mDNS packet during future backoff must not wake reconnect loop"
    );
}

#[test]
fn stale_dial_and_auto_dial_guards_do_not_evict_newer_reservations() {
    let (_root, _peer_root, inner, peer_device) = make_inner_with_peer();

    let DialReservation::Dial(old_dial) =
        reserve_dial(&inner, &peer_device.id).expect("first dial")
    else {
        panic!("expected fresh dial guard");
    };
    let (batch, _) = reserve_reconnect_batch(&inner, Instant::now(), false);
    assert!(batch.is_empty(), "in-flight dial suppresses auto-dial");

    // Simulate disable -> re-enable clearing maps while old guards are still alive.
    inner.lock().unwrap().stop_network_tasks();

    let DialReservation::Dial(new_dial) =
        reserve_dial(&inner, &peer_device.id).expect("second dial")
    else {
        panic!("expected fresh dial guard after stop");
    };
    let DialReservation::Wait(new_waiter) = reserve_dial(&inner, &peer_device.id).expect("waiter")
    else {
        panic!("expected shared waiter receiver");
    };

    drop(old_dial);
    assert!(
        inner
            .lock()
            .unwrap()
            .in_flight_dials
            .contains_key(&peer_device.id),
        "stale DialGuard must not evict a newer in-flight dial"
    );
    assert!(
        new_waiter.try_recv().is_err(),
        "stale DialGuard must not wake waiters of a newer dial"
    );
    drop(new_dial);
    assert!(
        new_waiter.is_closed(),
        "dropping the active DialGuard must wake all shared waiters"
    );

    // Same token check for AutoDialGuard across stop_network_tasks().
    let (first_batch, _) = reserve_reconnect_batch(&inner, Instant::now(), false);
    assert_eq!(first_batch.len(), 1);
    let old_auto = AutoDialGuard {
        inner: Arc::clone(&inner),
        device_id: first_batch[0].0.clone(),
        token: first_batch[0].1,
    };

    inner.lock().unwrap().stop_network_tasks();
    let (second_batch, _) = reserve_reconnect_batch(&inner, Instant::now(), false);
    assert_eq!(second_batch.len(), 1);
    let new_auto = AutoDialGuard {
        inner: Arc::clone(&inner),
        device_id: second_batch[0].0.clone(),
        token: second_batch[0].1,
    };

    drop(old_auto);
    assert_eq!(
        inner.lock().unwrap().auto_dialing.get(&peer_device.id),
        Some(&second_batch[0].1),
        "stale AutoDialGuard must not evict a newer auto-dial reservation"
    );
    drop(new_auto);
    assert!(
        !inner
            .lock()
            .unwrap()
            .auto_dialing
            .contains_key(&peer_device.id)
    );
}

#[test]
fn paired_peer_announcement_evicts_unpaired_entry_when_cache_is_full() {
    let (_root, _peer_root, inner, peer_device) = make_inner_with_peer();
    let now = Instant::now();

    // Fill all MAX_DISCOVERED_PEERS slots across 16 LAN sources with unpaired IDs.
    let mut seq = 0_u16;
    for host in 1..=16_u8 {
        let src = Ipv4Addr::new(192, 168, 50, host);
        for _ in 0..mdns::MAX_DISCOVERED_PEERS_PER_SOURCE {
            seq += 1;
            let fake_id = format!("{seq:04x}").repeat(16);
            let pkt = mdns::build_announcement_packet(
                &LocalAnnouncement {
                    device_id: fake_id,
                    device_name: format!("Unpaired-{seq}"),
                    device_kind: DeviceKind::Desktop,
                    port: 47_992,
                    addresses: vec![src],
                },
                RECORD_TTL_SECS,
            );
            apply_mdns_response(&inner, &pkt, Some(src), now);
        }
    }
    assert_eq!(
        inner.lock().unwrap().discovery.peers(now).len(),
        mdns::MAX_DISCOVERED_PEERS
    );

    let paired_pkt = mdns::build_announcement_packet(
        &LocalAnnouncement {
            device_id: peer_device.id.clone(),
            device_name: "Workstation".to_owned(),
            device_kind: DeviceKind::Desktop,
            port: 47_992,
            addresses: vec![Ipv4Addr::new(192, 168, 50, 99)],
        },
        RECORD_TTL_SECS,
    );
    apply_mdns_response(
        &inner,
        &paired_pkt,
        Some(Ipv4Addr::new(192, 168, 50, 99)),
        now,
    );

    let guard = inner.lock().unwrap();
    assert!(
        guard.discovery.get(&peer_device.id, now).is_some(),
        "paired peer announcement must not be starved by unpaired discovery cache entries"
    );
    assert_eq!(guard.discovery.peers(now).len(), mdns::MAX_DISCOVERED_PEERS);
}
