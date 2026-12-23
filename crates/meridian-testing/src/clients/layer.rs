use std::sync::{Arc, Mutex};

use wayland_client::{
    Connection, Dispatch, QueueHandle,
    globals::GlobalListContents,
    protocol::{
        wl_buffer::{self, WlBuffer},
        wl_compositor::WlCompositor,
        wl_output::WlOutput,
        wl_registry::WlRegistry,
        wl_shm::WlShm,
        wl_shm_pool::WlShmPool,
        wl_surface::WlSurface,
    },
};
use wayland_protocols::ext::session_lock::v1::client::{
    ext_session_lock_manager_v1::ExtSessionLockManagerV1,
    ext_session_lock_surface_v1::{self, ExtSessionLockSurfaceV1},
    ext_session_lock_v1::{self, ExtSessionLockV1},
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{self, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self, Anchor, ZwlrLayerSurfaceV1},
};

use super::surface::{Running, connect, ignore_events, solid};
use crate::{Compositor, wait_until};

/// A screen locker covering every output in one color.
pub struct Locker {
    heard: Arc<Mutex<Vec<Locking>>>,
    lock: ExtSessionLockV1,
    running: Running,
}

/// What a [`Locker`] was told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Locking {
    /// The session is its to hold.
    Locked,
    /// It was refused the lock, or the lock was taken back.
    Finished,
}

impl Locker {
    /// Asks for the lock, covering each output in `color` (0xRRGGBB).
    pub fn lock(compositor: &Compositor, color: u32) -> Self {
        let (connection, stream, globals, queue) = connect::<LockerClient>(compositor);
        let handle = queue.handle();
        let manager: ExtSessionLockManagerV1 = globals
            .bind(&handle, 1..=1, ())
            .expect("ext_session_lock_manager_v1");
        let surfaces = globals
            .bind::<WlCompositor, _, _>(&handle, 4..=6, ())
            .expect("wl_compositor");
        let lock = manager.lock(&handle, ());
        let mut lock_surfaces = Vec::new();
        for global in globals.contents().clone_list() {
            if global.interface == "wl_output" {
                let output: WlOutput = globals.registry().bind(global.name, 4, &handle, ());
                let surface = surfaces.create_surface(&handle, ());
                let lock_surface =
                    lock.get_lock_surface(&surface, &output, &handle, surface.clone());
                lock_surfaces.push(lock_surface);
            }
        }
        let heard = Arc::default();
        let client = LockerClient {
            shm: globals.bind(&handle, 1..=1, ()).expect("wl_shm"),
            color,
            heard: Arc::clone(&heard),
            _lock_surfaces: lock_surfaces,
        };
        let running = Running::spawn(connection, stream, queue, client);
        running.flush();
        Self {
            heard,
            lock,
            running,
        }
    }

    pub fn heard(&self) -> Vec<Locking> {
        self.heard.lock().expect("what it heard").clone()
    }

    #[track_caller]
    pub fn wait_for(&self, locking: Locking) {
        wait_until(&format!("the locker told {locking:?}"), || {
            self.heard().contains(&locking)
        });
    }

    pub fn unlock(&self) {
        self.lock.unlock_and_destroy();
        self.running.flush();
    }
}

struct LockerClient {
    shm: WlShm,
    color: u32,
    heard: Arc<Mutex<Vec<Locking>>>,
    _lock_surfaces: Vec<ExtSessionLockSurfaceV1>,
}

impl Dispatch<ExtSessionLockV1, ()> for LockerClient {
    fn event(
        client: &mut Self,
        _: &ExtSessionLockV1,
        event: ext_session_lock_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let heard = match event {
            ext_session_lock_v1::Event::Locked => Locking::Locked,
            ext_session_lock_v1::Event::Finished => Locking::Finished,
            _ => return,
        };
        client.heard.lock().expect("what it heard").push(heard);
    }
}

impl Dispatch<ExtSessionLockSurfaceV1, WlSurface> for LockerClient {
    fn event(
        client: &mut Self,
        lock_surface: &ExtSessionLockSurfaceV1,
        event: ext_session_lock_surface_v1::Event,
        surface: &WlSurface,
        _: &Connection,
        handle: &QueueHandle<Self>,
    ) {
        if let ext_session_lock_surface_v1::Event::Configure {
            serial,
            width,
            height,
        } = event
        {
            lock_surface.ack_configure(serial);
            let size = (width.cast_signed(), height.cast_signed());
            let buffer = solid(&client.shm, size, client.color, handle);
            surface.attach(Some(&buffer), 0, 0);
            surface.damage_buffer(0, 0, size.0, size.1);
            surface.commit();
        }
    }
}

/// A stand-in for the on-screen keyboard's surface: a band of one color
/// along the bottom, there for meridian to bring up and send down.
pub struct Keys {
    _surface: ZwlrLayerSurfaceV1,
    _running: Running,
}

impl Keys {
    /// Keys `height` tall, all `color` (0xRRGGBB).
    pub fn open(compositor: &Compositor, height: u32, color: u32) -> Self {
        let (connection, stream, globals, queue) = connect::<KeysClient>(compositor);
        let handle = queue.handle();
        let shell: ZwlrLayerShellV1 = globals
            .bind(&handle, 1..=4, ())
            .expect("zwlr_layer_shell_v1");
        let surface = globals
            .bind::<WlCompositor, _, _>(&handle, 4..=6, ())
            .expect("wl_compositor")
            .create_surface(&handle, ());
        let layer_surface = shell.get_layer_surface(
            &surface,
            None,
            zwlr_layer_shell_v1::Layer::Overlay,
            "keyboard".to_owned(),
            &handle,
            surface.clone(),
        );
        layer_surface.set_anchor(Anchor::Left | Anchor::Right | Anchor::Bottom);
        layer_surface.set_size(0, height);
        surface.commit();
        let client = KeysClient {
            shm: globals.bind(&handle, 1..=1, ()).expect("wl_shm"),
            color,
        };
        let running = Running::spawn(connection, stream, queue, client);
        running.flush();
        Self {
            _surface: layer_surface,
            _running: running,
        }
    }
}

struct KeysClient {
    shm: WlShm,
    color: u32,
}

impl Dispatch<ZwlrLayerSurfaceV1, WlSurface> for KeysClient {
    fn event(
        client: &mut Self,
        layer_surface: &ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        surface: &WlSurface,
        _: &Connection,
        handle: &QueueHandle<Self>,
    ) {
        if let zwlr_layer_surface_v1::Event::Configure {
            serial,
            width,
            height,
        } = event
        {
            layer_surface.ack_configure(serial);
            let size = (width.cast_signed(), height.cast_signed());
            let buffer = solid(&client.shm, size, client.color, handle);
            surface.attach(Some(&buffer), 0, 0);
            surface.damage_buffer(0, 0, size.0, size.1);
            surface.commit();
        }
    }
}

ignore_events!(LockerClient: WlCompositor, WlSurface, WlShm, WlShmPool, WlOutput, ExtSessionLockManagerV1);
ignore_events!(KeysClient: WlCompositor, WlSurface, WlShm, WlShmPool, ZwlrLayerShellV1);

impl Dispatch<WlBuffer, ()> for LockerClient {
    fn event(
        _: &mut Self,
        buffer: &WlBuffer,
        event: wl_buffer::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            buffer.destroy();
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for LockerClient {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wayland_client::protocol::wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlBuffer, ()> for KeysClient {
    fn event(
        _: &mut Self,
        buffer: &WlBuffer,
        event: wl_buffer::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            buffer.destroy();
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for KeysClient {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wayland_client::protocol::wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
