//! Clipboard payloads ([`ClipboardImage`], [`ClipboardFiles`]) and Wayland
//! data-device clipboard integration.
//!
//! Inside an [`App`](crate::App), prefer [`Sender::copy_text`](crate::Sender::copy_text),
//! [`Sender::copy_files`](crate::Sender::copy_files),
//! [`Sender::has_clipboard_text`](crate::Sender::has_clipboard_text),
//! [`Sender::has_clipboard_image`](crate::Sender::has_clipboard_image),
//! [`Sender::has_clipboard_files`](crate::Sender::has_clipboard_files),
//! [`Sender::read_clipboard_text`](crate::Sender::read_clipboard_text),
//! [`Sender::read_clipboard_image`](crate::Sender::read_clipboard_image), and
//! [`Sender::read_clipboard_files`](crate::Sender::read_clipboard_files).
//! Components holding a [`Display`] directly can also call
//! [`Display::copy`](crate::Display::copy),
//! [`Display::copy_primary`](crate::Display::copy_primary), and
//! [`Display::copy_files`](crate::Display::copy_files).
//!
//! ```no_run
//! use meridian_toolkit::prelude::*;
//!
//! fn copy_greeting(sender: &Sender<()>) {
//!     sender.copy_text("Hello, world!");
//! }
//! ```

mod dispatch;
mod pipe;
mod primary;

use std::{
    cell::Cell,
    collections::VecDeque,
    os::fd::AsFd,
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
};

use rustix::pipe::{PipeFlags, pipe_with};
use wayland_client::{
    Proxy, QueueHandle,
    backend::ObjectId,
    protocol::{
        wl_data_device::WlDataDevice,
        wl_data_device_manager::{DndAction, WlDataDeviceManager},
        wl_data_offer::WlDataOffer,
        wl_data_source::WlDataSource,
        wl_seat::WlSeat,
    },
};
use wayland_protocols::wp::primary_selection::zv1::client::{
    zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1,
    zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1,
    zwp_primary_selection_offer_v1::ZwpPrimarySelectionOfferV1,
    zwp_primary_selection_source_v1::ZwpPrimarySelectionSourceV1,
};

use self::pipe::{ActiveRead, MAX_RECEIVED_BYTES, push_active_read, read_pipe};
use crate::{
    display::{Display, Heard},
    entry::Secret,
    seat::{self, Input},
};

/// The types text is offered as, and asked for in this order.
pub(crate) const TEXT: [&str; 3] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];

pub(crate) const COPIED_FILES: &str = "x-special/gnome-copied-files";

/// Files held on the clipboard: their URIs and whether the operation is a
/// cut (false for copy).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardFiles {
    pub uris: Vec<String>,
    pub cut: bool,
}

/// A picture held on the clipboard: its bytes, of the type `mime`, as
/// `image/png`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardImage {
    pub mime: String,
    pub bytes: Vec<u8>,
}

pub(crate) enum Copied {
    Text(Arc<[u8]>),
    Files(ClipboardFiles),
    Image(Arc<[u8]>),
}

#[derive(Default)]
pub(crate) struct Clipboard {
    pub(crate) manager: Option<WlDataDeviceManager>,
    pub(crate) device: Option<WlDataDevice>,
    devices: Vec<(ObjectId, WlDataDevice)>,
    offer: Option<WlDataOffer>,
    source: Option<WlDataSource>,
    own_text: Option<String>,
    own_files: Option<ClipboardFiles>,
    own_image: Option<ClipboardImage>,
    reading: VecDeque<ActiveRead>,
    pub(crate) primary_manager: Option<ZwpPrimarySelectionDeviceManagerV1>,
    primary_device: Option<ZwpPrimarySelectionDeviceV1>,
    primary_devices: Vec<(ObjectId, ZwpPrimarySelectionDeviceV1)>,
    primary_offer: Option<ZwpPrimarySelectionOfferV1>,
    primary_source: Option<ZwpPrimarySelectionSourceV1>,
    primary_own_text: Option<String>,
    primary_reading: VecDeque<ActiveRead>,
}

pub(crate) struct Offered {
    pub(crate) types: Vec<String>,
    pub(crate) action: DndAction,
    pub(crate) source_actions: DndAction,
}

