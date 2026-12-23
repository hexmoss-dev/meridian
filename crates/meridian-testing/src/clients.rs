//! Wayland clients a test runs in its own process, each on a thread and a
//! connection of its own: a window that keeps the input that reaches it and
//! the text typed into it, a screen locker, the keys of an on-screen
//! keyboard, apps copying and pasting text, and an input method.

mod layer;
mod seat;
mod surface;
mod xdg;

use std::{
    io::{Read, Write},
    os::fd::AsFd,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use wayland_client::{
    Connection, Dispatch, QueueHandle,
    globals::GlobalListContents,
    protocol::{wl_registry::WlRegistry, wl_seat::WlSeat},
};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1::{self, ExtDataControlDeviceV1},
    ext_data_control_manager_v1::ExtDataControlManagerV1,
    ext_data_control_offer_v1::ExtDataControlOfferV1,
    ext_data_control_source_v1::{self, ExtDataControlSourceV1},
};

pub use self::{
    layer::{Keys, Locker, Locking},
    seat::{Input, InputMethod, TextField},
    xdg::Window,
};

use self::surface::{Running, connect, ignore_events};
use crate::{Compositor, wait_until};

/// An app putting text on the clipboard, and serving it for as long as it
/// is there.
pub struct Copier {
    read: Arc<Mutex<Vec<String>>>,
    manager: ExtDataControlManagerV1,
    device: ExtDataControlDeviceV1,
    handle: QueueHandle<CopierClient>,
    running: Running,
}

impl Copier {
    pub fn new(compositor: &Compositor) -> Self {
        let (connection, stream, globals, queue) = connect::<CopierClient>(compositor);
        let handle = queue.handle();
        let manager: ExtDataControlManagerV1 = globals
            .bind(&handle, 1..=1, ())
            .expect("ext_data_control_manager_v1");
        let seat: WlSeat = globals.bind(&handle, 1..=1, ()).expect("wl_seat");
        let device = manager.get_data_device(&seat, &handle, ());
        let read = Arc::default();
        let client = CopierClient {
            read: Arc::clone(&read),
            unended: Vec::new(),
        };
        let running = Running::spawn(connection, stream, queue, client);
        Self {
            read,
            manager,
            device,
            handle,
            running,
        }
    }

    pub fn copy(&self, text: &str) {
        self.offer(text, &["text/plain;charset=utf-8", "text/plain"], true);
    }

    /// Copies `text` marked as a password, as password managers do.
    pub fn copy_password(&self, text: &str) {
        self.offer(
            text,
            &[
                "text/plain;charset=utf-8",
                "text/plain",
                "x-kde-passwordManagerHint",
            ],
            true,
        );
    }

    /// Copies `data` offered as each of `types`, as a picture is offered
    /// as `image/png`.
    pub fn copy_as(&self, data: &str, types: &[&str]) {
        self.offer(data, types, true);
    }

    /// Copies `text`, and writes it to whoever reads it without ever
    /// closing what it writes to, as an app that hangs does.
    pub fn copy_unended(&self, text: &str) {
        self.offer(text, &["text/plain;charset=utf-8", "text/plain"], false);
    }

    /// Offers `chunk` as plain text, writing it repeatedly to whoever reads
    /// until `stop` becomes true, then closing the pipe.
    pub fn copy_streaming(&self, chunk: &str, stop: Arc<AtomicBool>) {
        self.offer_with(
            chunk,
            &["text/plain;charset=utf-8", "text/plain"],
            true,
            Some(stop),
        );
    }

    fn offer(&self, text: &str, types: &[&str], ends: bool) {
        self.offer_with(text, types, ends, None);
    }

    fn offer_with(&self, text: &str, types: &[&str], ends: bool, stop: Option<Arc<AtomicBool>>) {
        let source = self.manager.create_data_source(
            &self.handle,
            Copied {
                text: text.to_owned(),
                ends,
                stop,
            },
        );
        for text_type in types {
            source.offer((*text_type).to_owned());
        }
        self.device.set_selection(Some(&source));
        self.running.flush();
    }

    /// What of the text it copied others have read, in the order they did.
    pub fn read(&self) -> Vec<String> {
        self.read.lock().expect("what was read").clone()
    }

    #[track_caller]
    pub fn wait_read(&self, text: &str) {
        wait_until(&format!("{text:?} read from the clipboard"), || {
            self.read().iter().any(|read| read == text)
        });
    }
}

struct CopierClient {
    read: Arc<Mutex<Vec<String>>>,
    unended: Vec<std::fs::File>,
}

struct Copied {
    text: String,
    ends: bool,
    stop: Option<Arc<AtomicBool>>,
}

