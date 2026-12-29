//! The session's sounds as it starts and as it ends, which meridian-daemon
//! plays.

use std::{ffi::OsString, thread, time::Duration};

use crate::session::{self, BusType};

const PATIENCE: Duration = Duration::from_secs(2);

pub(crate) fn play(
    environment: &[(OsString, OsString)],
    name: &'static str,
) -> thread::JoinHandle<()> {
    let address = session::bus_address(environment, BusType::Session);
    thread::spawn(move || {
        // A connection of its own, whose calls wait no longer than that.
        let played = zbus::block_on(async {
            let builder = match &address {
                Some(address) => zbus::connection::Builder::address(address.as_str()),
                None => zbus::connection::Builder::session(),
            };
            let bus = builder.method_timeout(PATIENCE).build().await?;
            bus.call_method(
                Some("org.hexmoss.meridian.Daemon"),
                "/org/hexmoss/meridian/Audio",
                Some("org.hexmoss.meridian.Audio"),
                "Play",
                &(name,),
            )
            .await
        });
        if let Err(error) = played {
            tracing::debug!("{name} not played: {error}");
        }
    })
}
