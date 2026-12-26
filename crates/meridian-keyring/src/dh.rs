//! Diffie-Hellman over the IETF MODP groups, as the Secret Service's
//! dh-ietf1024 sessions and the prompter's secret exchange use it, and the
//! AES-128-CBC both then encrypt secrets with. Constant time in the
//! private key, through crypto-bigint.

use std::io;

use aes::Aes128;
use cbc::cipher::{BlockModeDecrypt, BlockModeEncrypt, KeyIvInit, block_padding::Pkcs7};
use crypto_bigint::{
    Odd, Uint,
    modular::{FixedMontyForm, FixedMontyParams},
};
use hkdf::Hkdf;
use sha2::Sha256;
use zeroize::{Zeroize, Zeroizing};

use crate::{crypto, sys::Locked};

/// RFC 2409 6.2, the Second Oakley Group.
pub const MODP_1024: &str = "FFFFFFFFFFFFFFFFC90FDAA22168C234C4C6628B80DC1CD129024E088A67CC74\
     020BBEA63B139B22514A08798E3404DDEF9519B3CD3A431B302B0A6DF25F1437\
     4FE1356D6D51C245E485B576625E7EC6F44C42E9A637ED6B0BFF5CB6F406B7ED\
     EE386BFB5A899FA5AE9F24117C4B1FE649286651ECE65381FFFFFFFFFFFFFFFF";

/// RFC 3526 2, group 5.
pub const MODP_1536: &str = "FFFFFFFFFFFFFFFFC90FDAA22168C234C4C6628B80DC1CD129024E088A67CC74\
     020BBEA63B139B22514A08798E3404DDEF9519B3CD3A431B302B0A6DF25F1437\
     4FE1356D6D51C245E485B576625E7EC6F44C42E9A637ED6B0BFF5CB6F406B7ED\
     EE386BFB5A899FA5AE9F24117C4B1FE649286651ECE45B3DC2007CB8A163BF05\
     98DA48361C55D39A69163FA8FD24CF5F83655D23DCA3AD961C62F356208552BB\
     9ED529077096966D670C354E4ABC9804F1746C08CA237327FFFFFFFFFFFFFFFF";

pub const AES_KEY_LEN: usize = 16;
pub const IV_LEN: usize = 16;

/// Why Diffie-Hellman key agreement did not produce a shared secret.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum DhError {
    #[error("the peer's public key is not in the group")]
    BadPeer,
    #[error("cannot allocate locked memory for key agreement")]
    Memory,
}

/// Ciphertext that does not decrypt to padded plaintext.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("the secret does not decrypt")]
pub struct BadCiphertext;

/// One side's key pair in the group whose prime `hex` is.
pub struct KeyPair<const LIMBS: usize> {
    params: FixedMontyParams<LIMBS>,
    private: Zeroizing<Uint<LIMBS>>,
    public: Uint<LIMBS>,
}

impl<const LIMBS: usize> KeyPair<LIMBS> {
    pub fn generate(prime_hex: &str) -> Self {
        let mut bytes = Zeroizing::new(vec![0; Uint::<LIMBS>::BYTES]);
        loop {
            crypto::fill_random(&mut bytes);
            // Below 2^(bits - 1), so below p, as the other implementations
            // of this protocol pick it.
            bytes[0] &= 0x7F;
            let private = Zeroizing::new(Uint::<LIMBS>::from_be_slice(&bytes));
            if !bool::from(private.is_zero()) {
                return Self::with_private(prime_hex, private);
            }
        }
    }

    fn with_private(prime_hex: &str, private: Zeroizing<Uint<LIMBS>>) -> Self {
        let prime = Uint::<LIMBS>::from_be_hex(prime_hex);
        let params =
            FixedMontyParams::new_vartime(Odd::new(prime).expect("the MODP primes are odd"));
        let base = FixedMontyForm::new(&Uint::from_u8(2), &params);
        let public = base.pow(&*private).retrieve();
        Self {
            params,
            private,
            public,
        }
    }

