use super::*;

const ED25519: &str = "ssh-ed25519 \
    AAAAC3NzaC1lZDI1NTE5AAAAIN3SvaipDwiyYTAcyWyXFhMzzwotumUSXZJ0Soc2BaIb me@host";

#[test]
fn a_public_key_file_reads() {
    let identity = parse_public_key(&format!("{ED25519}\n")).unwrap();
    assert_eq!(identity.comment, b"me@host");
    assert_eq!(identity.blob.len(), 51);
    // As `ssh-keygen -lf` prints it for this key.
    assert_eq!(
        fingerprint(&identity.blob),
        "SHA256:fBKERFIhvirPTam5FEAD/FaBF6V5v9eBftbTZxwwzfs"
    );
}

#[test]
fn a_key_of_another_type_than_it_says_is_refused() {
    let swapped = ED25519.replace("ssh-ed25519", "ssh-rsa");
    assert!(parse_public_key(&swapped).is_none());
    assert!(parse_public_key("").is_none());
    assert!(parse_public_key("ssh-ed25519").is_none());
    assert!(parse_public_key("+\r\0`").is_none());
}

#[test]
fn identities_go_round() {
    let identities = vec![
        Identity {
            blob: b"one".to_vec(),
            comment: b"first".to_vec(),
        },
        Identity {
            blob: b"two".to_vec(),
            comment: Vec::new(),
        },
    ];
    let answer = identities_answer(&identities);
    assert_eq!(parse_identities(&answer), Some(identities));
    for length in 0..answer.len() {
        assert!(parse_identities(&answer[..length]).is_none(), "{length}");
    }
    let mut longer = answer.clone();
    longer.push(0);
    assert!(parse_identities(&longer).is_none());
}

#[test]
fn a_sign_request_names_its_key() {
    let mut request = vec![SIGN_REQUEST];
    put_string(&mut request, b"blob");
    put_string(&mut request, b"data");
    request.extend_from_slice(&0u32.to_be_bytes());
    assert_eq!(signing_key(&request), Some(&b"blob"[..]));
    assert_eq!(signing_key(&request[..5]), None);
    assert_eq!(signing_key(&[REQUEST_IDENTITIES]), None);
}

#[test]
fn framing_is_bounded() {
    let mut framed = Vec::new();
    write_message(&mut framed, &[REQUEST_IDENTITIES]).unwrap();
    assert_eq!(framed, [0, 0, 0, 1, REQUEST_IDENTITIES]);
    let message = read_message(&mut &framed[..]).unwrap().unwrap();
    assert_eq!(*message, [REQUEST_IDENTITIES]);
    assert!(read_message(&mut &[][..]).unwrap().is_none());
    for length in [0u32, MAX_MESSAGE as u32 + 1, u32::MAX] {
        let framed = length.to_be_bytes();
        assert!(read_message(&mut &framed[..]).is_err(), "{length}");
    }
    assert!(read_message(&mut &[0, 0, 0, 2, 1][..]).is_err());
}
