//! `meridian-connect`: user service exposing `org.hexmoss.meridian.Connect`
//! on the session D-Bus for encrypted LAN/Tailscale discovery, file/folder/link
//! sharing, and clipboard sync.

use std::{process::ExitCode, rc::Rc};

use futures_util::StreamExt;
use meridian_config::{Group as _, Store, groups::Connectivity};
use meridian_connect::{
    clipboard::{ClipboardConfig, ClipboardReject, wayland::WaylandClipboard},
    dbus::{BUS_NAME, ConnectInterface, emit_event},
    service::{ServiceError, ServiceEvent, ServiceHandle, ServiceOptions, start_on_current_loop},
    transfers_bus::TransfersBridge,
};
use meridian_loop::Loop;
use zbus::{
    Connection,
    fdo::{DBusProxy, RequestNameFlags, RequestNameReply},
};

fn main() -> ExitCode {
    meridian_malloc::share_arenas();
    meridian_log::init();
    let mut main_loop = match Loop::new() {
        Ok(main_loop) => main_loop,
        Err(error) => {
            tracing::error!("cannot create main loop: {error}");
            return ExitCode::FAILURE;
        }
    };
    meridian_loop::spawn(async {
        if let Err(error) = run().await {
            tracing::error!("meridian-connect exited with error: {error}");
        }
        meridian_loop::quit();
    });
    if let Err(error) = main_loop.run() {
        tracing::error!("main loop failed: {error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let store = Store::desktop();
    let initial = store.get::<Connectivity>();
    let service = start_on_current_loop(ServiceOptions::production(initial.clone()), false)?;

    let session = Connection::session().await?;
    let Some(mut lost) = register_bus_name(&session, &service).await? else {
        service.shutdown();
        return Ok(());
    };

    let transfers_bridge = TransfersBridge::start(session.clone(), service.clone());
    let wayland_clip = start_clipboard_bridge(&initial, &service);
    let _lock_follower = follow_lock_state(service.clone());
    spawn_config_watcher(&store, service.clone(), wayland_clip.clone());
    spawn_event_dispatcher(
        service.clone(),
        session.clone(),
        transfers_bridge,
        wayland_clip,
    );
    let mut heart = meridian_watchdog::Heart::start();
    if let Some(every) = heart.every() {
        meridian_loop::every(every, move || heart.beat()).keep();
    }
    lost.next().await;
    service.shutdown();
    Ok(())
}

async fn register_bus_name(
    session: &Connection,
    service: &ServiceHandle,
) -> Result<Option<zbus::fdo::NameLostStream>, zbus::Error> {
    ConnectInterface::register(session, service.clone()).await?;
    let bus = DBusProxy::new(session).await?;
    let lost = bus.receive_name_lost_with_args(&[(0, BUS_NAME)]).await?;
    match session
        .request_name_with_flags(BUS_NAME, RequestNameFlags::DO_NOT_QUEUE)
        .await
    {
        Ok(RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner) => Ok(Some(lost)),
        Ok(_) | Err(zbus::Error::NameTaken) => {
            tracing::info!("{BUS_NAME} is already served");
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

fn start_clipboard_bridge(
    initial: &Connectivity,
    service: &ServiceHandle,
) -> Option<Rc<WaylandClipboard>> {
    let cfg = ClipboardConfig {
        images_enabled: initial.clipboard_images,
        max_mib: initial.clipboard_max_mib,
    };
    WaylandClipboard::try_start(initial.enabled, cfg.images_enabled, cfg.max_bytes()).map(
        |(bridge, offers)| {
            let bridge = Rc::new(bridge);
            spawn_clipboard_outbound(offers, service.clone());
            bridge
        },
    )
}

fn follow_lock_state(service: ServiceHandle) -> Option<meridian_control::Follower> {
    meridian_control::follow(&["lock"], move |event| {
        if event["event"] == "lock" {
            let locked = event["locked"] == true;
            service.set_locked(locked);
        }
    })
}

fn spawn_clipboard_outbound(
    offers: async_channel::Receiver<meridian_connect::clipboard::wayland::LocalClipboardOffer>,
    service: ServiceHandle,
) {
    meridian_loop::spawn(async move {
        while let Ok(offer) = offers.recv().await {
            if !service.enabled() || service.is_locked() {
                continue;
            }
            let result = service
                .push_clipboard(
                    offer.offered_mimes,
                    offer.secret_hint,
                    offer.mime_type,
                    offer.bytes,
                )
                .await;
            if let Err(error) = result {
                match error {
                    ServiceError::Disabled
                    | ServiceError::Clipboard(
                        ClipboardReject::Secret
                        | ClipboardReject::Locked
                        | ClipboardReject::ImagesDisabled
                        | ClipboardReject::UnsupportedMime
                        | ClipboardReject::TooLarge
                        | ClipboardReject::Empty,
                    ) => tracing::debug!("clipboard offer skipped: {error}"),
                    other => tracing::warn!("clipboard sync push failed: {other}"),
                }
            }
        }
    });
}

fn spawn_config_watcher(
    store: &Store,
    service: ServiceHandle,
    wayland_clip: Option<Rc<WaylandClipboard>>,
) {
    let Ok(watcher) = store.watch() else {
        tracing::warn!("cannot watch connectivity.toml for live updates");
        return;
    };
    let (tx, rx) = async_channel::bounded::<Connectivity>(4);
    let watch_store = store.clone();
    let _ = std::thread::Builder::new()
        .name("connect-config".to_owned())
        .spawn(move || {
            let mut watcher = watcher;
            loop {
                let changed = watcher.changed();
                if changed.is_every() || changed.names().any(|name| name == Connectivity::NAME) {
                    let next = watch_store.get::<Connectivity>();
                    if tx.send_blocking(next).is_err() {
                        break;
                    }
                }
            }
        });

    meridian_loop::spawn(async move {
        while let Ok(next) = rx.recv().await {
            if let Some(clip) = &wayland_clip {
                let cfg = ClipboardConfig {
                    images_enabled: next.clipboard_images,
                    max_mib: next.clipboard_max_mib,
                };
                clip.update_limits(cfg.images_enabled, cfg.max_bytes());
            }
            if let Err(error) = service.apply_config(next).await {
                tracing::warn!("failed applying updated connectivity config: {error}");
            }
        }
    });
}

fn spawn_event_dispatcher(
    service: ServiceHandle,
    connection: Connection,
    transfers_bridge: TransfersBridge,
    wayland_clip: Option<Rc<WaylandClipboard>>,
) {
    let events = service.subscribe();
    meridian_loop::spawn(async move {
        while let Ok(event) = events.recv().await {
            match &event {
                ServiceEvent::EnabledChanged(_) | ServiceEvent::LockStateChanged(_) => {
                    if let Some(clip) = &wayland_clip {
                        clip.set_active(service.enabled() && !service.is_locked());
                    }
                }
                ServiceEvent::TransferUpdated(record) => {
                    if record.state.is_active() {
                        transfers_bridge.report(record);
                    } else {
                        transfers_bridge.remove(&record.id);
                    }
                }
                ServiceEvent::TransfersCleared(ids) => {
                    for id in ids {
                        transfers_bridge.remove(id);
                    }
                }
                ServiceEvent::ClipboardReceived {
                    mime_type, bytes, ..
                } => {
                    if let Some(clip) = &wayland_clip {
                        clip.apply_remote(mime_type.clone(), bytes.clone());
                    }
                }
                _ => {}
            }
            emit_event(&connection, &event).await;
        }
    });
}
