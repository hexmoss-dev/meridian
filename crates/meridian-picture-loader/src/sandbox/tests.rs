use super::{MAX_WRITTEN, enter, limit, shut_enough};

const SHUT_OFF: &str = "MERIDIAN_PICTURE_LOADER_TEST_SHUT_OFF";
const LIMITED: &str = "MERIDIAN_PICTURE_LOADER_TEST_LIMITED";

#[test]
fn a_loader_decodes_only_with_its_calls_cut() {
    assert!(shut_enough(true).is_ok());
    assert!(shut_enough(false).is_err());
}

#[test]
fn clamped_limit_respects_existing_hard_limit() {
    use rustix::process::Rlimit;

    assert_eq!(
        super::clamped_limit(
            8 << 30,
            Rlimit {
                current: Some(2 << 30),
                maximum: Some(4 << 30),
            },
        ),
        Rlimit {
            current: Some(4 << 30),
            maximum: Some(4 << 30),
        }
    );
    assert_eq!(
        super::clamped_limit(
            20,
            Rlimit {
                current: Some(60),
                maximum: Some(120),
            },
        ),
        Rlimit {
            current: Some(20),
            maximum: Some(20),
        }
    );
    assert_eq!(
        super::clamped_limit(
            20,
            Rlimit {
                current: None,
                maximum: None,
            },
        ),
        Rlimit {
            current: Some(20),
            maximum: Some(20),
        }
    );
}

#[test]
#[cfg(any(
    target_arch = "x86_64",
    target_arch = "aarch64",
    target_arch = "riscv64"
))]
#[expect(unsafe_code, reason = "asking the kernel for processes it must refuse")]
fn a_shut_off_loader_starts_threads_and_no_process() {
    if std::env::var_os(SHUT_OFF).is_none() {
        let status = std::process::Command::new(std::env::current_exe().expect("the test"))
            .args([
                "--exact",
                "sandbox::tests::a_shut_off_loader_starts_threads_and_no_process",
            ])
            .args(["--test-threads", "1", "--nocapture"])
            .env(SHUT_OFF, "1")
            .status()
            .expect("the test started again");
        assert!(status.success(), "{status}");
        return;
    }
    enter().expect("shut off");
    let four = std::thread::spawn(|| 2 + 2).join().expect("a thread");
    assert_eq!(four, 4);
    let refused = |made: libc::c_long| {
        if made == 0 {
            // SAFETY: a process that should not have been made ends at
            // once, touching nothing its parent shares.
            unsafe { libc::_exit(1) };
        }
        (made, std::io::Error::last_os_error().raw_os_error())
    };
    // SAFETY: refused, as below; a process made by mistake ends above.
    let forked = refused(unsafe { libc::fork() }.into());
    assert_eq!(forked, (-1, Some(libc::EPERM)));
    // SAFETY: a clone as fork makes it, which is refused.
    let cloned = refused(unsafe { libc::syscall(libc::SYS_clone, libc::SIGCHLD, 0, 0, 0, 0) });
    assert_eq!(cloned, (-1, Some(libc::EPERM)));
    // SAFETY: clone3 is refused before it reads its arguments.
    let cloned3 = refused(unsafe { libc::syscall(libc::SYS_clone3, 0, 0) });
    assert_eq!(cloned3, (-1, Some(libc::ENOSYS)));
}

#[test]
#[expect(unsafe_code, reason = "writing past the loader's bound on a memfd")]
fn a_limited_loader_writes_no_further_than_a_picture_takes() {
    if std::env::var_os(LIMITED).is_none() {
        let status = std::process::Command::new(std::env::current_exe().expect("the test"))
            .args([
                "--exact",
                "sandbox::tests::a_limited_loader_writes_no_further_than_a_picture_takes",
            ])
            .args(["--test-threads", "1", "--nocapture"])
            .env(LIMITED, "1")
            .status()
            .expect("the test started again");
        assert!(status.success(), "{status}");
        return;
    }
    // SAFETY: ignoring a signal touches no memory; the write past the
    // bound returns EPIPE instead of killing the process.
    unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_IGN) };
    limit().expect("limited");
    // SAFETY: the name is a C string; the descriptor is owned below.
    let fd = unsafe { libc::memfd_create(c"written".as_ptr(), libc::MFD_CLOEXEC) };
    assert!(fd >= 0, "{}", std::io::Error::last_os_error());
    let written = |at: u64| {
        let at = libc::off_t::try_from(at).expect("an offset");
        // SAFETY: one byte from a live buffer, to the memfd made above.
        let written = unsafe { libc::pwrite(fd, [1_u8].as_ptr().cast(), 1, at) };
        (written, std::io::Error::last_os_error().raw_os_error())
    };
    assert_eq!(written(MAX_WRITTEN - 1).0, 1);
    assert_eq!(written(MAX_WRITTEN), (-1, Some(libc::EFBIG)));
}

#[test]
fn mapped_limit_scales_with_ram_and_caps_at_8_gib() {
    assert_eq!(
        super::parse_mem_total("MemTotal:       8388608 kB\nMemFree: 100 kB\n"),
        Some(8 << 30)
    );
    assert_eq!(super::mapped_limit_for(Some(256 << 20)), super::MIN_MAPPED);
    assert_eq!(super::mapped_limit_for(Some(4 << 30)), 2 << 30);
    assert_eq!(super::mapped_limit_for(Some(8 << 30)), 4 << 30);
    assert_eq!(
        super::mapped_limit_for(Some(32 << 30)),
        super::MAX_MAPPED_CAP
    );
    assert_eq!(super::mapped_limit_for(None), super::MAX_MAPPED_CAP);
}
