use std::collections::HashMap;

use futures_util::{Stream, StreamExt, future::Either};
use zbus::{
    Connection, MatchRule, MessageStream,
    message::{self, Message},
    names::BusName,
    zvariant::OwnedObjectPath,
};

use super::{
    OBJECT_MANAGER, PROPERTIES, body,
    connection::{
        Cut, Drained, DrainedStream, MAX_QUEUED_SIGNALS, PresenceEvent, drain_messages, draining,
        presence_sequenced,
    },
    proxy::{Properties, get_all, properties_in},
};

/// The signals `member` of `interface` that `sender` sends from `path`,
/// any member for none and from anyone for no sender; listened for once
/// this is ready. A sender's well-known name stands for whoever owns it
/// when each signal comes, as for [`signals_of`].
///
/// # Errors
/// When they cannot be listened for.
/// An item from a continuously drained D-Bus signal stream that exposes queue
/// overflow so callers can reconcile missed signals.
#[derive(Debug)]
pub enum SignalEvent {
    Message(Message),
    Overflow,
}

/// The signals of `interface` on `path` from `sender` (any sender when
/// none), matching `member` when given, exposing queue overflow events.
///
/// # Errors
/// When they cannot be listened for.
pub async fn signals_with_overflow(
    bus: &Connection,
    (sender, path, interface): (Option<&str>, &str, &str),
    member: Option<&str>,
) -> zbus::Result<impl Stream<Item = SignalEvent> + use<>> {
    let mut rule = MatchRule::builder()
        .msg_type(message::Type::Signal)
        .path(path)?
        .interface(interface)?;
    if let Some(member) = member {
        rule = rule.member(member)?;
    }
    Ok(followed_drained(bus, sender, rule)
        .await?
        .map(|item| match item {
            Drained::Item(message) => SignalEvent::Message(message),
            Drained::Overflow(_) => SignalEvent::Overflow,
        }))
}

/// The signals of `interface` on `path` from `sender` (any sender when
/// none), matching `member` when given.
///
/// # Errors
/// When they cannot be listened for.
pub async fn signals(
    bus: &Connection,
    (sender, path, interface): (Option<&str>, &str, &str),
    member: Option<&str>,
) -> zbus::Result<impl Stream<Item = Message> + use<>> {
    let mut rule = MatchRule::builder()
        .msg_type(message::Type::Signal)
        .path(path)?
        .interface(interface)?;
    if let Some(member) = member {
        rule = rule.member(member)?;
    }
    followed(bus, sender, rule).await
}

async fn followed(
    bus: &Connection,
    sender: Option<&str>,
    rule: zbus::match_rule::Builder<'_>,
) -> zbus::Result<impl Stream<Item = Message> + use<>> {
    Ok(followed_drained(bus, sender, rule)
        .await?
        .filter_map(|item| {
            let message = match item {
                Drained::Item(message) => Some(message),
                Drained::Overflow(_) => {
                    tracing::debug!("dropped unread D-Bus signals past {MAX_QUEUED_SIGNALS}");
                    None
                }
            };
            std::future::ready(message)
        }))
}

