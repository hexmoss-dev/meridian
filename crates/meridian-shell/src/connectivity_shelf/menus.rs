//! Frosted right-click context menus and hover detail popovers for the
//! Connectivity Shelf.

use meridian_locale::tr;
use meridian_toolkit::{
    Align, Font, Insets, Keystroke, Keysym, MenuItem, Paint, View, Weight, WidgetInput,
    WidgetLayout, WidgetLook, column, empty, fitted, label, menu, menu_card, overlay, paint, row,
    style::DIM, wrap_box,
};

use super::{
    Message,
    model::{
        ConnectSnapshot, PairedDeviceInfo, TransferDirection, TransferInfo, TransferKind,
        TransferState, TransportKind, clipboard_policy_label, file_policy_label, format_bytes,
        format_eta, format_saved_path, format_speed,
    },
};

const MENU_MAX_WIDTH: f32 = 240.0;
const DEVICE_POPOVER_WIDTH: f32 = 286.0;
const TILE_POPOVER_WIDTH: f32 = 316.0;
const POPOVER_PADDING: f32 = 10.0;
const CAP_FONT: Font = Font::SMALL.size(9.0);
const META_KEY_WIDTH: f32 = 76.0;
const TAILSCALE_COLOR: [f32; 4] = [0.369, 0.612, 1.0, 1.0];
const TAILSCALE_LIGHT_TEXT: [f32; 4] = [0.07, 0.31, 0.74, 1.0];
const TAILSCALE_DARK_TEXT: [f32; 4] = [0.45, 0.69, 1.0, 1.0];
const OFFLINE_COLOR: [f32; 4] = [0.55, 0.58, 0.64, 0.75];

pub(super) const TAILSCALE_TEXT: Paint =
    Paint::styled(|style| Paint::Color(tailscale_text_color(style)));

