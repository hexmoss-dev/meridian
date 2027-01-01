//! ext-data-control, and wlr-data-control for clipboard managers that
//! predate it: the clipboard and the primary selection read and set
//! without the keyboard, as clipboard managers and the portal do. Only
//! clients outside a sandbox see them.

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use wayland_protocols::ext::data_control::v1::server::{
    ext_data_control_device_v1::{self, ExtDataControlDeviceV1},
    ext_data_control_manager_v1::{self, ExtDataControlManagerV1},
    ext_data_control_offer_v1::{self, ExtDataControlOfferV1},
    ext_data_control_source_v1::{self, ExtDataControlSourceV1},
};
use wayland_protocols_wlr::data_control::v1::server::{
    zwlr_data_control_device_v1::{self, ZwlrDataControlDeviceV1},
    zwlr_data_control_manager_v1::{self, ZwlrDataControlManagerV1},
    zwlr_data_control_offer_v1::{self, ZwlrDataControlOfferV1},
    zwlr_data_control_source_v1::{self, ZwlrDataControlSourceV1},
};
use wayland_server::{Client, DataInit, DisplayHandle, New, Resource, backend::ClientId};

use super::{Holder, Offered, SelectionOffer, Slot};
use crate::{
    dispatch::{Binds, Requests},
    security::unsandboxed,
    state::State,
    xwayland::wm::Selection,
};

pub fn create_globals(display: &DisplayHandle) {
    display.create_global::<State, ExtDataControlManagerV1, _>(1, ManagerGlobal);
    display.create_global::<State, ZwlrDataControlManagerV1, _>(2, ManagerGlobal);
}

#[derive(Debug, Clone)]
pub struct Device {
    kind: DeviceKind,
    lock_depth: Arc<AtomicUsize>,
}

#[derive(Debug, Clone)]
enum DeviceKind {
    Ext(ExtDataControlDeviceV1),
    Wlr(ZwlrDataControlDeviceV1),
}

fn send_ext_selection(
    display: &DisplayHandle,
    device: &ExtDataControlDeviceV1,
    selection: Selection,
    offer: Option<SelectionOffer>,
) {
    let offer = offer.and_then(|offer| {
        let mime_types = Arc::clone(&offer.mime_types);
        let resource = device
            .client()?
            .create_resource::<ExtDataControlOfferV1, _, State>(display, device.version(), offer)
            .ok()?;
        device.data_offer(&resource);
        for mime_type in mime_types.iter() {
            resource.offer(mime_type.clone());
        }
        Some(resource)
    });
    match selection {
        Selection::Clipboard => device.selection(offer.as_ref()),
        Selection::Primary => device.primary_selection(offer.as_ref()),
    }
}

fn send_wlr_selection(
    display: &DisplayHandle,
    device: &ZwlrDataControlDeviceV1,
    selection: Selection,
    offer: Option<SelectionOffer>,
) {
    if selection == Selection::Primary && device.version() < 2 {
        return;
    }
    let offer = offer.and_then(|offer| {
        let mime_types = Arc::clone(&offer.mime_types);
        let resource = device
            .client()?
            .create_resource::<ZwlrDataControlOfferV1, _, State>(display, device.version(), offer)
            .ok()?;
        device.data_offer(&resource);
        for mime_type in mime_types.iter() {
            resource.offer(mime_type.clone());
        }
        Some(resource)
    });
    match selection {
        Selection::Clipboard => device.selection(offer.as_ref()),
        Selection::Primary => device.primary_selection(offer.as_ref()),
    }
}

impl Device {
    fn new_ext(device: ExtDataControlDeviceV1, lock_depth: Arc<AtomicUsize>) -> Self {
        Self {
            kind: DeviceKind::Ext(device),
            lock_depth,
        }
    }

    fn new_wlr(device: ZwlrDataControlDeviceV1, lock_depth: Arc<AtomicUsize>) -> Self {
        Self {
            kind: DeviceKind::Wlr(device),
            lock_depth,
        }
    }

    fn is_ext(&self, resource: &ExtDataControlDeviceV1) -> bool {
        matches!(&self.kind, DeviceKind::Ext(device) if device == resource)
    }

    fn is_wlr(&self, resource: &ZwlrDataControlDeviceV1) -> bool {
        matches!(&self.kind, DeviceKind::Wlr(device) if device == resource)
    }

    fn client(&self) -> Option<Client> {
        match &self.kind {
            DeviceKind::Ext(device) => device.client(),
            DeviceKind::Wlr(device) => device.client(),
        }
    }

