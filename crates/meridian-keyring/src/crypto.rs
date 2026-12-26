//! The keyring's own cryptography, all from `RustCrypto`: Argon2id from a
//! password to a key, XChaCha20-Poly1305 for whatever is sealed, and
//! HMAC-SHA256 digests for finding items in a locked keyring.

use std::sync::OnceLock;

use base64ct::{Base64, Encoding};
use chacha20poly1305::{
    AeadInOut, KeyInit, XChaCha20Poly1305,
    aead::{Nonce, Tag},
};
use hmac::{Hmac, Mac};
use sha2::Sha256;

use crate::sys::Locked;

pub const KEY_LEN: usize = 32;
pub const SALT_LEN: usize = 32;
pub const DIGEST_LEN: usize = 32;
const NONCE_LEN: usize = 24;
const TAG_LEN: usize = 16;
/// What sealing adds to the plaintext: the nonce before it, the tag after.
pub const SEAL_OVERHEAD: usize = NONCE_LEN + TAG_LEN;

pub type Digest = [u8; DIGEST_LEN];

/// A 32-byte key on locked pages.
#[derive(Debug)]
pub struct Key(Locked);

impl Key {
    pub fn random() -> Self {
        let mut key = Locked::new(KEY_LEN);
        fill_random(&mut key);
        Self(key)
    }

    pub fn from_locked(locked: Locked) -> Option<Self> {
        (locked.len() == KEY_LEN).then_some(Self(locked))
    }

    pub fn from_array(bytes: &[u8; KEY_LEN]) -> Self {
        Self(Locked::from_slice(bytes))
    }

    #[must_use]
    pub fn duplicate(&self) -> Self {
        Self(Locked::from_slice(&self.0))
    }
}

impl std::ops::Deref for Key {
    type Target = [u8; KEY_LEN];

    fn deref(&self) -> &[u8; KEY_LEN] {
        (&*self.0).try_into().expect("Key is always KEY_LEN bytes")
    }
}

/// Sealed data that does not open: a wrong key, or changed bytes.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("the data does not authenticate")]
pub struct Unauthentic;

/// Argon2id's costs, as a keyring file keeps them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kdf {
    pub memory_kib: u32,
    pub iterations: u32,
    pub lanes: u32,
}

/// Costs a keyring file asks for that are not accepted.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("Argon2id costs out of range: {0:?}")]
pub struct BadCosts(pub Kdf);

impl Kdf {
    /// What new keyrings get, and what weaker ones are raised to when they
    /// are next unlocked.
    pub const DEFAULT: Self = Self {
        memory_kib: 64 * 1024,
        iterations: 3,
        lanes: 1,
    };
    const MAX_MEMORY_KIB: u32 = 1024 * 1024;
    const MAX_ITERATIONS: u32 = 64;
    const MAX_LANES: u32 = 16;

    pub fn check(self) -> Result<Self, BadCosts> {
        let within = (8..=Self::MAX_MEMORY_KIB).contains(&self.memory_kib)
            && (1..=Self::MAX_ITERATIONS).contains(&self.iterations)
            && (1..=Self::MAX_LANES).contains(&self.lanes)
            && self.memory_kib >= 8 * self.lanes;
        if within {
            Ok(self)
        } else {
            Err(BadCosts(self))
        }
    }

    /// Whether a keyring sealed with these should be sealed again with the
    /// defaults.
    pub fn is_weak(self) -> bool {
        self.memory_kib < Self::DEFAULT.memory_kib || self.iterations < Self::DEFAULT.iterations
    }

    /// The key `password` and `salt` make. Slow on purpose.
    pub fn derive(self, password: &[u8], salt: &[u8; SALT_LEN]) -> Result<Key, BadCosts> {
        let params =
            argon2::Params::new(self.memory_kib, self.iterations, self.lanes, Some(KEY_LEN))
                .map_err(|_| BadCosts(self))?;
        let argon =
            argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
        let mut key = Locked::new(KEY_LEN);
        argon
            .hash_password_into(password, salt, &mut key)
            .map_err(|_| BadCosts(self))?;
        Ok(Key(key))
    }
}

