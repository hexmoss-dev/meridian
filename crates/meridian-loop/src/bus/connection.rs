use std::{
    cell::Cell,
    collections::{HashMap, VecDeque},
    pin::{Pin, pin},
    rc::{Rc, Weak},
    sync::{Arc, Mutex, OnceLock, PoisonError},
    task::{Context, Poll, Waker},
};

use futures_util::{
    FutureExt, Stream, StreamExt,
    future::{AbortHandle, Either, abortable},
    stream::FuturesUnordered,
};
use zbus::{
    Connection, DynamicType, MessageStream, Variant,
    fdo::{self, DBusProxy},
    message::{self, Message},
    proxy::CacheProperties,
};

use super::{Refusal, Return, body};
use crate::Task;

type Job<S> = Box<dyn FnOnce(&Rc<S>) + Send>;

/// Calls taken on zbus's thread for `S`, which lives on the loop's.
pub struct Calls<S>(async_channel::Sender<Job<S>>);

impl<S: 'static> Calls<S> {
    /// Answers the calls on the loop's thread for as long as `shared`
    /// lives.
    pub fn serve(shared: Weak<S>) -> Self {
        let (sender, jobs) = async_channel::unbounded::<Job<S>>();
        crate::spawn(async move {
            while let Ok(job) = jobs.recv().await {
                let Some(shared) = shared.upgrade() else {
                    return;
                };
                job(&shared);
            }
        });
        Self(sender)
    }

    /// Runs `job` on the loop's thread and waits for what it answers, now
    /// or later.
    ///
    /// # Errors
    ///
    /// The service is stopping.
    pub async fn ask<T: Send + 'static>(
        &self,
        job: impl FnOnce(&Rc<S>, Answer<T>) + Send + 'static,
    ) -> fdo::Result<T> {
        let (answer, answered) = async_channel::bounded(1);
        self.0
            .send(Box::new(move |shared| job(shared, Answer(answer))))
            .await
            .map_err(stopping)?;
        answered.recv().await.map_err(stopping)
    }

    /// Runs `job` on the loop's thread, answering the call at once.
    ///
    /// # Errors
    ///
    /// The service is stopping.
    pub async fn run(&self, job: impl FnOnce(&Rc<S>) + Send + 'static) -> fdo::Result<()> {
        self.ask(move |shared, answer| {
            job(shared);
            answer.give(());
        })
        .await
    }
}

fn stopping(_: impl std::error::Error) -> fdo::Error {
    fdo::Error::Failed("the service is stopping".to_owned())
}

/// The answer to one call.
pub struct Answer<T>(async_channel::Sender<T>);

impl<T> Answer<T> {
    pub fn give(self, value: T) {
        // The caller gone meanwhile has nobody to tell.
        let _ = self.0.try_send(value);
    }
}

/// Signals sent from the loop's thread in the order they are made.
#[derive(Clone)]
pub struct Outbox(async_channel::Sender<Message>);

impl Outbox {
    /// Sends on the loop of this thread.
    pub fn new(connection: &Connection) -> Self {
        let (outbox, sending) = Self::sending(connection);
        crate::spawn(sending);
        outbox
    }

    /// An outbox, and what sends what is given to it, to be run on
    /// whichever executor the thread has.
    pub fn sending(connection: &Connection) -> (Self, impl Future<Output = ()> + use<>) {
        let (sender, messages) = async_channel::unbounded::<Message>();
        let connection = connection.clone();
        let sending = async move {
            while let Ok(message) = messages.recv().await {
                if let Err(error) = connection.send(&message).await {
                    tracing::warn!("could not send a message: {error}");
                }
            }
        };
        (Self(sender), sending)
    }

    /// Sends what was given so far and nothing after: the sending future
    /// ends once it is out.
    pub fn close(&self) {
        self.0.close();
    }

    /// Sends `message` after what was given before it.
    pub fn send(&self, message: Message) {
        // Only once the loop is gone, with nobody left to send to.
        let _ = self.0.try_send(message);
    }

    pub fn signal<B>(&self, path: &str, interface: &str, member: &str, body: &B)
    where
        B: serde::Serialize + DynamicType,
    {
        self.signal_to(None, path, interface, member, body);
    }

