use super::*;

#[test]
fn gecos_expands_ampersand_and_stops_at_comma() {
    assert_eq!(gecos_name("Ada Lovelace,Room 1,,", "ada"), "Ada Lovelace");
    assert_eq!(gecos_name("& Lovelace,123", "ada"), "Ada Lovelace");
    assert_eq!(gecos_name(",,,", "ada"), "");
}

#[test]
fn os_release_parses_quoted_and_escaped_values() {
    let sample = "\
# comment
NAME=\"Example Linux\"
PRETTY_NAME=\"Example \\\"Test\\\" 42\"
LOGO=example-logo
SINGLE='kept\\literal'
NAME=\"Overridden\"
";
    assert_eq!(
        parse_os_release(sample, "PRETTY_NAME").as_deref(),
        Some("Example \"Test\" 42")
    );
    assert_eq!(
        parse_os_release(sample, "LOGO").as_deref(),
        Some("example-logo")
    );
    assert_eq!(
        parse_os_release(sample, "SINGLE").as_deref(),
        Some("kept\\literal")
    );
    assert_eq!(
        parse_os_release(sample, "NAME").as_deref(),
        Some("Overridden")
    );
    assert_eq!(parse_os_release(sample, "MISSING"), None);
}

#[test]
fn host_and_user_names_are_non_empty() {
    assert_ne!(host_name(), "");
    assert_ne!(user_name(), "");
    assert_ne!(real_name(), "");
    let uid = rustix::process::getuid().as_raw();
    let account = account_of(uid).expect("current uid exists in passwd");
    assert_ne!(account.login, "");
}

#[test]
fn local_ipv4_addresses_filters_loopback_and_link_local() {
    let addresses = local_ipv4_addresses().expect("getifaddrs succeeds");
    for (name, ip) in addresses {
        assert_ne!(name, "");
        assert!(!ip.is_loopback());
        assert!(!ip.is_link_local());
        assert!(!is_virtual_interface(&name));
    }
}

#[test]
fn is_virtual_interface_filters_container_and_vm_bridges() {
    for virtual_name in [
        "incusbr0",
        "lxdbr0",
        "lxcbr0",
        "docker0",
        "br-a1b2c3d4",
        "virbr0",
        "veth9f8e7d",
        "podman0",
        "cni0",
        "cni-podman0",
    ] {
        assert!(
            is_virtual_interface(virtual_name),
            "{virtual_name} should be classified as a virtual interface"
        );
    }
    for physical_name in ["eth0", "enp5s0", "wlan0", "wlp3s0", "br0", "bond0"] {
        assert!(
            !is_virtual_interface(physical_name),
            "{physical_name} should not be classified as a virtual interface"
        );
    }
}

#[test]
fn unit_escape_encodes_disallowed_bytes() {
    assert_eq!(unit_escape("org.example.App-1"), "org.example.App\\x2d1");
    assert_eq!(unit_escape("plain_name:2"), "plain_name:2");
}

#[test]
fn scope_args_and_unit_names_are_unique_and_well_formed() {
    let first = next_scope_unit("app-meridian-demo");
    let second = next_scope_unit("app-meridian-demo");
    assert_ne!(first, second);
    assert!(first.starts_with("app-meridian-demo-"));
    assert!(first.strip_suffix(".scope").is_some());
    let args = scope_args(&first, "app.slice", Some("Demo"));
    assert_eq!(
        args,
        vec![
            OsString::from("--user"),
            OsString::from("--scope"),
            OsString::from("--quiet"),
            OsString::from("--collect"),
            OsString::from(format!("--unit={first}")),
            OsString::from("--slice=app.slice"),
            OsString::from("--description=Demo"),
            OsString::from("--"),
        ]
    );
}

