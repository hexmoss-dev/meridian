use std::time::Duration;

#[test]
fn wrong_passwords_wait_longer_each_time_up_to_half_a_minute() {
    let waits: Vec<u64> = (0..10)
        .map(|failures| super::backoff(failures).as_secs())
        .collect();
    assert_eq!(waits, [0, 0, 0, 1, 2, 4, 8, 16, 30, 30]);
    assert_eq!(super::backoff(u32::MAX), Duration::from_secs(30));
}