    /// A signal for `destination` alone, or for anyone listening.
    pub fn signal_to<B>(
        &self,
        destination: Option<&str>,
        path: &str,
        interface: &str,
        member: &str,
        body: &B,
    ) where
        B: serde::Serialize + DynamicType,
    {
        let mut builder = Message::signal(path, interface, member);
        if let Some(destination) = destination {
            builder = builder.destination(destination);
        }
        match builder.build(body) {
            Ok(message) => self.send(message),
            Err(error) => tracing::warn!("could not make {interface}.{member}: {error}"),
        }
    }

    /// Emits `PropertiesChanged` for `changed`, unless nothing did.
    pub fn properties_changed(
        &self,
        path: &str,
        interface: &str,
        changed: &HashMap<&str, Variant<'_>>,
    ) {
        if changed.is_empty() {
            return;
        }
        self.signal(
            path,
            "org.freedesktop.DBus.Properties",
            "PropertiesChanged",
            &(interface, changed, Vec::<&str>::new()),
        );
    }

    /// Answers `call` after what was given before, unless its caller wants
    /// no answer.
    pub fn reply(&self, call: &Message, answer: Result<Return, Refusal>) {
        let header = call.header();
        if header
            .primary()
            .flags()
            .contains(message::Flags::NO_REPLY_EXPECTED)
        {
            return;
        }
        let reply = match answer {
            Ok(reply) => (reply.0)(Message::method_return(&header)),
            Err((name, why)) => Message::error(&header, name).build(&(why,)),
        };
        match reply {
            Ok(reply) => self.send(reply),
            Err(error) => tracing::warn!("cannot answer a call: {error}"),
        }
    }
}

/// Calls `gone` once `name` has no owner, as when a caller has left the bus
/// or never stayed; it is not called when the task is dropped first.
pub fn when_gone(connection: &Connection, name: String, gone: impl FnOnce() + 'static) -> Task {
    let connection = connection.clone();
    Task::start(async move {
        if let Err(error) = until_gone(&connection, &name).await {
            tracing::warn!("{name} is not followed on the bus: {error}");
            return;
        }
        gone();
    })
}

async fn until_gone(connection: &Connection, name: &str) -> zbus::Result<()> {
    let mut owners = pin!(owners(connection, name).await?);
    let Some(Some(initial)) = owners.next().await else {
        return Ok(());
    };
    while let Some(owner) = owners.next().await {
        if owner.as_deref() != Some(initial.as_str()) {
            break;
        }
    }
    Ok(())
}

type BackgroundJob = Pin<Box<dyn Future<Output = ()> + Send>>;

/// A task running on the shared background D-Bus worker thread, canceled on
/// drop unless detached.
#[must_use = "dropped, the task is canceled"]
pub struct BackgroundTask(Option<AbortHandle>);

impl BackgroundTask {
    /// Lets the task run to completion after this handle is dropped.
    pub fn detach(mut self) {
        self.0 = None;
    }
}

impl Drop for BackgroundTask {
    fn drop(&mut self) {
        if let Some(handle) = self.0.take() {
            handle.abort();
        }
    }
}

fn background_sender() -> &'static async_channel::Sender<BackgroundJob> {
    static SENDER: OnceLock<async_channel::Sender<BackgroundJob>> = OnceLock::new();
    SENDER.get_or_init(|| {
        let (tx, rx) = async_channel::unbounded::<BackgroundJob>();
        std::thread::Builder::new()
            .name("meridian-bus".to_owned())
            .spawn(move || {
                async_io::block_on(drive_background_tasks(rx));
            })
            .expect("spawn meridian-bus thread");
        tx
    })
}

async fn drive_background_tasks(rx: async_channel::Receiver<BackgroundJob>) {
    let mut tasks = FuturesUnordered::<BackgroundJob>::new();
    loop {
        if tasks.is_empty() {
            let Ok(job) = rx.recv().await else {
                break;
            };
            tasks.push(job);
            continue;
        }
        match futures_util::future::select(pin!(rx.recv()), tasks.next()).await {
            Either::Left((Ok(job), _)) => tasks.push(job),
            Either::Left((Err(_), _)) => break,
            Either::Right(_) => {}
        }
    }
}

/// Runs `future` on the shared background D-Bus worker thread so signal drains
/// and fire-and-forget bus tasks make progress even outside a [`crate::Loop`].
pub fn spawn(future: impl Future<Output = ()> + Send + 'static) -> BackgroundTask {
    let (future, handle) = abortable(future);
    let _ = background_sender().send_blocking(Box::pin(async move {
        if let Err(payload) = std::panic::AssertUnwindSafe(future).catch_unwind().await {
            tracing::error!(
                "bus background task panicked: {}",
                crate::panic_message(payload.as_ref())
            );
        }
    }));
    BackgroundTask(Some(handle))
}

