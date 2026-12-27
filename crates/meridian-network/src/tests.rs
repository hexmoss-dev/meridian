use super::*;

fn message_with(
    kind: u16,
    destination_length: u8,
    source_length: u8,
    table: u8,
    route_kind: u8,
    rta_table: Option<u32>,
) -> Vec<u8> {
    let mut message = Vec::new();
    let attr_len = if rta_table.is_some() { 8 } else { 0 };
    let length = u32::try_from(HEADER + ROUTE + attr_len).expect("a short message");
    message.extend_from_slice(&length.to_ne_bytes());
    message.extend_from_slice(&kind.to_ne_bytes());
    message.extend_from_slice(&[0; 10]);
    message.extend_from_slice(&[
        2,
        destination_length,
        source_length,
        0,
        table,
        3,
        0,
        route_kind,
    ]);
    message.extend_from_slice(&[0; 4]);
    if let Some(table_id) = rta_table {
        message.extend_from_slice(&8_u16.to_ne_bytes());
        message.extend_from_slice(&15_u16.to_ne_bytes());
        message.extend_from_slice(&table_id.to_ne_bytes());
    }
    message
}

fn message(kind: u16, destination_length: u8, table: u8, route_kind: u8) -> Vec<u8> {
    message_with(kind, destination_length, 0, table, route_kind, None)
}

fn defaults(read: &[u8]) -> usize {
    messages(read)
        .filter(|(kind, body)| is_default(*kind, body))
        .count()
}

#[test]
fn only_a_global_unicast_default_route_outside_local_table_counts() {
    assert_eq!(defaults(&message(NEW_ROUTE, 0, MAIN_TABLE, UNICAST)), 1);
    assert_eq!(defaults(&message(NEW_ROUTE, 24, MAIN_TABLE, UNICAST)), 0);
    assert_eq!(defaults(&message(NEW_ROUTE, 0, MAIN_TABLE, 6)), 0);
    assert_eq!(defaults(&message(NEW_ROUTE, 0, 52, UNICAST)), 1);
    assert_eq!(defaults(&message(NEW_ROUTE, 0, 255, UNICAST)), 0);
    assert_eq!(
        defaults(&message_with(NEW_ROUTE, 0, 0, 0, UNICAST, Some(51_820))),
        1
    );
    assert_eq!(
        defaults(&message_with(NEW_ROUTE, 0, 0, 0, UNICAST, Some(255))),
        0
    );
    assert_eq!(
        defaults(&message_with(NEW_ROUTE, 0, 64, MAIN_TABLE, UNICAST, None)),
        0
    );
    assert_eq!(defaults(&message(DELETED_ROUTE, 0, MAIN_TABLE, UNICAST)), 0);
}

#[test]
fn messages_are_read_one_after_another_and_a_cut_one_is_left() {
    let mut both = message(NEW_ROUTE, 24, MAIN_TABLE, UNICAST);
    both.extend(message(NEW_ROUTE, 0, MAIN_TABLE, UNICAST));
    assert_eq!(defaults(&both), 1);
    assert_eq!(messages(&both[..both.len() - 2]).count(), 1);
}

#[test]
fn a_default_route_the_kernel_lists_is_found() {
    // The kernel's own list of the main table's IPv4 routes: a default
    // one there is found, whether this machine is online or not.
    let listed = std::fs::read_to_string("/proc/net/route").unwrap_or_default();
    let listed_default = listed.lines().skip(1).any(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        fields.get(1) == Some(&"00000000") && fields.get(7) == Some(&"00000000")
    });
    let found = default_route().expect("the routing table");
    assert!(
        found || !listed_default,
        "a default route listed was not found"
    );
}