pub(super) fn tailscale_text_color(style: &meridian_toolkit::style::Style) -> [f32; 4] {
    if style.glass_dark_ink() {
        TAILSCALE_LIGHT_TEXT
    } else {
        TAILSCALE_DARK_TEXT
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum MenuTarget {
    Device(String),
    Tile(String),
    EmptyGrid,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum MenuAction {
    SendFiles(String),
    SendClipboard,
    OpenSettings,
    AcceptTransfer(String),
    DenyTransfer(String),
    CancelTransfer(String),
    OpenTransfer(String),
    ShowInFolder(String),
    CopyTransfer(String),
    SendTransferTo {
        transfer_id: String,
        device_id: String,
    },
    RemoveTransfer(String),
    ClearFinished,
}

pub(super) fn device_context_menu(device: &PairedDeviceInfo) -> View<Message> {
    let send_files = MenuItem::new(
        tr!("connectivity-shelf-send-files"),
        Message::MenuAction(MenuAction::SendFiles(device.id.clone())),
    )
    .enabled(device.online);
    let send_clip = MenuItem::new(
        tr!("connectivity-shelf-send-clipboard"),
        Message::MenuAction(MenuAction::SendClipboard),
    )
    .enabled(device.online && device.can_send_clipboard());
    let settings = MenuItem::new(
        tr!("connectivity-shelf-settings"),
        Message::MenuAction(MenuAction::OpenSettings),
    );
    wrap_menu(vec![vec![send_files, send_clip], vec![settings]])
}

pub(super) fn empty_grid_context_menu(has_finished: bool) -> View<Message> {
    let clear = MenuItem::new(
        tr!("connectivity-shelf-clear-finished"),
        Message::MenuAction(MenuAction::ClearFinished),
    )
    .enabled(has_finished);
    let settings = MenuItem::new(
        tr!("connectivity-shelf-settings"),
        Message::MenuAction(MenuAction::OpenSettings),
    );
    wrap_menu(vec![vec![clear], vec![settings]])
}

pub(super) fn tile_context_menu(
    transfer: &TransferInfo,
    snapshot: &ConnectSnapshot,
    has_finished: bool,
) -> View<Message> {
    let id = transfer.id.clone();
    let sections = match transfer.state {
        TransferState::PendingApproval => vec![
            vec![
                MenuItem::new(
                    tr!("connectivity-shelf-accept"),
                    Message::MenuAction(MenuAction::AcceptTransfer(id.clone())),
                ),
                MenuItem::new(
                    tr!("deny"),
                    Message::MenuAction(MenuAction::DenyTransfer(id.clone())),
                )
                .destructive(),
            ],
            vec![remove_item(id)],
        ],
        TransferState::Running => vec![
            vec![
                MenuItem::new(
                    tr!("connectivity-shelf-cancel-transfer"),
                    Message::MenuAction(MenuAction::CancelTransfer(id)),
                )
                .destructive(),
            ],
            vec![MenuItem::disabled(tr!("connectivity-shelf-show-in-folder"))],
        ],
        TransferState::Done => done_tile_sections(transfer, snapshot, has_finished),
        TransferState::Declined | TransferState::Canceled | TransferState::Failed => {
            vec![vec![remove_item(id)], footer_section(has_finished)]
        }
    };
    wrap_menu(sections)
}

fn done_tile_sections(
    transfer: &TransferInfo,
    snapshot: &ConnectSnapshot,
    has_finished: bool,
) -> Vec<Vec<MenuItem<Message>>> {
    let id = transfer.id.clone();
    let mut primary = Vec::new();
    if transfer.kind == TransferKind::Link {
        let has_link = transfer.link_payload().is_some();
        primary.push(
            MenuItem::new(
                tr!("open-link"),
                Message::MenuAction(MenuAction::OpenTransfer(id.clone())),
            )
            .enabled(transfer.link_url.is_some()),
        );
        primary.push(
            MenuItem::new(
                tr!("connectivity-shelf-copy-link"),
                Message::MenuAction(MenuAction::CopyTransfer(id.clone())),
            )
            .enabled(has_link),
        );
    } else {
        let has_path = transfer.primary_path().is_some();
        primary.push(
            MenuItem::new(
                tr!("open"),
                Message::MenuAction(MenuAction::OpenTransfer(id.clone())),
            )
            .enabled(has_path),
        );
        primary.push(
            MenuItem::new(
                tr!("connectivity-shelf-show-in-folder"),
                Message::MenuAction(MenuAction::ShowInFolder(id.clone())),
            )
            .enabled(has_path),
        );
        primary.push(
            MenuItem::new(
                tr!("connectivity-shelf-copy-path"),
                Message::MenuAction(MenuAction::CopyTransfer(id.clone())),
            )
            .enabled(has_path),
        );
    }
    let mut sections = vec![primary];
    if let Some(send_submenu) = send_to_device_submenu(&id, snapshot) {
        sections.push(vec![send_submenu]);
    }
    sections.push(vec![remove_item(id)]);
    sections.push(footer_section(has_finished));
    sections
}

fn send_to_device_submenu(
    transfer_id: &str,
    snapshot: &ConnectSnapshot,
) -> Option<MenuItem<Message>> {
    if snapshot.devices.is_empty() {
        return None;
    }
    let peers: Vec<MenuItem<Message>> = snapshot
        .devices
        .iter()
        .map(|device| {
            let label = format!("{} ({})", device.name, device.transport.tag());
            let swatch = match device.transport {
                TransportKind::Lan => [0.157, 0.710, 0.718, 1.0],
                TransportKind::Tailscale => TAILSCALE_COLOR,
                TransportKind::Offline => OFFLINE_COLOR,
            };
            MenuItem::new(
                label,
                Message::MenuAction(MenuAction::SendTransferTo {
                    transfer_id: transfer_id.to_owned(),
                    device_id: device.id.clone(),
                }),
            )
            .swatch(swatch)
            .enabled(device.online)
        })
        .collect();
    Some(MenuItem::submenu(
        tr!("connectivity-shelf-send-to-device"),
        vec![peers],
    ))
}

fn remove_item(id: String) -> MenuItem<Message> {
    MenuItem::new(
        tr!("connectivity-shelf-remove"),
        Message::MenuAction(MenuAction::RemoveTransfer(id)),
    )
}

fn footer_section(has_finished: bool) -> Vec<MenuItem<Message>> {
    vec![
        MenuItem::new(
            tr!("connectivity-shelf-clear-finished"),
            Message::MenuAction(MenuAction::ClearFinished),
        )
        .enabled(has_finished),
        MenuItem::new(
            tr!("connectivity-shelf-settings"),
            Message::MenuAction(MenuAction::OpenSettings),
        ),
    ]
}

fn wrap_menu(sections: Vec<Vec<MenuItem<Message>>>) -> View<Message> {
    menu(fitted(MENU_MAX_WIDTH, sections))
        .max_width(MENU_MAX_WIDTH)
        .on_key(menu_escape)
}

fn menu_escape(keystroke: &Keystroke) -> Option<Message> {
    (keystroke.pressed && keystroke.keysym == Keysym::Escape).then_some(Message::MenuClosed)
}

pub(super) fn device_hover_popover(device: &PairedDeviceInfo) -> View<Message> {
    let verified = overlay![
        label(tr!("connectivity-shelf-verified"))
            .font(Font::MONOSPACE.size(8.5).weight(Weight::SEMI_BOLD))
            .foreground(paint::SUCCESS_TEXT)
            .margin(Insets {
                top: 2.0,
                right: 7.0,
                bottom: 2.0,
                left: 7.0,
            })
    ]
    .radius(8.0)
    .background(paint::GLASS_CONTROL);
    let header = row![
        label(&device.name)
            .font(Font::HEADING.size(11.0))
            .ellipsize()
            .expand_width()
            .align(Align::Start, Align::Center),
        verified,
    ]
    .spacing(8.0);
    let conn_line = match device.primary_address() {
        Some(address) => format!("{} · {address}", device.transport.label()),
        None => device.transport.label(),
    };
    let content = column![
        header,
        label(conn_line)
            .font(Font::MONOSPACE.size(9.5))
            .opacity(DIM)
            .ellipsize(),
        device_policy_chips(device),
    ]
    .spacing(6.0)
    .margin(Insets::all(POPOVER_PADDING))
    .min_size(DEVICE_POPOVER_WIDTH, 0.0)
    .max_width(DEVICE_POPOVER_WIDTH);
    menu_card(content)
}

fn device_policy_chips(device: &PairedDeviceInfo) -> View<Message> {
    let streaming = if device.allow_streaming {
        tr!("on")
    } else {
        tr!("off")
    };
    wrap_box(vec![
        policy_chip(tr!(
            "connectivity-shelf-policy-files",
            policy = &file_policy_label(&device.file_sharing)
        )),
        policy_chip(tr!(
            "connectivity-shelf-policy-clipboard",
            policy = &clipboard_policy_label(&device.clipboard)
        )),
        policy_chip(tr!(
            "connectivity-shelf-policy-streaming",
            policy = &streaming
        )),
    ])
    .grid_spacing(5.0, 5.0)
    .into()
}

pub(super) fn tile_hover_popover(
    transfer: &TransferInfo,
    peer: Option<&PairedDeviceInfo>,
) -> View<Message> {
    let header = row![
        label(&transfer.title)
            .font(Font::HEADING.size(11.0))
            .ellipsize_in_middle()
            .expand_width()
            .align(Align::Start, Align::Center),
        tile_status_badge(transfer),
    ]
    .spacing(8.0)
    .align(Align::Fill, Align::Center);
    let mut lines: Vec<View<Message>> = vec![
        header.into(),
        column(tile_detail_rows(transfer, peer)).spacing(4.0).into(),
    ];
    if let Some(error) = transfer
        .error
        .as_deref()
        .map(str::trim)
        .filter(|error| !error.is_empty())
    {
        lines.push(
            label(error.to_owned())
                .font(Font::SMALL.size(8.8))
                .foreground(paint::ERROR_TEXT)
                .ellipsize()
                .into(),
        );
    }
    if transfer.is_draggable() {
        lines.push(
            label(tr!("connectivity-shelf-drag-hint"))
                .font(Font::SMALL.size(8.8))
                .opacity(DIM)
                .into(),
        );
    }
    let content = column(lines)
        .spacing(6.0)
        .margin(Insets::all(POPOVER_PADDING))
        .min_size(TILE_POPOVER_WIDTH, 0.0)
        .max_width(TILE_POPOVER_WIDTH);
    menu_card(content)
}

fn tile_status_badge(transfer: &TransferInfo) -> View<Message> {
    match transfer.state {
        TransferState::PendingApproval => micro_badge(
            tr!("connectivity-shelf-status-ask"),
            paint::WARNING,
            paint::ON_WARNING,
        ),
        TransferState::Running => {
            let pct = format!("{}%", (transfer.progress() * 100.0).round() as u32);
            let fg = if transfer.direction == TransferDirection::Outgoing {
                TAILSCALE_TEXT
            } else {
                paint::ACCENT_TEXT
            };
            micro_badge(pct, paint::ACCENT_SOFT, fg)
        }
        TransferState::Done if transfer.kind == TransferKind::Link => micro_badge(
            tr!("connectivity-shelf-status-link"),
            paint::ACCENT_SOFT,
            TAILSCALE_TEXT,
        ),
        TransferState::Done if transfer.direction == TransferDirection::Outgoing => micro_badge(
            tr!("connectivity-shelf-status-sent"),
            paint::ACCENT_SOFT,
            paint::ACCENT_TEXT,
        ),
        TransferState::Done => empty()
            .min_size(6.0, 6.0)
            .radius(3.0)
            .background(paint::SUCCESS)
            .align(Align::Center, Align::Center),
        TransferState::Declined => micro_badge(
            tr!("connectivity-shelf-status-denied"),
            paint::DESTRUCTIVE_SOFT,
            paint::DESTRUCTIVE_TEXT,
        ),
        TransferState::Canceled => micro_badge(
            tr!("connectivity-shelf-status-canceled"),
            paint::GLASS_CONTROL,
            Paint::Foreground(DIM),
        ),
        TransferState::Failed => micro_badge(
            tr!("connectivity-shelf-status-failed"),
            paint::DESTRUCTIVE_SOFT,
            paint::ERROR_TEXT,
        ),
    }
}

fn micro_badge(text: String, bg: Paint, fg: Paint) -> View<Message> {
    overlay![
        label(text)
            .font(Font::SMALL.size(8.2).weight(Weight::SEMI_BOLD).tabular())
            .foreground(fg)
            .margin(Insets {
                top: 1.5,
                right: 5.5,
                bottom: 1.5,
                left: 5.5,
            })
    ]
    .radius(6.0)
    .background(bg)
    .align(Align::End, Align::Center)
    .into()
}

fn tile_detail_rows(
    transfer: &TransferInfo,
    peer: Option<&PairedDeviceInfo>,
) -> Vec<View<Message>> {
    let mut rows = vec![tile_primary_detail_row(transfer)];
    if transfer.state == TransferState::Running {
        let rate = format!(
            "{} · {} ({})",
            format_speed(transfer.speed_bps),
            format_eta(transfer.eta_secs),
            format_bytes(transfer.bytes_done),
        );
        rows.push(detail_row(
            tr!("connectivity-shelf-detail-rate"),
            rate,
            false,
        ));
    }
    let raw_peer = match peer {
        Some(device) => format!("{} · {}", device.name, device.transport.label()),
        None => transfer.peer_name.clone(),
    };
    if !raw_peer.is_empty() {
        let peer_label = if transfer.direction == TransferDirection::Outgoing {
            format!("↑ {raw_peer}")
        } else {
            raw_peer
        };
        rows.push(detail_row(
            tr!("connectivity-shelf-detail-peer"),
            peer_label,
            false,
        ));
    }
    if let Some(path) = transfer.primary_path() {
        rows.push(detail_row(
            tr!("connectivity-shelf-detail-path"),
            format_saved_path(path),
            true,
        ));
    }
    rows
}

fn tile_primary_detail_row(transfer: &TransferInfo) -> View<Message> {
    match transfer.kind {
        TransferKind::Folder => {
            let value = if transfer.files_total > 0 {
                format!(
                    "{} · {}",
                    tr!(
                        "connectivity-shelf-files-count",
                        count = transfer.files_total
                    ),
                    format_bytes(transfer.bytes_total)
                )
            } else {
                format_bytes(transfer.bytes_total)
            };
            detail_row(tr!("connectivity-shelf-detail-contents"), value, false)
        }
        TransferKind::Link => detail_row(
            tr!("connectivity-shelf-detail-target"),
            transfer.link_payload().unwrap_or_default().to_owned(),
            true,
        ),
        TransferKind::Files => {
            let value = if transfer.files_total > 1 {
                format!(
                    "{} · {}",
                    tr!(
                        "connectivity-shelf-files-count",
                        count = transfer.files_total
                    ),
                    format_bytes(transfer.bytes_total)
                )
            } else {
                format_bytes(transfer.bytes_total)
            };
            detail_row(tr!("connectivity-shelf-detail-size"), value, false)
        }
    }
}

fn policy_chip(text: String) -> View<Message> {
    overlay![label(text).font(CAP_FONT).margin(Insets {
        top: 2.0,
        right: 6.0,
        bottom: 2.0,
        left: 6.0,
    })]
    .radius(6.0)
    .background(paint::GLASS_CONTROL)
    .border(1.0, paint::INSET_RIM)
    .into()
}

fn detail_row(key: String, value: String, monospace: bool) -> View<Message> {
    let val_view = if monospace {
        label(value)
            .font(Font::MONOSPACE.size(9.2))
            .foreground(paint::ACCENT_TEXT)
    } else {
        label(value).font(Font::SMALL.size(9.5))
    };
    row![
        overlay![label(key).font(Font::SMALL.size(9.2)).opacity(DIM)]
            .min_size(META_KEY_WIDTH, 0.0)
            .align(Align::Start, Align::Center),
        val_view
            .ellipsize_in_middle()
            .expand_width()
            .align(Align::Start, Align::Center),
    ]
    .spacing(6.0)
    .into()
}

pub(super) fn status_dot(transport: TransportKind, size: f32) -> View<Message> {
    let fill = match transport {
        TransportKind::Lan => paint::ACCENT,
        TransportKind::Tailscale => Paint::Color(TAILSCALE_COLOR),
        TransportKind::Offline => Paint::Color(OFFLINE_COLOR),
    };
    empty()
        .min_size(size, size)
        .radius(size / 2.0)
        .background(fill)
        .align(Align::Center, Align::Center)
}