/// The signals `rule` matches from `sender`, continuously drained on zbus's
/// executor into a bounded queue so unread signals never stall the connection.
async fn followed_drained(
    bus: &Connection,
    sender: Option<&str>,
    rule: zbus::match_rule::Builder<'_>,
) -> zbus::Result<DrainedStream<Message>> {
    let name = match sender.map(BusName::try_from).transpose()? {
        Some(BusName::WellKnown(name)) => name,
        unique => {
            let rule = match unique {
                Some(sender) => rule.sender(sender)?,
                None => rule,
            };
            let said = MessageStream::for_match_rule(rule.build(), bus, None).await?;
            return Ok(drain_messages(
                bus,
                "bus-signals",
                Vec::new(),
                said.filter_map(|message| std::future::ready(message.ok())),
            ));
        }
    };
    let changes = MatchRule::builder()
        .msg_type(message::Type::Signal)
        .sender("org.freedesktop.DBus")?
        .path("/org/freedesktop/DBus")?
        .interface("org.freedesktop.DBus")?
        .member("NameOwnerChanged")?
        .arg(0, name.as_str())?
        .build();
    let mut changes = MessageStream::for_match_rule(changes, bus, None).await?;
    let mut kept = Vec::new();
    let said = draining(
        MessageStream::for_match_rule(rule.sender(name.clone())?.build(), bus, None),
        &mut changes,
        |change| kept.extend(change.ok().map(BusEvent::Owner)),
    )
    .await?;
    let mut heard = Box::pin(ordered_stream::join(
        ordered_stream::OrderedStreamExt::map(said, |said| said.map(BusEvent::Said)),
        ordered_stream::OrderedStreamExt::map(changes, |change| change.map(BusEvent::Owner)),
    ));
    let asked = (name.as_str(),);
    let call = bus.call_method(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        Some("org.freedesktop.DBus"),
        "GetNameOwner",
        &asked,
    );
    let mut hearing = ordered_stream::OrderedStreamExt::into_stream(heard.as_mut());
    let answer = draining(call, &mut hearing, |heard| {
        kept.extend(heard.ok());
    })
    .await;
    let (reply, owner) = match answer {
        Ok(reply) => {
            let owner = body::<String>(&reply);
            (reply, owner)
        }
        Err(zbus::Error::MethodError(_, _, reply)) => (reply, None),
        Err(error) => return Err(error),
    };
    let answered = reply.recv_position();
    // Taken too, at once: what came before the answer but was still queued.
    loop {
        let before = std::future::poll_fn(|context| {
            std::task::Poll::Ready(ordered_stream::OrderedStream::poll_next_before(
                heard.as_mut(),
                context,
                Some(&answered),
            ))
        });
        match futures_util::FutureExt::now_or_never(before) {
            Some(std::task::Poll::Ready(ordered_stream::PollResult::Item { data, .. })) => {
                kept.extend(data.ok());
            }
            _ => break,
        }
    }
    kept.sort_by_key(|heard| heard.message().recv_position());
    let (before, after): (Vec<BusEvent>, Vec<BusEvent>) = kept
        .into_iter()
        .partition(|heard| heard.message().recv_position() < answered);
    let earlier = said_before(before, owner.clone());
    let later = futures_util::stream::iter(after)
        .chain(
            ordered_stream::OrderedStreamExt::into_stream(heard)
                .filter_map(|heard| std::future::ready(heard.ok())),
        )
        .scan(owner, |owner, heard| {
            let said = match heard {
                BusEvent::Owner(change) => {
                    *owner = new_owner(&change);
                    None
                }
                BusEvent::Said(said) => from(&said, owner.as_deref()).then_some(said),
            };
            std::future::ready(Some(said))
        })
        .filter_map(std::future::ready);
    Ok(drain_messages(bus, "bus-signals", earlier, later))
}

enum BusEvent {
    Said(Message),
    Owner(Message),
}

impl BusEvent {
    fn message(&self) -> &Message {
        let (Self::Said(message) | Self::Owner(message)) = self;
        message
    }
}

fn said_before(before: Vec<BusEvent>, owner: Option<String>) -> Vec<Message> {
    let mut then = owner;
    let mut earlier = Vec::new();
    for heard in before.into_iter().rev() {
        match heard {
            BusEvent::Owner(change) => then = old_owner(&change),
            BusEvent::Said(said) if from(&said, then.as_deref()) => earlier.push(said),
            BusEvent::Said(_) => {}
        }
    }
    earlier.reverse();
    earlier
}

fn from(said: &Message, owner: Option<&str>) -> bool {
    owner.is_some() && said.header().sender().map(zbus::names::UniqueName::as_str) == owner
}

fn old_owner(change: &Message) -> Option<String> {
    body::<(String, String, String)>(change)
        .map(|(_, old, _)| old)
        .filter(|old| !old.is_empty())
}

