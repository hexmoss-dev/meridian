use zbus::{ObjectPath, Str};

use super::*;

#[test]
fn text_for_a_body_shows_as_written() {
    assert_eq!(
        markup_escaped(r#"<a href="x">Tom & 'Jerry'</a>"#),
        "&lt;a href=&quot;x&quot;&gt;Tom &amp; &#39;Jerry&#39;&lt;/a&gt;"
    );
}

fn told(values: Vec<(&str, Variant<'static>)>) -> Properties {
    values
        .into_iter()
        .map(|(key, value)| (key.to_owned(), OwnedVariant::try_from(value).unwrap()))
        .collect()
}

#[test]
fn properties_are_read_as_the_types_they_are() {
    let properties = told(vec![
        ("State", Variant::from(100_u32)),
        ("Strength", Variant::from(70_u8)),
        ("Name", Variant::from(Str::from("wired"))),
        ("Ssid", Variant::from(b"home".to_vec())),
        (
            "Devices",
            Variant::from(vec![ObjectPath::from_static_str_unchecked("/d/1")]),
        ),
        (
            "Active",
            Variant::from(ObjectPath::from_static_str_unchecked("/a/2")),
        ),
        ("Pairs", Variant::from(vec![(4_u32, 8_u32)])),
        ("Signal", Variant::from((64_u32, true))),
        ("Retries", Variant::from(HashMap::from([(2_u32, 3_u32)]))),
    ]);
    assert_eq!(get::<u32>(&properties, "State"), Some(100));
    assert_eq!(get::<u8>(&properties, "Strength"), Some(70));
    assert_eq!(get::<String>(&properties, "Name").as_deref(), Some("wired"));
    assert_eq!(get::<Vec<u8>>(&properties, "Ssid"), Some(b"home".to_vec()));
    assert_eq!(paths_of(&properties, "Devices"), ["/d/1"]);
    assert_eq!(path_of(&properties, "Active"), "/a/2");
    assert_eq!(path_of(&properties, "Missing"), "/");
    assert_eq!(
        get::<Vec<(u32, u32)>>(&properties, "Pairs"),
        Some(vec![(4, 8)])
    );
    assert_eq!(get::<(u32, bool)>(&properties, "Signal"), Some((64, true)));
    assert_eq!(
        get::<HashMap<u32, u32>>(&properties, "Retries"),
        Some(HashMap::from([(2, 3)]))
    );
    assert_eq!(get::<u32>(&properties, "Name"), None);
}

#[test]
fn object_path_keeps_valid_paths_and_falls_back_to_root() {
    assert_eq!(
        object_path("/org/example/Item").as_str(),
        "/org/example/Item"
    );
    assert_eq!(object_path("/").as_str(), "/");
    assert_eq!(object_path("").as_str(), "/");
    assert_eq!(object_path("relative/path").as_str(), "/");
    assert_eq!(object_path("/bad//path").as_str(), "/");
}

fn properties_signal(interface: &str, level: u32) -> Message {
    let delta = told(vec![("Level", Variant::from(level))]);
    let invalidated: Vec<String> = Vec::new();
    Message::signal("/org/example/Test", PROPERTIES, "PropertiesChanged")
        .build(&(interface, delta, invalidated))
        .unwrap()
}

#[test]
fn signal_buffered_before_service_exit_does_not_repopulate_state() {
    let cut = Cut::default();
    let mut present = true;
    let mut now = told(vec![("Level", Variant::from(1_u32))]);
    let stale = properties_signal("org.example.Test", 99);

    let step = step_presence(
        &mut present,
        &cut,
        &mut now,
        HashMap::clear,
        (Some(stale.recv_position()), false),
    );
    assert_eq!(step, WatchStep::Emit);
    assert!(!present);
    assert_eq!(now, HashMap::default());

    let after_exit = step_signal(
        present,
        &cut,
        Drained::Item(stale),
        |signal, state| {
            let (_, delta, invalidated) = body::<(String, Properties, Vec<String>)>(signal)?;
            state.extend(delta);
            Some(!invalidated.is_empty())
        },
        &mut now,
    );
    assert_eq!(after_exit, WatchStep::Skip);
    assert_eq!(now, HashMap::default());
}

#[test]
fn overflow_buffered_before_service_exit_does_not_trigger_reread() {
    let cut = Cut::default();
    let mut present = true;
    let mut objects: Objects = HashMap::new();
    let seq = message::Sequence::default();

    let step = step_presence(
        &mut present,
        &cut,
        &mut objects,
        HashMap::clear,
        (Some(seq), false),
    );
    assert_eq!(step, WatchStep::Emit);
    assert!(!present);

    let after_exit = step_signal(
        present,
        &cut,
        Drained::Overflow(seq),
        |signal, state| merged(state, signal, "/"),
        &mut objects,
    );
    assert_eq!(after_exit, WatchStep::Skip);
    assert_eq!(objects, HashMap::default());

    // Even after a service reappears at the same or later sequence, the
    // older overflow sequence remains cut out.
    let restart = step_presence(
        &mut present,
        &cut,
        &mut objects,
        HashMap::clear,
        (Some(seq), true),
    );
    assert_eq!(restart, WatchStep::Reread);
    let stale_overflow = step_signal(
        present,
        &cut,
        Drained::Overflow(seq),
        |signal, state| merged(state, signal, "/"),
        &mut objects,
    );
    assert_eq!(stale_overflow, WatchStep::Skip);
}

#[test]
fn activatable_presence_retains_state_across_idle_exit_and_rereads_on_return() {
    let cut = Cut::default();
    let mut present = true;
    let mut now = told(vec![("Level", Variant::from(42_u32))]);
    let stale = properties_signal("org.example.Test", 99);

    let on_exit = step_presence_retained(&mut present, &cut, (Some(stale.recv_position()), false));
    assert_eq!(on_exit, WatchStep::Skip);
    assert!(!present);
    assert_eq!(get::<u32>(&now, "Level"), Some(42));

    let stale_after_exit = step_signal(
        present,
        &cut,
        Drained::Item(stale),
        |signal, state| {
            let (_, delta, invalidated) = body::<(String, Properties, Vec<String>)>(signal)?;
            state.extend(delta);
            Some(!invalidated.is_empty())
        },
        &mut now,
    );
    assert_eq!(stale_after_exit, WatchStep::Skip);
    assert_eq!(get::<u32>(&now, "Level"), Some(42));

    let on_return = step_presence_retained(&mut present, &cut, (None, true));
    assert_eq!(on_return, WatchStep::Reread);
    assert!(present);
}

#[test]
fn early_portal_signals_stay_bounded_keeping_latest_entries() {
    let mut early = std::collections::VecDeque::new();
    for index in 0..500_usize {
        super::proxy::push_bounded_early(&mut early, index, super::connection::MAX_QUEUED_SIGNALS);
    }
    assert_eq!(early.len(), super::connection::MAX_QUEUED_SIGNALS);
    assert_eq!(
        early.front().copied(),
        Some(500 - super::connection::MAX_QUEUED_SIGNALS)
    );
    assert_eq!(early.back().copied(), Some(499));
}

#[test]
fn shared_bus_connect_serializes_concurrent_callers_and_recovers_on_error() {
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    };

    let slot = Arc::new(Mutex::new(super::connection::SharedSlot::new()));
    let active = Arc::new(AtomicUsize::new(0));
    let max_active = Arc::new(AtomicUsize::new(0));
    let calls = Arc::new(AtomicUsize::new(0));

    let mut looping = crate::Loop::new().expect("loop");
    let finished = Arc::new(AtomicUsize::new(0));
    for _ in 0..3 {
        let slot = Arc::clone(&slot);
        let active = Arc::clone(&active);
        let max_active = Arc::clone(&max_active);
        let calls = Arc::clone(&calls);
        let finished = Arc::clone(&finished);
        crate::spawn(async move {
            let res = super::connection::shared(&slot, || {
                let active = Arc::clone(&active);
                let max_active = Arc::clone(&max_active);
                let calls = Arc::clone(&calls);
                async move {
                    let now = active.fetch_add(1, Ordering::SeqCst) + 1;
                    max_active.fetch_max(now, Ordering::SeqCst);
                    calls.fetch_add(1, Ordering::SeqCst);
                    crate::sleep(std::time::Duration::from_millis(15)).await;
                    active.fetch_sub(1, Ordering::SeqCst);
                    Err(zbus::Error::Failure("synthetic".to_owned()))
                }
            })
            .await;
            assert!(res.is_err());
            finished.fetch_add(1, Ordering::SeqCst);
        });
    }
    looping.turn_until(|| finished.load(Ordering::SeqCst) == 3);
    assert_eq!(
        max_active.load(Ordering::SeqCst),
        1,
        "concurrent callers must serialize through SharedSlot"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 3);
}

#[test]
fn error_helpers_read_both_fdo_and_method_errors() {
    let fdo = zbus::Error::FDO(Box::new(zbus::fdo::Error::UnknownInterface(
        "not yet registered".to_owned(),
    )));
    assert_eq!(
        error_name(&fdo).as_deref(),
        Some("org.freedesktop.DBus.Error.UnknownInterface")
    );
    assert_eq!(error_message(&fdo), Some("not yet registered"));

    let call = Message::method_call("/org/example/Test", "Ping")
        .build(&())
        .unwrap();
    let reply = Message::error(&call.header(), "org.example.Error.Custom")
        .build(&("custom detail",))
        .unwrap();
    let custom = zbus::Error::from(reply);
    assert_eq!(
        error_name(&custom).as_deref(),
        Some("org.example.Error.Custom")
    );
    assert_eq!(error_message(&custom), Some("custom detail"));

    assert_eq!(error_name(&zbus::Error::InvalidReply), None);
    assert_eq!(error_message(&zbus::Error::InvalidReply), None);
}

#[test]
fn is_polkit_dismissed_recognizes_error_names_and_messages() {
    let call = Message::method_call("/org/example/Test", "PowerOff")
        .build(&())
        .unwrap();
    let method_error = |name: &str, detail: &str| {
        zbus::Error::from(
            Message::error(&call.header(), name)
                .build(&(detail,))
                .unwrap(),
        )
    };

    assert!(is_polkit_dismissed(&method_error(
        "org.freedesktop.PolicyKit1.Error.NotAuthorizedDismissed",
        "authentication refused",
    )));
    assert!(is_polkit_dismissed(&method_error(
        "org.freedesktop.DBus.Error.AccessDenied",
        "Authentication dismissed by user",
    )));
    assert!(is_polkit_dismissed(&method_error(
        "org.freedesktop.DBus.Error.Failed",
        "Action Canceled",
    )));
    assert!(is_polkit_dismissed(&method_error(
        "org.freedesktop.DBus.Error.Failed",
        "Request cancelled",
    )));
    assert!(is_polkit_dismissed(&zbus::Error::FDO(Box::new(
        zbus::fdo::Error::Failed("prompt dismissed".to_owned()),
    ))));

    assert!(!is_polkit_dismissed(&method_error(
        "org.freedesktop.DBus.Error.AccessDenied",
        "not authorized",
    )));
    assert!(!is_polkit_dismissed(&zbus::Error::InvalidReply));
}

struct TestBus {
    _dir: tempfile::TempDir,
    address: String,
    daemon: std::process::Child,
}

impl TestBus {
    fn start() -> Self {
        use std::{
            io::{BufRead, BufReader},
            process::{Command, Stdio},
        };

        let dir = tempfile::tempdir().expect("tempdir");
        let services = dir.path().join("services");
        std::fs::create_dir_all(&services).expect("services dir");
        let config = dir.path().join("bus.conf");
        std::fs::write(
            &config,
            format!(
                "<busconfig>\n<type>session</type>\n<listen>unix:dir={}</listen>\n\
                 <servicedir>{}</servicedir>\n<auth>EXTERNAL</auth>\n\
                 <policy context=\"default\">\
                 <allow send_destination=\"*\" eavesdrop=\"true\"/>\
                 <allow eavesdrop=\"true\"/><allow own=\"*\"/></policy>\n</busconfig>\n",
                dir.path().display(),
                services.display(),
            ),
        )
        .expect("bus config");
        let mut daemon = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", config.display()))
            .args(["--nofork", "--nopidfile", "--print-address"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("dbus-daemon spawns");
        let mut address = String::new();
        BufReader::new(daemon.stdout.take().expect("stdout"))
            .read_line(&mut address)
            .expect("bus address");
        Self {
            _dir: dir,
            address: address.trim().to_owned(),
            daemon,
        }
    }
}

impl Drop for TestBus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

fn ping_call(sender: Option<&str>) -> Message {
    let builder = Message::method_call("/org/example/Test", "Ping");
    let builder = match sender {
        Some(name) => builder.sender(name),
        None => builder,
    };
    builder.build(&()).unwrap()
}

#[test]
fn require_unsandboxed_checks_sender_pid_and_fails_closed() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    let bus = TestBus::start();
    let address = bus.address.clone();
    let mut looping = crate::Loop::new().expect("loop");
    let done = Arc::new(AtomicBool::new(false));
    let finished = Arc::clone(&done);

    crate::spawn(async move {
        let client = zbus::connection::Builder::address(address.as_str())
            .build()
            .await
            .expect("bus connection");
        let self_name = client
            .unique_name()
            .expect("unique name")
            .as_str()
            .to_owned();

        let no_sender = ping_call(None);
        let unknown = ping_call(Some(":1.999999"));
        let own = ping_call(Some(&self_name));
        let denied = |res| matches!(res, Err(fdo::Error::AccessDenied(_)));

        assert!(denied(
            require_unsandboxed(&client, &no_sender.header(), |_| false).await
        ));
        assert!(denied(
            require_unsandboxed(&client, &unknown.header(), |_| false).await
        ));
        assert!(denied(
            require_unsandboxed(&client, &own.header(), |pid| pid == std::process::id()).await
        ));
        assert!(
            require_unsandboxed(&client, &own.header(), |pid| pid != std::process::id())
                .await
                .is_ok()
        );

        finished.store(true, Ordering::SeqCst);
    });

    looping.turn_until(|| done.load(Ordering::SeqCst));
}
