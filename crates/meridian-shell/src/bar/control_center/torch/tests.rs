use std::{
    cell::{Cell, RefCell},
    fs,
    rc::Rc,
    time::Duration,
};

use super::{Torch, flash_led};

fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(|&name| name.to_owned()).collect()
}

#[test]
fn a_torch_is_taken_before_a_flash_and_other_leds_never() {
    let leds = names(&["input3::capslock", "white:flash", "led:torch_0", "mmc0::"]);
    assert_eq!(flash_led(&leds), Some("led:torch_0"));
    let leds = names(&["input3::capslock", "white:flash"]);
    assert_eq!(flash_led(&leds), Some("white:flash"));
    let leds = names(&["input3::capslock", "lcd-backlight", "enp42s0-0::lan"]);
    assert_eq!(flash_led(&leds), None);
}

#[test]
fn probe_and_refresh_run_off_thread_and_update_cached_state() {
    let dir = tempfile::tempdir().expect("temp leds dir");
    let led = dir.path().join("led:torch_0");
    fs::create_dir(&led).expect("led dir");
    fs::write(led.join("max_brightness"), "255\n").expect("max_brightness");
    fs::write(led.join("brightness"), "0\n").expect("brightness");

    let mut looping = meridian_loop::Loop::new().expect("event loop");
    let probed = Rc::new(RefCell::new(None));
    let probed_slot = Rc::clone(&probed);
    let _probe_task = Torch::probe_from(dir.path().to_path_buf(), move |found| {
        *probed_slot.borrow_mut() = Some(found);
    });
    assert!(
        probed.borrow().is_none(),
        "probe must not read sysfs synchronously on the main loop"
    );
    looping.turn_until(|| probed.borrow().is_some());
    let mut torch = probed.borrow_mut().take().flatten().expect("probed torch");
    assert_eq!(torch.name, "led:torch_0");
    assert_eq!(torch.max, 255);
    assert!(!torch.lit());

    fs::write(led.join("brightness"), "128\n").expect("lit brightness");
    let refreshed = Rc::new(Cell::new(None));
    let refreshed_slot = Rc::clone(&refreshed);
    let _refresh_task = torch.refresh_from(dir.path().to_path_buf(), move |lit| {
        refreshed_slot.set(Some(lit));
    });
    assert!(
        refreshed.get().is_none(),
        "refresh must not read sysfs synchronously on the main loop"
    );
    looping.turn_until(|| refreshed.get().is_some());
    assert_eq!(refreshed.get(), Some(true));
    assert!(torch.apply_refresh(true));
    assert!(torch.lit());
    assert!(!torch.apply_refresh(true));
    assert!(torch.apply_refresh(false));
    assert!(!torch.lit());
}

#[test]
fn probe_ignores_missing_dir_and_zero_max_brightness() {
    let dir = tempfile::tempdir().expect("temp leds dir");
    let missing = dir.path().join("absent");
    let led = dir.path().join("white:flash");
    fs::create_dir(&led).expect("led dir");
    fs::write(led.join("max_brightness"), "0\n").expect("zero max_brightness");
    fs::write(led.join("brightness"), "0\n").expect("brightness");

    let mut looping = meridian_loop::Loop::new().expect("event loop");
    let missing_result = Rc::new(RefCell::new(None));
    let missing_slot = Rc::clone(&missing_result);
    let _task = Torch::probe_from(missing, move |found| {
        *missing_slot.borrow_mut() = Some(found);
    });
    looping.turn_until(|| missing_result.borrow().is_some());
    assert_eq!(missing_result.borrow().as_ref(), Some(&None));

    let zero_result = Rc::new(RefCell::new(None));
    let zero_slot = Rc::clone(&zero_result);
    let _task = Torch::probe_from(dir.path().to_path_buf(), move |found| {
        *zero_slot.borrow_mut() = Some(found);
    });
    looping.turn_until(|| zero_result.borrow().is_some());
    assert_eq!(zero_result.borrow().as_ref(), Some(&None));
}

#[test]
fn dropping_probe_task_cancels_callback() {
    let dir = tempfile::tempdir().expect("temp leds dir");
    let led = dir.path().join("led:torch_0");
    fs::create_dir(&led).expect("led dir");
    fs::write(led.join("max_brightness"), "255\n").expect("max_brightness");
    fs::write(led.join("brightness"), "1\n").expect("brightness");

    let mut looping = meridian_loop::Loop::new().expect("event loop");
    let called = Rc::new(Cell::new(false));
    let called_slot = Rc::clone(&called);
    let task = Torch::probe_from(dir.path().to_path_buf(), move |_| {
        called_slot.set(true);
    });
    drop(task);
    for _ in 0..10 {
        looping
            .turn(Some(Duration::from_millis(5)))
            .expect("turn loop");
    }
    assert!(!called.get());
}