/// Base64 text decoded, in time that does not depend on what it says;
/// none for text that is not base64.
pub fn base64_decode(text: &str) -> Option<Vec<u8>> {
    Base64::decode_vec(text).ok()
}

/// Bytes from the kernel's random number generator.
pub fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    fill_random(&mut bytes);
    bytes
}

pub fn fill_random(bytes: &mut [u8]) {
    getrandom::fill(bytes).expect("the kernel gives random bytes");
}

/// `plaintext` sealed under `key`, `aad` authenticated along: a random
/// nonce, the ciphertext, the tag.
pub fn seal(key: &[u8; KEY_LEN], plaintext: &[u8], aad: &[u8]) -> Vec<u8> {
    seal_with_nonce(key, random(), plaintext, aad)
}

fn seal_with_nonce(
    key: &[u8; KEY_LEN],
    nonce: [u8; NONCE_LEN],
    plaintext: &[u8],
    aad: &[u8],
) -> Vec<u8> {
    let cipher = XChaCha20Poly1305::new(key.into());
    let mut sealed = Vec::with_capacity(plaintext.len() + SEAL_OVERHEAD);
    sealed.extend_from_slice(&nonce);
    sealed.extend_from_slice(plaintext);
    let tag = cipher
        .encrypt_inout_detached(
            &Nonce::<XChaCha20Poly1305>::from(nonce),
            aad,
            (&mut sealed[NONCE_LEN..]).into(),
        )
        .expect("XChaCha20 seals any length a Vec holds");
    sealed.extend_from_slice(&tag);
    sealed
}

/// What `seal` sealed, on locked pages.
pub fn open(key: &[u8; KEY_LEN], sealed: &[u8], aad: &[u8]) -> Result<Locked, Unauthentic> {
    if sealed.len() < SEAL_OVERHEAD {
        return Err(Unauthentic);
    }
    let cipher = XChaCha20Poly1305::new(key.into());
    let (nonce, rest) = sealed.split_at(NONCE_LEN);
    let (ciphertext, tag) = rest.split_at(rest.len() - TAG_LEN);
    let nonce = Nonce::<XChaCha20Poly1305>::try_from(nonce).map_err(|_| Unauthentic)?;
    let tag = Tag::<XChaCha20Poly1305>::try_from(tag).map_err(|_| Unauthentic)?;
    let mut plaintext = Locked::try_from_slice(ciphertext).map_err(|_| Unauthentic)?;
    cipher
        .decrypt_inout_detached(&nonce, aad, (&mut *plaintext).into(), &tag)
        .map_err(|_| Unauthentic)?;
    Ok(plaintext)
}

/// An attribute as a locked keyring lets it be looked for. The name and
/// value go in with their lengths, so no two pairs digest alike.
pub fn digest(key: &[u8; KEY_LEN], name: &str, value: &str) -> Digest {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC takes any key");
    for part in [name, value] {
        mac.update(&(part.len() as u64).to_le_bytes());
        mac.update(part.as_bytes());
    }
    mac.finalize().into_bytes().into()
}

/// A secret kept in the process's memory, sealed under a key that lives on
/// locked pages, so the ordinary heap only ever holds it encrypted.
#[derive(Clone)]
pub struct Sealed(Vec<u8>);

fn memory_key() -> &'static Key {
    static KEY: OnceLock<Key> = OnceLock::new();
    KEY.get_or_init(Key::random)
}

impl Sealed {
    pub fn new(secret: &[u8]) -> Self {
        Self(seal(memory_key(), secret, &[]))
    }

    pub fn try_reveal(&self) -> Result<Locked, Unauthentic> {
        open(memory_key(), &self.0, &[])
    }

    pub fn reveal(&self) -> Locked {
        self.try_reveal()
            .expect("memory sealed by this process opens")
    }

    pub fn len(&self) -> usize {
        self.0.len() - SEAL_OVERHEAD
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl std::fmt::Debug for Sealed {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "Sealed({} bytes)", self.len())
    }
}

#[cfg(test)]
pub(crate) mod tests;