impl Default for Offered {
    fn default() -> Self {
        Self {
            types: Vec::new(),
            action: DndAction::empty(),
            source_actions: DndAction::empty(),
        }
    }
}

pub(crate) const FILES: &str = "text/uri-list";

pub(crate) fn offers(offer: &WlDataOffer, as_type: &str) -> bool {
    offer.data::<Mutex<Offered>>().is_some_and(|offered| {
        offered
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .types
            .iter()
            .any(|offered| offered == as_type)
    })
}

fn first_text_type(types: &[String]) -> Option<&'static str> {
    TEXT.into_iter()
        .find(|text| types.iter().any(|offered| offered == text))
}

pub(crate) fn text_of(offer: &WlDataOffer) -> Option<&'static str> {
    let offered = offer.data::<Mutex<Offered>>()?;
    let offered = offered.lock().unwrap_or_else(PoisonError::into_inner);
    first_text_type(&offered.types)
}

fn image_of(offer: &WlDataOffer) -> Option<String> {
    let offered = offer.data::<Mutex<Offered>>()?;
    let offered = offered.lock().unwrap_or_else(PoisonError::into_inner);
    let types = &offered.types;
    types
        .iter()
        .find(|offered| *offered == "image/png")
        .or_else(|| types.iter().find(|offered| offered.starts_with("image/")))
        .cloned()
}

pub(crate) fn action_of(offer: &WlDataOffer) -> DndAction {
    offer
        .data::<Mutex<Offered>>()
        .map_or(DndAction::empty(), |offered| {
            offered
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .action
        })
}

pub(crate) fn source_actions_of(offer: &WlDataOffer) -> DndAction {
    offer
        .data::<Mutex<Offered>>()
        .map_or(DndAction::empty(), |offered| {
            offered
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .source_actions
        })
}

fn release_data_device(device: &WlDataDevice) {
    if device.version() >= 2 {
        device.release();
    }
}

impl Clipboard {
    pub(super) fn clear_own(&mut self, files_lost: &mut bool) {
        self.own_text = None;
        self.own_image = None;
        *files_lost |= self.own_files.take().is_some();
    }

    pub(crate) fn add_seat(&mut self, seat: &WlSeat, handle: &QueueHandle<Heard>) {
        let seat_id = seat.id();
        if let Some(manager) = &self.manager {
            if let Some(index) = self.devices.iter().position(|(id, _)| *id == seat_id) {
                let (_, previous) = self.devices.remove(index);
                release_data_device(&previous);
            }
            self.devices
                .push((seat_id.clone(), manager.get_data_device(seat, handle, ())));
            self.device = self.devices.first().map(|(_, device)| device.clone());
        }
        if let Some(manager) = &self.primary_manager {
            if let Some(index) = self
                .primary_devices
                .iter()
                .position(|(id, _)| *id == seat_id)
            {
                let (_, previous) = self.primary_devices.remove(index);
                previous.destroy();
            }
            self.primary_devices
                .push((seat_id, manager.get_device(seat, handle, ())));
            self.primary_device = self
                .primary_devices
                .first()
                .map(|(_, device)| device.clone());
        }
    }

    pub(crate) fn remove_seat(&mut self, seat_id: &ObjectId) {
        if let Some(index) = self.devices.iter().position(|(id, _)| id == seat_id) {
            let (_, gone) = self.devices.remove(index);
            release_data_device(&gone);
        }
        self.device = self.devices.first().map(|(_, device)| device.clone());
        if let Some(index) = self
            .primary_devices
            .iter()
            .position(|(id, _)| id == seat_id)
        {
            let (_, gone) = self.primary_devices.remove(index);
            gone.destroy();
        }
        self.primary_device = self
            .primary_devices
            .first()
            .map(|(_, device)| device.clone());
    }
}

impl Display {
    pub(crate) fn paste(&self) {
        let (own, offer) = {
            let heard = self.shared().heard.borrow();
            (
                heard.clipboard.own_text.clone(),
                heard.clipboard.offer.clone(),
            )
        };
        if let Some(text) = own {
            self.pasted(text.as_bytes());
            return;
        }
        let Some(offer) = offer else {
            return;
        };
        let Some(text) = text_of(&offer) else {
            return;
        };
        let (done_flag, reading) =
            self.receive_tracked(&offer, text, "paste", |display, pasted| {
                if let Some(pasted) = pasted {
                    display.pasted(pasted);
                }
            });
        self.push_reading(reading.map(|source| ActiveRead {
            done: done_flag,
            _source: source,
        }));
    }

