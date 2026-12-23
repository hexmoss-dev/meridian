use super::*;

#[test]
fn key_and_button_states_match_pressed_flag() {
    assert_eq!(key_state(true), ei::keyboard::KeyState::Press);
    assert_eq!(key_state(false), ei::keyboard::KeyState::Released);
    assert_eq!(button_state(true), ei::button::ButtonState::Press);
    assert_eq!(button_state(false), ei::button::ButtonState::Released);
}