/// Messages held per continuously drained D-Bus stream before older unread
/// items are dropped and an overflow sequence is reported.
pub(super) const MAX_QUEUED_SIGNALS: usize = 256;

#[derive(Debug)]
pub(super) enum Drained<T> {
    Item(T),
    Overflow(message::Sequence),
}

struct QueueState<T> {
    items: VecDeque<T>,
    overflow_at: Option<message::Sequence>,
    closed: bool,
    waker: Option<Waker>,
}

pub(super) struct DrainedStream<T> {
    shared: Arc<Mutex<QueueState<T>>>,
    _task: BackgroundTask,
}

impl<T> Stream for DrainedStream<T> {
    type Item = Drained<T>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let mut state = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(seq) = state.overflow_at.take() {
            return Poll::Ready(Some(Drained::Overflow(seq)));
        }
        if let Some(item) = state.items.pop_front() {
            return Poll::Ready(Some(Drained::Item(item)));
        }
        if state.closed {
            return Poll::Ready(None);
        }
        state.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}

fn push_bounded(state: &mut QueueState<Message>, message: Message) {
    if state.items.len() >= MAX_QUEUED_SIGNALS
        && let Some(dropped) = state.items.pop_front()
    {
        let seq = dropped.recv_position();
        state.overflow_at = Some(state.overflow_at.map_or(seq, |prev| prev.max(seq)));
    }
    state.items.push_back(message);
}

pub(super) fn drain_messages<S>(initial: Vec<Message>, stream: S) -> DrainedStream<Message>
where
    S: Stream<Item = Message> + Send + 'static,
{
    let mut state = QueueState {
        items: VecDeque::new(),
        overflow_at: None,
        closed: false,
        waker: None,
    };
    for message in initial {
        push_bounded(&mut state, message);
    }
    let shared = Arc::new(Mutex::new(state));
    let sink = Arc::clone(&shared);
    let task = spawn(async move {
        let mut stream = pin!(stream);
        while let Some(message) = stream.next().await {
            let mut state = sink.lock().unwrap_or_else(PoisonError::into_inner);
            push_bounded(&mut state, message);
            if let Some(waker) = state.waker.take() {
                waker.wake();
            }
        }
        let mut state = sink.lock().unwrap_or_else(PoisonError::into_inner);
        state.closed = true;
        if let Some(waker) = state.waker.take() {
            waker.wake();
        }
    });
    DrainedStream {
        shared,
        _task: task,
    }
}

type OwnerChange = (message::Sequence, Option<String>);

struct OwnerState {
    lost: Option<message::Sequence>,
    latest: Option<OwnerChange>,
    closed: bool,
    waker: Option<Waker>,
}

struct OwnerStream {
    shared: Arc<Mutex<OwnerState>>,
    _task: BackgroundTask,
}

impl Stream for OwnerStream {
    type Item = OwnerChange;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let mut state = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(lost_seq) = state.lost.take()
            && let Some((latest_seq, Some(_))) = &state.latest
            && lost_seq < *latest_seq
        {
            return Poll::Ready(Some((lost_seq, None)));
        }
        if let Some(value) = state.latest.take() {
            return Poll::Ready(Some(value));
        }
        if state.closed {
            return Poll::Ready(None);
        }
        state.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}

fn drain_owners<S>(stream: S) -> OwnerStream
where
    S: Stream<Item = OwnerChange> + Send + 'static,
{
    let shared = Arc::new(Mutex::new(OwnerState {
        lost: None,
        latest: None,
        closed: false,
        waker: None,
    }));
    let sink = Arc::clone(&shared);
    let task = spawn(async move {
        let mut stream = pin!(stream);
        while let Some((seq, owner)) = stream.next().await {
            let mut state = sink.lock().unwrap_or_else(PoisonError::into_inner);
            if owner.is_none() {
                state.lost = Some(seq);
            }
            state.latest = Some((seq, owner));
            if let Some(waker) = state.waker.take() {
                waker.wake();
            }
        }
        let mut state = sink.lock().unwrap_or_else(PoisonError::into_inner);
        state.closed = true;
        if let Some(waker) = state.waker.take() {
            waker.wake();
        }
    });
    OwnerStream {
        shared,
        _task: task,
    }
}

