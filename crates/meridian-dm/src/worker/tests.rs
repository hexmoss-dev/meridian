use std::os::fd::AsRawFd;

use super::*;

#[test]
fn unknown_pam_error_keeps_code_in_log_but_omits_it_for_greeter() {
    let unknown = PamError::Unknown(99);
    assert_eq!(unknown.to_string(), "PAM failed with 99");
    assert_eq!(greeter_text(&unknown), "");
    assert_eq!(
        greeter_text(&PamError::Failed("Authentication failure".to_owned())),
        "Authentication failure"
    );
}

#[test]
fn configured_shell_closes_inherited_non_stdio_fds() {
    let file = tempfile::tempfile().expect("tempfile creates");
    let leaked_fd = file.as_raw_fd();
    assert!(leaked_fd >= 3, "expected fd >= 3, got {leaked_fd}");
    rustix::io::fcntl_setfd(&file, rustix::io::FdFlags::empty()).expect("clear CLOEXEC");

    let account = Account {
        uid: rustix::process::getuid().as_raw(),
        gid: rustix::process::getgid().as_raw(),
        groups: Vec::new(),
        home: "/tmp".to_owned(),
        shell: "/bin/false".to_owned(),
    };
    let script = format!(
        "/bin/sh -c 'readlink /proc/$$/fd/0; if [ -e /proc/$$/fd/{leaked_fd} ]; then echo LEAKED; else echo CLOSED; fi'"
    );
    let (mut command, controlling) =
        configure_shell(&account, &script, Vec::new(), None).expect("configure_shell");
    assert!(!controlling);
    command.stdout(Stdio::piped());
    let output = command.output().expect("spawn configured shell");
    drop(file);
    assert!(output.status.success(), "child status: {}", output.status);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines, vec!["/dev/null", "CLOSED"]);
}

#[test]
#[expect(unsafe_code, reason = "tests null pointer handling in passwd_strings")]
fn passwd_strings_rejects_null_pointers() {
    // SAFETY: null pointers are handled explicitly; c-strings are valid NUL-terminated literals.
    unsafe {
        assert!(passwd_strings(std::ptr::null(), c"/bin/sh".as_ptr()).is_none());
        assert!(passwd_strings(c"/home/ada".as_ptr(), std::ptr::null()).is_none());
        assert_eq!(
            passwd_strings(c"/home/ada".as_ptr(), c"/bin/sh".as_ptr()),
            Some(("/home/ada".to_owned(), "/bin/sh".to_owned()))
        );
    }
}
