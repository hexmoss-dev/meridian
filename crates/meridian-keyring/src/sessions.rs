//! Secret Service sessions: how a client's secrets travel over the bus,
//! in the clear or AES-encrypted under a key agreed by Diffie-Hellman.

use serde::{Deserialize, Serialize};
use zbus::{OwnedObjectPath, OwnedVariant, Type, Variant};
use zeroize::Zeroize;

use crate::{
    dh::{self, MODP_1024, Modp1024},
    sys::Locked,
};

pub const PLAIN: &str = "plain";
pub const DH_AES: &str = "dh-ietf1024-sha256-aes128-cbc-pkcs7";

pub struct Session {
    /// The client that opened it; only it may use it.
    pub sender: String,
    pub path: String,
    key: Option<Locked>,
}

/// A secret as the Secret Service sends it, `(oayays)`: the session, the
/// parameters (the AES IV), the value and its content type. The value is
/// wiped when it is dropped.
#[derive(Debug, Serialize, Deserialize, Type)]
pub struct Secret {
    pub session: OwnedObjectPath,
    pub parameters: Vec<u8>,
    pub value: Vec<u8>,
    pub content_type: String,
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.value.zeroize();
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("the algorithm {0} is not supported")]
    Algorithm(String),
    #[error("the session's input is not what {0} takes")]
    Input(&'static str),
    #[error(transparent)]
    Peer(#[from] dh::DhError),
    #[error("the secret is for another session")]
    OtherSession,
    #[error("the secret or its content type is over its bound")]
    TooLarge,
    #[error("cannot allocate locked memory for secret: {0}")]
    Memory(#[from] std::io::Error),
    #[error(transparent)]
    Ciphertext(#[from] dh::BadCiphertext),
}

/// `value` owned; the keyring's values hold no file descriptors, the only
/// values that cannot be.
pub fn owned<'a>(value: impl Into<Variant<'a>>) -> OwnedVariant {
    OwnedVariant::try_from(value.into()).expect("a value with no file descriptor is owned")
}

impl Session {
    /// Opens a plain (unencrypted) session.
    pub fn open_plain(sender: String, path: String) -> (Self, OwnedVariant) {
        (
            Self {
                sender,
                path,
                key: None,
            },
            owned(""),
        )
    }

    /// Extracts the client public key bytes from a `DH_AES` `OpenSession` input.
    pub fn dh_peer_bytes(input: &Variant<'_>) -> Result<Vec<u8>, SessionError> {
        input
            .try_clone()
            .ok()
            .and_then(|input| Vec::<u8>::try_from(input).ok())
            .ok_or(SessionError::Input(DH_AES))
    }

    /// Opens a Diffie-Hellman AES session with `peer`'s public key bytes.
    pub fn open_dh(
        sender: String,
        path: String,
        peer: &[u8],
    ) -> Result<(Self, OwnedVariant), SessionError> {
        let pair = Modp1024::generate(MODP_1024);
        let shared = pair.shared(peer)?;
        let key = dh::aes_key(&shared)?;
        Ok((
            Self {
                sender,
                path,
                key: Some(key),
            },
            owned(pair.public()),
        ))
    }

    /// Opens a session with `algorithm`, `input` being what the client's
    /// variant held; what to answer the client with goes back with it.
    pub fn open(
        sender: String,
        path: String,
        algorithm: &str,
        input: &Variant<'_>,
    ) -> Result<(Self, OwnedVariant), SessionError> {
        match algorithm {
            PLAIN => Ok(Self::open_plain(sender, path)),
            DH_AES => {
                let peer = Self::dh_peer_bytes(input)?;
                Self::open_dh(sender, path, &peer)
            }
            other => Err(SessionError::Algorithm(other.to_owned())),
        }
    }

    /// `secret` as the Secret Service sends it.
    pub fn encode(&self, secret: &[u8], content_type: &str) -> Result<Secret, SessionError> {
        let (parameters, value) = match &self.key {
            None => (Vec::new(), secret.to_vec()),
            Some(key) => {
                let (iv, ciphertext) = dh::encrypt(key, secret)?;
                (iv.to_vec(), ciphertext)
            }
        };
        Ok(Secret {
            session: OwnedObjectPath::try_from(self.path.as_str())
                .expect("session paths are valid"),
            parameters,
            value,
            content_type: content_type.to_owned(),
        })
    }

    /// The secret and content type in `encoded`, which must be for this
    /// session.
    pub fn decode(&self, encoded: &Secret) -> Result<(Locked, String), SessionError> {
        if encoded.session.as_str() != self.path {
            return Err(SessionError::OtherSession);
        }
        if encoded.content_type.len() > crate::format::MAX_STRING {
            return Err(SessionError::TooLarge);
        }
        let max_wire = if self.key.is_some() {
            crate::format::MAX_SECRET + 16
        } else {
            crate::format::MAX_SECRET
        };
        if encoded.value.len() > max_wire {
            return Err(SessionError::TooLarge);
        }
        let secret = match &self.key {
            None => Locked::try_from_slice(&encoded.value)?,
            Some(key) => {
                let plain = dh::decrypt(key, &encoded.parameters, &encoded.value)?;
                if plain.len() > crate::format::MAX_SECRET {
                    return Err(SessionError::TooLarge);
                }
                plain
            }
        };
        Ok((secret, encoded.content_type.clone()))
    }
}

#[cfg(test)]
mod tests;