/// The session bus, over one connection the process shares.
///
/// # Errors
/// When there is no session bus.
pub async fn session() -> zbus::Result<Connection> {
    static SESSION: Mutex<SharedSlot> = Mutex::new(SharedSlot::new());
    shared(&SESSION, Connection::session).await
}

/// The system bus, over one connection the process shares.
///
/// # Errors
/// When there is no system bus.
pub async fn system() -> zbus::Result<Connection> {
    static SYSTEM: Mutex<SharedSlot> = Mutex::new(SharedSlot::new());
    shared(&SYSTEM, Connection::system).await
}

pub(super) struct SharedSlot {
    pub(super) connection: Option<Connection>,
    connecting: bool,
    waiters: Vec<async_channel::Sender<()>>,
}

impl SharedSlot {
    pub(super) const fn new() -> Self {
        Self {
            connection: None,
            connecting: false,
            waiters: Vec::new(),
        }
    }
}

struct ConnectingGuard<'a>(&'a Mutex<SharedSlot>);

impl Drop for ConnectingGuard<'_> {
    fn drop(&mut self) {
        let mut slot = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        slot.connecting = false;
        for waiter in slot.waiters.drain(..) {
            let _ = waiter.try_send(());
        }
    }
}

pub(super) async fn shared<F>(
    kept: &Mutex<SharedSlot>,
    mut connect: impl FnMut() -> F,
) -> zbus::Result<Connection>
where
    F: Future<Output = zbus::Result<Connection>>,
{
    loop {
        let wait = {
            let mut slot = kept.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(connection) = slot.connection.as_ref() {
                if !connection.is_closed() {
                    return Ok(connection.clone());
                }
                slot.connection = None;
            }
            if slot.connecting {
                let (tx, rx) = async_channel::bounded(1);
                slot.waiters.push(tx);
                Some(rx)
            } else {
                slot.connecting = true;
                None
            }
        };
        if let Some(rx) = wait {
            let _ = rx.recv().await;
            continue;
        }
        let guard = ConnectingGuard(kept);
        let connection = connect().await?;
        {
            let mut slot = kept.lock().unwrap_or_else(PoisonError::into_inner);
            slot.connection = Some(connection.clone());
        }
        drop(guard);
        return Ok(connection);
    }
}

pub(super) type PresenceEvent = (Option<message::Sequence>, bool);

/// Whether `name` has an owner on the bus: as it is once this is ready,
/// then each time it comes or goes.
///
/// # Errors
/// When it cannot be followed.
pub async fn presence(
    bus: &Connection,
    name: &str,
) -> zbus::Result<impl Stream<Item = bool> + use<>> {
    Ok(owners(bus, name).await?.map(|owner| owner.is_some()))
}

pub(super) async fn presence_sequenced(
    bus: &Connection,
    name: &str,
) -> zbus::Result<impl Stream<Item = PresenceEvent> + use<>> {
    Ok(owners_sequenced(bus, name)
        .await?
        .map(|(seq, owner)| (seq, owner.is_some())))
}

/// The unique name owning `name` on the bus, none while nobody does: as
/// it is once this is ready, then each time it changes.
///
/// # Errors
/// When it cannot be followed.
pub async fn owners(
    bus: &Connection,
    name: &str,
) -> zbus::Result<impl Stream<Item = Option<String>> + use<>> {
    Ok(owners_sequenced(bus, name).await?.map(|(_, owner)| owner))
}

/// Sends `GetNameOwner` for `name` and returns the raw reply message (whether
/// `MethodReturn` or `Error`) alongside the unique owner name if any, keeping
/// `recv_position()` even when `zbus` would parse `NameHasNoOwner` into `Error::FDO`.
pub(super) async fn raw_name_owner_reply(
    bus: &Connection,
    name: &str,
) -> zbus::Result<(Message, Option<String>)> {
    let mut builder = Message::method_call("/org/freedesktop/DBus", "GetNameOwner")
        .destination("org.freedesktop.DBus")
        .interface("org.freedesktop.DBus");
    if let Some(sender) = bus.unique_name() {
        builder = builder.sender(sender);
    }
    let call = builder.build(&(name,))?;
    let serial = call.primary_header().serial_num();
    let mut replies = MessageStream::from(bus);
    bus.send(&call).await?;
    while let Some(incoming) = replies.next().await {
        let message = incoming?;
        if matches!(
            message.message_type(),
            message::Type::MethodReturn | message::Type::Error
        ) && message.header().reply_serial() == Some(serial)
        {
            let owner = (message.message_type() == message::Type::MethodReturn)
                .then(|| body::<String>(&message))
                .flatten();
            return Ok((message, owner));
        }
    }
    Err(zbus::Error::InputOutput(Arc::new(std::io::Error::new(
        std::io::ErrorKind::UnexpectedEof,
        "D-Bus connection closed waiting for GetNameOwner",
    ))))
}

