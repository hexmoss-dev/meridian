use super::*;

#[test]
fn reached_within_times_out_and_terminates_unresponsive_greeter() {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = dir.path().join("greeter");
    let listener = UnixListener::bind(&socket).expect("listener binds");
    let stub = dir.path().join("silent-greeter");
    fs::write(
        &stub,
        "#!/bin/sh\n\
         printf '\"authenticated\"\\n'\n\
         read -r _start\n\
         printf '\"started\"\\n'\n\
         read -r _go\n\
         exec sleep 30\n",
    )
    .expect("stub writes");
    fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).expect("stub executable");

    let mut login = WorkerLogin::new(
        &stub,
        Seat {
            service: GREETER.to_owned(),
            class: "greeter".to_owned(),
            vt: None,
        },
    );
    login
        .authenticate(GREETER, &mut Unattended)
        .expect("stub authenticates");
    let mut session = login.open("true", Vec::new()).expect("stub opens");
    session.go().expect("stub goes");

    let started = Instant::now();
    let stream = reached_within(
        &listener,
        rustix::process::getuid().as_raw(),
        &mut session,
        Duration::from_millis(120),
    )
    .expect("reached_within returns Ok");
    assert!(stream.is_none());
    assert!(session.ended(), "unresponsive greeter was terminated");
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "reached_within hung: {:?}",
        started.elapsed()
    );
}
