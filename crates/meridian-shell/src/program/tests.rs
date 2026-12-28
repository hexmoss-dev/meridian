use std::{cell::RefCell, path::PathBuf, rc::Rc};

use async_process::{Command, Stdio};
use futures_util::AsyncReadExt;
use meridian_applets::{Place, program::Manifest};
use serde_json::{Value, json};

use super::{
    Gauge, Level, MAX_CHARS, MAX_ITEMS, MAX_WIDGETS, Process, Running, State, Waiting, fit, spoken,
};

fn test_process() -> Rc<Process> {
    Process::new(
        Manifest {
            id: "test/applet".to_owned(),
            name: "Test".to_owned(),
            description: String::new(),
            icon: String::new(),
            exec: PathBuf::from("/bin/true"),
            places: vec![Place::Panel],
            shared: false,
            protocol: 2,
            folder: PathBuf::from("/tmp"),
            settings: Vec::new(),
        },
        "test/applet".to_owned(),
    )
}

fn attach_child(
    process: &Process,
    child: &mut async_process::Child,
) -> Rc<RefCell<Option<async_process::ChildStdin>>> {
    let (stop, _stopped) = async_channel::bounded::<()>(1);
    let input = Rc::new(RefCell::new(child.stdin.take()));
    process.process.replace(Some(Running {
        _stop: stop,
        input: Rc::clone(&input),
    }));
    process.queue.borrow_mut().clear();
    process.writing.set(false);
    input
}

#[test]
fn screen_readers_hear_an_applet_s_name_and_its_label() {
    assert_eq!(spoken("Uptime", "", false), "Uptime");
    assert_eq!(spoken("Uptime", "3 days", false), "Uptime: 3 days");
    assert_eq!(spoken("Uptime", "3 days", true), "Uptime");
}

#[test]
fn what_a_program_shows_is_cut_to_the_most_the_shell_takes() {
    let long = "é".repeat(MAX_CHARS + 10);
    let mut items: Vec<_> = (0..MAX_ITEMS + 10)
        .map(|item| json!({"id": item.to_string()}))
        .collect();
    items[0]["label"] = json!(long);
    let widgets: Vec<_> = (0..MAX_WIDGETS + 10)
        .map(|_| json!({"type": "list", "items": items}))
        .collect();
    let mut update = json!({
        "label": long,
        "menu": [{"label": "More", "submenu": items}],
        "card": {"widgets": widgets},
    });
    let update = update.as_object_mut().expect("an object");
    assert!(fit(update));
    let chars = |value: &serde_json::Value| value.as_str().map_or(0, |text| text.chars().count());
    assert_eq!(chars(&update["label"]), MAX_CHARS);
    let submenu = update["menu"][0]["submenu"].as_array().expect("a submenu");
    assert_eq!(submenu.len(), MAX_ITEMS);
    assert_eq!(chars(&submenu[0]["label"]), MAX_CHARS);
    let widgets = update["card"]["widgets"].as_array().expect("widgets");
    assert_eq!(widgets.len(), MAX_WIDGETS);
    assert_eq!(
        widgets[0]["items"].as_array().map(Vec::len),
        Some(MAX_ITEMS)
    );
    assert!(!fit(update));
}

#[test]
fn a_slider_s_newest_value_stands_in_for_those_before() {
    let mut waiting = Waiting::default();
    for value in [0.1, 0.2, 0.3] {
        assert!(waiting.push(&json!({"event": "card", "id": "volume", "value": value})));
        assert!(waiting.push(&json!({"event": "card", "id": "bass", "value": value / 2.0})));
    }
    assert!(waiting.push(&json!({"event": "card", "id": "go"})));
    let lines: Vec<String> = std::iter::from_fn(|| waiting.pop()).collect();
    assert_eq!(
        lines,
        [
            "{\"event\":\"card\",\"id\":\"volume\",\"value\":0.3}\n",
            "{\"event\":\"card\",\"id\":\"bass\",\"value\":0.15}\n",
            "{\"event\":\"card\",\"id\":\"go\"}\n",
        ]
    );
}

#[test]
fn a_line_saying_what_shows_already_changes_nothing() {
    let mut state = State::default();
    let line = json!({"label": "18°", "menu": [{"id": "refresh"}], "card": {"widgets": []}});
    let update = line.as_object().expect("an object");
    assert!(state.merge(update));
    assert!(!state.merge(update));
    assert!(state.merge(json!({"label": "19°"}).as_object().expect("an object")));
}

#[test]
fn a_gauge_is_kept_from_empty_to_full() {
    let mut state = State::default();
    let mut shown = |icon: Value| {
        state.merge(json!({ "icon": icon }).as_object().expect("an object"));
        (state.icon.clone(), state.gauge)
    };
    let full = shown(json!({"name": "disk-symbolic", "gauge": 1.7, "level": "warning"}));
    assert_eq!(
        full,
        (
            Some("disk-symbolic".to_owned()),
            Some(Gauge {
                share: 1.0,
                level: Some(Level::Warning),
            })
        )
    );
    let unknown = shown(json!({"name": "disk-symbolic", "gauge": -1, "level": "loud"}));
    assert_eq!(
        unknown.1,
        Some(Gauge {
            share: 0.0,
            level: None,
        })
    );
    assert_eq!(shown(json!({"name": "disk-symbolic"})).1, None);
    assert_eq!(shown(json!("disk-symbolic")).1, None);
}

