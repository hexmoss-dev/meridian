use std::{
    collections::HashMap,
    io,
    net::{Ipv4Addr, SocketAddrV4, UdpSocket},
    time::{Duration, Instant},
};

use async_io::Async;
use meridian_paired::{DeviceKind, clean_name, parse_device_id};

/// mDNS IPv4 multicast group (RFC 6762).
pub const MDNS_ADDR: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);
/// Standard mDNS UDP port.
pub const MDNS_PORT: u16 = 5353;
/// DNS-SD service type announced by `meridian-connect`.
pub const SERVICE_TYPE: &str = "_meridian-connect._tcp.local.";
/// Time-to-live for announced mDNS records.
pub const RECORD_TTL_SECS: u32 = 120;
/// Maximum UDP packet accepted from the mDNS socket.
pub const MAX_MDNS_PACKET_BYTES: usize = 4096;
/// Maximum discovered LAN peers retained in memory.
pub const MAX_DISCOVERED_PEERS: usize = 128;
// Bounds discovery cache entries attributed to one LAN source IP so a single
// host cannot fill all MAX_DISCOVERED_PEERS slots with forged device IDs.
pub const MAX_DISCOVERED_PEERS_PER_SOURCE: usize = 8;
// Bounds LAN addresses kept per discovered peer so a forged mDNS response with
// many A records cannot stall outbound reconnection.
const MAX_DISCOVERED_ADDRESSES_PER_PEER: usize = 4;
/// Maximum local IPv4 addresses published in one mDNS announcement.
const MAX_ANNOUNCED_ADDRESSES: usize = 16;

const DNS_HEADER_BYTES: usize = 12;
// Stops pointer compression loops while covering deep valid DNS-SD chains.
const MAX_COMPRESSION_HOPS: usize = 16;
// Caps resource record parsing per UDP datagram to bound untrusted packet CPU work.
const MAX_DNS_RECORDS: usize = 64;
// Bounds TXT key-value pairs per service instance; Meridian publishes 4 keys.
const MAX_TXT_ENTRIES: usize = 16;

const TYPE_A: u16 = 1;
const TYPE_PTR: u16 = 12;
const TYPE_TXT: u16 = 16;
const TYPE_SRV: u16 = 33;
const CLASS_IN: u16 = 1;
const CLASS_IN_FLUSH: u16 = 0x8001;
const FLAGS_RESPONSE_AA: u16 = 0x8400;

/// Local service metadata published over LAN mDNS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalAnnouncement {
    pub device_id: String,
    pub device_name: String,
    pub device_kind: DeviceKind,
    pub port: u16,
    pub addresses: Vec<Ipv4Addr>,
}

/// Nearby peer discovered over LAN mDNS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredPeer {
    pub id: String,
    pub name: String,
    pub kind: DeviceKind,
    pub address: Ipv4Addr,
    pub addresses: Vec<Ipv4Addr>,
    pub port: u16,
    pub expires_at: Instant,
}

/// Outcome of applying an mDNS response datagram to [`DiscoveryCache`].
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ApplyPacketResult {
    pub changed: bool,
    pub changed_peers: Vec<String>,
    pub seen_peers: Vec<String>,
}

#[derive(Debug, Clone)]
struct CachedPeer {
    peer: DiscoveredPeer,
    source_ip: Option<Ipv4Addr>,
}

/// Bounded table of nearby peers learned from mDNS responses.
#[derive(Debug, Default)]
pub struct DiscoveryCache {
    peers: HashMap<String, CachedPeer>,
}

impl DiscoveryCache {
    pub fn apply_packet(&mut self, local_id: &str, packet: &[u8], now: Instant) -> bool {
        self.apply_packet_from(local_id, packet, None, now).changed
    }

    pub fn apply_packet_from(
        &mut self,
        local_id: &str,
        packet: &[u8],
        source_ip: Option<Ipv4Addr>,
        now: Instant,
    ) -> ApplyPacketResult {
        self.apply_packet_from_with_protected(local_id, packet, source_ip, now, |_| false)
    }

    pub fn apply_packet_from_with_protected(
        &mut self,
        local_id: &str,
        packet: &[u8],
        source_ip: Option<Ipv4Addr>,
        now: Instant,
        is_protected: impl Fn(&str) -> bool,
    ) -> ApplyPacketResult {
        let Some(parsed) = parse_response_packet(packet, source_ip) else {
            return ApplyPacketResult::default();
        };
        let mut outcome = ApplyPacketResult::default();
        for record in parsed {
            if record.id == local_id {
                continue;
            }
            self.apply_one_record(record, source_ip, now, &is_protected, &mut outcome);
        }
        outcome
    }

