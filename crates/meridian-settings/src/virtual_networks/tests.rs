use super::*;

#[test]
fn a_network_s_state_and_bridge_are_read() {
    let info = "Name:           default\nActive:         yes\nBridge:         virbr0\n";
    assert_eq!(field(info, "Active"), Some("yes"));
    assert_eq!(field(info, "Bridge"), Some("virbr0"));
}

#[test]
fn the_address_takes_its_prefix_from_a_netmask_or_as_given() {
    assert_eq!(
        address("<network><ip address='192.168.122.1' netmask='255.255.255.0'>"),
        Some("192.168.122.1/24".to_owned())
    );
    assert_eq!(
        address(r#"<ip family="ipv6" address="fd00::1" prefix="64"/>"#),
        Some("fd00::1/64".to_owned())
    );
    assert_eq!(address("<network><bridge name='br0'/></network>"), None);
}

#[test]
fn an_unquoted_address_is_none() {
    assert_eq!(address("<ip address=é192.168.122.1é>"), None);
}

#[test]
fn a_machine_s_interfaces_name_their_networks() {
    let table = " Interface   Type      Source    Model    MAC\n\
                     -------------------------------------------------------\n \
                     vnet0       network   default   virtio   52:54:00:12:34:56\n \
                     vnet1       bridge    br0       e1000    52:54:00:65:43:21\n";
    assert_eq!(sources(table), [("network", "default"), ("bridge", "br0")]);
}

#[test]
fn hung_virsh_helper_times_out_and_returns_none() {
    use std::cell::Cell;

    let mut running = meridian_loop::Loop::new().expect("event loop");
    let done = Rc::new(Cell::new(false));
    let mark = Rc::clone(&done);
    meridian_loop::spawn(async move {
        let output =
            run_command_within("sh", &["-c", "sleep 30"], Duration::from_millis(150)).await;
        assert!(output.is_none());
        mark.set(true);
        meridian_loop::quit();
    });
    running.run().expect("run loop");
    assert!(done.get());
}

#[test]
fn oversized_virsh_output_is_rejected() {
    use std::cell::Cell;

    let mut running = meridian_loop::Loop::new().expect("event loop");
    let done = Rc::new(Cell::new(false));
    let mark = Rc::clone(&done);
    meridian_loop::spawn(async move {
        let output = run_command_within(
            "sh",
            &[
                "-c",
                "dd if=/dev/zero bs=4096 count=300 2>/dev/null | tr '\\0' 'a'",
            ],
            Duration::from_secs(5),
        )
        .await;
        assert!(
            output.is_none(),
            "output larger than 1 MiB must be rejected"
        );
        mark.set(true);
        meridian_loop::quit();
    });
    running.run().expect("run loop");
    assert!(done.get());
}