    pub(crate) fn receive(
        &self,
        offer: &WlDataOffer,
        text: &str,
        name: &str,
        done: impl FnOnce(&Self, Option<&[u8]>) + 'static,
    ) -> Option<meridian_loop::Source> {
        self.receive_pipe(|fd| offer.receive(text.to_owned(), fd), name, done)
    }

    fn receive_tracked(
        &self,
        offer: &WlDataOffer,
        text: &str,
        name: &str,
        done: impl FnOnce(&Self, Option<&[u8]>) + 'static,
    ) -> (Rc<Cell<bool>>, Option<meridian_loop::Source>) {
        let finished = Rc::new(Cell::new(false));
        let mark = Rc::clone(&finished);
        let source = self.receive_pipe(
            |fd| offer.receive(text.to_owned(), fd),
            name,
            move |display, bytes| {
                mark.set(true);
                done(display, bytes);
            },
        );
        (finished, source)
    }

    fn push_reading(&self, reading: Option<ActiveRead>) {
        let evicted = {
            let mut heard = self.shared().heard.borrow_mut();
            push_active_read(&mut heard.clipboard.reading, reading)
        };
        drop(evicted);
    }

    fn receive_pipe(
        &self,
        ask: impl FnOnce(std::os::fd::BorrowedFd<'_>),
        name: &str,
        done: impl FnOnce(&Self, Option<&[u8]>) + 'static,
    ) -> Option<meridian_loop::Source> {
        let (read, write) = match pipe_with(PipeFlags::CLOEXEC) {
            Ok(ends) => ends,
            Err(error) => {
                tracing::warn!("cannot make a pipe to read a {name} through: {error}");
                done(self, None);
                return None;
            }
        };
        ask(write.as_fd());
        drop(write);
        self.flush();
        let weak = Rc::downgrade(&self.0);
        read_pipe(read, name, MAX_RECEIVED_BYTES, move |bytes| {
            let Some(shared) = weak.upgrade() else {
                return;
            };
            if shared.heard.try_borrow_mut().is_ok() {
                done(&Display(shared), bytes);
            } else {
                let owned = bytes.map(<[u8]>::to_vec);
                meridian_loop::idle(move || done(&Display(shared), owned.as_deref()));
            }
        })
    }

    fn pasted(&self, bytes: &[u8]) {
        let text = match std::str::from_utf8(bytes) {
            Ok(text) => Secret::from(text),
            Err(_) => Secret::from(String::from_utf8_lossy(bytes).into_owned()),
        };
        {
            let mut heard = self.shared().heard.borrow_mut();
            if let Some(surface) = heard.keys.focus.clone() {
                seat::queue(&mut heard, &surface, Input::Pasted(text));
            }
        }
        self.tell();
    }

    /// Puts `text` on the clipboard, as the press or key last struck asks.
    pub fn copy(&self, text: impl Into<String>) {
        let text = text.into();
        let Some((_, serial)) = self.last_input() else {
            #[cfg(debug_assertions)]
            tracing::warn!(
                "Display::copy ignored because no pointer or keyboard input serial has been received yet"
            );
            return;
        };
        let shared = self.shared();
        let mut heard = shared.heard.borrow_mut();
        heard.clipboard.own_files = None;
        heard.clipboard.own_image = None;
        let bytes = Arc::from(text.as_bytes());
        heard.clipboard.own_text = Some(text);
        let (Some(manager), Some(device)) = (
            heard.clipboard.manager.clone(),
            heard.clipboard.device.clone(),
        ) else {
            return;
        };
        let source = manager.create_data_source(&shared.handle, Copied::Text(bytes));
        for text in TEXT {
            source.offer(text.to_owned());
        }
        device.set_selection(Some(&source), serial);
        if let Some(copied) = heard.clipboard.source.replace(source) {
            copied.destroy();
        }
        drop(heard);
        self.flush();
    }

    /// Whether the clipboard currently offers plain text.
    pub fn has_clipboard_text(&self) -> bool {
        let heard = self.shared().heard.borrow();
        heard.clipboard.own_text.is_some()
            || heard
                .clipboard
                .offer
                .as_ref()
                .is_some_and(|offer| text_of(offer).is_some())
    }

    /// Reads plain text from the clipboard, calling `done` once it arrives.
    pub fn read_clipboard_text(&self, done: impl FnOnce(Option<String>) + 'static) {
        let shared = self.shared();
        let (own, offer) = {
            let heard = shared.heard.borrow();
            (
                heard.clipboard.own_text.clone(),
                heard.clipboard.offer.clone(),
            )
        };
        if let Some(text) = own {
            done(Some(text));
            return;
        }
        let Some((offer, mime)) = offer.and_then(|offer| text_of(&offer).map(|mime| (offer, mime)))
        else {
            done(None);
            return;
        };
        let (done_flag, reading) =
            self.receive_tracked(&offer, mime, "clipboard text", move |_, bytes| {
                done(bytes.map(decode_utf8));
            });
        self.push_reading(reading.map(|source| ActiveRead {
            done: done_flag,
            _source: source,
        }));
    }

    /// Puts file `uris` on the clipboard, marked as `cut` or copied, as the
    /// press or key last struck asks.
    pub fn copy_files(&self, uris: impl IntoIterator<Item = impl Into<String>>, cut: bool) {
        let uris: Vec<String> = uris.into_iter().map(Into::into).collect();
        let files = ClipboardFiles { uris, cut };
        let shared = self.shared();
        let serial = self.last_input().map(|(_, serial)| serial);
        #[cfg(debug_assertions)]
        if serial.is_none() {
            tracing::warn!(
                "Display::copy_files kept locally only because no pointer or keyboard input serial has been received yet"
            );
        }
        let mut heard = shared.heard.borrow_mut();
        heard.clipboard.own_text = None;
        heard.clipboard.own_image = None;
        heard.clipboard.own_files = Some(files.clone());
        let (Some(serial), Some(manager), Some(device)) = (
            serial,
            heard.clipboard.manager.clone(),
            heard.clipboard.device.clone(),
        ) else {
            return;
        };
        let source = manager.create_data_source(&shared.handle, Copied::Files(files));
        source.offer(COPIED_FILES.to_owned());
        source.offer(FILES.to_owned());
        for text in TEXT {
            source.offer(text.to_owned());
        }
        device.set_selection(Some(&source), serial);
        if let Some(copied) = heard.clipboard.source.replace(source) {
            copied.destroy();
        }
        drop(heard);
        self.flush();
    }

    /// Whether the clipboard currently offers files.
    pub fn has_clipboard_files(&self) -> bool {
        let heard = self.shared().heard.borrow();
        if heard.clipboard.own_files.is_some() {
            return true;
        }
        heard
            .clipboard
            .offer
            .as_ref()
            .is_some_and(|offer| offers(offer, COPIED_FILES) || offers(offer, FILES))
    }

    /// Puts encoded image `bytes` with MIME type `mime` (such as `"image/png"`)
    /// on the clipboard, as the press or key last struck asks.
    pub fn copy_image(&self, mime: impl Into<String>, bytes: impl Into<Vec<u8>>) {
        let mime = mime.into();
        let bytes = bytes.into();
        let shared = self.shared();
        let serial = self.last_input().map(|(_, serial)| serial);
        #[cfg(debug_assertions)]
        if serial.is_none() {
            tracing::warn!(
                "Display::copy_image kept locally only because no pointer or keyboard input serial has been received yet"
            );
        }
        let mut heard = shared.heard.borrow_mut();
        heard.clipboard.own_text = None;
        heard.clipboard.own_files = None;
        heard.clipboard.own_image = Some(ClipboardImage {
            mime: mime.clone(),
            bytes: bytes.clone(),
        });
        let (Some(serial), Some(manager), Some(device)) = (
            serial,
            heard.clipboard.manager.clone(),
            heard.clipboard.device.clone(),
        ) else {
            return;
        };
        let source = manager.create_data_source(&shared.handle, Copied::Image(Arc::from(bytes)));
        source.offer(mime);
        device.set_selection(Some(&source), serial);
        if let Some(copied) = heard.clipboard.source.replace(source) {
            copied.destroy();
        }
        drop(heard);
        self.flush();
    }

    /// Whether the clipboard holds a picture and no files, as a screenshot
    /// copied does.
    pub fn has_clipboard_image(&self) -> bool {
        let heard = self.shared().heard.borrow();
        if heard.clipboard.own_image.is_some() {
            return true;
        }
        drop(heard);
        !self.has_clipboard_files()
            && self
                .shared()
                .heard
                .borrow()
                .clipboard
                .offer
                .as_ref()
                .is_some_and(|offer| image_of(offer).is_some())
    }

    /// Reads the picture the clipboard holds, calling `done` once it has
    /// arrived.
    pub fn read_clipboard_image(&self, done: impl FnOnce(Option<ClipboardImage>) + 'static) {
        let shared = self.shared();
        let (own, offer) = {
            let heard = shared.heard.borrow();
            (
                heard.clipboard.own_image.clone(),
                heard.clipboard.offer.clone(),
            )
        };
        if let Some(image) = own {
            done(Some(image));
            return;
        }
        let Some((offer, mime)) =
            offer.and_then(|offer| image_of(&offer).map(|mime| (offer, mime)))
        else {
            done(None);
            return;
        };
        let (done_flag, reading) =
            self.receive_tracked(&offer, &mime.clone(), "clipboard picture", |_, bytes| {
                done(bytes.map(|bytes| ClipboardImage {
                    mime,
                    bytes: bytes.to_vec(),
                }));
            });
        self.push_reading(reading.map(|source| ActiveRead {
            done: done_flag,
            _source: source,
        }));
    }

    /// Reads file URIs from the clipboard, calling `done` once they arrive.
    pub fn read_clipboard_files(&self, done: impl FnOnce(Option<ClipboardFiles>) + 'static) {
        let shared = self.shared();
        let (own, offer) = {
            let heard = shared.heard.borrow();
            (
                heard.clipboard.own_files.clone(),
                heard.clipboard.offer.clone(),
            )
        };
        if let Some(files) = own {
            done(Some(files));
            return;
        }
        let Some(offer) = offer else {
            done(None);
            return;
        };
        let (mime, gnome_format) = if offers(&offer, COPIED_FILES) {
            (COPIED_FILES, true)
        } else if offers(&offer, FILES) {
            (FILES, false)
        } else {
            done(None);
            return;
        };
        let (done_flag, reading) =
            self.receive_tracked(&offer, mime, "clipboard files", move |_, bytes| {
                let parsed = bytes.and_then(|bytes| {
                    let text = String::from_utf8_lossy(bytes);
                    if gnome_format {
                        parse_copied_files(&text)
                    } else {
                        parse_uri_list(&text)
                    }
                });
                done(parsed);
            });
        self.push_reading(reading.map(|source| ActiveRead {
            done: done_flag,
            _source: source,
        }));
    }
}

fn decode_utf8(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => String::from_utf8_lossy(bytes).into_owned(),
    }
}