    fn apply_one_record(
        &mut self,
        record: ParsedPeerRecord,
        source_ip: Option<Ipv4Addr>,
        now: Instant,
        is_protected: &impl Fn(&str) -> bool,
        outcome: &mut ApplyPacketResult,
    ) {
        if record.ttl_secs == 0 {
            if self
                .peers
                .get(&record.id)
                .is_some_and(|existing| matches_goodbye_source(existing, &record, source_ip))
            {
                self.peers.remove(&record.id);
                outcome.changed = true;
            }
            return;
        }
        let source_key = source_ip.unwrap_or(record.address);
        if !self.reserve_slot(&record.id, source_key, now, is_protected) {
            return;
        }
        let expires_at = now + Duration::from_secs(u64::from(record.ttl_secs.min(600)));
        let next = DiscoveredPeer {
            id: record.id.clone(),
            name: record.name,
            kind: record.kind,
            address: record.address,
            addresses: record.addresses,
            port: record.port,
            expires_at,
        };
        let differs = self.peers.get(&record.id).is_none_or(|prev| {
            prev.peer.name != next.name
                || prev.peer.kind != next.kind
                || prev.peer.address != next.address
                || prev.peer.addresses != next.addresses
                || prev.peer.port != next.port
        });
        if !outcome.seen_peers.contains(&record.id) {
            outcome.seen_peers.push(record.id.clone());
        }
        if differs && !outcome.changed_peers.contains(&record.id) {
            outcome.changed_peers.push(record.id.clone());
        }
        self.peers.insert(
            record.id,
            CachedPeer {
                peer: next,
                source_ip,
            },
        );
        if differs {
            outcome.changed = true;
        }
    }

    fn count_for_source(&self, exclude_id: &str, source_key: Ipv4Addr) -> usize {
        self.peers
            .iter()
            .filter(|(id, entry)| {
                id.as_str() != exclude_id
                    && entry.source_ip.unwrap_or(entry.peer.address) == source_key
            })
            .count()
    }

    fn evict_unprotected(
        &mut self,
        source_filter: Option<Ipv4Addr>,
        is_protected: &impl Fn(&str) -> bool,
    ) -> bool {
        let victim = self
            .peers
            .iter()
            .filter(|(id, entry)| {
                !is_protected(id)
                    && source_filter
                        .is_none_or(|src| entry.source_ip.unwrap_or(entry.peer.address) == src)
            })
            .min_by_key(|(_, entry)| entry.peer.expires_at)
            .map(|(id, _)| id.clone());
        victim.is_some_and(|id| self.peers.remove(&id).is_some())
    }

    fn reserve_slot(
        &mut self,
        id: &str,
        source_key: Ipv4Addr,
        now: Instant,
        is_protected: &impl Fn(&str) -> bool,
    ) -> bool {
        let protected = is_protected(id);
        if self.count_for_source(id, source_key) >= MAX_DISCOVERED_PEERS_PER_SOURCE {
            self.prune_expired(now);
            if self.count_for_source(id, source_key) >= MAX_DISCOVERED_PEERS_PER_SOURCE
                && (!protected || !self.evict_unprotected(Some(source_key), is_protected))
            {
                return false;
            }
        }
        if !self.peers.contains_key(id) && self.peers.len() >= MAX_DISCOVERED_PEERS {
            self.prune_expired(now);
            if self.peers.len() >= MAX_DISCOVERED_PEERS
                && (!protected || !self.evict_unprotected(None, is_protected))
            {
                return false;
            }
        }
        true
    }

    pub fn prune_expired(&mut self, now: Instant) -> bool {
        let before = self.peers.len();
        self.peers.retain(|_, entry| entry.peer.expires_at > now);
        self.peers.len() != before
    }

    pub fn clear(&mut self) {
        self.peers.clear();
    }

    pub fn peers(&self, now: Instant) -> Vec<DiscoveredPeer> {
        let mut list: Vec<DiscoveredPeer> = self
            .peers
            .values()
            .filter(|entry| entry.peer.expires_at > now)
            .map(|entry| entry.peer.clone())
            .collect();
        list.sort_by(|left, right| {
            left.name
                .to_lowercase()
                .cmp(&right.name.to_lowercase())
                .then_with(|| left.id.cmp(&right.id))
        });
        list
    }

