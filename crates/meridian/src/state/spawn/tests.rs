use std::{
    ffi::OsString,
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    time::{Duration, Instant},
};

use super::*;

fn write_executable(path: &Path, body: &str) {
    fs::write(path, body).expect("script written");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("executable mode");
}

fn base_env(root: &Path) -> Vec<(OsString, OsString)> {
    vec![
        ("TERMINAL".into(), "".into()),
        ("HOME".into(), root.as_os_str().to_owned()),
        ("PATH".into(), root.join("bin").into_os_string()),
        (
            "XDG_CONFIG_HOME".into(),
            root.join("config").into_os_string(),
        ),
        (
            "XDG_CONFIG_DIRS".into(),
            root.join("etc-xdg").into_os_string(),
        ),
        ("XDG_DATA_HOME".into(), root.join("data").into_os_string()),
        (
            "XDG_DATA_DIRS".into(),
            root.join("system-data").into_os_string(),
        ),
        ("XDG_CURRENT_DESKTOP".into(), "Meridian".into()),
        (
            "DBUS_SESSION_BUS_ADDRESS".into(),
            "unix:path=/nonexistent".into(),
        ),
    ]
}

#[test]
fn launch_terminal_runs_preferred_entry_without_xdg_terminal_exec() {
    let root = tempfile::tempdir().expect("tempdir");
    let bin = root.path().join("bin");
    let config = root.path().join("config");
    let apps = root.path().join("data/applications");
    let marker = root.path().join("launched.txt");
    fs::create_dir_all(&bin).expect("bin dir");
    fs::create_dir_all(&config).expect("config dir");
    fs::create_dir_all(&apps).expect("apps dir");

    write_executable(
        &bin.join("foot"),
        &format!("#!/bin/sh\nprintf 'foot\\n' > '{}'\n", marker.display()),
    );
    write_executable(
        &bin.join("chosen-term"),
        &format!(
            "#!/bin/sh\nprintf 'chosen:%s\\n' \"$*\" > '{}'\n",
            marker.display()
        ),
    );

    fs::write(
        apps.join("foot.desktop"),
        "[Desktop Entry]\nType=Application\nName=Foot\nExec=foot\n\
             Categories=System;TerminalEmulator;\n",
    )
    .expect("foot entry");
    fs::write(
        apps.join("org.example.Chosen.desktop"),
        "[Desktop Entry]\nType=Application\nName=Chosen\nExec=chosen-term --ready\n\
             Categories=System;TerminalEmulator;\n",
    )
    .expect("chosen entry");
    fs::write(
        config.join("xdg-terminals.list"),
        "org.example.Chosen.desktop\n",
    )
    .expect("terminals list");

    let env = base_env(root.path());
    launch_terminal(None, &env);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !marker.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        fs::read_to_string(&marker).expect("marker written"),
        "chosen:--ready\n"
    );
}

#[test]
fn resolve_terminal_honors_lists_exclusions_missing_binaries_and_fallbacks() {
    let root = tempfile::tempdir().expect("tempdir");
    let bin = root.path().join("bin");
    let config = root.path().join("config");
    let system_lists = root.path().join("system-data/xdg-terminal-exec");
    let system_apps = root.path().join("system-data/applications");
    fs::create_dir_all(&bin).expect("bin dir");
    fs::create_dir_all(&config).expect("config dir");
    fs::create_dir_all(&system_lists).expect("system lists dir");
    fs::create_dir_all(&system_apps).expect("system apps dir");

    write_executable(&bin.join("caret"), "#!/bin/sh\n");
    write_executable(&bin.join("foot"), "#!/bin/sh\n");

    fs::write(
        system_apps.join("org.hexmoss.Caret.desktop"),
        "[Desktop Entry]\nType=Application\nName=Caret\nExec=caret\n\
             Categories=System;TerminalEmulator;\n",
    )
    .expect("caret entry");
    fs::write(
        system_apps.join("foot.desktop"),
        "[Desktop Entry]\nType=Application\nName=Foot\nExec=foot\n\
             Categories=System;TerminalEmulator;\n",
    )
    .expect("foot entry");
    fs::write(
        system_apps.join("missing.desktop"),
        "[Desktop Entry]\nType=Application\nName=Missing\nExec=missing-binary\n\
             Categories=System;TerminalEmulator;\n",
    )
    .expect("missing entry");
    fs::write(
        system_lists.join("meridian-xdg-terminals.list"),
        "org.hexmoss.Caret.desktop\n",
    )
    .expect("shipped list");

    let env = base_env(root.path());
    assert_eq!(
        resolve_terminal(&env),
        Some(TerminalLaunch::Commands {
            id: "org.hexmoss.Caret".to_owned(),
            description: Some("Caret".to_owned()),
            commands: vec![vec!["caret".to_owned()]],
        })
    );

    // User list skips broken missing.desktop and excludes Caret, falling back to Foot.
    fs::write(
        config.join("xdg-terminals.list"),
        "missing.desktop\n-org.hexmoss.Caret.desktop\n",
    )
    .expect("user exclusion list");
    assert_eq!(
        resolve_terminal(&env),
        Some(TerminalLaunch::Commands {
            id: "foot".to_owned(),
            description: Some("Foot".to_owned()),
            commands: vec![vec!["foot".to_owned()]],
        })
    );

    // Excluding every installed desktop entry falls through to PATH program fallback.
    fs::write(
        config.join("xdg-terminals.list"),
        "-org.hexmoss.Caret.desktop\n-foot.desktop\n",
    )
    .expect("exclude all desktop entries");
    assert_eq!(
        resolve_terminal(&env),
        Some(TerminalLaunch::Commands {
            id: "caret".to_owned(),
            description: None,
            commands: vec![vec![bin.join("caret").display().to_string()]],
        })
    );

    // Without any desktop entries at all, PATH program fallback finds caret then foot.
    fs::remove_dir_all(&system_apps).expect("remove desktop entries");
    fs::remove_file(config.join("xdg-terminals.list")).expect("remove user list");
    assert_eq!(
        resolve_terminal(&env),
        Some(TerminalLaunch::Commands {
            id: "caret".to_owned(),
            description: None,
            commands: vec![vec![bin.join("caret").display().to_string()]],
        })
    );

    fs::remove_file(bin.join("caret")).expect("remove caret");
    fs::remove_file(bin.join("foot")).expect("remove foot");
    assert_eq!(resolve_terminal(&env), None);
}

#[test]
fn launch_terminal_honors_terminal_environment_override() {
    let root = tempfile::tempdir().expect("tempdir");
    let bin = root.path().join("bin");
    let marker = root.path().join("env-launched.txt");
    fs::create_dir_all(&bin).expect("bin dir");
    write_executable(
        &bin.join("env-term"),
        &format!(
            "#!/bin/sh\nprintf 'env:%s\\n' \"$*\" > '{}'\n",
            marker.display()
        ),
    );

    let mut env = base_env(root.path());
    env.push(("TERMINAL".into(), "env-term --override".into()));
    launch_terminal(None, &env);

    let deadline = Instant::now() + Duration::from_secs(5);
    while !marker.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        fs::read_to_string(&marker).expect("marker written"),
        "env:--override\n"
    );
}
