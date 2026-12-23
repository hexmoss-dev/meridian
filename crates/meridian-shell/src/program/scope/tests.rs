use super::*;

#[test]
fn the_service_is_the_last_part_of_the_cgroup() {
    let shell =
        "0::/user.slice/user-1000.slice/user@1000.service/session.slice/meridian-shell.service\n";
    assert_eq!(service_of(shell), Some("meridian-shell.service"));
    let terminal = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/vte-spawn-1.scope\n";
    assert_eq!(service_of(terminal), None);
    assert_eq!(service_of("1:name=systemd:/user.slice/a.service\n"), None);
}

#[test]
fn scope_command_sets_raised_memory_limits_and_applet_slice() {
    let args = command_for(
        "meridian-applet-1-0.scope",
        "weather",
        Path::new("/tmp/applet"),
    );
    let strings: Vec<String> = args
        .into_iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert!(strings.contains(&"MemoryHigh=256M".to_owned()));
    assert!(strings.contains(&"MemoryMax=512M".to_owned()));
    assert!(strings.contains(&format!("--slice={SLICE}")));
}
