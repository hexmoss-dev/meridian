//! What the session is asked of: logind to lock, suspend, hibernate, restart
//! or power off, or to leave the power button alone, and when it sleeps, and
//! where the pointer is on meridian's displays. All of it away from the
//! shell's main loop.

use std::{future::Future, os::fd::OwnedFd, pin::pin, time::Duration};

use futures_util::{
    StreamExt as _,
    future::{Either, select},
};
use meridian_services::login1::{
    MANAGER as LOGIND_MANAGER, PATH as LOGIND_PATH, SERVICE as LOGIND, SESSION as LOGIND_SESSION,
};

const SCREENSAVER: &str = "org.freedesktop.ScreenSaver";
const SCREENSAVER_PATH: &str = "/org/freedesktop/ScreenSaver";
/// Bounds waiting for `ScreenSaver` `ActiveChanged(true)` before blanking so
/// the power button still turns displays off if the lock daemon is stuck.
const LOCK_WAIT: Duration = Duration::from_secs(2);

/// Asks logind, which checks with polkit, to suspend, reboot or power off.
pub fn call_logind(method: &'static str) {
    meridian_loop::spawn(async move {
        if let Err(error) = logind(method).await {
            tracing::warn!("{method} failed: {error}");
        }
    });
}

/// Keeps logind from doing `what` itself, `why`, until the file it hands
/// back is closed.
pub async fn inhibit(what: &str, why: &str) -> zbus::Result<OwnedFd> {
    let (held,): (zbus::zvariant::OwnedFd,) = meridian_loop::bus::system()
        .await?
        .call_method(
            Some(LOGIND),
            LOGIND_PATH,
            Some(LOGIND_MANAGER),
            "Inhibit",
            &(what, "Meridian", why, "block"),
        )
        .await?
        .body()
        .deserialize()?;
    Ok(held.into())
}