fn parse_xdp_scope_app_id(unit: &str) -> Option<&str> {
    // Mirrors xdg-desktop-portal's ^app-(?:[[:alnum:]]+\-)?(.+?)(?:\-[[:alnum:]]*)\.scope$.
    let body = unit.strip_prefix("app-")?.strip_suffix(".scope")?;
    let (before_random, random) = body.rsplit_once('-')?;
    if !random.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return None;
    }
    if let Some((launcher, app_id)) = before_random.split_once('-')
        && !launcher.is_empty()
        && launcher.bytes().all(|byte| byte.is_ascii_alphanumeric())
    {
        return (!app_id.is_empty()).then_some(app_id);
    }
    (!before_random.is_empty()).then_some(before_random)
}

#[test]
fn next_scope_unit_uses_single_alphanumeric_random_suffix_for_portal_app_id() {
    for raw_id in ["org.hexmoss.Pulse", "org.example.My-App"] {
        let escaped = unit_escape(raw_id);
        let prefix = format!("app-meridian-{escaped}");
        let unit = next_scope_unit(&prefix);
        assert!(unit.starts_with(&format!("{prefix}-")));
        assert_eq!(
            parse_xdp_scope_app_id(&unit),
            Some(escaped.as_str()),
            "portal scope parser must recover {escaped} from {unit}"
        );
    }
}

