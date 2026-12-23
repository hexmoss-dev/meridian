use super::*;

fn message(kind: u16, destination_length: u8, table: u8, route_kind: u8) -> Vec<u8> {
    let mut message = Vec::new();
    let length = u32::try_from(HEADER + ROUTE + 3).expect("a short message");
    message.extend_from_slice(&length.to_ne_bytes());
    message.extend_from_slice(&kind.to_ne_bytes());
    message.extend_from_slice(&[0; 10]);
    message.extend_from_slice(&[2, destination_length, 0, 0, table, 3, 0, route_kind]);
    message.extend_from_slice(&[0; 4 + 3 + 1]);
    message
}

fn defaults(read: &[u8]) -> usize {
    messages(read)
        .filter(|(kind, body)| is_default(*kind, body))
        .count()
}

#[test]
fn only_a_default_route_of_the_main_table_that_leads_somewhere_counts() {
    assert_eq!(defaults(&message(NEW_ROUTE, 0, MAIN_TABLE, UNICAST)), 1);
    assert_eq!(defaults(&message(NEW_ROUTE, 24, MAIN_TABLE, UNICAST)), 0);
    assert_eq!(defaults(&message(NEW_ROUTE, 0, MAIN_TABLE, 6)), 0);
    assert_eq!(defaults(&message(NEW_ROUTE, 0, 52, UNICAST)), 0);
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