/// Why meridian gave no pointer display to go on.
#[derive(Debug, thiserror::Error)]
pub enum AskError {
    #[error(transparent)]
    Control(#[from] meridian_control::AskError),
    #[error("no displays")]
    NoDisplays,
    #[error("a display without a name")]
    Nameless,
}

/// Asks logind, which checks with polkit, to suspend, reboot or power off,
/// and waits for its answer.
pub async fn logind(method: &str) -> zbus::Result<()> {
    let bus = meridian_loop::bus::system().await?;
    let names = (LOGIND, LOGIND_PATH, LOGIND_MANAGER);
    meridian_loop::bus::ask_authorized(&bus, names, method, &(true,)).await
}

/// Asks logind to lock the session the shell is in, which meridian-lock
/// waits to be told.
pub fn lock() {
    meridian_loop::spawn(async {
        if let Err(error) = lock_session().await {
            tracing::warn!("the session was not locked: {error}");
        }
    });
}

/// Requests a session lock and waits for `org.freedesktop.ScreenSaver` to
/// confirm `ActiveChanged(true)` before returning, so callers can blank
/// displays only once the lock screen is active. Returns immediately after
/// requesting the lock when no `ScreenSaver` service owns the bus name.
pub async fn lock_and_wait() {
    let session_bus = meridian_loop::bus::session().await.ok();
    lock_and_wait_on(session_bus.as_ref(), lock_session(), LOCK_WAIT).await;
}

async fn lock_and_wait_on(
    session_bus: Option<&zbus::Connection>,
    request_lock: impl Future<Output = zbus::Result<()>>,
    timeout: Duration,
) {
    let Some(bus) = session_bus else {
        if let Err(error) = request_lock.await {
            tracing::warn!("the session was not locked: {error}");
        }
        return;
    };
    if !screensaver_owned(bus).await {
        if let Err(error) = request_lock.await {
            tracing::warn!("the session was not locked: {error}");
        }
        return;
    }
    let active_changes = meridian_loop::bus::signals(
        bus,
        (Some(SCREENSAVER), SCREENSAVER_PATH, SCREENSAVER),
        Some("ActiveChanged"),
    )
    .await
    .ok();
    if screensaver_active(bus).await {
        return;
    }
    if let Err(error) = request_lock.await {
        tracing::warn!("logind lock failed, falling back to ScreenSaver.Lock: {error}");
        if let Err(fallback) = bus
            .call_method(
                Some(SCREENSAVER),
                SCREENSAVER_PATH,
                Some(SCREENSAVER),
                "Lock",
                &(),
            )
            .await
        {
            tracing::warn!("ScreenSaver.Lock failed: {fallback}");
            return;
        }
    }
    let Some(signals) = active_changes else {
        return;
    };
    let wait_active = async move {
        let mut signals = pin!(signals);
        while let Some(signal) = signals.next().await {
            if meridian_loop::bus::body::<(bool,)>(&signal) == Some((true,)) {
                return;
            }
        }
    };
    if matches!(
        select(pin!(wait_active), pin!(async_io::Timer::after(timeout))).await,
        Either::Right(_)
    ) {
        tracing::warn!("timed out waiting for screen lock confirmation");
    }
}

async fn screensaver_owned(bus: &zbus::Connection) -> bool {
    bus.call_method(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        Some("org.freedesktop.DBus"),
        "NameHasOwner",
        &(SCREENSAVER,),
    )
    .await
    .and_then(|reply| reply.body().deserialize::<(bool,)>())
    .is_ok_and(|(owned,)| owned)
}

async fn screensaver_active(bus: &zbus::Connection) -> bool {
    bus.call_method(
        Some(SCREENSAVER),
        SCREENSAVER_PATH,
        Some(SCREENSAVER),
        "GetActive",
        &(),
    )
    .await
    .and_then(|reply| reply.body().deserialize::<(bool,)>())
    .is_ok_and(|(active,)| active)
}

pub async fn lock_session() -> zbus::Result<()> {
    let bus = meridian_loop::bus::system().await?;
    // "auto" is the caller's own session.
    let (session,): (zbus::zvariant::OwnedObjectPath,) = bus
        .call_method(
            Some(LOGIND),
            LOGIND_PATH,
            Some(LOGIND_MANAGER),
            "GetSession",
            &("auto",),
        )
        .await?
        .body()
        .deserialize()?;
    bus.call_method(
        Some(LOGIND),
        session.as_str(),
        Some(LOGIND_SESSION),
        "Lock",
        &(),
    )
    .await?;
    Ok(())
}

/// The display the pointer is on, as meridian says.
pub async fn pointer_output() -> Result<String, AskError> {
    pointer_place().await.map(|(output, _)| output)
}

/// The display the pointer is on, as meridian says, and where on it the
/// pointer is from its top left, when it says.
pub async fn pointer_place() -> Result<(String, Option<(i32, i32)>), AskError> {
    let outputs: serde_json::Value = meridian_control::ask_json(&["output"]).await?;
    let output = outputs["outputs"]
        .as_array()
        .and_then(|outputs| {
            outputs
                .iter()
                .find(|output| output["pointer"] == true)
                .or_else(|| outputs.first())
        })
        .ok_or(AskError::NoDisplays)?;
    let name = output["name"].as_str().ok_or(AskError::Nameless)?;
    let at = output["pointer_at"].as_array().and_then(|at| {
        let coordinate = |index: usize| at.get(index)?.as_i64()?.try_into().ok();
        Some((coordinate(0)?, coordinate(1)?))
    });
    Ok((name.to_owned(), at))
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    use std::time::{Duration, Instant};

    use meridian_testing::{Bus, Reply, Service};

    use super::*;

    const SCREENSAVER_XML: &str = r#"<node><interface name="org.freedesktop.ScreenSaver">
  <method name="GetActive"><arg type="b" direction="out"/></method>
  <method name="Lock"/>
  <signal name="ActiveChanged"><arg type="b"/></signal>
</interface></node>"#;

    #[test]
    fn lock_and_wait_returns_immediately_without_screensaver_owner() {
        let dir = tempfile::tempdir().expect("tempdir");
        let bus = Bus::start(dir.path());
        let called = Arc::new(AtomicBool::new(false));
        let mark = Arc::clone(&called);
        let started = Instant::now();
        zbus::block_on(async {
            let conn = zbus::connection::Builder::address(bus.address())
                .expect("bus address")
                .build()
                .await
                .expect("bus connection");
            lock_and_wait_on(
                Some(&conn),
                async move {
                    mark.store(true, Ordering::SeqCst);
                    Ok(())
                },
                Duration::from_secs(5),
            )
            .await;
        });
        assert!(called.load(Ordering::SeqCst));
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "should not wait for timeout when ScreenSaver is absent"
        );
    }

    #[test]
    fn lock_and_wait_falls_back_to_screensaver_lock_and_waits_for_active_changed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let bus = Bus::start(dir.path());
        let active = Arc::new(AtomicBool::new(false));
        let active_flag = Arc::clone(&active);
        let service = Service::builder(SCREENSAVER)
            .object(SCREENSAVER_PATH, SCREENSAVER_XML, move |call| {
                if call.method == "GetActive" {
                    return Ok(Reply::with((active_flag.load(Ordering::SeqCst),)));
                }
                Ok(Reply::empty())
            })
            .start(bus.address());
        let waiter = std::thread::spawn({
            let address = bus.address().to_owned();
            move || {
                zbus::block_on(async {
                    let conn = zbus::connection::Builder::address(address.as_str())
                        .expect("bus address")
                        .build()
                        .await
                        .expect("bus connection");
                    lock_and_wait_on(
                        Some(&conn),
                        async { Err(zbus::Error::Failure("no logind".to_owned())) },
                        Duration::from_secs(5),
                    )
                    .await;
                });
            }
        });
        meridian_testing::wait_until("fallback ScreenSaver.Lock called", || {
            !service.calls_to("Lock").is_empty()
        });
        assert!(!waiter.is_finished(), "must wait until ActiveChanged(true)");
        active.store(true, Ordering::SeqCst);
        service.emit(SCREENSAVER_PATH, SCREENSAVER, "ActiveChanged", &(true,));
        waiter.join().expect("lock_and_wait finished");
    }
}