fn new_owner(change: &Message) -> Option<String> {
    body::<(String, String, String)>(change)
        .map(|(_, _, new)| new)
        .filter(|new| !new.is_empty())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WatchStep {
    Skip,
    Emit,
    Reread,
}

pub(super) fn step_presence<T>(
    present: &mut bool,
    cut: &Cut,
    state: &mut T,
    clear: impl FnOnce(&mut T),
    (seq, now): PresenceEvent,
) -> WatchStep {
    *present = now;
    if let Some(seq) = seq {
        cut.advance(seq);
    }
    if now {
        WatchStep::Reread
    } else {
        clear(state);
        WatchStep::Emit
    }
}

pub(super) fn step_signal<T>(
    present: bool,
    cut: &Cut,
    event: Drained<Message>,
    apply: impl FnOnce(&Message, &mut T) -> Option<bool>,
    state: &mut T,
) -> WatchStep {
    if !present {
        return WatchStep::Skip;
    }
    match event {
        Drained::Overflow(seq) => {
            if cut.passes_sequence(seq) {
                WatchStep::Reread
            } else {
                WatchStep::Skip
            }
        }
        Drained::Item(signal) => {
            if !cut.passes(&signal) {
                return WatchStep::Skip;
            }
            match apply(&signal, state) {
                Some(true) => WatchStep::Reread,
                Some(false) => WatchStep::Emit,
                None => WatchStep::Skip,
            }
        }
    }
}

struct PropertyTarget {
    bus: Connection,
    service: String,
    path: String,
    interface: String,
}

fn apply_properties_changed(
    interface: &str,
    signal: &Message,
    now: &mut Properties,
) -> Option<bool> {
    match body::<(String, Properties, Vec<String>)>(signal) {
        Some((of, _, _)) if of != interface => None,
        Some((_, delta, invalidated)) => {
            now.extend(delta);
            Some(!invalidated.is_empty())
        }
        None => Some(false),
    }
}

/// The properties of `interface` of `service`'s object at `path`: as they
/// are once this is ready, and again after each change and as the service
/// comes and goes; none while it is gone. With `start`, the first read
/// starts a service D-Bus can start that is not running.
///
/// # Errors
/// When they cannot be followed.
pub async fn watch_properties(
    bus: &Connection,
    (service, path, interface): (&str, &str, &str),
    start: bool,
) -> zbus::Result<impl Stream<Item = Properties> + use<>> {
    watch_properties_mode(bus, (service, path, interface), start, true).await
}

/// Like [`watch_properties`] with `start = true`, for on-demand D-Bus
/// services (such as `systemd-timedated` and `systemd-hostnamed`) that exit
/// after an idle timeout. Keeps the last read properties when the service
/// leaves the bus and re-reads them whenever it returns.
///
/// # Errors
/// When they cannot be followed.
pub async fn watch_activatable_properties(
    bus: &Connection,
    (service, path, interface): (&str, &str, &str),
) -> zbus::Result<impl Stream<Item = Properties> + use<>> {
    watch_properties_mode(bus, (service, path, interface), true, false).await
}

async fn watch_properties_mode(
    bus: &Connection,
    (service, path, interface): (&str, &str, &str),
    start: bool,
    clear_on_exit: bool,
) -> zbus::Result<impl Stream<Item = Properties> + use<>> {
    let cut = Cut::default();
    let rule = MatchRule::builder()
        .msg_type(message::Type::Signal)
        .path(path)?
        .interface(PROPERTIES)?
        .member("PropertiesChanged")?;
    let changed = followed_drained(bus, Some(service), rule).await?;
    let mut there = Box::pin(presence_sequenced(bus, service).await?);
    let (init_seq, running) = there.next().await.unwrap_or((None, false));
    if let Some(seq) = init_seq {
        cut.advance(seq);
    }
    let target = PropertyTarget {
        bus: bus.clone(),
        service: service.to_owned(),
        path: path.to_owned(),
        interface: interface.to_owned(),
    };
    let (now, present) = if running || start {
        read_properties(&target, &cut, &mut there, running).await
    } else {
        (Properties::new(), false)
    };
    let state = (there, changed, now.clone(), present, target);
    let later = futures_util::stream::unfold(state, move |mut state| {
        let cut = cut.clone();
        async move {
            let emitted = advance_properties(&mut state, &cut, clear_on_exit).await?;
            Some((emitted, state))
        }
    });
    Ok(futures_util::stream::once(std::future::ready(now)).chain(later))
}

async fn advance_properties<P: Stream<Item = PresenceEvent> + Unpin>(
    (there, changed, now, present, target): &mut (
        P,
        DrainedStream<Message>,
        Properties,
        bool,
        PropertyTarget,
    ),
    cut: &Cut,
    clear_on_exit: bool,
) -> Option<Properties> {
    loop {
        let step =
            next_property_step(target, cut, there, changed, now, present, clear_on_exit).await?;
        match step {
            WatchStep::Skip => continue,
            WatchStep::Emit => {}
            WatchStep::Reread => {
                let (read, next_present) = read_properties(target, cut, there, *present).await;
                *present = next_present;
                if !clear_on_exit && !*present && read.is_empty() && !now.is_empty() {
                    continue;
                }
                *now = read;
            }
        }
        return Some(now.clone());
    }
}

async fn next_property_step(
    target: &PropertyTarget,
    cut: &Cut,
    there: &mut (impl Stream<Item = PresenceEvent> + Unpin),
    changed: &mut (impl Stream<Item = Drained<Message>> + Unpin),
    now: &mut Properties,
    present: &mut bool,
    clear_on_exit: bool,
) -> Option<WatchStep> {
    match futures_util::future::select(there.next(), changed.next()).await {
        Either::Left((None, _)) | Either::Right((None, _)) => None,
        Either::Left((Some(event), _)) => Some(if clear_on_exit {
            step_presence(present, cut, now, HashMap::clear, event)
        } else {
            step_presence_retained(present, cut, event)
        }),
        Either::Right((Some(event), _)) => Some(step_signal(
            *present,
            cut,
            event,
            |signal, props| apply_properties_changed(&target.interface, signal, props),
            now,
        )),
    }
}

pub(super) fn step_presence_retained(
    present: &mut bool,
    cut: &Cut,
    (seq, now): PresenceEvent,
) -> WatchStep {
    *present = now;
    if let Some(seq) = seq {
        cut.advance(seq);
    }
    if now {
        WatchStep::Reread
    } else {
        WatchStep::Skip
    }
}

async fn read_state(
    call: impl AsyncFn() -> zbus::Result<Message>,
    cut: &Cut,
    there: &mut (impl Stream<Item = PresenceEvent> + Unpin),
) -> Option<zbus::Result<Message>> {
    loop {
        let mut present = None;
        let answer = draining(call(), there, |(seq, now)| {
            if let Some(seq) = seq {
                cut.advance(seq);
            }
            present = Some(now);
        })
        .await;
        cut.answered(&answer);
        match present {
            Some(true) => {}
            Some(false) => return None,
            None => return Some(answer),
        }
    }
}

async fn read_properties(
    target: &PropertyTarget,
    cut: &Cut,
    there: &mut (impl Stream<Item = PresenceEvent> + Unpin),
    was_present: bool,
) -> (Properties, bool) {
    let call = async || {
        get_all(
            &target.bus,
            &target.service,
            &target.path,
            &target.interface,
        )
        .await
    };
    match read_state(call, cut, there).await {
        Some(answer) => {
            let present = was_present || answer.is_ok();
            (
                properties_in(answer, &target.service, &target.path, &target.interface),
                present,
            )
        }
        None => (Properties::new(), false),
    }
}

/// What `GetManagedObjects` answers: each object's interfaces with their
/// properties.
pub type Objects = HashMap<OwnedObjectPath, HashMap<String, Properties>>;

/// `service`'s objects under `root`: as they are once this is ready, and
/// again after each change it tells of, and as it comes and goes; none
/// while it is gone. With `start`, the first read starts a service D-Bus
/// can start that is not running.
///
/// # Errors
/// When they cannot be followed.
pub async fn watch_objects(
    bus: &Connection,
    service: &str,
    root: &str,
    start: bool,
) -> zbus::Result<impl Stream<Item = Objects> + use<>> {
    let cut = Cut::default();
    let said = followed_drained(
        bus,
        Some(service),
        MatchRule::builder().msg_type(message::Type::Signal),
    )
    .await?;
    let mut there = Box::pin(presence_sequenced(bus, service).await?);
    let (init_seq, running) = there.next().await.unwrap_or((None, false));
    if let Some(seq) = init_seq {
        cut.advance(seq);
    }
    let names = (bus.clone(), service.to_owned(), root.to_owned());
    let (now, present) = if running || start {
        managed_objects(&names, &cut, &mut there, running).await
    } else {
        (Objects::new(), false)
    };
    let later = futures_util::stream::unfold(
        (there, said, now.clone(), present, names),
        move |(mut there, mut said, mut objects, mut present, names)| {
            let cut = cut.clone();
            async move {
                loop {
                    let step = next_object_step(
                        &names.2,
                        &cut,
                        &mut there,
                        &mut said,
                        &mut objects,
                        &mut present,
                    )
                    .await?;
                    match step {
                        WatchStep::Skip => continue,
                        WatchStep::Emit => {}
                        WatchStep::Reread => {
                            (objects, present) =
                                managed_objects(&names, &cut, &mut there, present).await;
                        }
                    }
                    return Some((objects.clone(), (there, said, objects, present, names)));
                }
            }
        },
    );
    Ok(futures_util::stream::once(std::future::ready(now)).chain(later))
}

async fn next_object_step(
    root: &str,
    cut: &Cut,
    there: &mut (impl Stream<Item = PresenceEvent> + Unpin),
    said: &mut (impl Stream<Item = Drained<Message>> + Unpin),
    objects: &mut Objects,
    present: &mut bool,
) -> Option<WatchStep> {
    match futures_util::future::select(there.next(), said.next()).await {
        Either::Left((None, _)) | Either::Right((None, _)) => None,
        Either::Left((Some(event), _)) => {
            Some(step_presence(present, cut, objects, HashMap::clear, event))
        }
        Either::Right((Some(event), _)) => Some(step_signal(
            *present,
            cut,
            event,
            |signal, objects| merged(objects, signal, root),
            objects,
        )),
    }
}

pub(super) fn merged(objects: &mut Objects, signal: &Message, root: &str) -> Option<bool> {
    let header = signal.header();
    let path = header.path()?;
    if root != "/" && path.as_str() != root && !path.starts_with(&format!("{root}/")) {
        return None;
    }
    match (header.interface()?.as_str(), header.member()?.as_str()) {
        (PROPERTIES, "PropertiesChanged") => {
            let (interface, changed, invalidated) =
                body::<(String, Properties, Vec<String>)>(signal)?;
            let properties = objects
                .get_mut(&OwnedObjectPath::from(path.to_owned()))?
                .get_mut(&interface)?;
            properties.extend(changed);
            Some(!invalidated.is_empty())
        }
        (OBJECT_MANAGER, "InterfacesAdded") => {
            let (object, added) = body::<(OwnedObjectPath, HashMap<String, Properties>)>(signal)?;
            objects.entry(object).or_default().extend(added);
            Some(false)
        }
        (OBJECT_MANAGER, "InterfacesRemoved") => {
            let (object, removed) = body::<(OwnedObjectPath, Vec<String>)>(signal)?;
            if let Some(interfaces) = objects.get_mut(&object) {
                interfaces.retain(|interface, _| !removed.contains(interface));
                if interfaces.is_empty() {
                    objects.remove(&object);
                }
            }
            Some(false)
        }
        _ => None,
    }
}

async fn managed_objects(
    (bus, service, root): &(Connection, String, String),
    cut: &Cut,
    there: &mut (impl Stream<Item = PresenceEvent> + Unpin),
    was_present: bool,
) -> (Objects, bool) {
    let call = async || {
        bus.call_method(
            Some(service.as_str()),
            root.as_str(),
            Some(OBJECT_MANAGER),
            "GetManagedObjects",
            &(),
        )
        .await
    };
    let Some(answer) = read_state(call, cut, there).await else {
        return (Objects::new(), false);
    };
    let present = was_present || answer.is_ok();
    let objects = match answer.and_then(|reply| reply.body().deserialize::<(Objects,)>()) {
        Ok((objects,)) => objects,
        Err(error) => {
            tracing::debug!("the objects of {service} are not read: {error}");
            Objects::new()
        }
    };
    (objects, present)
}

/// The signals `service` sends while it owns its name, from once this is
/// ready. The bus is asked only for signals from the name, but signals
/// another rule of the connection asks for come in beside them unchecked:
/// these are told apart by the unique name owning it.
///
/// # Errors
/// When they cannot be listened for.
pub async fn signals_of(
    bus: &Connection,
    service: &str,
) -> zbus::Result<impl Stream<Item = Message> + use<>> {
    followed(
        bus,
        Some(service),
        MatchRule::builder().msg_type(message::Type::Signal),
    )
    .await
}
