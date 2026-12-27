use xkbcommon::xkb;

use super::*;

#[test]
fn the_keymap_has_a_key_for_each_character_and_each_named_key() {
    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let keymap = xkb::Keymap::new_from_string(
        &context,
        keymap(&['ж', '😀']),
        xkb::KEYMAP_FORMAT_TEXT_V1,
        xkb::KEYMAP_COMPILE_NO_FLAGS,
    )
    .expect("the keymap compiles");
    let typed = |code: u32| {
        let state = xkb::State::new(&keymap);
        state.key_get_utf8(xkb::Keycode::new(code))
    };
    assert_eq!(typed(FIRST_CHARACTER), "ж");
    assert_eq!(typed(FIRST_CHARACTER + 1), "😀");
    let state = xkb::State::new(&keymap);
    assert_eq!(
        state.key_get_one_sym(xkb::Keycode::new(Named::BackSpace.code())),
        xkb::Keysym::BackSpace
    );
    assert!(typing_keymap(&super::keymap(&[])));
    let control = keymap.mod_get_index(xkb::MOD_NAME_CTRL);
    assert_eq!(1 << control, Modifiers::CONTROL.0);
    let shift = keymap.mod_get_index(xkb::MOD_NAME_SHIFT);
    assert_eq!(1 << shift, Modifiers::SHIFT.0);
}

#[test]
fn text_past_a_keymap_s_keys_goes_on_in_another() {
    let text: String = (0..MAX_CHARACTERS as u32 + 5)
        .filter_map(|at| char::from_u32(0x4e00 + at))
        .collect();
    let stretches = TextKeys::default().stretches(&format!("{text}\n"));
    assert_eq!(stretches.len(), 2);
    assert!(stretches.iter().all(|stretch| stretch.keymap.is_some()));
    assert_eq!(stretches[0].codes.len(), MAX_CHARACTERS);
    assert_eq!(stretches[1].codes.len(), 6);
    assert_eq!(
        stretches[1].codes[5],
        Named::Return.code() - 8,
        "a newline is the Return key"
    );
}

#[test]
fn a_character_keeps_its_key_from_one_text_to_the_next() {
    let mut keys = TextKeys::default();
    let first = keys.stretches("öд").remove(0);
    assert!(first.keymap.is_some());
    let again = keys.stretches("дö").remove(0);
    assert_eq!(again.keymap, None, "nothing new to give");
    assert_eq!(again.codes, [first.codes[1], first.codes[0]]);
    let more = keys.stretches("✓ö").remove(0);
    assert!(more.keymap.is_some());
    assert_eq!(more.codes[1], first.codes[0]);
}

#[test]
fn typist_uses_named_keys_chunks_past_limit_and_deduplicates_non_adjacent() {
    use wayland_client::{Connection, Proxy};

    let (client, _server) = std::os::unix::net::UnixStream::pair().expect("socket pair");
    let connection = Connection::from_socket(client).expect("connection");
    let keyboard = ZwpVirtualKeyboardV1::inert(connection.backend().downgrade());
    let mut typist = Typist::new(keyboard);

    typist.type_text("a\nb\tc").expect("type named whitespace");
    assert!(
        !typist.keys.characters.contains(&'\n') && !typist.keys.characters.contains(&'\t'),
        "newlines and tabs must use Named keys instead of Unicode character slots"
    );

    let over_limit: String = (0..MAX_CHARACTERS as u32 + 30)
        .filter_map(|at| char::from_u32(0x4e00 + at))
        .collect();
    typist.type_text(&over_limit).expect("type over limit");
    assert!(
        typist.keys.characters.len() <= MAX_CHARACTERS,
        "character slots {} must never exceed {MAX_CHARACTERS}",
        typist.keys.characters.len()
    );

    let (client2, _server2) = std::os::unix::net::UnixStream::pair().expect("socket pair");
    let connection2 = Connection::from_socket(client2).expect("connection");
    let keyboard2 = ZwpVirtualKeyboardV1::inert(connection2.backend().downgrade());
    let mut dedup = Typist::new(keyboard2);
    let base: String = (0..MAX_CHARACTERS as u32 - 2)
        .filter_map(|at| char::from_u32(0x4e00 + at))
        .collect();
    dedup.type_text(&base).expect("fill 198 slots");
    dedup.type_text("XYX").expect("type non-adjacent duplicate");
    assert_eq!(
        dedup.keys.characters.len(),
        MAX_CHARACTERS,
        "non-adjacent duplicate XYX must fit in the 2 remaining slots without resetting"
    );
}

