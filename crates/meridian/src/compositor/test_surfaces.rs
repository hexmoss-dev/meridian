use std::{os::unix::net::UnixStream, sync::Arc};

use wayland_server::{
    Client, DataInit, Dispatch, Display, DisplayHandle,
    backend::{ClientData, ClientId, DisconnectReason},
    protocol::wl_surface::{self, WlSurface},
};

use super::{subsurface, surface::Surface};

struct TestClient;

impl ClientData for TestClient {
    fn initialized(&self, _: ClientId) {}
    fn disconnected(&self, _: ClientId, _: DisconnectReason) {}
}

pub(crate) struct SurfaceTree {
    _display: Display<Self>,
    _peer: UnixStream,
    handle: DisplayHandle,
    client: Client,
}

impl Dispatch<WlSurface, Surface> for SurfaceTree {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlSurface,
        _: wl_surface::Request,
        _: &Surface,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}

impl SurfaceTree {
    pub(crate) fn new() -> Self {
        let display = Display::<Self>::new().expect("wayland display");
        let (server, peer) = UnixStream::pair().expect("socket pair");
        let mut handle = display.handle();
        let client = handle
            .insert_client(server, Arc::new(TestClient))
            .expect("test client");
        Self {
            _display: display,
            _peer: peer,
            handle,
            client,
        }
    }

    pub(crate) fn surface(&self) -> WlSurface {
        self.client
            .create_resource::<WlSurface, Surface, Self>(&self.handle, 1, Surface::new())
            .expect("test surface")
    }

    pub(crate) fn subsurface(&self, parent: &WlSurface) -> WlSurface {
        let child = self.surface();
        subsurface::place_above_current(parent, &child);
        child
    }
}