impl Dispatch<ExtDataControlSourceV1, Copied> for CopierClient {
    fn event(
        client: &mut Self,
        source: &ExtDataControlSourceV1,
        event: ext_data_control_source_v1::Event,
        copied: &Copied,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_data_control_source_v1::Event::Send { fd, .. } => {
                let mut written = std::fs::File::from(fd);
                if let Some(stop) = &copied.stop {
                    let _ = rustix::pipe::fcntl_setpipe_size(&written, 512 * 1024);
                    let bytes = Arc::new(copied.text.as_bytes().to_vec());
                    if let Ok(mut extra) = written.try_clone() {
                        let bytes = Arc::clone(&bytes);
                        let stop = Arc::clone(stop);
                        std::thread::spawn(move || {
                            while !stop.load(Ordering::Relaxed) {
                                if extra.write_all(&bytes).is_err() {
                                    break;
                                }
                            }
                        });
                    }
                    let stop = Arc::clone(stop);
                    let read = Arc::clone(&client.read);
                    std::thread::spawn(move || {
                        let mut chunks = 0usize;
                        while !stop.load(Ordering::Relaxed) {
                            if written.write_all(&bytes).is_err() {
                                break;
                            }
                            chunks += 1;
                            if chunks == 1 {
                                read.lock()
                                    .expect("what was read")
                                    .push("streaming".to_owned());
                            }
                        }
                    });
                } else {
                    let _ = written.write_all(copied.text.as_bytes());
                    if !copied.ends {
                        client.unended.push(written);
                    }
                    client
                        .read
                        .lock()
                        .expect("what was read")
                        .push(copied.text.clone());
                }
            }
            ext_data_control_source_v1::Event::Cancelled => source.destroy(),
            _ => {}
        }
    }
}

impl Dispatch<ExtDataControlDeviceV1, ()> for CopierClient {
    fn event(
        _: &mut Self,
        _: &ExtDataControlDeviceV1,
        _: ext_data_control_device_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }

    wayland_client::event_created_child!(CopierClient, ExtDataControlDeviceV1, [
        ext_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, ()),
    ]);
}

/// An app reading what is on the clipboard as text each time it changes.
pub struct Paster {
    pasted: Arc<Mutex<Vec<String>>>,
    _running: Running,
}

impl Paster {
    pub fn new(compositor: &Compositor) -> Self {
        let (connection, stream, globals, queue) = connect::<PasterClient>(compositor);
        let handle = queue.handle();
        let manager: ExtDataControlManagerV1 = globals
            .bind(&handle, 1..=1, ())
            .expect("ext_data_control_manager_v1");
        let seat: WlSeat = globals.bind(&handle, 1..=1, ()).expect("wl_seat");
        manager.get_data_device(&seat, &handle, ());
        let pasted = Arc::default();
        let client = PasterClient {
            pasted: Arc::clone(&pasted),
        };
        let running = Running::spawn(connection, stream, queue, client);
        running.flush();
        Self {
            pasted,
            _running: running,
        }
    }

    /// What the clipboard held, each time it changed, in order.
    pub fn pasted(&self) -> Vec<String> {
        self.pasted.lock().expect("what was pasted").clone()
    }

    #[track_caller]
    pub fn wait_pasted(&self, pasted: &[&str]) {
        wait_until(&format!("{pasted:?} on the clipboard"), || {
            self.pasted() == pasted
        });
    }
}

struct PasterClient {
    pasted: Arc<Mutex<Vec<String>>>,
}

impl Dispatch<ExtDataControlDeviceV1, ()> for PasterClient {
    fn event(
        client: &mut Self,
        _: &ExtDataControlDeviceV1,
        event: ext_data_control_device_v1::Event,
        (): &(),
        connection: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let ext_data_control_device_v1::Event::Selection { id: Some(offer) } = event else {
            return;
        };
        let (mut reader, writer) = std::io::pipe().expect("a pipe");
        offer.receive("text/plain;charset=utf-8".to_owned(), writer.as_fd());
        connection.flush().expect("the receive sent");
        drop(writer);
        let mut text = String::new();
        reader.read_to_string(&mut text).expect("what was pasted");
        client.pasted.lock().expect("what was pasted").push(text);
        offer.destroy();
    }

    wayland_client::event_created_child!(PasterClient, ExtDataControlDeviceV1, [
        ext_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, ()),
    ]);
}

ignore_events!(CopierClient: ExtDataControlManagerV1, ExtDataControlOfferV1, WlSeat);
ignore_events!(PasterClient: ExtDataControlManagerV1, ExtDataControlOfferV1, WlSeat);

impl Dispatch<WlRegistry, GlobalListContents> for CopierClient {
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

impl Dispatch<WlRegistry, GlobalListContents> for PasterClient {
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
