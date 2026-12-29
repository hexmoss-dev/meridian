use super::*;

fn nothing() -> Variant<'static> {
    Variant::from("")
}

#[test]
fn plain_secrets_round_trip() {
    let (session, output) = Session::open(":1.1".into(), "/s/1".into(), PLAIN, &nothing()).unwrap();
    assert_eq!(<&str>::try_from(&output).unwrap(), "");
    let encoded = session.encode(b"hunter2", "text/plain").unwrap();
    let (secret, content_type) = session.decode(&encoded).unwrap();
    assert_eq!(&*secret, b"hunter2");
    assert_eq!(content_type, "text/plain");
}

#[test]
fn dh_sessions_agree_with_the_client() {
    let client = Modp1024::generate(MODP_1024);
    let input = Variant::from(client.public());
    let (session, output) = Session::open(":1.1".into(), "/s/1".into(), DH_AES, &input).unwrap();
    let server = Vec::<u8>::try_from(output).unwrap();
    let key = dh::aes_key(&client.shared(&server).unwrap()).unwrap();
    let encoded = session.encode(b"hunter2", "text/plain").unwrap();
    let secret = dh::decrypt(&key, &encoded.parameters, &encoded.value).unwrap();
    assert_eq!(&*secret, b"hunter2");
    assert_eq!(&*session.decode(&encoded).unwrap().0, b"hunter2");
}

#[test]
fn unknown_algorithms_and_bad_keys_are_refused() {
    assert!(matches!(
        Session::open(":1.1".into(), "/s/1".into(), "rot13", &nothing()),
        Err(SessionError::Algorithm(_))
    ));
    let zero = Variant::from(vec![0u8]);
    assert!(matches!(
        Session::open(":1.1".into(), "/s/1".into(), DH_AES, &zero),
        Err(SessionError::Peer(_))
    ));
    assert!(matches!(
        Session::open(":1.1".into(), "/s/1".into(), DH_AES, &nothing()),
        Err(SessionError::Input(_))
    ));
}

#[test]
fn a_secret_for_another_session_is_refused() {
    let (one, _) = Session::open(":1.1".into(), "/s/1".into(), PLAIN, &nothing()).unwrap();
    let (other, _) = Session::open(":1.1".into(), "/s/2".into(), PLAIN, &nothing()).unwrap();
    assert!(matches!(
        other.decode(&one.encode(b"x", "").unwrap()),
        Err(SessionError::OtherSession)
    ));
}

#[test]
fn decode_rejects_oversized_secret_before_locking_memory() {
    let (session, _) = Session::open(":1.1".into(), "/s/1".into(), PLAIN, &nothing()).unwrap();
    let encoded = session
        .encode(&vec![b'x'; crate::format::MAX_SECRET + 1], "text/plain")
        .unwrap();
    assert!(
        session.decode(&encoded).is_err(),
        "oversized secret must be rejected by Session::decode"
    );
}