async fn owners_sequenced(
    bus: &Connection,
    name: &str,
) -> zbus::Result<impl Stream<Item = (Option<message::Sequence>, Option<String>)> + use<>> {
    let owners = DBusProxy::builder(bus)
        .cache_properties(CacheProperties::No)
        .build()
        .await?;
    let cut = Cut::default();
    let raw = owners
        .receive_name_owner_changed_with_args(&[(0, name)])
        .await?
        .filter_map(|change| {
            let seq = change.message().recv_position();
            let next = change
                .args()
                .ok()
                .map(|args| (seq, args.new_owner().as_ref().map(ToString::to_string)));
            std::future::ready(next)
        });
    let changes = drain_owners(raw);
    let (init_seq, now) = match raw_name_owner_reply(bus, name).await {
        Ok((reply, owner)) => {
            let seq = reply.recv_position();
            cut.advance(seq);
            (Some(seq), owner)
        }
        Err(_) => (None, None),
    };
    let changes = changes.filter_map(move |(seq, owner)| {
        let keep = cut.passes_sequence(seq);
        std::future::ready(keep.then_some((Some(seq), owner)))
    });
    Ok(futures_util::stream::once(std::future::ready((init_seq, now))).chain(changes))
}

/// Where a stream of a connection's signals goes on from after a call
/// that read the state they change. Those the connection received before
/// the answer are skipped, for the answer has them already, and those after
/// it are kept, however many are queued by the time the answer is taken.
/// Only for signals of the sender that answers whose effect the answer
/// holds: events, as of what a user did, and what others say, as the bus
/// of the sender coming or going, are never cut.
#[derive(Clone, Default)]
pub struct Cut(Rc<Cell<Option<message::Sequence>>>);

impl Cut {
    /// Whether the connection received `message` after the answer last cut
    /// at.
    pub fn passes(&self, message: &Message) -> bool {
        self.passes_sequence(message.recv_position())
    }

    pub(super) fn passes_sequence(&self, seq: message::Sequence) -> bool {
        self.0.get().is_none_or(|answer| seq > answer)
    }

    /// [`Cut::passes`], for [`StreamExt::filter`].
    pub fn passing(&self) -> impl FnMut(&Message) -> std::future::Ready<bool> + use<> {
        let cut = self.clone();
        move |message| std::future::ready(cut.passes(message))
    }

    /// Awaits `call`, made on the connection `stream` is of, while taking
    /// from `stream` and dropping what it takes (see [`draining`]), then
    /// cuts at its answer.
    ///
    /// # Errors
    /// What the call fails with.
    pub async fn at<S: Stream + Unpin>(
        &self,
        call: impl Future<Output = zbus::Result<Message>>,
        stream: &mut S,
    ) -> zbus::Result<Message> {
        let answer = draining(call, stream, drop).await;
        self.answered(&answer);
        answer
    }

    pub(super) fn advance(&self, seq: message::Sequence) {
        let next = self.0.get().map_or(seq, |prev| prev.max(seq));
        self.0.set(Some(next));
    }

    /// Cuts at `answer`, a refusal too.
    pub fn answered(&self, answer: &zbus::Result<Message>) {
        if let Ok(reply) | Err(zbus::Error::MethodError(_, _, reply)) = answer {
            self.advance(reply.recv_position());
        }
    }
}

/// Awaits `call` while handing `taken` what `stream` hears meanwhile. A
/// stream nobody takes from holds at most 64 messages, then stops the
/// connection's reader: the answer to `call` and to every other call on
/// the connection would wait behind it for good. The call is polled
/// first, so all that is taken came before its answer.
pub async fn draining<T, S: Stream + Unpin>(
    call: impl Future<Output = T>,
    stream: &mut S,
    mut taken: impl FnMut(S::Item),
) -> T {
    let mut call = std::pin::pin!(call);
    loop {
        match futures_util::future::select(call.as_mut(), stream.next()).await {
            futures_util::future::Either::Left((answer, _)) => return answer,
            futures_util::future::Either::Right((Some(item), _)) => taken(item),
            futures_util::future::Either::Right((None, _)) => return call.await,
        }
    }
}
