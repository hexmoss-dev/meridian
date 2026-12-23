use super::*;

#[test]
fn capget_reads_current_thread_capabilities() {
    assert!(capget().is_some());
}

#[test]
fn with_sys_nice_returns_value_and_preserves_capabilities() {
    let before = capget().unwrap();
    let value = with_sys_nice(|| 42);
    assert_eq!(value, 42);
    let after = capget().unwrap();
    assert_eq!(before[0].effective, after[0].effective);
    assert_eq!(before[0].permitted, after[0].permitted);
}

#[test]
fn with_sys_nice_restores_capabilities_across_panic() {
    let before = capget().unwrap();
    let result = std::panic::catch_unwind(|| {
        with_sys_nice(|| -> () {
            panic!("simulated failure");
        });
    });
    assert!(result.is_err());
    let after = capget().unwrap();
    assert_eq!(before[0].effective, after[0].effective);
}
