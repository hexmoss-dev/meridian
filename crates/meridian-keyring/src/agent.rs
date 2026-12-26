//! The ssh agent protocol, as far as the proxy reads it: messages framed by
//! a u32 big-endian length, the identities list and the key a sign request
//! names. Everything else goes through unread.

use std::io::{self, Read, Write};

use base64ct::{Base64, Encoding};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::crypto;

pub const FAILURE: u8 = 5;
pub const REQUEST_IDENTITIES: u8 = 11;
pub const IDENTITIES_ANSWER: u8 = 12;
pub const SIGN_REQUEST: u8 = 13;
pub const REMOVE_IDENTITY: u8 = 18;
pub const SUCCESS: u8 = 6;

/// As OpenSSH's own agent bounds a message.
pub const MAX_MESSAGE: usize = 256 * 1024;
const MAX_IDENTITIES: u32 = 4096;

/// A key the agent offers: its public blob and comment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub blob: Vec<u8>,
    pub comment: Vec<u8>,
}

/// The next message, its type byte first; none when the other side closed
/// between messages. Private keys pass through here, so it is zeroed.
pub fn read_message(stream: &mut impl Read) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    let mut length = [0; 4];
    match stream.read_exact(&mut length) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error),
    }
    let length = u32::from_be_bytes(length) as usize;
    if length == 0 || length > MAX_MESSAGE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("an agent message of {length} bytes"),
        ));
    }
    let mut message = Zeroizing::new(vec![0; length]);
    stream.read_exact(&mut message)?;
    Ok(Some(message))
}

pub fn write_message(stream: &mut impl Write, message: &[u8]) -> io::Result<()> {
    let length = u32::try_from(message.len())
        .ok()
        .filter(|&length| length as usize <= MAX_MESSAGE)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "an agent message too long"))?;
    let mut framed = Zeroizing::new(Vec::with_capacity(4 + message.len()));
    framed.extend_from_slice(&length.to_be_bytes());
    framed.extend_from_slice(message);
    stream.write_all(&framed)
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn u32(&mut self) -> Option<u32> {
        let (head, rest) = self.0.split_first_chunk::<4>()?;
        self.0 = rest;
        Some(u32::from_be_bytes(*head))
    }

    fn string(&mut self) -> Option<&'a [u8]> {
        let length = self.u32()? as usize;
        if length > self.0.len() {
            return None;
        }
        let (string, rest) = self.0.split_at(length);
        self.0 = rest;
        Some(string)
    }
}

fn put_string(bytes: &mut Vec<u8>, string: &[u8]) {
    bytes.extend_from_slice(&(string.len() as u32).to_be_bytes());
    bytes.extend_from_slice(string);
}

/// The identities in an identities answer.
pub fn parse_identities(message: &[u8]) -> Option<Vec<Identity>> {
    let (&IDENTITIES_ANSWER, rest) = message.split_first()? else {
        return None;
    };
    let mut reader = Reader(rest);
    let count = reader.u32()?;
    if count > MAX_IDENTITIES {
        return None;
    }
    let identities = (0..count)
        .map(|_| {
            Some(Identity {
                blob: reader.string()?.to_vec(),
                comment: reader.string()?.to_vec(),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    reader.0.is_empty().then_some(identities)
}

fn identity_wire_len(identity: &Identity) -> usize {
    8usize
        .saturating_add(identity.blob.len())
        .saturating_add(identity.comment.len())
}

/// Appends distinct identities from `extra` that fit within `MAX_MESSAGE`.
pub fn merge_identities(
    mut identities: Vec<Identity>,
    extra: impl IntoIterator<Item = Identity>,
) -> Vec<Identity> {
    let mut size = 5usize.saturating_add(
        identities
            .iter()
            .map(identity_wire_len)
            .fold(0usize, usize::saturating_add),
    );
    for candidate in extra {
        if identities.len() >= MAX_IDENTITIES as usize {
            break;
        }
        if identities.iter().any(|held| held.blob == candidate.blob) {
            continue;
        }
        let next = size.saturating_add(identity_wire_len(&candidate));
        if next > MAX_MESSAGE {
            continue;
        }
        size = next;
        identities.push(candidate);
    }
    identities
}

pub fn identities_answer(identities: &[Identity]) -> Vec<u8> {
    let mut message = vec![IDENTITIES_ANSWER];
    message.extend_from_slice(&(identities.len() as u32).to_be_bytes());
    for identity in identities {
        put_string(&mut message, &identity.blob);
        put_string(&mut message, &identity.comment);
    }
    message
}

/// The public blob of the key a sign request asks to sign with.
pub fn signing_key(message: &[u8]) -> Option<&[u8]> {
    let (&SIGN_REQUEST, rest) = message.split_first()? else {
        return None;
    };
    Reader(rest).string()
}

/// Asks the agent to let go of the key with this public blob.
pub fn remove_identity(blob: &[u8]) -> Vec<u8> {
    let mut message = vec![REMOVE_IDENTITY];
    put_string(&mut message, blob);
    message
}

/// The key in a `.pub` file: its type, the base64 blob, a comment.
pub fn parse_public_key(text: &str) -> Option<Identity> {
    let mut fields = text.trim().splitn(3, char::is_whitespace);
    let kind = fields.next()?;
    let blob = crypto::base64_decode(fields.next()?)?;
    let comment = fields.next().unwrap_or_default().trim();
    // The blob begins with its own type: anything else is not a key.
    (Reader(&blob).string()? == kind.as_bytes()).then(|| Identity {
        comment: comment.as_bytes().to_vec(),
        blob,
    })
}

/// The key's fingerprint as ssh-keygen shows it.
pub fn fingerprint(blob: &[u8]) -> String {
    let digest = Base64::encode_string(&Sha256::digest(blob));
    format!("SHA256:{}", digest.trim_end_matches('='))
}

#[cfg(test)]
mod tests;
