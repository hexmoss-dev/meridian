//! The display a stream shows, lit by the screen of the device streaming: its
//! brightness is that screen's, told and set by the stream's server while it
//! is on the bus as `org.hexmoss.meridian.StreamDisplay`.

use std::{
    cell::RefCell,
    collections::HashMap,
    pin::pin,
    rc::{Rc, Weak},
    time::Duration,
};

use futures_util::{StreamExt, stream};
use zbus::{
    Connection, fdo::DBusProxy, names::BusName, proxy::CacheProperties, zvariant::OwnedValue,
};

use meridian_loop::Task;

const NAME: &str = "org.hexmoss.meridian.StreamDisplay";
const PATH: &str = "/org/hexmoss/meridian/StreamDisplay";
const INTERFACE: &str = "org.hexmoss.meridian.StreamDisplay";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
// Bounds D-Bus calls to StreamDisplay so a wedged peer cannot stall reads or writes forever.
const CALL_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Default)]
struct WriteQueue {
    pending: Option<f64>,
    running: bool,
    task: Option<Task>,
}

pub struct Streamed {
    connection: Connection,
    following: RefCell<Option<Task>>,
    reader: RefCell<Option<Task>>,
    writer: Rc<RefCell<WriteQueue>>,
    shown: RefCell<Option<(String, f64)>>,
    changed: Box<dyn Fn()>,
}

enum Event {
    Told(HashMap<String, OwnedValue>),
    There(bool),
}

impl Streamed {
    /// Follows the display a stream shows, `changed` called as it comes, goes
    /// or its level moves.
    pub fn follow(connection: &Connection, changed: impl Fn() + 'static) -> Rc<Self> {
        let streamed = Rc::new(Self {
            connection: connection.clone(),
            following: RefCell::default(),
            reader: RefCell::default(),
            writer: Rc::default(),
            shown: RefCell::default(),
            changed: Box::new(changed),
        });
        let following = Task::start(follow(connection.clone(), Rc::downgrade(&streamed)));
        streamed.following.replace(Some(following));
        streamed
    }

    /// The display shown and its level.
    pub fn shown(&self) -> Option<(String, f64)> {
        self.shown.borrow().clone()
    }

    /// Sets the display named `name`, if it is the one shown; whether it was.
    pub fn set(&self, name: &str, level: f64) -> bool {
        if !level.is_finite() {
            return false;
        }
        let level = level.clamp(0.0, 1.0);
        {
            let mut shown = self.shown.borrow_mut();
            match shown.as_mut() {
                Some((shown, kept)) if shown == name => *kept = level,
                _ => return false,
            }
        }
        let mut writer = self.writer.borrow_mut();
        writer.pending = Some(level);
        if !writer.running {
            writer.running = true;
            let connection = self.connection.clone();
            let queue = Rc::clone(&self.writer);
            writer.task = Some(Task::start(drain_writes(connection, queue)));
        }
        true
    }

    fn start_read(self: &Rc<Self>) {
        let task = Task::start(read(self.connection.clone(), Rc::downgrade(self)));
        self.reader.replace(Some(task));
    }

    fn told(&self, changed: &HashMap<String, OwnedValue>) {
        let moved = {
            let mut shown = self.shown.borrow_mut();
            let Some((name, level)) = shown.as_mut() else {
                return;
            };
            let mut moved = false;
            if let Some(told) = display(changed) {
                moved |= *name != told;
                *name = told;
            }
            if let Some(told) = brightness(changed) {
                moved |= (*level - told).abs() > f64::EPSILON;
                *level = told;
            }
            moved
        };
        if moved {
            (self.changed)();
        }
    }

    fn gone(&self) {
        self.reader.borrow_mut().take();
        {
            let mut writer = self.writer.borrow_mut();
            writer.pending = None;
            writer.running = false;
            writer.task = None;
        }
        if self.shown.take().is_some() {
            (self.changed)();
        }
    }
}

async fn drain_writes(connection: Connection, queue: Rc<RefCell<WriteQueue>>) {
    loop {
        let next = {
            let mut writer = queue.borrow_mut();
            let Some(level) = writer.pending.take() else {
                writer.running = false;
                writer.task = None;
                return;
            };
            level
        };
        let set = meridian_loop::within(
            CALL_TIMEOUT,
            connection.call_method(Some(NAME), PATH, Some(INTERFACE), "SetBrightness", &(next,)),
        )
        .await;
        match set {
            Some(Ok(_)) => {}
            Some(Err(error)) => {
                tracing::warn!("the streamed display's brightness was not set: {error}");
            }
            None => {
                tracing::warn!("setting the streamed display's brightness timed out");
            }
        }
    }
}

fn display(properties: &HashMap<String, OwnedValue>) -> Option<String> {
    String::try_from(properties.get("Display")?.try_clone().ok()?).ok()
}

fn brightness(properties: &HashMap<String, OwnedValue>) -> Option<f64> {
    let value = f64::try_from(properties.get("Brightness")?).ok()?;
    value.is_finite().then(|| value.clamp(0.0, 1.0))
}

async fn follow(connection: Connection, streamed: Weak<Streamed>) {
    if let Err(error) = hear(&connection, &streamed).await {
        tracing::warn!("streamed displays are not followed: {error}");
    }
}

async fn hear(connection: &Connection, streamed: &Weak<Streamed>) -> zbus::Result<()> {
    let told = meridian_loop::bus::signals(
        connection,
        (Some(NAME), PATH, PROPERTIES),
        Some("PropertiesChanged"),
    )
    .await?
    .filter_map(|message| async move {
        let (interface, changed, _) = message
            .body()
            .deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>()
            .ok()?;
        (interface == INTERFACE).then_some(Event::Told(changed))
    });
    let bus = DBusProxy::builder(connection)
        .cache_properties(CacheProperties::No)
        .build()
        .await?;
    let owners = bus
        .receive_name_owner_changed_with_args(&[(0, NAME)])
        .await?
        .filter_map(|change| async move {
            let args = change.args().ok()?;
            Some(Event::There(args.new_owner().is_some()))
        });
    let mut heard = pin!(stream::select(told, owners));
    if bus.name_has_owner(BusName::try_from(NAME)?).await?
        && let Some(streamed) = streamed.upgrade()
    {
        streamed.start_read();
    }
    while let Some(heard) = heard.next().await {
        let Some(streamed) = streamed.upgrade() else {
            break;
        };
        match heard {
            Event::Told(changed) => streamed.told(&changed),
            Event::There(true) => streamed.start_read(),
            Event::There(false) => streamed.gone(),
        }
    }
    Ok(())
}

async fn read(connection: Connection, streamed: Weak<Streamed>) {
    let reply = meridian_loop::within(
        CALL_TIMEOUT,
        connection.call_method(Some(NAME), PATH, Some(PROPERTIES), "GetAll", &(INTERFACE,)),
    )
    .await;
    let all = match reply {
        Some(Ok(reply)) => match reply.body().deserialize::<HashMap<String, OwnedValue>>() {
            Ok(all) => all,
            Err(error) => {
                tracing::warn!("the streamed display cannot be read: {error}");
                return;
            }
        },
        Some(Err(error)) => {
            tracing::warn!("the streamed display cannot be read: {error}");
            return;
        }
        None => {
            tracing::warn!("reading the streamed display timed out");
            return;
        }
    };
    let Some(streamed) = streamed.upgrade() else {
        return;
    };
    if let (Some(name), Some(level)) = (display(&all), brightness(&all)) {
        streamed.shown.replace(Some((name, level)));
        (streamed.changed)();
    }
}

#[cfg(test)]
mod tests;
