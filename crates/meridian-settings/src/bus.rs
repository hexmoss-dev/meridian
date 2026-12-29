//! Asking system services over D-Bus, for pages that follow more than one
//! of a service's objects.

use std::{
    pin::pin,
    rc::Rc,
    time::{Duration, Instant},
};

use futures_util::{Stream, StreamExt, future::Either};
pub use meridian_loop::bus::{Properties, get, owned, path_of, paths_of, properties};
use zbus::Connection;

/// How long a burst of changes is let settle before the service is read.
pub(crate) const SETTLE: Duration = Duration::from_millis(100);

/// Whether `service` currently has an owner on `connection`, without activating it.
pub(crate) async fn name_has_owner(connection: &Connection, service: &str) -> bool {
    connection
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "NameHasOwner",
            &(service,),
        )
        .await
        .and_then(|reply| reply.body().deserialize::<(bool,)>())
        .is_ok_and(|(owned,)| owned)
}

/// Runs `read` with the system bus once the service is known to be there or
/// not, and again, settled, after whatever it says and whenever it comes or
/// goes; the second argument says whether it is there.
pub fn follow(service: &'static str, read: impl Fn(&Connection, bool) + 'static) {
    let read = Rc::new(read);
    // Followed for as long as Settings runs.
    meridian_loop::spawn(async move {
        if let Err(error) = follow_on(service, false, &*read).await {
            tracing::warn!("{service} is not followed: {error}");
        }
    });
}

async fn follow_on(
    service: &str,
    start: bool,
    read: &dyn Fn(&Connection, bool),
) -> zbus::Result<()> {
    let connection = meridian_loop::bus::system().await?;
    follow_on_with_settle(&connection, service, start, SETTLE, read).await
}

pub(crate) enum FollowEvent {
    There(bool),
    Said,
}

/// Subscribes to presence and signals for `service` on `connection`,
/// returning the initial running state immediately alongside the remaining
/// event stream for [`follow_settled`].
pub(crate) async fn start_follow(
    connection: &Connection,
    service: &str,
    start: bool,
) -> zbus::Result<(bool, impl Stream<Item = FollowEvent> + use<>)> {
    if start
        && let Err(error) = connection
            .call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus"),
                "StartServiceByName",
                &(service, 0_u32),
            )
            .await
    {
        tracing::debug!("{service} was not started: {error}");
    }
    let (there, said) = futures_util::future::try_join(
        meridian_loop::bus::presence(connection, service),
        meridian_loop::bus::signals_of(connection, service),
    )
    .await?;
    let mut there = Box::pin(there.map(FollowEvent::There));
    let said = said.map(|_| FollowEvent::Said);
    let running = match there.next().await {
        Some(FollowEvent::There(running)) => running,
        _ => false,
    };
    Ok((running, futures_util::stream::select(there, said)))
}

/// Drives follow-up presence and signal events from [`start_follow`],
/// coalescing bursts over `settle` before calling `read`.
pub(crate) async fn follow_settled(
    connection: &Connection,
    mut running: bool,
    told: impl Stream<Item = FollowEvent>,
    settle: Duration,
    read: &dyn Fn(&Connection, bool),
) {
    let mut told = pin!(told);
    while let Some(first) = told.next().await {
        if let FollowEvent::There(there) = first {
            running = there;
        }
        // What else is told meanwhile is read with it.
        let settled = Instant::now() + settle;
        loop {
            let waited = pin!(async_io::Timer::at(settled));
            match futures_util::future::select(told.next(), waited).await {
                Either::Left((Some(FollowEvent::There(there)), _)) => running = there,
                Either::Left((Some(FollowEvent::Said), _)) => {}
                Either::Left((None, _)) => return,
                Either::Right(_) => break,
            }
        }
        read(connection, running);
    }
}

async fn follow_on_with_settle(
    connection: &Connection,
    service: &str,
    start: bool,
    settle: Duration,
    read: &dyn Fn(&Connection, bool),
) -> zbus::Result<()> {
    let (running, told) = start_follow(connection, service, start).await?;
    read(connection, running);
    follow_settled(connection, running, told, settle, read).await;
    Ok(())
}

/// Watches an on-demand system service's properties that exit after an idle
/// timeout; starts the service on first read, retains cached properties across
/// idle exit, and re-reads when the service returns.
pub fn watch_activatable(
    (service, path, interface): (&str, &str, &str),
    show: impl Fn(&Properties) + 'static,
) {
    let (service, path, interface) = (service.to_owned(), path.to_owned(), interface.to_owned());
    meridian_loop::spawn(async move {
        let watched = match meridian_loop::bus::system().await {
            Ok(connection) => {
                meridian_loop::bus::watch_activatable_properties(
                    &connection,
                    (&service, &path, &interface),
                )
                .await
            }
            Err(error) => Err(error),
        };
        drive_watch(&service, &interface, watched, &show).await;
    });
}

async fn drive_watch<S>(
    service: &str,
    interface: &str,
    watched: zbus::Result<S>,
    show: &dyn Fn(&Properties),
) where
    S: futures_util::Stream<Item = Properties>,
{
    match watched {
        Ok(watched) => {
            let mut watched = pin!(watched);
            while let Some(properties) = watched.next().await {
                show(&properties);
            }
        }
        Err(error) => tracing::warn!("{interface} of {service} is not followed: {error}"),
    }
}

/// Whether `error` indicates the user dismissed a polkit authentication prompt.
pub fn is_dismissed(error: &zbus::Error) -> bool {
    let Some(name) = meridian_loop::bus::error_name(error) else {
        return false;
    };
    if name.as_str().ends_with("NotAuthorizedDismissed") {
        return true;
    }
    meridian_loop::bus::error_message(error).is_some_and(|text| {
        let lower = text.to_ascii_lowercase();
        lower.contains("dismissed") || lower.contains("canceled") || lower.contains("cancelled")
    })
}

#[cfg(test)]
mod tests;
