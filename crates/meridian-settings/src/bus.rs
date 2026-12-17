//! Asking system services over D-Bus, for pages that follow more than one
//! of a service's objects.

use std::{
    pin::pin,
    rc::Rc,
    time::{Duration, Instant},
};

use futures_util::{StreamExt, future::Either};
pub use meridian_loop::bus::{Properties, get, owned, path_of, paths_of, properties};
use zbus::Connection;

/// How long a burst of changes is let settle before the service is read.
const SETTLE: Duration = Duration::from_millis(100);

/// Runs `read` with the system bus once the service is known to be there or
/// not, and again, settled, after whatever it says and whenever it comes or
/// goes; the second argument says whether it is there.
pub fn follow(service: &'static str, read: impl Fn(&Connection, bool) + 'static) {
    follow_mode(service, false, read);
}

/// Like [`follow`], first asking D-Bus to start an activatable service if it
/// is not already running.
pub fn follow_activatable(service: &'static str, read: impl Fn(&Connection, bool) + 'static) {
    follow_mode(service, true, read);
}

fn follow_mode(service: &'static str, start: bool, read: impl Fn(&Connection, bool) + 'static) {
    let read = Rc::new(read);
    // Followed for as long as Settings runs.
    meridian_loop::spawn(async move {
        if let Err(error) = follow_on(service, start, &*read).await {
            tracing::warn!("{service} is not followed: {error}");
        }
    });
}

async fn follow_on(
    service: &str,
    start: bool,
    read: &dyn Fn(&Connection, bool),
) -> zbus::Result<()> {
    enum Event {
        There(bool),
        Said,
    }
    let connection = meridian_loop::bus::system().await?;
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
    let there = meridian_loop::bus::presence(&connection, service)
        .await?
        .map(Event::There);
    let said = meridian_loop::bus::signals_of(&connection, service)
        .await?
        .map(|_| Event::Said);
    let mut told = pin!(futures_util::stream::select(there, said));
    let mut running = false;
    while let Some(first) = told.next().await {
        if let Event::There(there) = first {
            running = there;
        }
        // What else is told meanwhile is read with it.
        let settled = Instant::now() + SETTLE;
        loop {
            let waited = pin!(async_io::Timer::at(settled));
            match futures_util::future::select(told.next(), waited).await {
                Either::Left((Some(Event::There(there)), _)) => running = there,
                Either::Left((Some(Event::Said), _)) => {}
                Either::Left((None, _)) => return Ok(()),
                Either::Right(_) => break,
            }
        }
        read(&connection, running);
    }
    Ok(())
}

/// Runs `show` with the properties of `interface` of `service`'s object at
/// `path` once they are read, and again after each change and as the
/// service comes and goes, for as long as Settings runs; none while it is
/// gone. With `start`, the first read starts a service D-Bus can start.
pub fn watch(
    (service, path, interface): (&str, &str, &str),
    start: bool,
    show: impl Fn(&Properties) + 'static,
) {
    let (service, path, interface) = (service.to_owned(), path.to_owned(), interface.to_owned());
    meridian_loop::spawn(async move {
        let watched = match meridian_loop::bus::system().await {
            Ok(connection) => {
                meridian_loop::bus::watch_properties(
                    &connection,
                    (&service, &path, &interface),
                    start,
                )
                .await
            }
            Err(error) => Err(error),
        };
        drive_watch(&service, &interface, watched, &show).await;
    });
}

/// Like [`watch`] with `start = true`, for on-demand system services that exit
/// after an idle timeout; retains cached properties across idle exit and
/// re-reads when the service returns.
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
    let zbus::Error::MethodError(name, message, _) = error else {
        return false;
    };
    if name.as_str().ends_with("NotAuthorizedDismissed") {
        return true;
    }
    message.as_deref().is_some_and(|text| {
        let lower = text.to_ascii_lowercase();
        lower.contains("dismissed") || lower.contains("canceled") || lower.contains("cancelled")
    })
}
