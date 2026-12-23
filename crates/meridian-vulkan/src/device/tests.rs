use super::*;

#[test]
fn multiple_live_software_devices_and_repeated_reopens_succeed() {
    let _lock = test_lock();
    let first = Device::open(None, Priority::Normal, true).expect("first software device");
    let second = Device::open(None, Priority::Normal, true).expect("second software device");
    assert_ne!(first.device.handle(), second.device.handle());
    assert_eq!(first.validation_errors(), 0);
    assert_eq!(second.validation_errors(), 0);
    drop(first);
    drop(second);

    let reopened = Device::open(None, Priority::Normal, true).expect("reopened software device");
    assert_eq!(reopened.validation_errors(), 0);
}
