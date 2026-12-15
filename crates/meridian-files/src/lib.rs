//! Files on the user's side: following changes to them, the trash and
//! thumbnails as the freedesktop specifications have them, and the
//! user's folders.

use std::{ffi::OsString, os::unix::ffi::OsStringExt as _, path::PathBuf};

pub mod size;
pub mod thumbnail;
pub mod trash;
pub mod user;
pub mod watch;
pub mod write;

pub use watch::Watch;
pub use write::{Mode, WriteOptions, copy_whole, write_whole};

/// Decodes `%XX` byte escapes in a URI or `.trashinfo` path, returning `None`
/// if the result contains an embedded NUL byte (`%00` or raw `\0`).
#[must_use]
pub fn percent_decode_path(encoded: &str) -> Option<PathBuf> {
    let mut decoded = Vec::with_capacity(encoded.len());
    let mut rest = encoded.as_bytes();
    while let Some((&first, after)) = rest.split_first() {
        let escaped = (first == b'%')
            .then(|| after.get(..2))
            .flatten()
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        let byte = if let Some(byte) = escaped {
            rest = &after[2..];
            byte
        } else {
            rest = after;
            first
        };
        if byte == 0 {
            return None;
        }
        decoded.push(byte);
    }
    Some(PathBuf::from(OsString::from_vec(decoded)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_decode_path_decodes_hex_and_rejects_nul() {
        assert_eq!(
            percent_decode_path("/tmp/hello%20world%25.txt"),
            Some(PathBuf::from("/tmp/hello world%.txt"))
        );
        assert_eq!(
            percent_decode_path("/tmp/invalid%ZZescape"),
            Some(PathBuf::from("/tmp/invalid%ZZescape"))
        );
        assert_eq!(percent_decode_path("/tmp/bad%00path"), None);
        assert_eq!(percent_decode_path("/tmp/raw\0path"), None);
    }
}
