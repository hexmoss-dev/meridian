//! Client helpers for the freedesktop Secret Service (`org.freedesktop.secrets`).

use std::{cell::RefCell, collections::HashMap};

use futures_util::StreamExt;
use meridian_loop::bus::{self, object_path};
use serde::{Serialize, de::DeserializeOwned};
use zbus::{
    Connection, Message,
    zvariant::{DynamicType, OwnedObjectPath, OwnedValue, Structure, Type, Value},
};

pub const SERVICE: &str = "org.freedesktop.secrets";
pub const SERVICE_PATH: &str = "/org/freedesktop/secrets";
pub const SERVICE_IFACE: &str = "org.freedesktop.Secret.Service";
pub const COLLECTION: &str = "org.freedesktop.Secret.Collection";
pub const ITEM: &str = "org.freedesktop.Secret.Item";
pub const SESSION: &str = "org.freedesktop.Secret.Session";
pub const PROMPT: &str = "org.freedesktop.Secret.Prompt";

/// A secret as transferred over the Secret Service: `(session, parameters, value, content_type)`.
pub type Encoded = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);

/// Why a Secret Service operation failed.
#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    #[error(transparent)]
    Bus(#[from] zbus::Error),
    #[error("no default keyring was made")]
    NoKeyring,
    #[error("prompt canceled")]
    Dismissed,
    #[error("the prompt never completed")]
    Unanswered,
    #[error("{0}")]
    Failed(String),
}

/// Calls a method on `org.freedesktop.secrets` and deserializes its reply body.
///
/// # Errors
/// Returns any D-Bus transport, method, or deserialization error.
pub async fn call<R: DeserializeOwned + Type>(
    bus: &Connection,
    path: &str,
    interface: &str,
    method: &str,
    body: &(impl Serialize + DynamicType),
) -> zbus::Result<R> {
    bus.call_method(Some(SERVICE), path, Some(interface), method, body)
        .await?
        .body()
        .deserialize()
}

/// Opens a `plain` Secret Service session and returns its object path.
///
/// # Errors
/// Returns the D-Bus error if the Secret Service refuses or is unavailable.
pub async fn open_session(bus: &Connection) -> zbus::Result<String> {
    let (_, session): (OwnedValue, OwnedObjectPath) = call(
        bus,
        SERVICE_PATH,
        SERVICE_IFACE,
        "OpenSession",
        &("plain", Value::from("")),
    )
    .await?;
    Ok(session.as_str().to_owned())
}

/// Closes a Secret Service session, logging failures at debug level.
pub async fn close_session(bus: &Connection, session: &str) {
    if let Err(error) = call::<()>(bus, session, SESSION, "Close", &()).await {
        tracing::debug!("the secret session stays open: {error}");
    }
}

/// Dismisses an in-flight Secret Service prompt, logging failures at debug level.
pub async fn dismiss_prompt(bus: &Connection, path: &str) {
    if let Err(error) = call::<()>(bus, path, PROMPT, "Dismiss", &()).await {
        tracing::debug!("the secret prompt was not dismissed: {error}");
    }
}

/// Extracts the trailing prompt object path from a Secret Service method reply,
/// returning `None` when the prompt path is `"/"` or absent.
pub fn prompt_from_reply(reply: &Message) -> Option<String> {
    let body = reply.body();
    body.deserialize::<Structure<'_>>()
        .ok()
        .and_then(|answer| match answer.fields().last() {
            Some(Value::ObjectPath(prompt)) => Some(prompt.to_string()),
            _ => None,
        })
        .filter(|prompt| prompt != "/")
}

/// Runs `Prompt("")` at `path` and waits for `Completed`, racing against
/// `org.freedesktop.secrets` owner loss so a daemon crash or restart never hangs.
///
/// # Errors
/// Returns [`SecretError::Dismissed`] if canceled, [`SecretError::Unanswered`]
/// if the service disappears before completing, or [`SecretError::Bus`] on D-Bus errors.
pub async fn prompted(bus: &Connection, path: &str) -> Result<OwnedValue, SecretError> {
    prompted_tracked(bus, path, None).await
}