    /// Tells the device of `selection`, or that it is empty. wlr devices
    /// older than version 2 know no primary selection.
    pub fn offer_selection(&self, display: &DisplayHandle, selection: Selection, slot: &Slot) {
        if self.lock_depth.load(Ordering::Acquire) > 0 {
            return;
        }
        self.send_selection(display, selection, Some(slot));
    }

    fn clear_selection(&self, display: &DisplayHandle, selection: Selection) {
        self.send_selection(display, selection, None);
    }

    fn send_selection(&self, display: &DisplayHandle, selection: Selection, slot: Option<&Slot>) {
        let offer = slot.and_then(|slot| SelectionOffer::of(selection, slot));
        match &self.kind {
            DeviceKind::Ext(device) => send_ext_selection(display, device, selection, offer),
            DeviceKind::Wlr(device) => send_wlr_selection(display, device, selection, offer),
        }
    }
}

impl State {
    fn control_device_bound(&mut self, device: Device) {
        for selection in [Selection::Clipboard, Selection::Primary] {
            device.offer_selection(
                &self.display,
                selection,
                self.protocols.selections.slot(selection),
            );
        }
        self.protocols.selections.controls.push(device);
    }

    pub(crate) fn clear_control_selections(&mut self) {
        for device in &self.protocols.selections.controls {
            for selection in [Selection::Clipboard, Selection::Primary] {
                device.clear_selection(&self.display, selection);
            }
        }
    }

    pub(crate) fn sync_control_selections(&mut self) {
        for device in &self.protocols.selections.controls {
            for selection in [Selection::Clipboard, Selection::Primary] {
                device.offer_selection(
                    &self.display,
                    selection,
                    self.protocols.selections.slot(selection),
                );
            }
        }
    }
}

fn used_up(source: &impl Resource) -> Option<Arc<[String]>> {
    let (mime_types, used) = source
        .data::<Offered>()
        .expect("a data control source's types")
        .use_up();
    (!used).then_some(mime_types)
}

#[derive(Debug)]
struct ManagerGlobal;

impl Binds<ExtDataControlManagerV1> for ManagerGlobal {
    fn bind(
        &self,
        _state: &mut State,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<ExtDataControlManagerV1>,
        data_init: &mut DataInit<'_, State>,
    ) {
        data_init.init(resource, Manager);
    }

    fn can_view(&self, client: &Client) -> bool {
        unsandboxed(client)
    }
}

impl Binds<ZwlrDataControlManagerV1> for ManagerGlobal {
    fn bind(
        &self,
        _state: &mut State,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<ZwlrDataControlManagerV1>,
        data_init: &mut DataInit<'_, State>,
    ) {
        data_init.init(resource, Manager);
    }

    fn can_view(&self, client: &Client) -> bool {
        unsandboxed(client)
    }
}

#[derive(Debug)]
struct Manager;

fn can_register_control(state: &State, client: &Client) -> bool {
    let allowed = super::within_client_limits(
        &state.protocols.selections.controls,
        client,
        super::MAX_DEVICES_PER_CLIENT,
        super::MAX_DEVICES,
        Device::client,
    );
    if !allowed {
        tracing::warn!(
            per_client = super::MAX_DEVICES_PER_CLIENT,
            total = super::MAX_DEVICES,
            "data control device limit reached"
        );
    }
    allowed
}

impl Requests<ExtDataControlManagerV1> for Manager {
    fn request(
        &self,
        state: &mut State,
        client: &Client,
        _resource: &ExtDataControlManagerV1,
        request: ext_data_control_manager_v1::Request,
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        match request {
            ext_data_control_manager_v1::Request::CreateDataSource { id } => {
                data_init.init(id, Offered::default());
            }
            ext_data_control_manager_v1::Request::GetDataDevice { id, seat: _ } => {
                if !can_register_control(state, client) {
                    data_init.init(id, ControlDevice(false));
                    return;
                }
                let device = data_init.init(id, ControlDevice(true));
                state.control_device_bound(Device::new_ext(device, Arc::clone(&state.lock_depth)));
            }
            _ => {}
        }
    }
}

impl Requests<ZwlrDataControlManagerV1> for Manager {
    fn request(
        &self,
        state: &mut State,
        client: &Client,
        _resource: &ZwlrDataControlManagerV1,
        request: zwlr_data_control_manager_v1::Request,
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        match request {
            zwlr_data_control_manager_v1::Request::CreateDataSource { id } => {
                data_init.init(id, Offered::default());
            }
            zwlr_data_control_manager_v1::Request::GetDataDevice { id, seat: _ } => {
                if !can_register_control(state, client) {
                    data_init.init(id, ControlDevice(false));
                    return;
                }
                let device = data_init.init(id, ControlDevice(true));
                state.control_device_bound(Device::new_wlr(device, Arc::clone(&state.lock_depth)));
            }
            _ => {}
        }
    }
}

