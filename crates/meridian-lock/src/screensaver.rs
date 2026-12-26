//! `org.freedesktop.ScreenSaver` on the session bus: lets applications inhibit
//! idle dimming, blanking and locking, releasing their cookies automatically
//! when their bus connection leaves the bus.

use std::{
    collections::HashMap,
    future::Future,
    pin::{Pin, pin},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use futures_util::StreamExt as _;
use meridian_loop::bus;
use zbus::{
    Connection,
    fdo::{self, RequestNameFlags},
    message::Header,
};

const NAME: &str = "org.freedesktop.ScreenSaver";
const PRIMARY_PATH: &str = "/org/freedesktop/ScreenSaver";
const SHORT_PATH: &str = "/ScreenSaver";
/// Caps total active cookies across the session so runaway callers cannot grow
/// memory without bound.
const MAX_INHIBITS: usize = 256;
/// Caps active cookies per bus connection so one misbehaving client cannot
/// exhaust the session's table.
const MAX_INHIBITS_PER_CALLER: usize = 64;
/// Caps queued screen saver events from D-Bus callers to the main loop.
const MAX_EVENTS: usize = 64;
/// Throttles `SimulateUserActivity` forwards so D-Bus bursts cannot flood the
/// compositor control socket.
const ACTIVITY_MIN_INTERVAL: Duration = Duration::from_secs(1);

type CallerAllowed = Arc<dyn Fn(&str) -> Pin<Box<dyn Future<Output = bool> + Send>> + Send + Sync>;

/// Events delivered from D-Bus callers to the main loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Inhibited(bool),
    Lock,
    Activity,
}

#[derive(Default)]
struct State {
    next_cookie: u32,
    entries: HashMap<u32, String>,
    per_sender: HashMap<String, usize>,
    last_activity: Option<Instant>,
}

impl State {
    fn add(&mut self, sender: String) -> Result<(u32, bool), fdo::Error> {
        if self.entries.len() >= MAX_INHIBITS
            || self.per_sender.get(&sender).copied().unwrap_or(0) >= MAX_INHIBITS_PER_CALLER
        {
            return Err(fdo::Error::LimitsExceeded(
                "too many active screen saver inhibitions".to_owned(),
            ));
        }
        let was_empty = self.entries.is_empty();
        let mut cookie = self.next_cookie;
        loop {
            cookie = cookie.wrapping_add(1);
            if cookie != 0 && !self.entries.contains_key(&cookie) {
                break;
            }
        }
        self.next_cookie = cookie;
        *self.per_sender.entry(sender.clone()).or_default() += 1;
        self.entries.insert(cookie, sender);
        Ok((cookie, was_empty))
    }

    fn remove(&mut self, cookie: u32, sender: &str) -> Result<bool, fdo::Error> {
        if self.entries.get(&cookie).map(String::as_str) != Some(sender) {
            return Err(fdo::Error::InvalidArgs(
                "unknown inhibition cookie".to_owned(),
            ));
        }
        self.entries.remove(&cookie);
        if let Some(count) = self.per_sender.get_mut(sender) {
            *count -= 1;
            if *count == 0 {
                self.per_sender.remove(sender);
            }
        }
        Ok(self.entries.is_empty())
    }

    fn remove_sender(&mut self, sender: &str) -> bool {
        if self.per_sender.remove(sender).is_none() {
            return false;
        }
        let was_non_empty = !self.entries.is_empty();
        self.entries.retain(|_, owner| owner != sender);
        was_non_empty && self.entries.is_empty()
    }

    fn tracked_senders(&self) -> Vec<String> {
        self.per_sender.keys().cloned().collect()
    }

    fn prune_senders(&mut self, gone: &[String]) -> bool {
        let mut ended = false;
        for sender in gone {
            ended |= self.remove_sender(sender);
        }
        ended
    }
}

