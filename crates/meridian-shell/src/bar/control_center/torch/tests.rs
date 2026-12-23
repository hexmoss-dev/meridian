use super::flash_led;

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
