use super::*;

#[test]
fn both_sides_reach_the_same_key() {
    let one = Modp1024::generate(MODP_1024);
    let other = Modp1024::generate(MODP_1024);
    let shared = one.shared(&other.public()).unwrap();
    assert_eq!(shared.len(), 128);
    assert_eq!(&*shared, &*other.shared(&one.public()).unwrap());
    let one = Modp1536::generate(MODP_1536);
    let other = Modp1536::generate(MODP_1536);
    assert_eq!(
        &*one.shared(&other.public()).unwrap(),
        &*other.shared(&one.public()).unwrap()
    );
}

#[test]
fn the_1024_bit_group_matches_python() {
    // pow(2, x, p) and pow(pow(2, 12345678901234567890, p), x, p) in
    // Python, with x = 0x0123456789abcdef << 500 | 0xfeedface.
    let mut private = Uint::<16>::from_u64(0x0123_4567_89ab_cdef).shl(500);
    private = private.bitor(&Uint::from_u64(0xfeed_face));
    let pair = Modp1024::with_private(MODP_1024, Zeroizing::new(private));
    assert_eq!(crate::crypto::tests::hex(&pair.public()), PUBLIC);
    let peer = Modp1024::with_private(
        MODP_1024,
        Zeroizing::new(Uint::from_u64(12_345_678_901_234_567_890)),
    );
    assert_eq!(
        crate::crypto::tests::hex(&pair.shared(&peer.public()).unwrap()),
        SHARED
    );
}

const PUBLIC: &str = "691ab3cefacdefc36942f06caff9b4031b26b864970a1be013489924fd3a4c9e\
    0f959b4e34d7e154870865feca050b584f5148613bcbc8f3af840f6f86b4af20\
    373d4f9e95feadd5773a39dfe5e5695f8afafa4cf058cf20eb75f4520ad1373d\
    2bd09c13ad96e1963f5a508826fe7d76141b0b7eb6f030e0b6d4efd8077662b0";
const SHARED: &str = "afc02ffcca1212e325ef38f7430cfaa8fcb60db63b7042892acdac6b0c90dffb\
    2c16a81b26be5f6a1eff1c020c19faa326f937f47f26e7e4ea30a16d52578c81\
    8d8b43cfa6eca246bc9e1478e6136217aa2d67991f24d3a4dd5f6accf18dc2ec\
    f534d49031afe790320d7a640469116b642bf35b2b0d7250cbbb145cb81ef554";

#[test]
fn keys_outside_the_group_are_refused() {
    let pair = Modp1024::generate(MODP_1024);
    let prime = Uint::<16>::from_be_hex(MODP_1024).to_be_bytes();
    let less_one = Uint::<16>::from_be_hex(MODP_1024)
        .wrapping_sub(&Uint::ONE)
        .to_be_bytes();
    for peer in [&[][..], &[0], &[1], &prime[..], &less_one[..], &[0xFF; 129]] {
        assert_eq!(pair.shared(peer).unwrap_err(), DhError::BadPeer, "{peer:?}");
    }
    assert!(pair.shared(&[2]).is_ok());
}

#[test]
fn the_aes_key_matches_rfc_5869() {
    // Test case 3: SHA-256 with no salt and no info, cut to 16 bytes.
    let key = aes_key(&[0x0b; 22]).unwrap();
    assert_eq!(
        crate::crypto::tests::hex(&key),
        "8da4e775a563c18f715f802a063c5a31"
    );
}

#[test]
fn aes_cbc_matches_sp_800_38a() {
    // F.2.1 CBC-AES128.Encrypt, the first block, which PKCS#7 follows
    // with a block of padding.
    let key = hex_bytes("2b7e151628aed2a6abf7158809cf4f3c");
    let iv = hex_bytes("000102030405060708090a0b0c0d0e0f");
    let plaintext = hex_bytes("6bc1bee22e409f96e93d7e117393172a");
    let mut buffer = plaintext.clone();
    buffer.resize(32, 0);
    let ciphertext = cbc::Encryptor::<Aes128>::new_from_slices(&key, &iv)
        .unwrap()
        .encrypt_padded::<Pkcs7>(&mut buffer, 16)
        .unwrap()
        .to_vec();
    assert_eq!(
        crate::crypto::tests::hex(&ciphertext[..16]),
        "7649abac8119b246cee98e9b12e9197d"
    );
    assert_eq!(&*decrypt(&key, &iv, &ciphertext).unwrap(), &plaintext[..]);
}

#[test]
fn secrets_round_trip_and_bad_padding_is_refused() {
    let key = [7; 16];
    let (iv, ciphertext) = encrypt(&key, b"hunter2").unwrap();
    assert_eq!(ciphertext.len(), 16);
    assert_eq!(&*decrypt(&key, &iv, &ciphertext).unwrap(), b"hunter2");
    assert_eq!(
        decrypt(&key, &iv, &ciphertext[..8]).unwrap_err(),
        BadCiphertext
    );
}

fn hex_bytes(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap())
        .collect()
}
