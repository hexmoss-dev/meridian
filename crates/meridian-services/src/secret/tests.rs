use std::{
    future::Future,
    pin::pin,
    task::Poll,
    time::{Duration, Instant},
};

use meridian_loop::{Loop, bus::object_path};
use meridian_testing::{Bus, Reply, Service};
use zbus::Message;

use super::{PROMPT, SERVICE, SecretError, prompt_from_reply, prompted};

const PROMPT_PATH: &str = "/org/freedesktop/secrets/prompt/p1";
const PROMPT_XML: &str = r#"<node><interface name="org.freedesktop.Secret.Prompt">
  <method name="Prompt"><arg type="s" direction="in"/></method>
  <signal name="Completed"><arg type="b"/><arg type="v"/></signal>
</interface></node>"#;

fn run<T>(running: &mut Loop, future: impl Future<Output = T>, mut step: impl FnMut()) -> T {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut future = pin!(future);
    let waker = std::task::Waker::noop();
    loop {
        if let Poll::Ready(done) = future
            .as_mut()
            .poll(&mut std::task::Context::from_waker(waker))
        {
            return done;
        }
        assert!(Instant::now() < deadline, "timed out");
        step();
        running
            .turn(Some(Duration::from_millis(5)))
            .expect("loop turns");
    }
}

#[test]
fn prompt_from_reply_extracts_non_root_trailing_path() {
    let with_prompt = Message::method_call("/org/freedesktop/secrets", "Unlock")
        .expect("call")
        .build(&(vec![object_path("/a")], object_path(PROMPT_PATH)))
        .expect("body");
    assert_eq!(
        prompt_from_reply(&with_prompt).as_deref(),
        Some(PROMPT_PATH)
    );

    let no_prompt = Message::method_call("/org/freedesktop/secrets", "Unlock")
        .expect("call")
        .build(&(vec![object_path("/a")], object_path("/")))
        .expect("body");
    assert_eq!(prompt_from_reply(&no_prompt), None);
}

#[test]
fn prompted_returns_unanswered_when_service_owner_is_lost() {
    let directory = tempfile::tempdir().expect("tempdir");
    let bus = Bus::start(directory.path());
    let mut keyring = Some(
        Service::builder(SERVICE)
            .object(PROMPT_PATH, PROMPT_XML, |_| Ok(Reply::empty()))
            .start(bus.address()),
    );
    let mut running = Loop::new().expect("loop");
    let connection = run(
        &mut running,
        async {
            zbus::connection::Builder::address(bus.address())
                .expect("address")
                .build()
                .await
                .expect("connected")
        },
        || {},
    );

    let outcome = run(&mut running, prompted(&connection, PROMPT_PATH), || {
        if let Some(service) = keyring.as_ref()
            && !service.calls_to("Prompt").is_empty()
        {
            keyring.take();
        }
    });
    assert!(
        matches!(outcome, Err(SecretError::Unanswered)),
        "expected Unanswered on owner loss, got {outcome:?}"
    );
    assert_eq!(PROMPT, "org.freedesktop.Secret.Prompt");
}

#[test]
fn unlock_rejects_empty_unlocked_reply_and_empty_prompt_result() {
    let collection_path = "/org/freedesktop/secrets/collection/login";
    let service_xml = format!(
        r#"<node><interface name="{}">
            <method name="Unlock">
                <arg type="ao" direction="in"/>
                <arg type="ao" direction="out"/>
                <arg type="o" direction="out"/>
            </method>
        </interface></node>"#,
        super::SERVICE_IFACE
    );

    let directory = tempfile::tempdir().expect("tempdir");
    let bus = Bus::start(directory.path());
    let mode = std::sync::Arc::new(std::sync::atomic::AtomicU8::new(0));
    let mode_for_handler = std::sync::Arc::clone(&mode);
    let keyring = Service::builder(SERVICE)
        .object(
            super::SERVICE_PATH,
            &service_xml,
            move |_| match mode_for_handler.load(std::sync::atomic::Ordering::Relaxed) {
                0 => Ok(Reply::with((
                    Vec::<zbus::zvariant::OwnedObjectPath>::new(),
                    object_path("/"),
                ))),
                1 | 3 => Ok(Reply::with((
                    Vec::<zbus::zvariant::OwnedObjectPath>::new(),
                    object_path(PROMPT_PATH),
                ))),
                _ => Ok(Reply::with((
                    vec![object_path(collection_path)],
                    object_path("/"),
                ))),
            },
        )
        .object(PROMPT_PATH, PROMPT_XML, |_| Ok(Reply::empty()))
        .start(bus.address());

    let mut running = Loop::new().expect("loop");
    let connection = run(
        &mut running,
        async {
            zbus::connection::Builder::address(bus.address())
                .expect("address")
                .build()
                .await
                .expect("connected")
        },
        || {},
    );

    let direct = run(
        &mut running,
        super::unlock(&connection, collection_path, None),
        || {},
    );
    assert!(
        matches!(direct, Err(SecretError::Failed(_))),
        "expected Failed for empty direct unlock, got {direct:?}"
    );

    mode.store(1, std::sync::atomic::Ordering::Relaxed);
    let mut emitted = false;
    let prompted_empty = run(
        &mut running,
        super::unlock(&connection, collection_path, None),
        || {
            if !emitted && !keyring.calls_to("Prompt").is_empty() {
                emitted = true;
                let empty =
                    meridian_loop::bus::owned(Vec::<zbus::zvariant::OwnedObjectPath>::new());
                keyring.emit(PROMPT_PATH, PROMPT, "Completed", &(false, empty));
            }
        },
    );
    assert!(
        matches!(prompted_empty, Err(SecretError::Failed(_))),
        "expected Failed for empty prompt unlock, got {prompted_empty:?}"
    );

    mode.store(2, std::sync::atomic::Ordering::Relaxed);
    let direct_ok = run(
        &mut running,
        super::unlock(&connection, collection_path, None),
        || {},
    );
    assert!(direct_ok.is_ok(), "expected Ok, got {direct_ok:?}");

    mode.store(3, std::sync::atomic::Ordering::Relaxed);
    let previous_prompts = keyring.calls_to("Prompt").len();
    let mut emitted_ok = false;
    let prompted_ok = run(
        &mut running,
        super::unlock(&connection, collection_path, None),
        || {
            if !emitted_ok && keyring.calls_to("Prompt").len() > previous_prompts {
                emitted_ok = true;
                let unlocked = meridian_loop::bus::owned(vec![object_path(collection_path)]);
                keyring.emit(PROMPT_PATH, PROMPT, "Completed", &(false, unlocked));
            }
        },
    );
    assert!(prompted_ok.is_ok(), "expected Ok, got {prompted_ok:?}");
}