fn format_copied_files(files: &ClipboardFiles) -> String {
    let mut out = String::from(if files.cut { "cut" } else { "copy" });
    for uri in &files.uris {
        out.push('\n');
        out.push_str(uri);
    }
    out
}

pub(crate) fn files_as_text(uris: &[String]) -> String {
    let lines: Vec<String> = uris
        .iter()
        .map(|uri| {
            meridian_desktop::exec::path_of_uri(uri)
                .and_then(|path| path.into_os_string().into_string().ok())
                .unwrap_or_else(|| uri.clone())
        })
        .collect();
    lines.join("\n")
}

fn format_uri_list(uris: &[String]) -> String {
    let mut out = String::new();
    for uri in uris {
        out.push_str(uri);
        out.push_str("\r\n");
    }
    out
}

fn parse_copied_files(text: &str) -> Option<ClipboardFiles> {
    let mut lines = text.lines();
    let mode = lines.next()?.trim();
    let cut = match mode {
        "cut" => true,
        "copy" => false,
        _ => return None,
    };
    let uris: Vec<String> = lines
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_owned)
        .collect();
    (!uris.is_empty()).then_some(ClipboardFiles { uris, cut })
}

fn parse_uri_list(text: &str) -> Option<ClipboardFiles> {
    let uris: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_owned)
        .collect();
    (!uris.is_empty()).then_some(ClipboardFiles { uris, cut: false })
}

#[cfg(test)]
mod tests;
