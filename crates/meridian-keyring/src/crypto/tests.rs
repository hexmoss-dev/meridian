use std::fmt::Write;

use super::*;

#[test]
fn sealed_data_opens_with_its_key_and_aad_only() {
    let key: [u8; KEY_LEN] = random();
    let sealed = seal(&key, b"hunter2", b"header");
    assert_eq!(&*open(&key, &sealed, b"header").unwrap(), b"hunter2");
    assert_eq!(open(&key, &sealed, b"other").unwrap_err(), Unauthentic);
    let other: [u8; KEY_LEN] = random();
    assert_eq!(open(&other, &sealed, b"header").unwrap_err(), Unauthentic);
    assert_eq!(
        open(&key, &sealed[..20], b"header").unwrap_err(),
        Unauthentic
    );
}

#[test]
fn xchacha20_poly1305_matches_its_test_vector() {
    // draft-irtf-cfrg-xchacha-03 A.3.1, checked with libsodium's
    // crypto_aead_xchacha20poly1305_ietf_encrypt.
    let key: [u8; KEY_LEN] = std::array::from_fn(|index| 0x80 + index as u8);
    let nonce: [u8; NONCE_LEN] = std::array::from_fn(|index| 0x40 + index as u8);
    let aad = [
        0x50, 0x51, 0x52, 0x53, 0xc0, 0xc1, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7,
    ];
    let plaintext = b"Ladies and Gentlemen of the class of '99: If I could offer you only one \
        tip for the future, sunscreen would be it.";
    let sealed = seal_with_nonce(&key, nonce, plaintext, &aad);
    assert_eq!(hex(&sealed[NONCE_LEN..]), XCHACHA_VECTOR);
    assert_eq!(&*open(&key, &sealed, &aad).unwrap(), plaintext);
}

const XCHACHA_VECTOR: &str = "bd6d179d3e83d43b9576579493c0e939572a1700252bfaccbed2902c21396cbb\
    731c7f1b0b4aa6440bf3a82f4eda7e39ae64c6708c54c216cb96b72e1213b452\
    2f8c9ba40db5d945b11b69b982c1bb9e3f3fac2bc369488f76b2383565d3fff9\
    21f9664c97637da9768812f615c68b13b52ec0875924c1c7987947deafd8780acf49";

#[test]
fn every_flipped_bit_fails_to_open() {
    let key: [u8; KEY_LEN] = random();
    let sealed = seal(&key, b"pin", b"");
    for bit in 0..sealed.len() * 8 {
        let mut changed = sealed.clone();
        changed[bit / 8] ^= 1 << (bit % 8);
        assert!(open(&key, &changed, b"").is_err(), "bit {bit}");
    }
}

#[test]
fn argon2id_matches_its_test_vector() {
    // From the reference implementation:
    // `echo -n password | argon2 somesaltsomesaltsomesaltsomesalt -id -t 2 -m 16 -p 1 -l 32 -r`.
    let kdf = Kdf {
        memory_kib: 64 * 1024,
        iterations: 2,
        lanes: 1,
    };
    let key = kdf
        .derive(b"password", b"somesaltsomesaltsomesaltsomesalt")
        .unwrap();
    assert_eq!(hex(key.as_slice()), ARGON2ID_VECTOR);
}

const ARGON2ID_VECTOR: &str = "d02e95ebe4890faf31a7b8988486f0588b0ac46212bb1c9486885c7ea9d7ad1a";

#[test]
fn costs_outside_the_bounds_are_refused() {
    assert!(Kdf::DEFAULT.check().is_ok());
    for kdf in [
        Kdf {
            memory_kib: 4 * 1024 * 1024,
            ..Kdf::DEFAULT
        },
        Kdf {
            iterations: 0,
            ..Kdf::DEFAULT
        },
        Kdf {
            lanes: 200,
            ..Kdf::DEFAULT
        },
    ] {
        assert!(kdf.check().is_err(), "{kdf:?}");
    }
}

#[test]
fn digests_keep_name_and_value_apart() {
    let key: [u8; KEY_LEN] = random();
    assert_ne!(digest(&key, "ab", "c"), digest(&key, "a", "bc"));
    assert_eq!(digest(&key, "user", "me"), digest(&key, "user", "me"));
}

#[test]
fn hmac_sha256_matches_rfc_4231() {
    // Test case 2, the key standing in for ours by its length only.
    let mut mac = Hmac::<Sha256>::new_from_slice(b"Jefe").unwrap();
    mac.update(b"what do ya want for nothing?");
    assert_eq!(
        hex(&mac.finalize().into_bytes()),
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
    );
}

#[test]
fn memory_seals_round_trip() {
    let sealed = Sealed::new(b"in memory");
    assert_eq!(sealed.len(), 9);
    assert!(!sealed.is_empty());
    assert_eq!(&*sealed.reveal(), b"in memory");
    assert_eq!(format!("{sealed:?}"), "Sealed(9 bytes)");

    let empty = Sealed::new(b"");
    assert!(empty.is_empty());
    assert_eq!(empty.len(), 0);
    assert_eq!(&*empty.reveal(), b"");
}

#[test]
fn kdf_default_bounds_weakness_and_empty_aead_plaintext() {
    assert_eq!(Kdf::DEFAULT.memory_kib, 64 * 1024);
    assert!(!Kdf::DEFAULT.is_weak());
    assert!(
        Kdf {
            memory_kib: Kdf::DEFAULT.memory_kib - 1,
            ..Kdf::DEFAULT
        }
        .is_weak()
    );
    assert!(
        Kdf {
            iterations: Kdf::DEFAULT.iterations - 1,
            ..Kdf::DEFAULT
        }
        .is_weak()
    );
    assert!(
        !Kdf {
            memory_kib: Kdf::DEFAULT.memory_kib + 1024,
            iterations: Kdf::DEFAULT.iterations + 1,
            lanes: 1,
        }
        .is_weak()
    );

    assert!(
        Kdf {
            memory_kib: 16,
            iterations: 1,
            lanes: 4,
        }
        .check()
        .is_err()
    );
    assert!(
        Kdf {
            memory_kib: 32,
            iterations: 1,
            lanes: 4,
        }
        .check()
        .is_ok()
    );

    let key: [u8; KEY_LEN] = random();
    let sealed_empty = seal(&key, b"", b"aad");
    assert_eq!(sealed_empty.len(), SEAL_OVERHEAD);
    assert_eq!(&*open(&key, &sealed_empty, b"aad").unwrap(), b"");
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut hex, byte| {
        let _ = write!(hex, "{byte:02x}");
        hex
    })
}
