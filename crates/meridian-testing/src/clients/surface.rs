use std::{
    io::Write,
    net::Shutdown,
    os::{fd::AsFd, unix::net::UnixStream},
    thread::{self, JoinHandle},
};

use wayland_client::{
    Connection, Dispatch, EventQueue, QueueHandle,
    globals::{GlobalList, GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer::WlBuffer,
        wl_registry::WlRegistry,
        wl_shm::{self, WlShm},
        wl_shm_pool::WlShmPool,
    },
};

use crate::Compositor;

pub(super) type Area = (i32, i32, i32, i32);

pub(super) struct Running {
    connection: Connection,
    stream: UnixStream,
    pub(super) thread: Option<JoinHandle<()>>,
}

impl Running {
    pub(super) fn spawn<D: Send + 'static>(
        connection: Connection,
        stream: UnixStream,
        mut queue: EventQueue<D>,
        mut state: D,
    ) -> Self {
        let thread = thread::spawn(move || while queue.blocking_dispatch(&mut state).is_ok() {});
        Self {
            connection,
            stream,
            thread: Some(thread),
        }
    }

    pub(super) fn flush(&self) {
        self.connection.flush().expect("the requests sent");
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.stream.shutdown(Shutdown::Both);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub(super) fn connect<D>(
    compositor: &Compositor,
) -> (Connection, UnixStream, GlobalList, EventQueue<D>)
where
    D: Dispatch<WlRegistry, GlobalListContents> + 'static,
{
    let stream = compositor.connect();
    let connection = Connection::from_socket(stream.try_clone().expect("the connection shared"))
        .expect("a Wayland connection");
    let (globals, queue) = registry_queue_init::<D>(&connection).expect("the globals");
    (connection, stream, globals, queue)
}

pub(super) fn solid<D>(
    shm: &WlShm,
    size: (i32, i32),
    color: u32,
    handle: &QueueHandle<D>,
) -> WlBuffer
where
    D: Dispatch<WlShmPool, ()> + Dispatch<WlBuffer, ()> + 'static,
{
    painted(shm, size, color, None, handle)
}

pub(super) fn painted<D>(
    shm: &WlShm,
    (width, height): (i32, i32),
    color: u32,
    patch: Option<(Area, u32)>,
    handle: &QueueHandle<D>,
) -> WlBuffer
where
    D: Dispatch<WlShmPool, ()> + Dispatch<WlBuffer, ()> + 'static,
{
    let stride = width * 4;
    let pixel = |color: u32| (0xFF00_0000 | color).to_le_bytes();
    let mut pixels = pixel(color).repeat((width * height).unsigned_abs() as usize);
    if let Some(((x, y, patch_width, patch_height), color)) = patch {
        for row in y.max(0)..(y + patch_height).min(height) {
            for column in x.max(0)..(x + patch_width).min(width) {
                let start = (row * stride + column * 4).unsigned_abs() as usize;
                pixels[start..start + 4].copy_from_slice(&pixel(color));
            }
        }
    }
    buffer_of(shm, (width, height), &pixels, handle)
}

pub(super) fn speckled<D>(
    shm: &WlShm,
    (width, height): (i32, i32),
    seed: u32,
    handle: &QueueHandle<D>,
) -> WlBuffer
where
    D: Dispatch<WlShmPool, ()> + Dispatch<WlBuffer, ()> + 'static,
{
    let mut x = seed | 1;
    let pixels: Vec<u8> = (0..(width * height).unsigned_abs())
        .flat_map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (0xFF00_0000 | x).to_le_bytes()
        })
        .collect();
    buffer_of(shm, (width, height), &pixels, handle)
}

fn buffer_of<D>(
    shm: &WlShm,
    (width, height): (i32, i32),
    pixels: &[u8],
    handle: &QueueHandle<D>,
) -> WlBuffer
where
    D: Dispatch<WlShmPool, ()> + Dispatch<WlBuffer, ()> + 'static,
{
    let stride = width * 4;
    let mut file = tempfile::tempfile().expect("a file for shared memory");
    file.write_all(pixels).expect("the pixels written");
    let pool = shm.create_pool(file.as_fd(), stride * height, handle, ());
    let buffer = pool.create_buffer(
        0,
        width,
        height,
        stride,
        wl_shm::Format::Argb8888,
        handle,
        (),
    );
    pool.destroy();
    buffer
}

macro_rules! ignore_events {
    ($client:ty: $($proxy:ty),+) => {
        $(
            impl wayland_client::Dispatch<$proxy, ()> for $client {
                fn event(
                    _: &mut Self,
                    _: &$proxy,
                    _: <$proxy as wayland_client::Proxy>::Event,
                    (): &(),
                    _: &wayland_client::Connection,
                    _: &wayland_client::QueueHandle<Self>,
                ) {
                }
            }
        )+
    };
}

pub(super) use ignore_events;