enum PromptEvent {
    Completed(Message),
    Owner(Option<String>),
}

/// Same as [`prompted`], recording `path` in `active_prompt` while the prompt is
/// open so callers that cancel the future can call [`dismiss_prompt`].
///
/// # Errors
/// Same as [`prompted`].
pub async fn prompted_tracked(
    bus: &Connection,
    path: &str,
    active_prompt: Option<&RefCell<Option<String>>>,
) -> Result<OwnedValue, SecretError> {
    if let Some(tracked) = active_prompt {
        *tracked.borrow_mut() = Some(path.to_owned());
    }
    let outcome = run_prompt(bus, path).await;
    if let Some(tracked) = active_prompt {
        *tracked.borrow_mut() = None;
    }
    outcome
}

async fn run_prompt(bus: &Connection, path: &str) -> Result<OwnedValue, SecretError> {
    let mut owners = Box::pin(bus::owners(bus, SERVICE).await?);
    let Some(initial_owner) = owners.next().await.flatten() else {
        return Err(SecretError::Unanswered);
    };
    let completed = bus::signals(bus, (Some(SERVICE), path, PROMPT), Some("Completed")).await?;
    let mut events = Box::pin(futures_util::stream::select(
        completed.map(PromptEvent::Completed),
        owners.map(PromptEvent::Owner),
    ));
    let mut finished = None;
    let mut owner_lost = false;
    let prompt_call = call::<()>(bus, path, PROMPT, "Prompt", &("",));
    bus::draining(prompt_call, &mut events, |event| {
        record_prompt_event(event, &initial_owner, &mut finished, &mut owner_lost);
    })
    .await?;
    while finished.is_none() && !owner_lost {
        let Some(event) = events.next().await else {
            break;
        };
        record_prompt_event(event, &initial_owner, &mut finished, &mut owner_lost);
    }
    match finished {
        Some((false, result)) => Ok(result),
        Some((true, _)) => Err(SecretError::Dismissed),
        None => Err(SecretError::Unanswered),
    }
}

fn record_prompt_event(
    event: PromptEvent,
    initial_owner: &str,
    finished: &mut Option<(bool, OwnedValue)>,
    owner_lost: &mut bool,
) {
    match event {
        PromptEvent::Completed(signal) if finished.is_none() => {
            *finished = bus::body::<(bool, OwnedValue)>(&signal);
        }
        PromptEvent::Owner(next) if next.as_deref() != Some(initial_owner) => {
            *owner_lost = true;
        }
        PromptEvent::Completed(_) | PromptEvent::Owner(_) => {}
    }
}

/// Resolves the `"default"` collection path, optionally creating one when none exists.
///
/// # Errors
/// Returns [`SecretError`] on D-Bus failure or prompt cancellation/loss.
pub async fn default_collection(
    bus: &Connection,
    create: bool,
    active_prompt: Option<&RefCell<Option<String>>>,
) -> Result<Option<String>, SecretError> {
    let alias: OwnedObjectPath =
        call(bus, SERVICE_PATH, SERVICE_IFACE, "ReadAlias", &("default",)).await?;
    if alias.as_str() != "/" {
        return Ok(Some(alias.as_str().to_owned()));
    }
    if !create {
        return Ok(None);
    }
    let label = HashMap::from([(
        "org.freedesktop.Secret.Collection.Label",
        Value::from(meridian_locale::tr!("login")),
    )]);
    let (made, prompt): (OwnedObjectPath, OwnedObjectPath) = call(
        bus,
        SERVICE_PATH,
        SERVICE_IFACE,
        "CreateCollection",
        &(label, "default"),
    )
    .await?;
    if made.as_str() != "/" {
        return Ok(Some(made.as_str().to_owned()));
    }
    let created = prompted_tracked(bus, prompt.as_str(), active_prompt).await?;
    Ok(OwnedObjectPath::try_from(created)
        .ok()
        .map(|collection| collection.as_str().to_owned())
        .filter(|collection| collection != "/"))
}

