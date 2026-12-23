use std::path::Path;

use rustix::fs::XattrFlags;

/// Covers stored cgroup numeric and clamp strings (a `u64` is at most 20 ASCII
/// digits) with margin.
const MAX_VALUE_LEN: usize = 64;

/// Whether `cgroup` has an extended attribute named `name`.
pub fn has(cgroup: &Path, name: &str) -> bool {
    rustix::fs::getxattr(cgroup, name, &mut [0_u8; 0][..]).is_ok()
}

/// Reads a UTF-8 extended attribute from `cgroup`, if present and valid.
pub fn read_text(cgroup: &Path, name: &str) -> Option<String> {
    let mut buffer = [0_u8; MAX_VALUE_LEN];
    let length = rustix::fs::getxattr(cgroup, name, &mut buffer[..]).ok()?;
    std::str::from_utf8(&buffer[..length])
        .ok()
        .map(str::to_owned)
}

/// Reads a `u64` extended attribute from `cgroup`, if present and valid.
pub fn read_u64(cgroup: &Path, name: &str) -> Option<u64> {
    read_text(cgroup, name)?.parse().ok()
}

/// Stores `value` on `cgroup` under `name` only when the attribute does not
/// already exist.
///
/// # Errors
///
/// Returns the underlying `setxattr` error for failures other than `EEXIST`.
pub fn save_once(cgroup: &Path, name: &str, value: &str) -> rustix::io::Result<()> {
    match rustix::fs::setxattr(cgroup, name, value.as_bytes(), XattrFlags::CREATE) {
        Ok(()) | Err(rustix::io::Errno::EXIST) => Ok(()),
        Err(error) => Err(error),
    }
}

/// Removes `name` from `cgroup`, ignoring missing attributes or errors.
pub fn remove(cgroup: &Path, name: &str) {
    let _ = rustix::fs::removexattr(cgroup, name);
}

#[cfg(test)]
mod tests;
