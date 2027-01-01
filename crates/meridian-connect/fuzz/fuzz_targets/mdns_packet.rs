//! Arbitrary UDP payloads fed to mDNS query matching and discovery cache parsing.

#![no_main]

use std::{net::Ipv4Addr, time::Instant};

use libfuzzer_sys::fuzz_target;
use meridian_connect::mdns::{DiscoveryCache, is_query_for_us};

const LOCAL_ID: &str = "0000000000000000000000000000000000000000000000000000000000000000";

fuzz_target!(|data: &[u8]| {
    let _ = is_query_for_us(data);

    let now = Instant::now();
    let mut cache = DiscoveryCache::default();
    let _ = cache.apply_packet_from(LOCAL_ID, data, None, now);

    if let Some((ip_bytes, rest)) = data.split_at_checked(4) {
        let source_ip = Ipv4Addr::new(ip_bytes[0], ip_bytes[1], ip_bytes[2], ip_bytes[3]);
        let _ = cache.apply_packet_from(LOCAL_ID, rest, Some(source_ip), now);
    }

    let _ = cache.peers(now);
    let _ = cache.prune_expired(now);
});