/// Unlocks `collection`, running its prompt when required.
///
/// # Errors
/// Returns [`SecretError`] on D-Bus failure or prompt cancellation/loss.
pub async fn unlock(
    bus: &Connection,
    collection: &str,
    active_prompt: Option<&RefCell<Option<String>>>,
) -> Result<(), SecretError> {
    let (_, prompt): (Vec<OwnedObjectPath>, OwnedObjectPath) = call(
        bus,
        SERVICE_PATH,
        SERVICE_IFACE,
        "Unlock",
        &(vec![object_path(collection)],),
    )
    .await?;
    if prompt.as_str() != "/" {
        prompted_tracked(bus, prompt.as_str(), active_prompt).await?;
    }
    Ok(())
}

/// Searches `collection` for items matching `attributes`.
///
/// # Errors
/// Returns the D-Bus error when `SearchItems` fails.
pub async fn search_items(
    bus: &Connection,
    collection: &str,
    attributes: &[(&str, &str)],
) -> zbus::Result<Vec<OwnedObjectPath>> {
    let map: HashMap<&str, &str> = attributes.iter().copied().collect();
    call(bus, collection, COLLECTION, "SearchItems", &(map,)).await
}

/// Reads secrets for `items` using an open `session`.
///
/// # Errors
/// Returns the D-Bus error when `GetSecrets` fails.
pub async fn get_secrets(
    bus: &Connection,
    session: &str,
    items: &[OwnedObjectPath],
) -> zbus::Result<HashMap<OwnedObjectPath, Encoded>> {
    call(
        bus,
        SERVICE_PATH,
        SERVICE_IFACE,
        "GetSecrets",
        &(items, object_path(session)),
    )
    .await
}

/// Creates or replaces an item in `collection` using `session` and awaits any
/// returned prompt before returning so the caller keeps `session` open across the prompt.
///
/// # Errors
/// Returns [`SecretError`] on D-Bus failure or prompt cancellation/loss.
#[expect(
    clippy::too_many_arguments,
    reason = "maps directly to the Secret Service CreateItem D-Bus call plus optional prompt tracking"
)]
pub async fn create_item(
    bus: &Connection,
    collection: &str,
    session: &str,
    label: &str,
    attributes: &[(&str, &str)],
    secret: &[u8],
    content_type: &str,
    active_prompt: Option<&RefCell<Option<String>>>,
) -> Result<(), SecretError> {
    let attrs: HashMap<&str, &str> = attributes.iter().copied().collect();
    let properties = HashMap::from([
        (format!("{ITEM}.Label"), Value::from(label)),
        (format!("{ITEM}.Attributes"), Value::from(attrs)),
    ]);
    let encoded = (object_path(session), &[] as &[u8], secret, content_type);
    let (_, prompt): (OwnedObjectPath, OwnedObjectPath) = call(
        bus,
        collection,
        COLLECTION,
        "CreateItem",
        &(properties, encoded, true),
    )
    .await?;
    if prompt.as_str() != "/" {
        prompted_tracked(bus, prompt.as_str(), active_prompt).await?;
    }
    Ok(())
}

/// Deletes `item` and runs its prompt when required.
///
/// # Errors
/// Returns [`SecretError`] on D-Bus failure or prompt cancellation/loss.
pub async fn delete_item(
    bus: &Connection,
    item: &str,
    active_prompt: Option<&RefCell<Option<String>>>,
) -> Result<(), SecretError> {
    let prompt: OwnedObjectPath = call(bus, item, ITEM, "Delete", &()).await?;
    if prompt.as_str() != "/" {
        prompted_tracked(bus, prompt.as_str(), active_prompt).await?;
    }
    Ok(())
}

/// Reads the `Attributes` property of `item`.
///
/// # Errors
/// Returns the D-Bus error when reading `Attributes` fails.
pub async fn item_attributes(
    bus: &Connection,
    item: &str,
) -> zbus::Result<HashMap<String, String>> {
    let read: OwnedValue = call(bus, item, bus::PROPERTIES, "Get", &(ITEM, "Attributes")).await?;
    Ok(HashMap::try_from(read).unwrap_or_default())
}

#[cfg(test)]
mod tests {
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
}