#[test]
fn find_binary_falls_back_to_installed_directory() {
    let dir = tempfile::tempdir().unwrap();
    let helper = dir.path().join("meridian-helper-probe");
    std::fs::write(&helper, b"").unwrap();
    assert_eq!(
        find_binary("meridian-helper-probe", dir.path().to_str().unwrap()),
        Some(helper)
    );
    assert_eq!(
        find_binary("meridian-missing-probe", dir.path().to_str().unwrap()),
        None
    );
    let first = dir.path().join("libexec");
    let second = dir.path().join("lib-meridian");
    fs::create_dir_all(&first).unwrap();
    fs::create_dir_all(&second).unwrap();
    let in_second = second.join("meridian-helper-alt");
    fs::write(&in_second, b"").unwrap();
    assert_eq!(
        find_binary_in("meridian-helper-alt", &[first.as_path(), second.as_path()]),
        Some(in_second)
    );

    let euid = rustix::process::geteuid().as_raw();
    fs::set_permissions(&first, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(is_trusted_dir(&first, euid));
    fs::set_permissions(&first, fs::Permissions::from_mode(0o777)).unwrap();
    assert!(!is_trusted_dir(&first, euid));
    fs::set_permissions(&first, fs::Permissions::from_mode(0o755)).unwrap();

    let sibling = dir.path().join("sibling");
    let primary = dir.path().join("primary-libexec");
    let usr_lib = dir.path().join("usr-lib");
    let usr_lib_meridian = dir.path().join("usr-lib-meridian");
    for folder in [&sibling, &primary, &usr_lib, &usr_lib_meridian] {
        fs::create_dir_all(folder).unwrap();
    }
    let dirs = [
        sibling.as_path(),
        primary.as_path(),
        usr_lib.as_path(),
        usr_lib_meridian.as_path(),
    ];

    let in_meridian = usr_lib_meridian.join("meridian-keyboard");
    fs::write(&in_meridian, b"").unwrap();
    assert_eq!(
        find_binary_in("meridian-keyboard", &dirs),
        Some(in_meridian)
    );

    let in_usr_lib = usr_lib.join("meridian-keyboard");
    fs::write(&in_usr_lib, b"").unwrap();
    assert_eq!(find_binary_in("meridian-keyboard", &dirs), Some(in_usr_lib));

    let in_sibling = sibling.join("meridian-keyboard");
    fs::write(&in_sibling, b"").unwrap();
    assert_eq!(find_binary_in("meridian-keyboard", &dirs), Some(in_sibling));
}

#[expect(
    unsafe_code,
    reason = "spawns a test child with descriptors duplicated onto 3.. like socket activation"
)]
fn run_activation_child(
    test_name: &str,
    mode: &str,
    fds: &[std::os::fd::RawFd],
    fd_names: Option<&str>,
) {
    use std::os::unix::process::CommandExt;

    let mut raw: Vec<libc::c_int> = fds.to_vec();
    let above = 3 + i32::try_from(raw.len()).expect("small fd count");
    let mut command = std::process::Command::new(std::env::current_exe().expect("test binary"));
    command
        .args(["--exact", test_name, "--test-threads", "1", "--nocapture"])
        .env("MERIDIAN_TEST_ACTIVATION_CHILD", mode)
        .env("LISTEN_FDS", raw.len().to_string());
    if let Some(names) = fd_names {
        command.env("LISTEN_FDNAMES", names);
    } else {
        command.env_remove("LISTEN_FDNAMES");
    }
    // SAFETY: only async-signal-safe fcntl and dup2 run between fork and
    // exec on descriptors kept open in the parent until spawn returns.
    unsafe {
        command.pre_exec(move || {
            for fd in &mut raw {
                *fd = libc::fcntl(*fd, libc::F_DUPFD_CLOEXEC, above);
                if *fd < 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            for (index, &fd) in raw.iter().enumerate() {
                let target = 3 + i32::try_from(index).expect("small index");
                if libc::dup2(fd, target) < 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    let status = command.status().expect("child test process");
    assert!(
        status.success(),
        "child test {test_name} ({mode}) failed: {status}"
    );
}

#[expect(
    unsafe_code,
    reason = "sets LISTEN_PID in a single-threaded child test process"
)]
fn set_listen_pid_self() {
    // SAFETY: called only in a `--test-threads 1` child process before
    // spawning any threads.
    unsafe { std::env::set_var("LISTEN_PID", std::process::id().to_string()) };
}

#[test]
#[expect(
    unsafe_code,
    reason = "inspects FD_CLOEXEC on an inherited test descriptor"
)]
fn activated_unix_listener_claims_once_and_marks_extras_cloexec() {
    use std::os::{
        fd::{AsFd, AsRawFd, BorrowedFd},
        unix::net::UnixStream,
    };

    let test_name = "system::tests::activated_unix_listener_claims_once_and_marks_extras_cloexec";
    if std::env::var("MERIDIAN_TEST_ACTIVATION_CHILD").as_deref() != Ok("claim") {
        let dir = tempfile::tempdir().unwrap();
        let sock_path = dir.path().join("first.sock");
        let first = UnixListener::bind(&sock_path).unwrap();
        let extra = fs::File::open("/dev/null").unwrap();
        run_activation_child(
            test_name,
            "claim",
            &[first.as_raw_fd(), extra.as_raw_fd()],
            None,
        );
        return;
    }
    set_listen_pid_self();
    let first = activated_unix_listener().expect("first call claims listening fd 3");
    let flags = rustix::io::fcntl_getfd(first.as_fd()).unwrap();
    assert!(
        flags.contains(rustix::io::FdFlags::CLOEXEC),
        "claimed listener must have FD_CLOEXEC"
    );
    // SAFETY: fd 4 was inherited from parent; inspect its FD_CLOEXEC flag.
    let extra_flags = rustix::io::fcntl_getfd(unsafe { BorrowedFd::borrow_raw(4) }).unwrap();
    assert!(
        extra_flags.contains(rustix::io::FdFlags::CLOEXEC),
        "extra inherited fd 4 must have FD_CLOEXEC"
    );
    assert!(
        activated_unix_listener().is_none(),
        "second call must not double-adopt fd 3"
    );
    let addr = first.local_addr().unwrap();
    let path = addr.as_pathname().expect("bound pathname");
    let _client = UnixStream::connect(path).expect("first listener stays open");
    let _accepted = first.accept().expect("accepts on first listener");
}

#[test]
fn activated_unix_listener_rejects_non_socket_and_non_listening_sockets() {
    use std::os::{
        fd::AsRawFd,
        unix::net::{UnixDatagram, UnixStream},
    };

    let test_name =
        "system::tests::activated_unix_listener_rejects_non_socket_and_non_listening_sockets";
    if let Ok("file" | "connected" | "dgram") =
        std::env::var("MERIDIAN_TEST_ACTIVATION_CHILD").as_deref()
    {
        set_listen_pid_self();
        assert!(
            activated_unix_listener().is_none(),
            "invalid fd 3 must be rejected"
        );
    } else {
        let file = fs::File::open("/dev/null").unwrap();
        run_activation_child(test_name, "file", &[file.as_raw_fd()], None);

        let (a, _b) = UnixStream::pair().unwrap();
        run_activation_child(test_name, "connected", &[a.as_raw_fd()], None);

        let dgram = UnixDatagram::unbound().unwrap();
        run_activation_child(test_name, "dgram", &[dgram.as_raw_fd()], None);
    }
}

#[test]
fn listen_unix_sets_mode_and_replaces_stale_socket_and_symlink() {
    use std::os::unix::{fs::symlink, net::UnixStream};

    let dir = tempfile::tempdir().unwrap();

    let restricted = dir.path().join("restricted.sock");
    let (listener, activated) = listen_unix(&restricted, 0o600).unwrap();
    assert!(!activated);
    assert_eq!(
        fs::symlink_metadata(&restricted)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    let _client = UnixStream::connect(&restricted).unwrap();
    let _ = listener.accept().unwrap();
    drop(listener);

    let (replaced, _) = listen_unix(&restricted, 0o666).unwrap();
    assert_eq!(
        fs::symlink_metadata(&restricted)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o666
    );
    let _client = UnixStream::connect(&restricted).unwrap();
    let _ = replaced.accept().unwrap();

    let decoy = dir.path().join("decoy");
    fs::write(&decoy, b"keep").unwrap();
    fs::set_permissions(&decoy, fs::Permissions::from_mode(0o600)).unwrap();
    let link = dir.path().join("link.sock");
    symlink(&decoy, &link).unwrap();
    let (bound, _) = listen_unix(&link, 0o666).unwrap();
    assert_eq!(
        fs::symlink_metadata(&decoy).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let _client = UnixStream::connect(&link).unwrap();
    let _ = bound.accept().unwrap();

    // Exercise the long-path fallback when the temporary sibling exceeds sun_path.
    let mut long_dir = dir.path().to_path_buf();
    while long_dir.as_os_str().len() + 9 < MAX_UNIX_PATH - 2 {
        long_dir.push("abcdefgh");
    }
    let pad = (MAX_UNIX_PATH - 3).saturating_sub(long_dir.as_os_str().len());
    if pad > 1 {
        long_dir.push("a".repeat(pad - 1));
    }
    let long_sock = long_dir.join("s");
    let (long_listener, _) = listen_unix(&long_sock, 0o600).unwrap();
    assert_eq!(
        fs::symlink_metadata(&long_sock)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    let _client = UnixStream::connect(&long_sock).unwrap();
    let _ = long_listener.accept().unwrap();
}

#[test]
#[expect(
    unsafe_code,
    reason = "closes a gap descriptor and sets LISTEN_FDS inside a single-threaded child"
)]
fn activated_unix_listeners_claims_named_sockets_across_closed_gap() {
    use std::os::fd::{AsFd, AsRawFd};

    let test_name =
        "system::tests::activated_unix_listeners_claims_named_sockets_across_closed_gap";
    if std::env::var("MERIDIAN_TEST_ACTIVATION_CHILD").as_deref() != Ok("gap") {
        let dir = tempfile::tempdir().unwrap();
        let control = UnixListener::bind(dir.path().join("control.sock")).unwrap();
        let gap = UnixListener::bind(dir.path().join("gap.sock")).unwrap();
        let ssh = UnixListener::bind(dir.path().join("ssh.sock")).unwrap();
        run_activation_child(
            test_name,
            "gap",
            &[control.as_raw_fd(), gap.as_raw_fd(), ssh.as_raw_fd()],
            Some("control:gap:ssh"),
        );
        return;
    }
    set_listen_pid_self();
    // SAFETY: fd 4 was duplicated exclusively for this isolated child process.
    unsafe { libc::close(4) };
    let claimed = activated_unix_listeners();
    assert_eq!(claimed.len(), 2);
    assert_eq!(claimed[0].0, "control");
    assert_eq!(claimed[1].0, "ssh");
    for (_, listener) in &claimed {
        let flags = rustix::io::fcntl_getfd(listener.as_fd()).unwrap();
        assert!(flags.contains(rustix::io::FdFlags::CLOEXEC));
    }
    assert!(activated_unix_listeners().is_empty());
}

#[test]
#[expect(
    unsafe_code,
    reason = "inspects extra listening descriptor and overrides env in a single-threaded child"
)]
fn activated_unix_listener_keeps_extra_listener_open_and_rejects_oversized_count() {
    use std::os::fd::{AsFd, AsRawFd, BorrowedFd};

    let test_name = "system::tests::activated_unix_listener_keeps_extra_listener_open_and_rejects_oversized_count";
    if std::env::var("MERIDIAN_TEST_ACTIVATION_CHILD").as_deref() != Ok("extra") {
        let dir = tempfile::tempdir().unwrap();
        let first = UnixListener::bind(dir.path().join("first.sock")).unwrap();
        let second_path = dir.path().join("second.sock");
        let second = UnixListener::bind(&second_path).unwrap();
        run_activation_child(
            test_name,
            "extra",
            &[first.as_raw_fd(), second.as_raw_fd()],
            None,
        );
        return;
    }
    set_listen_pid_self();
    // SAFETY: runs in a `--test-threads 1` child process.
    unsafe { std::env::set_var("LISTEN_FDS", (MAX_ACTIVATED_FDS + 1).to_string()) };
    assert!(activated_unix_listener().is_none());
    // SAFETY: runs in a `--test-threads 1` child process.
    unsafe { std::env::set_var("LISTEN_FDS", "2") };
    let first = activated_unix_listener().expect("valid count after rejection claims fd 3");
    assert!(
        rustix::io::fcntl_getfd(first.as_fd())
            .unwrap()
            .contains(rustix::io::FdFlags::CLOEXEC)
    );
    // SAFETY: fd 4 was inherited from parent and remains unclaimed by activated_unix_listener.
    let extra = unsafe { BorrowedFd::borrow_raw(4) };
    let extra_flags = rustix::io::fcntl_getfd(extra).unwrap();
    assert!(extra_flags.contains(rustix::io::FdFlags::CLOEXEC));
    assert!(is_listening_unix_stream(extra));
}

#[test]
fn bind_unix_atomic_retries_collisions_and_falls_back_on_length_rollover() {
    let dir = tempfile::tempdir().unwrap();
    let occupied = dir.path().join("taken.sock");
    fs::write(&occupied, b"").unwrap();
    let retry = dir.path().join("free.sock");
    let target = dir.path().join("service.sock");
    let mut candidates = [occupied.clone(), retry].into_iter();
    let _listener = bind_unix_atomic_with(&target, 0o600, || candidates.next().unwrap()).unwrap();
    assert_eq!(
        fs::symlink_metadata(&target).unwrap().permissions().mode() & 0o777,
        0o600
    );

    let rollover_target = dir.path().join("rollover.sock");
    let overlong = dir.path().join("x".repeat(MAX_UNIX_PATH + 1));
    let mut rollover = [occupied, overlong].into_iter();
    let _fallback =
        bind_unix_atomic_with(&rollover_target, 0o600, || rollover.next().unwrap()).unwrap();
    assert_eq!(
        fs::symlink_metadata(&rollover_target)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
}