    pub fn get(&self, id: &str, now: Instant) -> Option<DiscoveredPeer> {
        self.peers
            .get(id)
            .filter(|entry| entry.peer.expires_at > now)
            .map(|entry| entry.peer.clone())
    }
}

fn matches_goodbye_source(
    existing: &CachedPeer,
    record: &ParsedPeerRecord,
    source_ip: Option<Ipv4Addr>,
) -> bool {
    match source_ip {
        Some(src) => existing.source_ip == Some(src) || existing.peer.addresses.contains(&src),
        None => {
            existing.source_ip.is_none()
                && record
                    .addresses
                    .iter()
                    .any(|ip| existing.peer.addresses.contains(ip))
        }
    }
}

/// Binds a non-blocking UDP multicast socket for LAN mDNS discovery and
/// announcement without requiring `avahi-daemon`.
///
/// # Errors
/// When the socket cannot be created, configured, or joined to `224.0.0.251`.
pub fn bind_multicast_socket() -> io::Result<Async<UdpSocket>> {
    let fd = rustix::net::socket_with(
        rustix::net::AddressFamily::INET,
        rustix::net::SocketType::DGRAM,
        rustix::net::SocketFlags::CLOEXEC | rustix::net::SocketFlags::NONBLOCK,
        None,
    )?;
    rustix::net::sockopt::set_socket_reuseaddr(&fd, true)?;
    let _ = rustix::net::sockopt::set_socket_reuseport(&fd, true);
    let addr = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, MDNS_PORT);
    rustix::net::bind(&fd, &addr)?;
    let socket = UdpSocket::from(fd);
    socket.set_multicast_loop_v4(false)?;
    socket.set_multicast_ttl_v4(255)?;
    socket.join_multicast_v4(&MDNS_ADDR, &Ipv4Addr::UNSPECIFIED)?;
    Async::new(socket)
}