#[test]
fn a_stale_writer_does_not_steal_events_from_a_restarted_process() {
    let mut running = meridian_loop::Loop::new().expect("a loop");
    let process = test_process();

    let mut first = Command::new("cat")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .expect("first cat");
    let mut first_out = first.stdout.take().expect("first stdout");
    let _ = attach_child(&process, &mut first);
    process.send(&json!({"event": "stale"}));

    let mut second = Command::new("cat")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .expect("second cat");
    let mut second_out = second.stdout.take().expect("second stdout");
    let _ = attach_child(&process, &mut second);
    process.send(&json!({"event": "hello"}));

    running.turn_until(|| !process.writing.get() && process.queue.borrow().lines.is_empty());
    process.process.take();
    drop(process);

    let (seen_first, seen_second) = zbus::block_on(async {
        let mut a = String::new();
        let mut b = String::new();
        first_out.read_to_string(&mut a).await.expect("first read");
        second_out
            .read_to_string(&mut b)
            .await
            .expect("second read");
        (a, b)
    });
    assert!(
        seen_first.is_empty(),
        "stale child received restarted events: {seen_first:?}"
    );
    assert_eq!(seen_second, "{\"event\":\"hello\"}\n");
}

#[test]
fn a_stale_writer_error_does_not_clear_writing_for_a_restarted_process() {
    let mut running = meridian_loop::Loop::new().expect("a loop");
    let process = test_process();
    let fill = json!({"event": "fill", "data": "x".repeat(512 * 1024)});

    let mut first = Command::new("sleep")
        .arg("30")
        .stdin(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .expect("first sleep");
    let first_input = attach_child(&process, &mut first);
    process.send(&fill);
    running.turn_until(|| first_input.borrow().is_none());

    let mut second = Command::new("sleep")
        .arg("30")
        .stdin(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .expect("second sleep");
    let second_input = attach_child(&process, &mut second);
    process.send(&fill);
    running.turn_until(|| second_input.borrow().is_none());

    let _ = first.kill();
    let _ = zbus::block_on(first.status());
    running.turn_until(|| first_input.borrow().is_some());

    assert!(
        process.writing.get(),
        "stale writer error cleared writing flag while restarted writer was active"
    );
    let _ = second.kill();
    let _ = zbus::block_on(second.status());
}

#[test]
fn applet_notice_rate_limit_caps_bursts_and_recovers_after_window() {
    use std::{
        collections::VecDeque,
        time::{Duration, Instant},
    };

    let mut recent = VecDeque::new();
    let start = Instant::now();
    for step in 0..5 {
        assert!(
            super::process::allow_notice(&mut recent, start + Duration::from_secs(step)),
            "first 5 notices inside 10s window must be allowed"
        );
    }
    assert!(
        !super::process::allow_notice(&mut recent, start + Duration::from_secs(5)),
        "6th notice inside 10s window must be throttled"
    );
    assert!(
        super::process::allow_notice(&mut recent, start + Duration::from_secs(10)),
        "notice after window expires must be allowed again"
    );
}

#[test]
fn dropping_unread_secret_instance_unholds_shared_process() {
    use std::{cell::Cell, collections::HashMap, time::Duration};

    let mut running = meridian_loop::Loop::new().expect("a loop");
    let folder = tempfile::tempdir().expect("tempdir");
    let process = Process::new(
        Manifest {
            id: "test/shared".to_owned(),
            name: "Shared".to_owned(),
            description: String::new(),
            icon: String::new(),
            exec: PathBuf::from("/bin/cat"),
            places: vec![Place::Panel],
            shared: true,
            protocol: 2,
            folder: folder.path().to_path_buf(),
            settings: Vec::new(),
        },
        "test/shared".to_owned(),
    );
    let make_instance = |instance: &str, secrets_read: bool| {
        let program = Rc::new(super::Program {
            process: Rc::clone(&process),
            instance: instance.to_owned(),
            place: "panel",
            settings: RefCell::new(json!({})),
            state: RefCell::default(),
            card_shown: Cell::new(false),
            visible: Cell::new(true),
            changed: RefCell::default(),
            opening: RefCell::default(),
            secrets: RefCell::new(HashMap::new()),
            secrets_read: Cell::new(secrets_read),
            secrets_asked: Cell::new(0),
            noticing: Cell::new(false),
        });
        process.instances.borrow_mut().push(Rc::downgrade(&program));
        program
    };

    let ready = make_instance("test/shared", true);
    let pending_a = make_instance("test/shared#2", false);
    let pending_b = make_instance("test/shared#3", false);

    process.spawn();
    assert!(
        process.held.get(),
        "spawn must hold while an instance has unread secrets"
    );
    assert!(process.process.borrow().is_none());

    // Dropping one of two unread instances must keep the process held.
    drop(pending_a);
    let _ = running.turn(Some(Duration::from_millis(10)));
    assert!(
        process.held.get() && process.process.borrow().is_none(),
        "process must remain held while another instance still has unread secrets"
    );

    drop(pending_b);
    for _ in 0..10 {
        let _ = running.turn(Some(Duration::from_millis(10)));
        if process.process.borrow().is_some() {
            break;
        }
    }

    let spawned = process.process.borrow().is_some();
    let held = process.held.get();
    process.process.take();
    drop(ready);
    assert!(!held, "held flag must clear once blocking instance drops");
    assert!(
        spawned,
        "shared process must spawn for surviving ready instances after unread instance drops"
    );
}
