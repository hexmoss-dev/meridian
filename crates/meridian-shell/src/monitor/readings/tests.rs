use super::*;

#[test]
fn the_processor_is_as_busy_as_its_ticks_not_idle() {
    let before = cpu_ticks("cpu  100 0 100 700 100 0 0 0 0 0\ncpu0 50 0 50 350 50 0 0 0 0 0\n");
    let now =
        cpu_ticks("cpu  200 0 200 1300 300 0 0 0 0 0\ncpu0 150 0 50 400 50 0 0 0 0 0\nintr 1");
    assert_eq!(now.len(), 2);
    assert!((busy_share(before[0], now[0]) - 0.2).abs() < 1e-9);
    assert!((busy_share(before[1], now[1]) - 100.0 / 150.0).abs() < 1e-9);
}

#[test]
fn memory_available_counts_as_free() {
    let (memory, swap) = memory(
        "MemTotal:       16000000 kB\nMemFree:  1000 kB\nMemAvailable:   12000000 kB\n\
             SwapTotal:  0 kB\nSwapFree: 0 kB\n",
    );
    assert_eq!(
        memory,
        Some(Used {
            used: 4_000_000 * 1024,
            total: 16_000_000 * 1024
        })
    );
    assert_eq!(swap, None);
}

#[test]
fn the_network_leaves_loopback_out() {
    let dev = "Inter-|   Receive |  Transmit\n face |bytes packets errs drop fifo frame compressed multicast|bytes\n\
                   lo: 500 5 0 0 0 0 0 0 500 5 0 0 0 0 0 0\n\
                   enp4s0: 1000 10 0 0 0 0 0 0 300 3 0 0 0 0 0 0\n\
                   wlan0: 24 1 0 0 0 0 0 0 6 1 0 0 0 0 0 0\n";
    assert_eq!(network_bytes(dev), (1024, 306));
}