/// Builds a DNS-SD PTR query packet for `_meridian-connect._tcp.local.`.
pub fn build_query_packet() -> Vec<u8> {
    let mut packet = Vec::with_capacity(64);
    packet.extend_from_slice(&[0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
    encode_dns_name(&mut packet, SERVICE_TYPE);
    packet.extend_from_slice(&TYPE_PTR.to_be_bytes());
    packet.extend_from_slice(&CLASS_IN.to_be_bytes());
    packet
}

/// Builds an mDNS announcement (or goodbye when `ttl_secs == 0`) containing
/// PTR, SRV, TXT, and A records for `local`.
pub fn build_announcement_packet(local: &LocalAnnouncement, ttl_secs: u32) -> Vec<u8> {
    let short_id = local.device_id.get(..16).unwrap_or(&local.device_id);
    let instance = format!("meridian-{short_id}.{SERVICE_TYPE}");
    let host = format!("meridian-{short_id}.local.");
    let addresses = &local.addresses[..local.addresses.len().min(MAX_ANNOUNCED_ADDRESSES)];
    let answer_count = 3_u16.saturating_add(u16::try_from(addresses.len()).unwrap_or(0));

    let mut packet = Vec::with_capacity(256);
    write_response_header(&mut packet, answer_count);
    write_service_records(&mut packet, local, &instance, &host, ttl_secs);
    for addr in addresses {
        write_rr(
            &mut packet,
            &host,
            TYPE_A,
            CLASS_IN_FLUSH,
            ttl_secs,
            &addr.octets(),
        );
    }
    packet
}

fn write_response_header(packet: &mut Vec<u8>, answer_count: u16) {
    packet.extend_from_slice(&0_u16.to_be_bytes());
    packet.extend_from_slice(&FLAGS_RESPONSE_AA.to_be_bytes());
    packet.extend_from_slice(&0_u16.to_be_bytes());
    packet.extend_from_slice(&answer_count.to_be_bytes());
    packet.extend_from_slice(&0_u16.to_be_bytes());
    packet.extend_from_slice(&0_u16.to_be_bytes());
}

fn write_service_records(
    packet: &mut Vec<u8>,
    local: &LocalAnnouncement,
    instance: &str,
    host: &str,
    ttl_secs: u32,
) {
    let mut ptr_rdata = Vec::new();
    encode_dns_name(&mut ptr_rdata, instance);
    write_rr(
        packet,
        SERVICE_TYPE,
        TYPE_PTR,
        CLASS_IN,
        ttl_secs,
        &ptr_rdata,
    );

    let mut srv_rdata = Vec::new();
    srv_rdata.extend_from_slice(&0_u16.to_be_bytes());
    srv_rdata.extend_from_slice(&0_u16.to_be_bytes());
    srv_rdata.extend_from_slice(&local.port.to_be_bytes());
    encode_dns_name(&mut srv_rdata, host);
    write_rr(
        packet,
        instance,
        TYPE_SRV,
        CLASS_IN_FLUSH,
        ttl_secs,
        &srv_rdata,
    );

    let mut txt_rdata = Vec::new();
    for entry in [
        format!("id={}", local.device_id),
        format!("name={}", clean_name(&local.device_name)),
        format!("kind={}", local.device_kind.as_str()),
        "v=1".to_owned(),
    ] {
        let bytes = truncate_utf8(&entry, 255).as_bytes();
        txt_rdata.push(bytes.len() as u8);
        txt_rdata.extend_from_slice(bytes);
    }
    write_rr(
        packet,
        instance,
        TYPE_TXT,
        CLASS_IN_FLUSH,
        ttl_secs,
        &txt_rdata,
    );
}

/// Reports whether `packet` contains a DNS-SD query for our service type.
pub fn is_query_for_us(packet: &[u8]) -> bool {
    if packet.len() < DNS_HEADER_BYTES {
        return false;
    }
    let flags = u16::from_be_bytes([packet[2], packet[3]]);
    if flags & 0x8000 != 0 {
        return false;
    }
    let qdcount = usize::from(u16::from_be_bytes([packet[4], packet[5]])).min(MAX_DNS_RECORDS);
    let mut offset = DNS_HEADER_BYTES;
    for _ in 0..qdcount {
        let Ok((name, next)) = decode_dns_name(packet, offset) else {
            return false;
        };
        if next + 4 > packet.len() {
            return false;
        }
        let qtype = u16::from_be_bytes([packet[next], packet[next + 1]]);
        offset = next + 4;
        if (qtype == TYPE_PTR || qtype == 255) && name.eq_ignore_ascii_case(SERVICE_TYPE) {
            return true;
        }
    }
    false
}

#[derive(Debug)]
struct ParsedPeerRecord {
    id: String,
    name: String,
    kind: DeviceKind,
    address: Ipv4Addr,
    addresses: Vec<Ipv4Addr>,
    port: u16,
    ttl_secs: u32,
}

#[derive(Debug)]
struct SrvRecord {
    port: u16,
    target: String,
    ttl: u32,
}

#[derive(Default)]
struct CollectedRecords {
    instances: Vec<String>,
    srvs: HashMap<String, SrvRecord>,
    txts: HashMap<String, (HashMap<String, String>, u32)>,
    addrs: HashMap<String, Vec<Ipv4Addr>>,
}

fn parse_response_packet(
    packet: &[u8],
    source_ip: Option<Ipv4Addr>,
) -> Option<Vec<ParsedPeerRecord>> {
    if packet.len() < DNS_HEADER_BYTES || packet.len() > MAX_MDNS_PACKET_BYTES {
        return None;
    }
    let flags = u16::from_be_bytes([packet[2], packet[3]]);
    if flags & 0x8000 == 0 {
        return None;
    }
    let question_count = usize::from(u16::from_be_bytes([packet[4], packet[5]]));
    let answer_count = usize::from(u16::from_be_bytes([packet[6], packet[7]]));
    let authority_count = usize::from(u16::from_be_bytes([packet[8], packet[9]]));
    let additional_count = usize::from(u16::from_be_bytes([packet[10], packet[11]]));
    let total_rrs = answer_count
        .saturating_add(authority_count)
        .saturating_add(additional_count);
    if question_count > MAX_DNS_RECORDS || total_rrs > MAX_DNS_RECORDS {
        return None;
    }

    let mut offset = DNS_HEADER_BYTES;
    for _ in 0..question_count {
        let (_, next) = decode_dns_name(packet, offset).ok()?;
        offset = next.checked_add(4)?;
        if offset > packet.len() {
            return None;
        }
    }

    let collected = collect_resource_records(packet, offset, total_rrs)?;
    Some(assemble_peer_records(collected, source_ip))
}

fn collect_resource_records(
    packet: &[u8],
    mut offset: usize,
    total_rrs: usize,
) -> Option<CollectedRecords> {
    let mut records = CollectedRecords::default();
    for _ in 0..total_rrs {
        let (name, next) = decode_dns_name(packet, offset).ok()?;
        if next.checked_add(10)? > packet.len() {
            return None;
        }
        let rtype = u16::from_be_bytes([packet[next], packet[next + 1]]);
        let ttl = u32::from_be_bytes([
            packet[next + 4],
            packet[next + 5],
            packet[next + 6],
            packet[next + 7],
        ]);
        let rdlength = usize::from(u16::from_be_bytes([packet[next + 8], packet[next + 9]]));
        let rdata_start = next + 10;
        let rdata_end = rdata_start.checked_add(rdlength)?;
        if rdata_end > packet.len() {
            return None;
        }
        offset = rdata_end;
        ingest_resource_record(
            &mut records,
            packet,
            &name,
            rtype,
            ttl,
            rdata_start,
            rdata_end,
        );
    }
    Some(records)
}

fn ingest_resource_record(
    records: &mut CollectedRecords,
    packet: &[u8],
    name: &str,
    rtype: u16,
    ttl: u32,
    rdata_start: usize,
    rdata_end: usize,
) {
    let rdlength = rdata_end - rdata_start;
    let name_lower = name.to_ascii_lowercase();
    match rtype {
        TYPE_PTR if name_lower == SERVICE_TYPE && rdlength > 0 => {
            if let Ok((instance, end)) = decode_dns_name(packet, rdata_start)
                && end <= rdata_end
            {
                records.instances.push(instance.to_ascii_lowercase());
            }
        }
        TYPE_SRV if rdlength > 6 => {
            let port = u16::from_be_bytes([packet[rdata_start + 4], packet[rdata_start + 5]]);
            if let Ok((target, end)) = decode_dns_name(packet, rdata_start + 6)
                && end <= rdata_end
            {
                records.srvs.insert(
                    name_lower,
                    SrvRecord {
                        port,
                        target: target.to_ascii_lowercase(),
                        ttl,
                    },
                );
            }
        }
        TYPE_TXT => {
            records.txts.insert(
                name_lower,
                (parse_txt(&packet[rdata_start..rdata_end]), ttl),
            );
        }
        TYPE_A if rdlength == 4 => {
            let ip = Ipv4Addr::new(
                packet[rdata_start],
                packet[rdata_start + 1],
                packet[rdata_start + 2],
                packet[rdata_start + 3],
            );
            if is_lan_ipv4(ip) {
                let entry = records.addrs.entry(name_lower).or_default();
                if !entry.contains(&ip) {
                    entry.push(ip);
                }
            }
        }
        _ => {}
    }
}

fn assemble_peer_records(
    mut records: CollectedRecords,
    source_ip: Option<Ipv4Addr>,
) -> Vec<ParsedPeerRecord> {
    if records.instances.is_empty() {
        let suffix = format!(".{SERVICE_TYPE}");
        records.instances.extend(
            records
                .srvs
                .keys()
                .filter(|key| key.ends_with(&suffix))
                .cloned(),
        );
    }
    records
        .instances
        .iter()
        .filter_map(|instance| assemble_one_peer(&records, instance, source_ip))
        .collect()
}

fn assemble_one_peer(
    records: &CollectedRecords,
    instance: &str,
    source_ip: Option<Ipv4Addr>,
) -> Option<ParsedPeerRecord> {
    let srv = records.srvs.get(instance)?;
    let (txt, txt_ttl) = records.txts.get(instance)?;
    let id = txt.get("id").filter(|id| parse_device_id(id).is_some())?;
    let ttl_secs = srv.ttl.min(*txt_ttl);
    let mut addresses = Vec::new();
    if let Some(src) = source_ip.filter(|ip| is_lan_ipv4(*ip)) {
        addresses.push(src);
    }
    if let Some(advertised) = records.addrs.get(&srv.target) {
        for &ip in advertised {
            if addresses.len() >= MAX_DISCOVERED_ADDRESSES_PER_PEER {
                break;
            }
            if !addresses.contains(&ip) {
                addresses.push(ip);
            }
        }
    }
    if ttl_secs == 0 {
        return Some(ParsedPeerRecord {
            id: id.clone(),
            name: String::new(),
            kind: DeviceKind::Desktop,
            address: addresses.first().copied().unwrap_or(Ipv4Addr::UNSPECIFIED),
            addresses,
            port: srv.port,
            ttl_secs: 0,
        });
    }
    let address = *addresses.first()?;
    if srv.port == 0 {
        return None;
    }
    let name = txt
        .get("name")
        .map(|value| clean_name(value))
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| id[..8].to_owned());
    let kind = txt
        .get("kind")
        .and_then(|value| DeviceKind::parse(value).ok())
        .unwrap_or_default();
    Some(ParsedPeerRecord {
        id: id.clone(),
        name,
        kind,
        address,
        addresses,
        port: srv.port,
        ttl_secs,
    })
}

fn is_lan_ipv4(ip: Ipv4Addr) -> bool {
    ip.is_private() || ip.is_link_local()
}

fn truncate_utf8(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn parse_txt(mut rdata: &[u8]) -> HashMap<String, String> {
    let mut fields = HashMap::new();
    while let Some((&len, rest)) = rdata.split_first() {
        if fields.len() >= MAX_TXT_ENTRIES {
            break;
        }
        let len = usize::from(len);
        if rest.len() < len {
            break;
        }
        if let Ok(entry) = std::str::from_utf8(&rest[..len])
            && let Some((key, value)) = entry.split_once('=')
        {
            fields.insert(key.to_ascii_lowercase(), value.to_owned());
        }
        rdata = &rest[len..];
    }
    fields
}

fn write_rr(out: &mut Vec<u8>, name: &str, rtype: u16, class: u16, ttl: u32, rdata: &[u8]) {
    encode_dns_name(out, name);
    out.extend_from_slice(&rtype.to_be_bytes());
    out.extend_from_slice(&class.to_be_bytes());
    out.extend_from_slice(&ttl.to_be_bytes());
    let len = u16::try_from(rdata.len()).unwrap_or(0);
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(&rdata[..usize::from(len)]);
}

fn encode_dns_name(out: &mut Vec<u8>, name: &str) {
    for label in name.trim_end_matches('.').split('.') {
        if label.is_empty() {
            continue;
        }
        let bytes = label.as_bytes();
        let len = bytes.len().min(63);
        out.push(len as u8);
        out.extend_from_slice(&bytes[..len]);
    }
    out.push(0);
}

fn decode_dns_name(packet: &[u8], start: usize) -> Result<(String, usize), ()> {
    let mut labels = Vec::new();
    let mut pos = start;
    let mut jumped = false;
    let mut return_offset = 0;
    let mut hops = 0;
    let mut total_bytes = 0_usize;

    loop {
        let len = *packet.get(pos).ok_or(())?;
        if len == 0 {
            if !jumped {
                return_offset = pos + 1;
            }
            break;
        }
        if len & 0xc0 == 0xc0 {
            pos = follow_dns_pointer(packet, pos, &mut jumped, &mut return_offset, &mut hops)?;
            continue;
        }
        if len & 0xc0 != 0 {
            return Err(());
        }
        let (label, next_pos) = read_dns_label(packet, pos, usize::from(len), &mut total_bytes)?;
        labels.push(label);
        pos = next_pos;
    }

    let mut name = labels.join(".");
    if !name.is_empty() {
        name.push('.');
    }
    Ok((name, return_offset))
}

fn follow_dns_pointer(
    packet: &[u8],
    pos: usize,
    jumped: &mut bool,
    return_offset: &mut usize,
    hops: &mut usize,
) -> Result<usize, ()> {
    if pos + 1 >= packet.len() || *hops >= MAX_COMPRESSION_HOPS {
        return Err(());
    }
    let ptr = usize::from(u16::from_be_bytes([packet[pos] & 0x3f, packet[pos + 1]]));
    if ptr >= packet.len() {
        return Err(());
    }
    if !*jumped {
        *return_offset = pos + 2;
        *jumped = true;
    }
    *hops += 1;
    Ok(ptr)
}

fn read_dns_label(
    packet: &[u8],
    pos: usize,
    label_len: usize,
    total_bytes: &mut usize,
) -> Result<(String, usize), ()> {
    let label_start = pos + 1;
    let label_end = label_start.checked_add(label_len).ok_or(())?;
    if label_end > packet.len() {
        return Err(());
    }
    *total_bytes = total_bytes.saturating_add(label_len + 1);
    if *total_bytes > 255 {
        return Err(());
    }
    let label = std::str::from_utf8(&packet[label_start..label_end]).map_err(|_| ())?;
    Ok((label.to_owned(), label_end))
}

#[cfg(test)]
mod tests;
