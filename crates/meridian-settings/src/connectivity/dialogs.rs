//! Modal pairing dialogs for Connectivity: show 6-digit verification code,
//! approve incoming pairing prompt, and pair by address or discovered peer.

use meridian_locale::tr;
use meridian_toolkit::{
    Align, Font, Insets, View, Widget, WidgetInput, WidgetLayout, WidgetLook, button, card_list,
    column, dialog, entry, entry_row, form_dialog, label, list_row, section, sections, style::DIM,
};

use super::{
    Message,
    backend::{ConnectivityState, DEFAULT_CONNECT_PORT, TransportKind, normalize_code, parse_port},
};
use crate::{
    rows::button_row,
    streaming::spaced,
    window::{Message as Shown, Ui},
};

const DIALOG_WIDTH: f32 = 420.0;
const ADDRESS_FIELD: &str = "connectivity:pair-address";
const PORT_FIELD: &str = "connectivity:pair-port";
const CODE_FIELD: &str = "connectivity:pair-code";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairingModal {
    Starting,
    ShowCode {
        session_id: String,
        code: String,
        expires_at: u64,
        peer_name: Option<String>,
        failed: bool,
    },
    IncomingRequest {
        session_id: String,
        peer_name: String,
        accepting: bool,
    },
    PairByAddress(PairByAddressForm),
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairByAddressForm {
    pub address: String,
    pub port: String,
    pub code: String,
    pub session_id: Option<String>,
    pub peer_name: Option<String>,
    pub busy: bool,
    pub error: Option<String>,
}

impl PairByAddressForm {
    pub fn empty() -> Self {
        Self {
            address: String::new(),
            port: DEFAULT_CONNECT_PORT.to_string(),
            code: String::new(),
            session_id: None,
            peer_name: None,
            busy: false,
            error: None,
        }
    }

    pub fn for_peer(name: String, address: String, port: u16) -> Self {
        Self {
            address,
            port: port.to_string(),
            code: String::new(),
            session_id: None,
            peer_name: Some(name),
            busy: true,
            error: None,
        }
    }

    pub fn parsed_port(&self) -> Option<u16> {
        parse_port(&self.port)
    }

    pub fn normalized_code(&self) -> String {
        normalize_code(&self.code)
    }

    pub fn can_request_code(&self) -> bool {
        !self.busy
            && self.session_id.is_none()
            && !self.address.trim().is_empty()
            && self.parsed_port().is_some()
    }

    pub fn can_submit(&self) -> bool {
        if self.busy || self.normalized_code().len() != 6 {
            return false;
        }
        self.session_id.is_some()
            || (!self.address.trim().is_empty() && self.parsed_port().is_some())
    }
}

impl PairingModal {
    pub fn active_session_id(&self) -> Option<&str> {
        match self {
            Self::ShowCode { session_id, .. } | Self::IncomingRequest { session_id, .. } => {
                Some(session_id.as_str())
            }
            Self::PairByAddress(form) => form.session_id.as_deref(),
            Self::Starting | Self::Failed(_) => None,
        }
    }
}

pub fn view(ui: &Ui, modal: &PairingModal, state: &ConnectivityState) -> View<Shown> {
    match modal {
        PairingModal::Starting => starting_dialog(),
        PairingModal::ShowCode {
            code,
            peer_name,
            failed,
            ..
        } => show_code_dialog(code, peer_name.as_deref(), *failed, state),
        PairingModal::IncomingRequest {
            peer_name,
            accepting,
            ..
        } => incoming_request_dialog(peer_name, *accepting),
        PairingModal::PairByAddress(form) => pair_by_address_dialog(ui, form),
        PairingModal::Failed(message) => failed_dialog(message),
    }
}

fn starting_dialog() -> View<Shown> {
    let content = column![
        label(tr!("connectivity-starting-pairing"))
            .wrap()
            .align(Align::Center, Align::Center)
    ]
    .spacing(12.0)
    .margin(Insets::all(18.0));
    dialog(
        tr!("pair-a-device"),
        Shown::Connectivity(Message::ClosePairing),
        content,
    )
    .width(DIALOG_WIDTH)
    .into()
}

fn show_code_dialog(
    code: &str,
    peer_name: Option<&str>,
    failed: bool,
    state: &ConnectivityState,
) -> View<Shown> {
    if failed {
        return failed_dialog(&tr!("connectivity-pairing-failed"));
    }
    let mut rows: Vec<View<Shown>> = vec![
        address_row(tr!("name"), state.effective_device_name())
            .key("name")
            .into(),
    ];
    for address in &state.addresses {
        let title = match TransportKind::classify(address) {
            TransportKind::Tailscale => "Tailscale".to_owned(),
            TransportKind::Lan | TransportKind::Offline => tr!("local-network"),
        };
        rows.push(
            address_row(title, address.clone())
                .key(address.clone())
                .into(),
        );
    }
    let prompt = match peer_name {
        Some(device) if !device.is_empty() => {
            tr!("connectivity-enter-code-on-peer", device = device)
        }
        _ => tr!("connectivity-enter-code-on-device"),
    };
    let content = column![
        label(spaced(code))
            .font(Font::TITLE)
            .align(Align::Center, Align::Center),
        label(prompt).wrap().align(Align::Center, Align::Center),
        card_list(rows),
        button(tr!("cancel"))
            .on_press(Shown::Connectivity(Message::ClosePairing))
            .align(Align::Center, Align::Center)
            .key("cancel-pairing"),
    ]
    .spacing(12.0)
    .margin(Insets::all(18.0));
    dialog(
        tr!("pair-a-device"),
        Shown::Connectivity(Message::ClosePairing),
        content,
    )
    .width(DIALOG_WIDTH)
    .into()
}

fn incoming_request_dialog(peer_name: &str, accepting: bool) -> View<Shown> {
    let prompt = tr!("connectivity-incoming-pair-request", device = peer_name);
    let content = column![label(prompt).wrap().align(Align::Start, Align::Center)]
        .spacing(12.0)
        .margin(Insets::all(18.0));
    form_dialog(tr!("pair-a-device"), content)
        .width(DIALOG_WIDTH)
        .cancel(tr!("deny"), Shown::Connectivity(Message::ClosePairing))
        .confirm(
            tr!("connectivity-accept"),
            (!accepting).then_some(Shown::Connectivity(Message::AcceptIncomingPairing)),
        )
        .into()
}

fn pair_by_address_dialog(ui: &Ui, form: &PairByAddressForm) -> View<Shown> {
    let description = pair_by_address_description(form);
    let mut rows: Vec<View<Shown>> = Vec::new();
    if form.session_id.is_none() {
        rows.push(pair_field(
            ADDRESS_FIELD,
            tr!("name-or-address"),
            &form.address,
            true,
        ));
        rows.push(pair_field(
            PORT_FIELD,
            tr!("connectivity-port"),
            &form.port,
            false,
        ));
        if form.can_request_code() {
            rows.push(
                button_row(
                    tr!("connectivity-request-code"),
                    Shown::Connectivity(Message::RequestAddressCode),
                )
                .key("request-code"),
            );
        }
    }
    rows.push(pair_field(
        CODE_FIELD,
        tr!("code"),
        &form.code,
        form.session_id.is_some(),
    ));
    let title = form
        .peer_name
        .as_deref()
        .map_or_else(|| tr!("connectivity-pair-by-address"), ToOwned::to_owned);
    let content = sections([section("").description(description).rows(rows)])
        .scrolled()
        .max_content_size(ui.dialog_room());
    form_dialog(title, content)
        .width(DIALOG_WIDTH)
        .cancel(tr!("cancel"), Shown::Connectivity(Message::ClosePairing))
        .confirm(
            tr!("connectivity-pair"),
            form.can_submit()
                .then_some(Shown::Connectivity(Message::SubmitPairByAddress)),
        )
        .into()
}

fn pair_by_address_description(form: &PairByAddressForm) -> String {
    if let Some(error) = &form.error {
        return error.clone();
    }
    if form.busy {
        if let Some(device) = form.peer_name.as_deref()
            && form.session_id.is_none()
        {
            return tr!("connectivity-waiting-peer-code", device = device);
        }
        return tr!("pairing");
    }
    if form.session_id.is_some() {
        let device = form
            .peer_name
            .as_deref()
            .filter(|name| !name.is_empty())
            .unwrap_or(form.address.trim());
        return tr!("connectivity-enter-code-from-peer", device = device);
    }
    tr!("connectivity-pair-address-prompt")
}

fn pair_field(id: &'static str, title: String, text: &str, auto_focus: bool) -> View<Shown> {
    let field = entry(text)
        .on_input(move |value| {
            Shown::Connectivity(match id {
                ADDRESS_FIELD => Message::PairAddressInput(value),
                PORT_FIELD => Message::PairPortInput(value),
                _ => Message::PairCodeInput(value),
            })
        })
        .on_submit(Shown::Connectivity(Message::SubmitPairByAddress))
        .on_focus(move |focus| {
            if focus {
                Shown::Draft(id.to_owned(), String::new())
            } else {
                Shown::Undraft(id.to_owned())
            }
        })
        .align(Align::Fill, Align::Center);
    let field = if auto_focus {
        field.focus_on_show()
    } else {
        field
    };
    entry_row(title, field).key(id).into()
}

fn failed_dialog(message: &str) -> View<Shown> {
    let content = column![
        label(message.to_owned())
            .wrap()
            .align(Align::Center, Align::Center),
        button(tr!("close"))
            .on_press(Shown::Connectivity(Message::ClosePairing))
            .align(Align::Center, Align::Center)
            .key("close-pairing"),
    ]
    .spacing(12.0)
    .margin(Insets::all(18.0));
    dialog(
        tr!("pair-a-device"),
        Shown::Connectivity(Message::ClosePairing),
        content,
    )
    .width(DIALOG_WIDTH)
    .into()
}

fn address_row(title: String, value: String) -> meridian_toolkit::ListRow<Shown> {
    list_row(title).suffix(label(value).opacity(DIM))
}
