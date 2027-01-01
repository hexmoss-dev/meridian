//! xdg-desktop-portal-meridian: the backend xdg-desktop-portal hands the
//! Meridian session's portal calls to.

mod access;
mod clipboard;
mod compositor;
mod global_shortcuts;
mod gpu;
mod inhibit;
mod input_capture;
mod options;
mod params;
mod pipewire;
mod pointer;
mod portal;
mod protocols;
mod question;
mod remote_input;
mod remotedesktop;
mod request;
mod screencast;
mod screenshot;
mod secret;
mod session;
mod settings;
mod sharing;
mod shot;
mod spa;
mod stream;
mod wallpaper;
mod wayland;

use std::{
    cell::{Cell, RefCell},
    process::ExitCode,
    rc::Rc,
};

use zbus::fdo::{DBusProxy, RequestNameFlags, RequestNameReply};

use crate::{
    compositor::Compositor,
    portal::{Bus, Portal},
};

fn main() -> ExitCode {
    meridian_malloc::share_arenas();
    meridian_log::init();
    let mut main_loop = match meridian_loop::Loop::new() {
        Ok(main_loop) => main_loop,
        Err(error) => {
            tracing::error!("cannot run the portal's loop: {error}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(error) = meridian_loop::quit_on_termination() {
        tracing::warn!("the portal ends without leaving the bus on SIGTERM and SIGINT: {error}");
    }

    let portal: Rc<RefCell<Option<(Bus, Portal)>>> = Rc::default();
    let failed = Rc::new(Cell::new(false));
    // Settings can be answered without a display; once a compositor becomes
    // reachable it attaches and exits with status 1 if that compositor leaves.
    let compositor = {
        let failure = Rc::clone(&failed);
        Compositor::connect(move || {
            failure.set(true);
            meridian_loop::quit();
        })
    };
    let (exported, failure) = (Rc::clone(&portal), Rc::clone(&failed));
    meridian_loop::spawn(async move {
        if let Err(error) = serve(&exported, &compositor).await {
            tracing::warn!("cannot put the portal on the bus: {error}");
            failure.set(true);
            meridian_loop::quit();
        }
    });
    if let Err(error) = main_loop.run() {
        tracing::warn!("the portal's loop stopped: {error}");
    }
    portal.replace(None);
    if failed.get() {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

#[derive(Debug, thiserror::Error)]
enum ServeError {
    #[error(transparent)]
    Bus(#[from] zbus::Error),
    #[error(transparent)]
    Fdo(#[from] zbus::fdo::Error),
    #[error("{0}")]
    Export(String),
    #[error("{0} is taken on the session bus")]
    NameTaken(&'static str),
}

async fn serve(
    exported: &RefCell<Option<(Bus, Portal)>>,
    compositor: &Rc<Compositor>,
) -> Result<(), ServeError> {
    let (bus, answering) = Bus::connect().await?;
    meridian_loop::spawn(answering);
    compositor.attach_bus(bus.connection()).await;
    let portal = Portal::export(&bus, compositor).map_err(|(_, why)| ServeError::Export(why))?;
    let names = DBusProxy::new(bus.connection()).await?;
    let reply = names
        .request_name(
            portal::BUS_NAME.try_into().expect("the portal's name"),
            RequestNameFlags::DO_NOT_QUEUE,
        )
        .await?;
    if reply != RequestNameReply::PrimaryOwner {
        return Err(ServeError::NameTaken(portal::BUS_NAME));
    }
    exported.replace(Some((bus, portal)));
    meridian_watchdog::ready();
    Ok(())
}