#[derive(Debug)]
struct ControlDevice(bool);

impl Requests<ExtDataControlDeviceV1> for ControlDevice {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        resource: &ExtDataControlDeviceV1,
        request: ext_data_control_device_v1::Request,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        let (selection, source) = match request {
            ext_data_control_device_v1::Request::SetSelection { source } => {
                (Selection::Clipboard, source)
            }
            ext_data_control_device_v1::Request::SetPrimarySelection { source } => {
                (Selection::Primary, source)
            }
            _ => return,
        };
        if !self.0 || state.locked() {
            if let Some(source) = source {
                source.cancelled();
            }
            return;
        }
        let source = match source {
            Some(source) => {
                let Some(mime_types) = used_up(&source) else {
                    resource.post_error(
                        ext_data_control_device_v1::Error::UsedSource,
                        "the source was used before",
                    );
                    return;
                };
                Some((Holder::Ext(source), mime_types))
            }
            None => None,
        };
        state.client_set_selection(selection, source);
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, resource: &ExtDataControlDeviceV1) {
        if self.0 {
            state
                .protocols
                .selections
                .controls
                .retain(|device| !device.is_ext(resource));
        }
    }
}

impl Requests<ZwlrDataControlDeviceV1> for ControlDevice {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        resource: &ZwlrDataControlDeviceV1,
        request: zwlr_data_control_device_v1::Request,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        let (selection, source) = match request {
            zwlr_data_control_device_v1::Request::SetSelection { source } => {
                (Selection::Clipboard, source)
            }
            zwlr_data_control_device_v1::Request::SetPrimarySelection { source } => {
                (Selection::Primary, source)
            }
            _ => return,
        };
        if !self.0 || state.locked() {
            if let Some(source) = source {
                source.cancelled();
            }
            return;
        }
        let source = match source {
            Some(source) => {
                let Some(mime_types) = used_up(&source) else {
                    resource.post_error(
                        zwlr_data_control_device_v1::Error::UsedSource,
                        "the source was used before",
                    );
                    return;
                };
                Some((Holder::Wlr(source), mime_types))
            }
            None => None,
        };
        state.client_set_selection(selection, source);
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, resource: &ZwlrDataControlDeviceV1) {
        if self.0 {
            state
                .protocols
                .selections
                .controls
                .retain(|device| !device.is_wlr(resource));
        }
    }
}

impl Requests<ExtDataControlSourceV1> for Offered {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        resource: &ExtDataControlSourceV1,
        request: ext_data_control_source_v1::Request,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        if let ext_data_control_source_v1::Request::Offer { mime_type } = request
            && !self.add(mime_type)
        {
            resource.post_error(
                ext_data_control_source_v1::Error::InvalidOffer,
                "types are offered before the source is used",
            );
        }
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, resource: &ExtDataControlSourceV1) {
        state.source_gone(&Holder::Ext(resource.clone()));
    }
}

impl Requests<ZwlrDataControlSourceV1> for Offered {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        resource: &ZwlrDataControlSourceV1,
        request: zwlr_data_control_source_v1::Request,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        if let zwlr_data_control_source_v1::Request::Offer { mime_type } = request
            && !self.add(mime_type)
        {
            resource.post_error(
                zwlr_data_control_source_v1::Error::InvalidOffer,
                "types are offered before the source is used",
            );
        }
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, resource: &ZwlrDataControlSourceV1) {
        state.source_gone(&Holder::Wlr(resource.clone()));
    }
}

impl Requests<ExtDataControlOfferV1> for SelectionOffer {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        _resource: &ExtDataControlOfferV1,
        request: ext_data_control_offer_v1::Request,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        if let ext_data_control_offer_v1::Request::Receive { mime_type, fd } = request {
            if state.locked() {
                return;
            }
            state.receive_selection(self, mime_type, fd);
        }
    }
}

impl Requests<ZwlrDataControlOfferV1> for SelectionOffer {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        _resource: &ZwlrDataControlOfferV1,
        request: zwlr_data_control_offer_v1::Request,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        if let zwlr_data_control_offer_v1::Request::Receive { mime_type, fd } = request {
            if state.locked() {
                return;
            }
            state.receive_selection(self, mime_type, fd);
        }
    }
}