struct Shared {
    state: Mutex<State>,
    locked: Arc<AtomicBool>,
    events: async_channel::Sender<Event>,
    caller_allowed: CallerAllowed,
    lock_pending: AtomicBool,
    activity_pending: AtomicBool,
    inhibit_dirty: AtomicBool,
}

impl Shared {
    fn new(
        locked: Arc<AtomicBool>,
        caller_allowed: CallerAllowed,
    ) -> (Arc<Self>, async_channel::Receiver<Event>) {
        let (events_tx, events_rx) = async_channel::bounded(MAX_EVENTS);
        let shared = Arc::new(Self {
            state: Mutex::default(),
            locked,
            events: events_tx,
            caller_allowed,
            lock_pending: AtomicBool::new(false),
            activity_pending: AtomicBool::new(false),
            inhibit_dirty: AtomicBool::new(false),
        });
        (shared, events_rx)
    }

    async fn require_unsandboxed(&self, header: &Header<'_>) -> fdo::Result<()> {
        let sender = header
            .sender()
            .map(zbus::names::UniqueName::as_str)
            .ok_or_else(|| fdo::Error::AccessDenied("missing bus sender".to_owned()))?;
        if !(self.caller_allowed)(sender).await {
            return Err(fdo::Error::AccessDenied(
                "sandboxed callers cannot control the screen saver".to_owned(),
            ));
        }
        Ok(())
    }

    fn emit_inhibited(&self, inhibited: bool) {
        if let Err(async_channel::TrySendError::Full(_)) =
            self.events.try_send(Event::Inhibited(inhibited))
        {
            self.inhibit_dirty.store(true, Ordering::Release);
            // Retry once after publishing `inhibit_dirty` so a consumer that
            // drained the channel in between cannot park without seeing it.
            let _ = self.events.try_send(Event::Inhibited(inhibited));
        }
    }

    fn add(&self, sender: String) -> fdo::Result<u32> {
        let mut state = self.state.lock().expect("screen saver state");
        let (cookie, started) = state.add(sender)?;
        if started {
            self.emit_inhibited(true);
        }
        Ok(cookie)
    }

    fn remove(&self, cookie: u32, sender: &str) -> fdo::Result<()> {
        let mut state = self.state.lock().expect("screen saver state");
        if state.remove(cookie, sender)? {
            self.emit_inhibited(false);
        }
        Ok(())
    }

    fn remove_sender(&self, sender: &str) {
        let mut state = self.state.lock().expect("screen saver state");
        if state.remove_sender(sender) {
            self.emit_inhibited(false);
        }
    }

    fn prune_senders(&self, gone: &[String]) {
        let mut state = self.state.lock().expect("screen saver state");
        if state.prune_senders(gone) {
            self.emit_inhibited(false);
        }
    }

    fn request_lock(&self) -> bool {
        if self
            .lock_pending
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return false;
        }
        if self.events.try_send(Event::Lock).is_err() {
            self.lock_pending.store(false, Ordering::Release);
            return false;
        }
        true
    }

    fn request_activity_at(&self, now: Instant) -> bool {
        let mut state = self.state.lock().expect("screen saver state");
        if state
            .last_activity
            .is_some_and(|last| now.saturating_duration_since(last) < ACTIVITY_MIN_INTERVAL)
        {
            return false;
        }
        if self
            .activity_pending
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return false;
        }
        if self.events.try_send(Event::Activity).is_err() {
            self.activity_pending.store(false, Ordering::Release);
            return false;
        }
        state.last_activity = Some(now);
        true
    }

    fn clear_dispatched(&self, event: Event) -> Event {
        match event {
            Event::Inhibited(_) => {
                self.inhibit_dirty.store(false, Ordering::Release);
                Event::Inhibited(self.is_inhibited())
            }
            Event::Lock => {
                self.lock_pending.store(false, Ordering::Release);
                Event::Lock
            }
            Event::Activity => {
                self.activity_pending.store(false, Ordering::Release);
                Event::Activity
            }
        }
    }

    fn is_inhibited(&self) -> bool {
        !self
            .state
            .lock()
            .expect("screen saver state")
            .entries
            .is_empty()
    }
}

