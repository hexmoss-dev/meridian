use super::*;

#[test]
fn an_event_is_typed_as_json_or_as_words() {
    assert_eq!(
        typed("{\"event\": \"click\", \"button\": 2}")
            .ok()
            .flatten(),
        Some(json!({"event": "click", "button": 2}))
    );
    assert_eq!(
        typed("card id=volume value=0.5 label=Loud").ok().flatten(),
        Some(json!({"event": "card", "id": "volume", "value": 0.5, "label": "Loud"}))
    );
    assert_eq!(typed("  ").ok().flatten(), None);
    assert!(matches!(typed("menu refresh"), Err(NoEvent::Word(_))));
    assert!(matches!(typed("{\"id\": 1}"), Err(NoEvent::Unnamed)));
    assert!(matches!(typed("{\"event\""), Err(NoEvent::Json(_))));
}

#[test]
fn discard_until_newline_skips_overlong_line_and_keeps_next_line() {
    let mut data = vec![b'x'; DISCARD_STEP * 3 + 17];
    data.push(b'\n');
    data.extend_from_slice(b"{\"label\":\"ok\"}\n");
    let mut reader = std::io::BufReader::new(data.as_slice());

    assert!(discard_until_newline(&mut reader).unwrap());
    let mut next = String::new();
    reader.read_line(&mut next).unwrap();
    assert_eq!(next, "{\"label\":\"ok\"}\n");

    let mut unterminated = std::io::BufReader::new(&b"no-newline"[..]);
    assert!(!discard_until_newline(&mut unterminated).unwrap());
}
