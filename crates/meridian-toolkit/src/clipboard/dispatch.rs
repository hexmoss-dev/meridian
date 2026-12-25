use std::sync::{Arc, Mutex, PoisonError};

use wayland_client::{
    Connection, Dispatch, QueueHandle, WEnum,
    protocol::{
        wl_data_device::{self, WlDataDevice},
        wl_data_device_manager::WlDataDeviceManager,
        wl_data_offer::{self, WlDataOffer},
        wl_data_source::{self, WlDataSource},
    },
};

use super::{
    COPIED_FILES, Copied, FILES, Offered, files_as_text, format_copied_files, format_uri_list,
};
use crate::{carry, display::Heard};

wayland_client::delegate_noop!(Heard: ignore WlDataDeviceManager);

impl Dispatch<WlDataDevice, ()> for Heard {
    fn event(
        heard: &mut Self,
        _: &WlDataDevice,
        event: wl_data_device::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_data_device::Event::Selection { id } = event {
            if id.is_none() {
                heard.clipboard.own_text = None;
                heard.clipboard.own_image = None;
                heard.clipboard_files_lost |= heard.clipboard.own_files.take().is_some();
            }
            if let Some(offer) = std::mem::replace(&mut heard.clipboard.offer, id) {
                offer.destroy();
            }
        } else {
            carry::heard(heard, event);
        }
    }

    wayland_client::event_created_child!(Heard, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, Mutex::default()),
    ]);
}

impl Dispatch<WlDataOffer, Mutex<Offered>> for Heard {
    fn event(
        _: &mut Self,
        _: &WlDataOffer,
        event: wl_data_offer::Event,
        offered: &Mutex<Offered>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let mut offered = offered.lock().unwrap_or_else(PoisonError::into_inner);
        match event {
            wl_data_offer::Event::Offer { mime_type } => offered.types.push(mime_type),
            wl_data_offer::Event::Action {
                dnd_action: WEnum::Value(action),
            } => offered.action = action,
            _ => {}
        }
    }
}

impl Dispatch<WlDataSource, Copied> for Heard {
    fn event(
        heard: &mut Self,
        source: &WlDataSource,
        event: wl_data_source::Event,
        copied: &Copied,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_source::Event::Send { mime_type, fd } => {
                let bytes = match copied {
                    Copied::Text(text) | Copied::Image(text) => Arc::clone(text),
                    Copied::Files(files) if mime_type == COPIED_FILES => {
                        format_copied_files(files).into_bytes().into()
                    }
                    Copied::Files(files) if mime_type == FILES => {
                        format_uri_list(&files.uris).into_bytes().into()
                    }
                    Copied::Files(files) => files_as_text(&files.uris).into_bytes().into(),
                };
                meridian_loop::write_fd(fd, bytes);
            }
            wl_data_source::Event::Cancelled => {
                if heard.clipboard.source.as_ref() == Some(source) {
                    heard.clipboard.source = None;
                    heard.clipboard.own_text = None;
                    heard.clipboard.own_image = None;
                    heard.clipboard_files_lost |= heard.clipboard.own_files.take().is_some();
                }
                source.destroy();
            }
            _ => {}
        }
    }
}