#[derive(Clone)]
struct ScreenSaverIface(Arc<Shared>);

#[zbus::interface(name = "org.freedesktop.ScreenSaver")]
impl ScreenSaverIface {
    #[expect(
        clippy::needless_pass_by_value,
        reason = "zbus injects the message header by value"
    )]
    fn inhibit(
        &self,
        #[zbus(header)] header: Header<'_>,
        application_name: &str,
        reason_for_inhibit: &str,
    ) -> fdo::Result<u32> {
        let sender = header
            .sender()
            .map(|name| name.as_str().to_owned())
            .ok_or_else(|| fdo::Error::Failed("missing bus sender".to_owned()))?;
        tracing::debug!(
            sender = %sender,
            app = application_name,
            reason = reason_for_inhibit,
            "screen saver inhibited"
        );
        self.0.add(sender)
    }

    #[zbus(name = "UnInhibit")]
    #[expect(
        clippy::needless_pass_by_value,
        reason = "zbus injects the message header by value"
    )]
    fn un_inhibit(&self, #[zbus(header)] header: Header<'_>, cookie: u32) -> fdo::Result<()> {
        let sender = header
            .sender()
            .map(zbus::names::UniqueName::as_str)
            .ok_or_else(|| fdo::Error::Failed("missing bus sender".to_owned()))?;
        self.0.remove(cookie, sender)
    }

    fn get_active(&self) -> bool {
        self.0.locked.load(Ordering::Acquire)
    }

    async fn lock(&self, #[zbus(header)] header: Header<'_>) -> fdo::Result<()> {
        self.0.require_unsandboxed(&header).await?;
        self.0.request_lock();
        Ok(())
    }

    async fn simulate_user_activity(&self, #[zbus(header)] header: Header<'_>) -> fdo::Result<()> {
        self.0.require_unsandboxed(&header).await?;
        if !self.0.locked.load(Ordering::Acquire) {
            self.0.request_activity_at(Instant::now());
        }
        Ok(())
    }

    #[zbus(signal)]
    async fn active_changed(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        active: bool,
    ) -> zbus::Result<()>;
}

/// Active `org.freedesktop.ScreenSaver` service on the session bus.
pub struct ScreenSaver {
    bus: Connection,
    locked: Arc<AtomicBool>,
    _watch: meridian_loop::Task,
    _dispatch: meridian_loop::Task,
}

impl ScreenSaver {
    pub fn start(bus: Connection, locked: bool, on_event: impl Fn(Event) + 'static) -> Self {
        let locked = Arc::new(AtomicBool::new(locked));
        let check_bus = bus.clone();
        let caller_allowed: CallerAllowed = Arc::new(move |sender| {
            let bus = check_bus.clone();
            let sender = sender.to_owned();
            Box::pin(caller_unsandboxed(bus, sender))
        });
        let (shared, events_rx) = Shared::new(Arc::clone(&locked), caller_allowed);
        let watch = meridian_loop::Task::start(serve_and_watch(bus.clone(), Arc::clone(&shared)));
        let dispatch = meridian_loop::Task::start(async move {
            while let Ok(event) = events_rx.recv().await {
                on_event(shared.clear_dispatched(event));
                if shared.inhibit_dirty.swap(false, Ordering::AcqRel) {
                    on_event(Event::Inhibited(shared.is_inhibited()));
                }
            }
        });
        Self {
            bus,
            locked,
            _watch: watch,
            _dispatch: dispatch,
        }
    }

