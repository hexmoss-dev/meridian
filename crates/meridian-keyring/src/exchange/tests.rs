use super::*;

#[test]
fn a_password_goes_across() {
    let mut prompter = Exchange::new();
    let mut client = Exchange::new();
    assert!(client.receive(&prompter.begin()).unwrap().is_none());
    assert!(
        prompter
            .receive(&client.send(None).unwrap())
            .unwrap()
            .is_none()
    );
    let reply = prompter.send(Some(b"hunter2")).unwrap();
    assert!(reply.starts_with("[sx-aes-1]\npublic="), "{reply}");
    assert_eq!(&*client.receive(&reply).unwrap().unwrap(), b"hunter2");
}

#[test]
fn nothing_is_sent_before_a_key_is_agreed() {
    assert!(matches!(
        Exchange::new().send(Some(b"x")),
        Err(ExchangeError::NotDerived)
    ));
}

#[test]
fn other_text_is_refused() {
    let mut exchange = Exchange::new();
    for text in [
        "",
        "public=AAAA",
        "[sx-aes-2]\npublic=Ag==\n",
        "[sx-aes-1]\nno equals\n",
    ] {
        assert!(
            matches!(exchange.receive(text), Err(ExchangeError::Malformed)),
            "{text:?}"
        );
    }
    for text in ["[sx-aes-1]\niv=AAAA\n", "[sx-aes-1]\npublic=A\0A\n"] {
        assert!(
            matches!(exchange.receive(text), Err(ExchangeError::NoPublicKey)),
            "{text:?}"
        );
    }
    assert!(matches!(
        exchange.receive("[sx-aes-1]\npublic=AQ==\n"),
        Err(ExchangeError::Peer(_))
    ));
}

#[test]
fn malformed_or_half_present_secret_is_refused() {
    let mut prompter = Exchange::new();
    let mut client = Exchange::new();
    let pub_header = prompter.begin();
    assert!(client.receive(&pub_header).unwrap().is_none());
    let _ = prompter.receive(&client.send(None).unwrap()).unwrap();

    let bad_secret = format!("{pub_header}secret=!!!not-base64!!!\niv=AAAAAAAAAAAAAAAAAAAAAA==\n");
    assert_eq!(
        client.receive(&bad_secret).unwrap_err(),
        ExchangeError::Malformed
    );

    let secret_only = format!("{pub_header}secret=AAAA\n");
    assert_eq!(
        client.receive(&secret_only).unwrap_err(),
        ExchangeError::Malformed
    );

    let iv_only = format!("{pub_header}iv=AAAAAAAAAAAAAAAAAAAAAA==\n");
    assert_eq!(
        client.receive(&iv_only).unwrap_err(),
        ExchangeError::Malformed
    );
}