#[test]
fn stretches_do_not_emit_empty_prefix_when_full() {
    let mut keys = TextKeys::default();
    let full: String = (0..MAX_CHARACTERS as u32)
        .filter_map(|at| char::from_u32(0x4e00 + at))
        .collect();
    let _ = keys.stretches(&full);
    let next = keys.stretches("a");
    assert_eq!(next.len(), 1);
    assert!(next[0].keymap.is_some());
    assert_eq!(next[0].codes.len(), 1);
}

fn compile_keymap(context: &xkb::Context, map: String) -> xkb::State {
    let compiled = xkb::Keymap::new_from_string(
        context,
        map,
        xkb::KEYMAP_FORMAT_TEXT_V1,
        xkb::KEYMAP_COMPILE_NO_FLAGS,
    )
    .expect("keymap compiles");
    xkb::State::new(&compiled)
}

#[test]
fn failed_keymap_delivery_keeps_given_false_until_next_success() {
    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let mut keys = TextKeys::default();
    let mut keymaps = Vec::new();
    let mut tapped = Vec::new();

    keys.step_text::<std::io::Error>("a", |map, codes| {
        keymaps.extend(map);
        tapped.extend_from_slice(codes);
        Ok(())
    })
    .expect("first keymap succeeds");
    assert!(keys.given);

    let failed = keys.step_text("b", |map, _| {
        assert!(map.is_some());
        Err(std::io::Error::other("memfd failed"))
    });
    assert!(failed.is_err());
    assert!(!keys.given);

    keys.step_text::<std::io::Error>("b\n\t", |map, codes| {
        keymaps.push(map.expect("must resend keymap after earlier failure"));
        tapped.extend_from_slice(codes);
        Ok(())
    })
    .expect("retry succeeds");
    assert!(keys.given);

    let state = compile_keymap(&context, keymaps.pop().expect("compiled keymap"));
    assert_eq!(state.key_get_utf8(xkb::Keycode::new(tapped[1] + 8)), "b");
    assert_eq!(
        state.key_get_one_sym(xkb::Keycode::new(tapped[2] + 8)),
        xkb::Keysym::Return
    );
    assert_eq!(
        state.key_get_one_sym(xkb::Keycode::new(tapped[3] + 8)),
        xkb::Keysym::Tab
    );

    let press_failed = keys.step_press(Key::Character('c'), |map, _| {
        assert!(map.is_some());
        Err(std::io::Error::other("memfd failed"))
    });
    assert!(press_failed.is_err());
    assert!(!keys.given);

    let mut press_result = None;
    keys.step_press::<std::io::Error>(Key::Character('c'), |map, code| {
        press_result = Some((map.expect("press retry must resend keymap"), code));
        Ok(())
    })
    .expect("press retry succeeds");
    let (press_map, press_code) = press_result.expect("press emitted");
    let press_state = compile_keymap(&context, press_map);
    assert_eq!(
        press_state.key_get_utf8(xkb::Keycode::new(press_code + 8)),
        "c"
    );
}

#[test]
fn crlf_emits_a_single_return_keystroke() {
    let crlf = TextKeys::default().stretches("a\r\nb\r\n");
    let lf = TextKeys::default().stretches("a\nb\n");
    assert_eq!(
        crlf, lf,
        "CRLF must normalize to a single Return keystroke per line break"
    );
    let standalone_cr = TextKeys::default().stretches("a\rb");
    assert_eq!(standalone_cr, TextKeys::default().stretches("a\nb"));
}
