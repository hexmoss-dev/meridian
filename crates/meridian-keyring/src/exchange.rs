//! The system prompter's secret exchange, sx-aes-1: each side sends a
//! Diffie-Hellman public key in the 1536-bit MODP group, and a password
//! goes back AES-128-CBC encrypted under the key both reach, as key file
//! text:
//!
//! ```text
//! [sx-aes-1]
//! public=<base64>
//! secret=<base64>
//! iv=<base64>
//! ```

use std::fmt::Write as _;

use crate::{
    crypto,
    dh::{self, MODP_1536, Modp1536},
    sys::Locked,
};
use base64ct::{Base64, Encoding};

const GROUP: &str = "[sx-aes-1]";
const MAX_TEXT: usize = 16 * 1024;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ExchangeError {
    #[error("the exchange is not sx-aes-1 text")]
    Malformed,
    #[error("the exchange has no public key")]
    NoPublicKey,
    #[error(transparent)]
    Peer(#[from] dh::DhError),
    #[error("nothing was received from the other side yet")]
    NotDerived,
    #[error("cannot allocate locked memory for secret")]
    Memory,
    #[error(transparent)]
    Ciphertext(#[from] dh::BadCiphertext),
}

pub struct Exchange {
    pair: Modp1536,
    key: Option<Locked>,
}

impl Default for Exchange {
    fn default() -> Self {
        Self::new()
    }
}

impl Exchange {
    pub fn new() -> Self {
        Self {
            pair: Modp1536::generate(MODP_1536),
            key: None,
        }
    }

    /// What starts the exchange: this side's public key.
    pub fn begin(&self) -> String {
        format!(
            "{GROUP}\npublic={}\n",
            Base64::encode_string(&self.pair.public())
        )
    }

    /// Takes in the other side's text: its key, and the secret it sent if
    /// it sent one.
    pub fn receive(&mut self, text: &str) -> Result<Option<Locked>, ExchangeError> {
        let fields = parse(text)?;
        let raw = |name: &str| {
            fields
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| *value)
        };
        let public = raw("public")
            .and_then(crypto::base64_decode)
            .ok_or(ExchangeError::NoPublicKey)?;
        let shared = self.pair.shared(&public)?;
        let key = self
            .key
            .insert(dh::aes_key(&shared).map_err(|_| ExchangeError::Memory)?);
        match (raw("secret"), raw("iv")) {
            (None, None) => Ok(None),
            (Some(secret), Some(iv)) => {
                let secret = crypto::base64_decode(secret).ok_or(ExchangeError::Malformed)?;
                let iv = crypto::base64_decode(iv).ok_or(ExchangeError::Malformed)?;
                Ok(Some(dh::decrypt(key, &iv, &secret)?))
            }
            _ => Err(ExchangeError::Malformed),
        }
    }

    /// The answer to send: this side's key, and `secret` encrypted.
    pub fn send(&self, secret: Option<&[u8]>) -> Result<String, ExchangeError> {
        let mut text = self.begin();
        if let Some(secret) = secret {
            let key = self.key.as_ref().ok_or(ExchangeError::NotDerived)?;
            let (iv, ciphertext) = dh::encrypt(key, secret).map_err(|_| ExchangeError::Memory)?;
            let _ = write!(
                text,
                "secret={}\niv={}\n",
                Base64::encode_string(&ciphertext),
                Base64::encode_string(&iv)
            );
        }
        Ok(text)
    }
}

fn parse(text: &str) -> Result<Vec<(&str, &str)>, ExchangeError> {
    if text.len() > MAX_TEXT {
        return Err(ExchangeError::Malformed);
    }
    let mut lines = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'));
    if lines.next() != Some(GROUP) {
        return Err(ExchangeError::Malformed);
    }
    lines
        .map(|line| {
            line.split_once('=')
                .map(|(name, value)| (name.trim(), value.trim()))
                .ok_or(ExchangeError::Malformed)
        })
        .collect()
}

#[cfg(test)]
mod tests;
