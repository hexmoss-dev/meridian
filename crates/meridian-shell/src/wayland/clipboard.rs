//! The clipboard, read as it changes and set, over ext-data-control, which
//! needs none of the shell's surfaces to have the keyboard.

use std::{
    fs::File,
    future::Future,
    os::fd::{AsFd, OwnedFd},
    sync::{Arc, Mutex},
};

use futures_util::AsyncReadExt;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1::{self, ExtDataControlDeviceV1},
    ext_data_control_manager_v1::ExtDataControlManagerV1,
    ext_data_control_offer_v1::{self, ExtDataControlOfferV1},
    ext_data_control_source_v1::{self, ExtDataControlSourceV1},
};

use super::{State, Wayland};

const TEXT_TYPES: [&str; 4] = [
    "text/plain;charset=utf-8",
    "text/plain",
    "UTF8_STRING",
    "STRING",
];
const IMAGE_TYPE: &str = "image/png";
const SECRET: &str = "x-kde-passwordManagerHint";
const LONGEST: usize = 1 << 20;
const CHUNK: usize = 64 * 1024;

type Types = Mutex<Vec<String>>;

pub(super) struct Clipboard {
    manager: ExtDataControlManagerV1,
    device: ExtDataControlDeviceV1,
}

impl Clipboard {
    pub(super) fn new(
        manager: ExtDataControlManagerV1,
        seat: &wayland_client::protocol::wl_seat::WlSeat,
        handle: &QueueHandle<State>,
    ) -> Self {
        let device = manager.get_data_device(seat, handle, ());
        Self { manager, device }
    }
}

impl Wayland {
    /// The text copied last, read once: none when it was read already, or
    /// what was copied is not text, or is a password.
    pub fn take_copied(&self) -> Option<impl Future<Output = Option<String>> + use<>> {
        let pipe = {
            let mut state = self.state.borrow_mut();
            if state.copied_taken {
                return None;
            }
            let pipe = {
                let offer = state.copied.as_ref()?;
                receive_offer(offer, &TEXT_TYPES).map(|(_, pipe)| pipe)
            };
            state.copied_taken = true;
            pipe
        };
        self.flush();
        Some(read_text(pipe?.into()))
    }

    /// Reads the current clipboard selection without consuming it for history,
    /// supporting UTF-8 text and optionally PNG images up to `max_bytes`.
    pub fn read_clipboard(
        &self,
        include_images: bool,
        max_bytes: usize,
    ) -> Option<impl Future<Output = Option<(String, Vec<u8>)>> + use<>> {
        let (mime, pipe) = {
            let state = self.state.borrow();
            let offer = state.copied.as_ref()?;
            let preferred: &[&str] = if include_images {
                &[
                    IMAGE_TYPE,
                    "text/plain;charset=utf-8",
                    "text/plain",
                    "UTF8_STRING",
                    "STRING",
                ]
            } else {
                &TEXT_TYPES
            };
            receive_offer(offer, preferred)?
        };
        self.flush();
        Some(read_bytes(mime, pipe.into(), max_bytes))
    }

    /// Puts `text` on the clipboard.
    pub fn copy(&self, text: &str) {
        self.put(&TEXT_TYPES, Arc::from(text.as_bytes()));
    }

    /// Puts a PNG picture on the clipboard; false when the shell cannot
    /// without the keyboard.
    pub fn copy_png(&self, png: &[u8]) -> bool {
        self.put(&["image/png"], Arc::from(png))
    }

    /// Puts the file at `uri` on the clipboard; false when the shell cannot
    /// without the keyboard.
    pub fn copy_uri(&self, uri: &str) -> bool {
        self.put(
            &["text/uri-list"],
            Arc::from(format!("{uri}\r\n").as_bytes()),
        )
    }

    fn put(&self, types: &[&str], bytes: Arc<[u8]>) -> bool {
        let Some(clipboard) = &self.clipboard else {
            return false;
        };
        let handle = self.state.borrow().handle.clone();
        let source = clipboard.manager.create_data_source(&handle, bytes);
        for &mime_type in types {
            source.offer(mime_type.to_owned());
        }
        clipboard.device.set_selection(Some(&source));
        self.flush();
        true
    }
}

fn receive_offer(
    offer: &ExtDataControlOfferV1,
    preferred: &[&str],
) -> Option<(String, std::io::PipeReader)> {
    let types = offer
        .data::<Types>()
        .map(|types| {
            types
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
        })
        .unwrap_or_default();
    if types.iter().any(|offered| offered == SECRET) {
        return None;
    }
    let chosen = preferred
        .iter()
        .copied()
        .find(|candidate| types.iter().any(|offered| offered == candidate))?;
    let (read, write) = std::io::pipe()
        .inspect_err(|error| {
            tracing::warn!("cannot read the clipboard: {error}");
        })
        .ok()?;
    offer.receive(chosen.to_owned(), write.as_fd());
    let normalized = if chosen == IMAGE_TYPE {
        IMAGE_TYPE
    } else {
        "text/plain;charset=utf-8"
    };
    Some((normalized.to_owned(), read))
}

async fn read_bytes(mime: String, read: OwnedFd, max_bytes: usize) -> Option<(String, Vec<u8>)> {
    let mut stream = async_io::Async::new(File::from(read)).ok()?;
    let mut payload = Vec::new();
    let mut chunk = vec![0; CHUNK];
    loop {
        let read = stream.read(&mut chunk).await.ok()?;
        if read == 0 {
            break;
        }
        payload.extend_from_slice(&chunk[..read]);
        if payload.len() > max_bytes {
            return None;
        }
    }
    if payload.is_empty() {
        return None;
    }
    Some((mime, payload))
}

async fn read_text(read: OwnedFd) -> Option<String> {
    let (_, bytes) = read_bytes("text/plain;charset=utf-8".to_owned(), read, LONGEST).await?;
    String::from_utf8(bytes).ok()
}

impl Dispatch<ExtDataControlDeviceV1, ()> for State {
    fn event(
        state: &mut Self,
        device: &ExtDataControlDeviceV1,
        event: ext_data_control_device_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_data_control_device_v1::Event::Selection { id } => {
                if let Some(unread) = std::mem::replace(&mut state.copied, id) {
                    unread.destroy();
                }
                state.copied_taken = false;
                state.changes.copied = true;
            }
            ext_data_control_device_v1::Event::PrimarySelection { id: Some(offer) } => {
                offer.destroy();
            }
            ext_data_control_device_v1::Event::Finished => device.destroy(),
            _ => {}
        }
    }

    wayland_client::event_created_child!(State, ExtDataControlDeviceV1, [
        ext_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, Types::default()),
    ]);
}

impl Dispatch<ExtDataControlOfferV1, Types> for State {
    fn event(
        _: &mut Self,
        _: &ExtDataControlOfferV1,
        event: ext_data_control_offer_v1::Event,
        types: &Types,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_data_control_offer_v1::Event::Offer { mime_type } = event {
            types
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(mime_type);
        }
    }
}

impl Dispatch<ExtDataControlSourceV1, Arc<[u8]>> for State {
    fn event(
        _: &mut Self,
        source: &ExtDataControlSourceV1,
        event: ext_data_control_source_v1::Event,
        bytes: &Arc<[u8]>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_data_control_source_v1::Event::Send { fd, .. } => {
                meridian_loop::write_fd(fd, Arc::clone(bytes));
            }
            ext_data_control_source_v1::Event::Cancelled => source.destroy(),
            _ => {}
        }
    }
}

wayland_client::delegate_noop!(State: ignore ExtDataControlManagerV1);
