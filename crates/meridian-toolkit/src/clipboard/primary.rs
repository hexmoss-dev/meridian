use std::{
    cell::Cell,
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
};

use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};
use wayland_protocols::wp::primary_selection::zv1::client::{
    zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1,
    zwp_primary_selection_device_v1::{self, ZwpPrimarySelectionDeviceV1},
    zwp_primary_selection_offer_v1::{self, ZwpPrimarySelectionOfferV1},
    zwp_primary_selection_source_v1::{self, ZwpPrimarySelectionSourceV1},
};

use super::{
    TEXT, decode_utf8, first_text_type,
    pipe::{ActiveRead, push_active_read},
};
use crate::display::{Display, Heard};

fn primary_text_of(offer: &ZwpPrimarySelectionOfferV1) -> Option<&'static str> {
    let offered = offer.data::<Mutex<Vec<String>>>()?;
    let offered = offered.lock().unwrap_or_else(PoisonError::into_inner);
    first_text_type(&offered)
}

impl Display {
    pub(crate) fn paste_primary(&self) {
        let weak = Rc::downgrade(&self.0);
        self.read_primary_text(move |text| {
            let Some(text) = text else {
                return;
            };
            let Some(shared) = weak.upgrade() else {
                return;
            };
            Display(shared).pasted(text.as_bytes());
        });
    }

    fn push_primary_reading(&self, reading: Option<ActiveRead>) {
        let evicted = {
            let mut heard = self.shared().heard.borrow_mut();
            push_active_read(&mut heard.clipboard.primary_reading, reading)
        };
        drop(evicted);
    }

    /// Puts `text` on the primary selection, as the press or key last struck asks.
    pub fn copy_primary(&self, text: impl Into<String>) {
        let text = text.into();
        let Some((_, serial)) = self.last_input() else {
            #[cfg(debug_assertions)]
            tracing::warn!(
                "Display::copy_primary ignored because no pointer or keyboard input serial has been received yet"
            );
            return;
        };
        let shared = self.shared();
        let mut heard = shared.heard.borrow_mut();
        let bytes: Arc<[u8]> = Arc::from(text.as_bytes());
        heard.clipboard.primary_own_text = Some(text);
        let (Some(manager), Some(device)) = (
            heard.clipboard.primary_manager.clone(),
            heard.clipboard.primary_device.clone(),
        ) else {
            return;
        };
        let source = manager.create_source(&shared.handle, bytes);
        for mime in TEXT {
            source.offer(mime.to_owned());
        }
        device.set_selection(Some(&source), serial);
        if let Some(old) = heard.clipboard.primary_source.replace(source) {
            old.destroy();
        }
        drop(heard);
        self.flush();
    }

    /// Whether the primary selection currently offers plain text.
    pub fn has_primary_text(&self) -> bool {
        let heard = self.shared().heard.borrow();
        heard.clipboard.primary_own_text.is_some()
            || heard
                .clipboard
                .primary_offer
                .as_ref()
                .is_some_and(|offer| primary_text_of(offer).is_some())
    }

    /// Reads plain text from the primary selection, calling `done` once it arrives.
    pub fn read_primary_text(&self, done: impl FnOnce(Option<String>) + 'static) {
        let shared = self.shared();
        let (own, offer) = {
            let heard = shared.heard.borrow();
            (
                heard.clipboard.primary_own_text.clone(),
                heard.clipboard.primary_offer.clone(),
            )
        };
        if let Some(text) = own {
            done(Some(text));
            return;
        }
        let Some((offer, mime)) =
            offer.and_then(|offer| primary_text_of(&offer).map(|mime| (offer, mime)))
        else {
            done(None);
            return;
        };
        let finished = Rc::new(Cell::new(false));
        let mark = Rc::clone(&finished);
        let reading = self.receive_pipe(
            |fd| offer.receive(mime.to_owned(), fd),
            "primary selection",
            move |_, bytes| {
                mark.set(true);
                done(bytes.map(decode_utf8));
            },
        );
        self.push_primary_reading(reading.map(|source| ActiveRead {
            done: finished,
            _source: source,
        }));
    }
}

wayland_client::delegate_noop!(Heard: ignore ZwpPrimarySelectionDeviceManagerV1);

impl Dispatch<ZwpPrimarySelectionDeviceV1, ()> for Heard {
    fn event(
        heard: &mut Self,
        _: &ZwpPrimarySelectionDeviceV1,
        event: zwp_primary_selection_device_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwp_primary_selection_device_v1::Event::Selection { id } = event {
            if id.is_none() || heard.clipboard.primary_source.is_none() {
                heard.clipboard.primary_own_text = None;
            }
            if let Some(offer) = std::mem::replace(&mut heard.clipboard.primary_offer, id) {
                offer.destroy();
            }
        }
    }

    wayland_client::event_created_child!(Heard, ZwpPrimarySelectionDeviceV1, [
        zwp_primary_selection_device_v1::EVT_DATA_OFFER_OPCODE => (ZwpPrimarySelectionOfferV1, Mutex::default()),
    ]);
}

impl Dispatch<ZwpPrimarySelectionOfferV1, Mutex<Vec<String>>> for Heard {
    fn event(
        _: &mut Self,
        _: &ZwpPrimarySelectionOfferV1,
        event: zwp_primary_selection_offer_v1::Event,
        offered: &Mutex<Vec<String>>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwp_primary_selection_offer_v1::Event::Offer { mime_type } = event {
            offered
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(mime_type);
        }
    }
}

impl Dispatch<ZwpPrimarySelectionSourceV1, Arc<[u8]>> for Heard {
    fn event(
        heard: &mut Self,
        source: &ZwpPrimarySelectionSourceV1,
        event: zwp_primary_selection_source_v1::Event,
        text: &Arc<[u8]>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwp_primary_selection_source_v1::Event::Send { fd, .. } => {
                meridian_loop::write_fd(fd, Arc::clone(text));
            }
            zwp_primary_selection_source_v1::Event::Cancelled => {
                if heard.clipboard.primary_source.as_ref() == Some(source) {
                    heard.clipboard.primary_source = None;
                    heard.clipboard.primary_own_text = None;
                }
                source.destroy();
            }
            _ => {}
        }
    }
}
