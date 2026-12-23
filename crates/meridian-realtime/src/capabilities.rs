//! Raising `CAP_SYS_NICE` from the permitted set only around the system calls
//! that need it, leaving it out of effective, inheritable, and ambient sets
//! everywhere else.

#![expect(
    unsafe_code,
    reason = "Linux capabilities are queried and changed through raw capget/capset syscalls"
)]

const LINUX_CAPABILITY_VERSION_3: u32 = 0x2008_0522;
const CAP_SYS_NICE_BIT: u32 = 1 << 23;

#[repr(C)]
struct CapHeader {
    version: u32,
    pid: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CapData {
    effective: u32,
    permitted: u32,
    inheritable: u32,
}

fn capget() -> Option<[CapData; 2]> {
    let mut header = CapHeader {
        version: LINUX_CAPABILITY_VERSION_3,
        pid: 0,
    };
    let mut data = [CapData::default(); 2];
    // SAFETY: `header` and `data` match Linux's `__user_cap_header_struct` and
    // two `__user_cap_data_struct` entries for `_LINUX_CAPABILITY_VERSION_3`.
    let rc = unsafe { libc::syscall(libc::SYS_capget, &raw mut header, data.as_mut_ptr()) };
    (rc == 0).then_some(data)
}

fn capset(data: &[CapData; 2]) -> bool {
    let header = CapHeader {
        version: LINUX_CAPABILITY_VERSION_3,
        pid: 0,
    };
    // SAFETY: `header` and `data` match Linux's V3 capability ABI and live through the syscall.
    let rc = unsafe { libc::syscall(libc::SYS_capset, &raw const header, data.as_ptr()) };
    rc == 0
}

struct SysNiceGuard {
    restore: [CapData; 2],
}

impl Drop for SysNiceGuard {
    fn drop(&mut self) {
        if !capset(&self.restore) {
            let error = std::io::Error::last_os_error();
            tracing::warn!("could not restore thread capabilities after CAP_SYS_NICE: {error}");
        }
    }
}

/// Whether the calling thread holds `CAP_SYS_NICE` in its permitted set.
pub fn has_sys_nice() -> bool {
    capget().is_some_and(|data| data[0].permitted & CAP_SYS_NICE_BIT != 0)
}

/// Runs `work` with `CAP_SYS_NICE` raised in the calling thread's effective
/// set when permitted, restoring the prior effective set before returning even
/// if `work` panics.
pub fn with_sys_nice<T>(work: impl FnOnce() -> T) -> T {
    let _guard = capget().and_then(|before| {
        if before[0].permitted & CAP_SYS_NICE_BIT == 0
            || before[0].effective & CAP_SYS_NICE_BIT != 0
        {
            return None;
        }
        let mut raised = before;
        raised[0].effective |= CAP_SYS_NICE_BIT;
        capset(&raised).then_some(SysNiceGuard { restore: before })
    });
    work()
}

#[cfg(test)]
mod tests;
