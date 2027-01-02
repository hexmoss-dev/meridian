//! meridian-daemon: the session's sound, the desktop's sounds and the
//! displays' brightness on D-Bus, as `org.hexmoss.meridian.Daemon`, for the top bar,
//! the keys and the shell. D-Bus starts it when first asked.

mod audio;
mod brightness;
mod call_focus;
mod caller;
mod ddc;
mod external;
mod levels;
mod mixer;
mod picture;
mod sounds;
mod streamed;

use std::{cell::Cell, process::ExitCode, rc::Rc};

use futures_util::StreamExt;
use zbus::{
    Connection,
    fdo::{DBusProxy, RequestNameFlags, RequestNameReply},
};

use meridian_loop::Loop;

use crate::{audio::Audio, brightness::Brightness};

const NAME: &str = "org.hexmoss.meridian.Daemon";

fn main() -> ExitCode {
    meridian_malloc::share_arenas();
    meridian_log::init();
    pipewire::init();
    let mut main_loop = match Loop::new() {
        Ok(main_loop) => main_loop,
        Err(error) => {
            tracing::error!("no main loop: {error}");
            return ExitCode::FAILURE;
        }
    };
    let failed = Rc::new(Cell::new(false));
    let exit_failed = Rc::clone(&failed);
    meridian_loop::spawn(async move {
        match serve().await {
            Ok(()) => {}
            Err(zbus::Error::NameTaken) => {
                tracing::info!("{NAME} is already served");
                exit_failed.set(true);
            }
            Err(error) => {
                tracing::warn!("not on the bus: {error}");
                exit_failed.set(true);
            }
        }
        meridian_loop::quit();
    });
    if let Err(error) = main_loop.run() {
        tracing::error!("the main loop failed: {error}");
        return ExitCode::FAILURE;
    }
    if failed.get() {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

async fn serve() -> zbus::Result<()> {
    let session = Connection::session().await?;
    let system = Connection::system()
        .await
        .inspect_err(|error| tracing::info!("no system bus: {error}"))
        .ok();
    let _brightness = Brightness::serve(&session, system.as_ref())
        .await
        .inspect_err(|error| tracing::warn!("no brightness: {error}"));
    let _audio = Audio::serve(&session)
        .await
        .inspect_err(|error| tracing::warn!("no sound: {error}"));
    let bus = DBusProxy::new(&session).await?;
    let mut lost = bus.receive_name_lost_with_args(&[(0, NAME)]).await?;
    let reply = session
        .request_name_with_flags(NAME, RequestNameFlags::DO_NOT_QUEUE)
        .await;
    match reply {
        Ok(RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner) => {}
        Ok(_) | Err(zbus::Error::NameTaken) => return Err(zbus::Error::NameTaken),
        Err(error) => return Err(error),
    }
    let mut heart = meridian_watchdog::Heart::start();
    if let Some(every) = heart.every() {
        meridian_loop::every(every, move || heart.beat()).keep();
    }
    lost.next().await;
    Ok(())
}