    /// The public key, big endian with no leading zeros.
    pub fn public(&self) -> Vec<u8> {
        let bytes = self.public.to_be_bytes();
        let start = bytes
            .iter()
            .position(|&byte| byte != 0)
            .unwrap_or(bytes.len());
        bytes[start..].to_vec()
    }

    /// The shared secret with the peer whose public key is `peer`, big
    /// endian and as long as the prime.
    pub fn shared(&self, peer: &[u8]) -> Result<Locked, DhError> {
        let width = Uint::<LIMBS>::BYTES;
        let start = peer
            .iter()
            .position(|&byte| byte != 0)
            .unwrap_or(peer.len());
        let peer = &peer[start..];
        if peer.len() > width {
            return Err(DhError::BadPeer);
        }
        let mut padded = vec![0; width];
        padded[width - peer.len()..].copy_from_slice(peer);
        let peer = Uint::<LIMBS>::from_be_slice(&padded);
        let prime = self.params.modulus().get();
        let one = Uint::<LIMBS>::ONE;
        if peer <= one || peer >= prime.wrapping_sub(&one) {
            return Err(DhError::BadPeer);
        }
        let shared = Zeroizing::new(
            FixedMontyForm::new(&peer, &self.params)
                .pow(&*self.private)
                .retrieve(),
        );
        let mut bytes = shared.to_be_bytes();
        let locked = Locked::try_from_slice(bytes.as_ref()).map_err(|_| DhError::Memory);
        bytes.as_mut().zeroize();
        locked
    }
}

/// The AES key both sides take from their shared secret: HKDF-SHA256, no
/// salt, no info.
pub fn aes_key(shared: &[u8]) -> io::Result<Locked> {
    let mut key = Locked::try_new(AES_KEY_LEN)?;
    Hkdf::<Sha256>::new(None, shared)
        .expand(&[], &mut key)
        .expect("16 bytes are within HKDF's length");
    Ok(key)
}

/// `plaintext` encrypted under `key` with a fresh IV: the IV and the
/// ciphertext.
pub fn encrypt(key: &[u8], plaintext: &[u8]) -> io::Result<([u8; IV_LEN], Vec<u8>)> {
    let iv: [u8; IV_LEN] = crypto::random();
    let padded = (plaintext.len() / 16)
        .checked_add(1)
        .and_then(|blocks| blocks.checked_mul(16))
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "plaintext length overflows"))?;
    let mut buffer = Locked::try_new(padded)?;
    buffer[..plaintext.len()].copy_from_slice(plaintext);
    let ciphertext = cbc::Encryptor::<Aes128>::new_from_slices(key, &iv)
        .expect("a 16 byte key and IV")
        .encrypt_padded::<Pkcs7>(&mut buffer, plaintext.len())
        .expect("the buffer has room for the padding")
        .to_vec();
    Ok((iv, ciphertext))
}

pub fn decrypt(key: &[u8], iv: &[u8], ciphertext: &[u8]) -> Result<Locked, BadCiphertext> {
    let decryptor =
        cbc::Decryptor::<Aes128>::new_from_slices(key, iv).map_err(|_| BadCiphertext)?;
    let mut buffer = Locked::try_from_slice(ciphertext).map_err(|_| BadCiphertext)?;
    let len = decryptor
        .decrypt_padded::<Pkcs7>(&mut buffer)
        .map_err(|_| BadCiphertext)?
        .len();
    buffer.truncate(len);
    Ok(buffer)
}

/// The group the Secret Service's dh-ietf1024 sessions use.
pub type Modp1024 = KeyPair<{ 1024 / 64 }>;
/// The group the prompter's secret exchange uses.
pub type Modp1536 = KeyPair<{ 1536 / 64 }>;

#[cfg(test)]
mod tests;
