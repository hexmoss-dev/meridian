use super::*;

#[test]
fn a_number_is_taken_once() {
    let mut replay = Replay::default();
    assert!(replay.accept(5));
    assert!(!replay.accept(5));
    assert!(replay.accept(6));
    assert!(replay.accept(4), "late but within the window");
    assert!(!replay.accept(4));
}

#[test]
fn a_number_far_behind_is_refused() {
    let mut replay = Replay::default();
    assert!(replay.accept(100));
    assert!(replay.accept(100 + 2 * REPLAY_WINDOW));
    assert!(!replay.accept(100));
    assert!(replay.accept(2 * REPLAY_WINDOW + 50));
}

#[test]
fn a_number_as_far_ahead_as_can_be_is_quick_and_taken_once() {
    let mut replay = Replay::default();
    assert!(replay.accept(0));
    assert!(replay.accept(u64::MAX));
    assert!(!replay.accept(u64::MAX));
    assert!(!replay.accept(0));
}

fn pair(pattern: &str, psk: Option<&[u8; 32]>) -> (HandshakeState, HandshakeState) {
    let (one, two) = (new_key().unwrap(), new_key().unwrap());
    (
        handshake(pattern, &one, psk, true).unwrap(),
        handshake(pattern, &two, psk, false).unwrap(),
    )
}

fn talk(mut a: HandshakeState, mut b: HandshakeState) -> Result<(Channel, Channel), snow::Error> {
    let (mut message, mut read) = (vec![0; 1024], vec![0; 1024]);
    let n = a.write_message(&[], &mut message)?;
    b.read_message(&message[..n], &mut read)?;
    let n = b.write_message(&[], &mut message)?;
    a.read_message(&message[..n], &mut read)?;
    let n = a.write_message(&[], &mut message)?;
    b.read_message(&message[..n], &mut read)?;
    Ok((Channel::new(a)?, Channel::new(b)?))
}

pub(crate) fn test_channels() -> (Channel, Channel) {
    let (a, b) = pair(SESSION, None);
    talk(a, b).expect("handshake completes")
}

#[test]
fn what_is_sealed_opens_on_the_other_side_once() {
    let (a, b) = pair(SESSION, None);
    let (a, b) = talk(a, b).unwrap();
    let mut sealed = Vec::new();
    a.seal(b"a picture", &mut sealed).unwrap();
    let mut plain = [0; 64];
    let read = b.open(&sealed, &mut plain).unwrap();
    assert_eq!(&plain[..read], b"a picture");
    assert!(b.open(&sealed, &mut plain).is_none(), "replayed");
    sealed[10] ^= 1;
    assert!(b.open(&sealed, &mut plain).is_none(), "changed");
}

#[test]
fn a_handshake_with_the_wrong_code_fails() {
    let (one, two) = (new_key().unwrap(), new_key().unwrap());
    let a = handshake(PAIRING, &one, Some(&[1; 32]), true).unwrap();
    let b = handshake(PAIRING, &two, Some(&[2; 32]), false).unwrap();
    assert!(talk(a, b).is_err());
}

#[test]
fn first_packet_across_word_boundary_still_accepts_earlier_packets_in_window() {
    let mut replay = Replay::default();
    assert!(replay.accept(64));
    assert!(
        replay.accept(63),
        "packet 63 is within REPLAY_WINDOW of first packet 64"
    );

    let mut far = Replay::default();
    assert!(far.accept(4096));
    assert!(
        far.accept(64),
        "packet 64 is within REPLAY_WINDOW of first packet 4096"
    );
    assert!(!far.accept(0), "packet 0 is outside REPLAY_WINDOW of 4096");
}

#[test]
fn seal_refuses_nonce_wrap_at_u64_max() {
    let (a, _b) = test_channels();
    a.next.store(u64::MAX, Ordering::Relaxed);
    let mut out = Vec::new();
    let err = a
        .seal(b"payload", &mut out)
        .expect_err("nonce exhaustion at u64::MAX must fail");
    assert!(matches!(
        err,
        snow::Error::State(snow::error::StateProblem::Exhausted)
    ));
    assert_eq!(a.next.load(Ordering::Relaxed), u64::MAX);
}