    pub fn set_locked(&self, locked: bool) {
        if self.locked.swap(locked, Ordering::AcqRel) == locked {
            return;
        }
        let bus = self.bus.clone();
        meridian_loop::spawn(async move {
            for path in [PRIMARY_PATH, SHORT_PATH] {
                if let Ok(iface) = bus
                    .object_server()
                    .interface::<_, ScreenSaverIface>(path)
                    .await
                    && let Err(error) =
                        ScreenSaverIface::active_changed(iface.signal_emitter(), locked).await
                {
                    tracing::warn!("could not emit ScreenSaver ActiveChanged on {path}: {error}");
                }
            }
        });
    }
}

async fn caller_unsandboxed(bus: Connection, sender: String) -> bool {
    let Ok(name) = zbus::names::BusName::try_from(sender.as_str()) else {
        return false;
    };
    let Ok(dbus) = fdo::DBusProxy::builder(&bus)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await
    else {
        return false;
    };
    let Ok(pid) = dbus.get_connection_unix_process_id(name).await else {
        return false;
    };
    meridian_loop::off_thread(move || !meridian_desktop::access::sandboxed(pid))
        .await
        .unwrap_or(false)
}

fn disconnected_sender<'a>(name: &str, old: &'a str, new: &str) -> Option<&'a str> {
    (name.starts_with(':') && new.is_empty() && !old.is_empty()).then_some(old)
}

async fn reconcile_senders(bus: &Connection, shared: &Arc<Shared>) {
    let tracked = shared
        .state
        .lock()
        .expect("screen saver state")
        .tracked_senders();
    if tracked.is_empty() {
        return;
    }
    let dbus = match fdo::DBusProxy::builder(bus)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await
    {
        Ok(dbus) => dbus,
        Err(error) => {
            tracing::warn!(
                "could not build D-Bus proxy to reconcile screen saver senders: {error}"
            );
            return;
        }
    };
    let mut gone = Vec::new();
    for sender in tracked {
        let Ok(name) = zbus::names::BusName::try_from(sender.as_str()) else {
            gone.push(sender);
            continue;
        };
        match dbus.name_has_owner(name).await {
            Ok(false) => gone.push(sender),
            Ok(true) => {}
            Err(error) => {
                tracing::warn!("could not check screen saver sender {sender}: {error}");
            }
        }
    }
    if gone.is_empty() {
        return;
    }
    shared.prune_senders(&gone);
}

async fn serve_and_watch(bus: Connection, shared: Arc<Shared>) {
    let owners = match bus::signals_with_overflow(
        &bus,
        (None, "/org/freedesktop/DBus", "org.freedesktop.DBus"),
        Some("NameOwnerChanged"),
    )
    .await
    {
        Ok(owners) => owners,
        Err(error) => {
            tracing::warn!("cannot follow bus disconnects for {NAME}: {error}");
            return;
        }
    };
    let iface = ScreenSaverIface(Arc::clone(&shared));
    for path in [PRIMARY_PATH, SHORT_PATH] {
        if let Err(error) = bus.object_server().at(path, iface.clone()).await {
            tracing::warn!("cannot expose {NAME} at {path}: {error}");
            return;
        }
    }
    if let Err(error) = bus
        .request_name_with_flags(NAME, RequestNameFlags::DoNotQueue.into())
        .await
    {
        tracing::warn!("cannot claim {NAME} on the session bus: {error}");
        return;
    }
    let mut owners = pin!(owners);
    while let Some(event) = owners.next().await {
        match event {
            bus::SignalEvent::Overflow => {
                reconcile_senders(&bus, &shared).await;
            }
            bus::SignalEvent::Message(signal) => {
                if signal
                    .header()
                    .sender()
                    .is_none_or(|sender| sender.as_str() != "org.freedesktop.DBus")
                {
                    continue;
                }
                let Ok((name, old, new)) = signal.body().deserialize::<(String, String, String)>()
                else {
                    continue;
                };
                if let Some(departed) = disconnected_sender(&name, &old, &new) {
                    shared.remove_sender(departed);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
