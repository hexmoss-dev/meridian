//! Spatial transfer grid and per-tile views for the Connectivity Shelf.

use std::collections::HashSet;

use meridian_desktop::exec::uri_of_path;
use meridian_locale::tr;
use meridian_toolkit::{
    Align, Axis, Font, Insets, Paint, Side, Trace, View, Weight, Widget, WidgetInput, WidgetLayout,
    WidgetLook, column, empty, grid, icon, label, overlay, paint, path, progress, row, scroll,
    style::{DIM, Tier},
    surface::WidgetMaterial,
    themed_icon,
};

use super::{
    Message, ShelfApp,
    menus::{MenuAction, MenuTarget, status_dot, tile_context_menu, tile_hover_popover},
    model::{
        ConnectSnapshot, PairedDeviceInfo, TransferDirection, TransferInfo, TransferKind,
        TransferState, TransportKind, transfer_meta_line,
    },
};
use crate::{apps, transfers::view::arc_segments};

const GRID_COLUMNS: usize = 4;
const GRID_GAP: f32 = 8.0;
const TILE_HEIGHT: f32 = 98.0;
const GRID_MAX_HEIGHT: f32 = TILE_HEIGHT * 2.0 + GRID_GAP + 4.0;
const ICON_REST: f32 = 36.0;
const ICON_ACTIVE: f32 = 32.0;
const RING_BOX: f32 = 44.0;
const RING_INSET: f32 = 0.08;
const RING_STROKE: f32 = 2.4;
const TAILSCALE_TEXT: [f32; 4] = [0.369, 0.612, 1.0, 1.0];

impl ShelfApp {
    pub(super) fn populated_grid(
        &self,
        visible: &[&TransferInfo],
        has_finished: bool,
    ) -> View<Message> {
        let mut cells: Vec<View<Message>> = visible
            .iter()
            .enumerate()
            .map(|(index, transfer)| {
                self.transfer_tile(transfer, has_finished)
                    .align(Align::Fill, Align::Fill)
                    .cell(index % GRID_COLUMNS, index / GRID_COLUMNS, 1, 1)
            })
            .collect();
        for column_index in 0..GRID_COLUMNS {
            cells.push(empty().cell(column_index, 0, 1, 1));
        }
        let grid_view = grid(cells)
            .grid_spacing(GRID_GAP, GRID_GAP)
            .grid_homogeneous(true, false);
        scroll(Axis::Down, grid_view)
            .max_content_size(GRID_MAX_HEIGHT)
            .into()
    }

    pub(super) fn transfer_tile(
        &self,
        transfer: &TransferInfo,
        has_finished: bool,
    ) -> View<Message> {
        let hovered = self.hovered_tile.as_deref() == Some(transfer.id.as_str());
        let menu_open = self.open_menu.as_ref() == Some(&MenuTarget::Tile(transfer.id.clone()));
        let show_hover = hovered && self.open_menu.is_none() && self.drag_target.is_none();
        build_transfer_tile(
            transfer,
            &self.snapshot,
            TileViewState {
                has_finished,
                hovered,
                menu_open,
                show_hover,
            },
        )
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct TileViewState {
    pub(super) has_finished: bool,
    pub(super) hovered: bool,
    pub(super) menu_open: bool,
    pub(super) show_hover: bool,
}

pub(super) fn build_transfer_tile(
    transfer: &TransferInfo,
    snapshot: &ConnectSnapshot,
    view_state: TileViewState,
) -> View<Message> {
    let id = transfer.id.clone();
    let peer = snapshot.device(&transfer.peer_id);
    let body = column![
        tile_header_row(transfer, peer),
        tile_icon_center(transfer),
        label(&transfer.title)
            .font(Font::BODY.weight(Weight::SEMI_BOLD).size(9.8))
            .ellipsize_in_middle()
            .centered()
            .align(Align::Fill, Align::Center),
        tile_bottom_slot(transfer, view_state.hovered),
    ]
    .spacing(3.0)
    .margin(Insets {
        top: 6.0,
        right: 7.0,
        bottom: 6.0,
        left: 7.0,
    });
    let (fill, border_width, border_paint) = tile_surface_style(transfer.state, view_state.hovered);
    let hover_id = id.clone();
    let menu_target = MenuTarget::Tile(id.clone());
    let menu_target_touch = menu_target.clone();
    let mut tile: View<Message> = overlay![body]
        .min_size(0.0, TILE_HEIGHT)
        .max_height(TILE_HEIGHT)
        .radius(12.0)
        .background(fill)
        .border(border_width, border_paint)
        .on_hover(move |on| Message::TileHover(hover_id.clone(), on))
        .on_secondary_press(move |_, _| Message::OpenMenu(menu_target.clone()))
        .on_touch_long_press(Message::OpenMenu(menu_target_touch))
        .into();
    if transfer.state == TransferState::Done
        && (transfer.primary_path().is_some() || transfer.link_url.is_some())
    {
        tile = tile.on_press(Message::MenuAction(MenuAction::OpenTransfer(id.clone())));
    }
    tile = attach_tile_drag(tile, transfer);
    attach_tile_popover(tile, transfer, snapshot, peer, view_state).key(("transfer-tile", id))
}

fn attach_tile_popover(
    tile: View<Message>,
    transfer: &TransferInfo,
    snapshot: &ConnectSnapshot,
    peer: Option<&PairedDeviceInfo>,
    view_state: TileViewState,
) -> View<Message> {
    if view_state.menu_open {
        tile.popover(
            Side::Bottom,
            tile_context_menu(transfer, snapshot, view_state.has_finished),
        )
        .popover_offset(0.0, 6.0)
        .on_popover_dismissed(Message::MenuClosed)
    } else if view_state.show_hover {
        tile.popover(Side::Bottom, tile_hover_popover(transfer, peer))
            .popover_offset(0.0, 8.0)
            .passive_popover()
    } else {
        tile
    }
}

fn tile_header_row(transfer: &TransferInfo, peer: Option<&PairedDeviceInfo>) -> View<Message> {
    let transport = peer.map_or(TransportKind::Lan, |device| device.transport);
    let peer_name = if transfer.peer_name.is_empty() {
        peer.map_or("", |device| device.name.as_str())
    } else {
        transfer.peer_name.as_str()
    };
    let peer_text = if transfer.direction == TransferDirection::Outgoing {
        format!("↑{peer_name}")
    } else {
        peer_name.to_owned()
    };
    row![
        status_dot(transport, 4.5),
        label(peer_text)
            .font(Font::SMALL.size(8.3))
            .opacity(DIM)
            .ellipsize()
            .expand_width()
            .align(Align::Start, Align::Center),
        tile_status_badge(transfer),
    ]
    .spacing(4.0)
    .align(Align::Fill, Align::Center)
    .into()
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
                Paint::Color(TAILSCALE_TEXT)
            } else {
                paint::ACCENT_TEXT
            };
            micro_badge(pct, paint::ACCENT_SOFT, fg)
        }
        TransferState::Done if transfer.kind == TransferKind::Link => micro_badge(
            tr!("connectivity-shelf-status-link"),
            paint::ACCENT_SOFT,
            Paint::Color(TAILSCALE_TEXT),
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
            .font(Font::SMALL.size(8.0).weight(Weight::SEMI_BOLD).tabular())
            .foreground(fg)
            .margin(Insets {
                top: 1.0,
                right: 4.5,
                bottom: 1.0,
                left: 4.5,
            })
    ]
    .radius(6.0)
    .background(bg)
    .align(Align::End, Align::Center)
    .into()
}

fn tile_icon_center(transfer: &TransferInfo) -> View<Message> {
    let running = transfer.state == TransferState::Running;
    let icon_size = if running { ICON_ACTIVE } else { ICON_REST };
    let glyph = transfer_icon_view(transfer, icon_size).align(Align::Center, Align::Center);
    let mut layers: Vec<View<Message>> = Vec::new();
    if running {
        let ring_color = if transfer.direction == TransferDirection::Outgoing {
            Paint::Color(TAILSCALE_TEXT)
        } else {
            paint::ACCENT
        };
        layers.push(
            path(
                arc_segments(1.0, RING_INSET),
                Trace::Line(RING_STROKE, Paint::Foreground(0.16)),
            )
            .min_size(RING_BOX, RING_BOX)
            .into(),
        );
        layers.push(
            path(
                arc_segments(transfer.progress().max(0.04), RING_INSET),
                Trace::Line(RING_STROKE, ring_color),
            )
            .min_size(RING_BOX, RING_BOX)
            .into(),
        );
    }
    layers.push(glyph);
    if transfer.kind == TransferKind::Folder && transfer.files_total > 0 {
        layers.push(folder_count_badge(transfer.files_total));
    }
    let box_size = if running { RING_BOX } else { ICON_REST };
    overlay(layers)
        .min_size(box_size, box_size)
        .align(Align::Center, Align::Center)
        .into()
}

fn folder_count_badge(count: u32) -> View<Message> {
    overlay![
        label(count.to_string())
            .font(Font::MONOSPACE.size(7.8).bold())
            .margin(Insets {
                top: 1.0,
                right: 4.0,
                bottom: 1.0,
                left: 4.0,
            })
    ]
    .radius(6.0)
    .background(paint::CARD)
    .border(1.0, paint::INSET_RIM)
    .align(Align::End, Align::End)
    .into()
}

fn tile_bottom_slot(transfer: &TransferInfo, hovered: bool) -> View<Message> {
    match transfer.state {
        TransferState::PendingApproval => ask_action_buttons(&transfer.id),
        TransferState::Running => {
            let meter_color = if transfer.direction == TransferDirection::Outgoing {
                Paint::Color(TAILSCALE_TEXT)
            } else {
                paint::ACCENT
            };
            column![
                label(transfer_meta_line(transfer))
                    .font(Font::SMALL.size(8.4))
                    .opacity(DIM)
                    .ellipsize()
                    .centered(),
                progress(meter_color, transfer.progress()),
            ]
            .spacing(2.0)
            .into()
        }
        _ => {
            let (text, color) = if hovered && transfer.is_draggable() {
                (tr!("connectivity-shelf-drag-hint"), paint::ACCENT_TEXT)
            } else {
                (transfer_meta_line(transfer), Paint::Foreground(DIM))
            };
            label(text)
                .font(Font::SMALL.size(8.4))
                .foreground(color)
                .ellipsize()
                .centered()
                .align(Align::Fill, Align::Center)
                .into()
        }
    }
}

fn ask_action_buttons(id: &str) -> View<Message> {
    row![
        micro_action_button(
            tr!("connectivity-shelf-accept"),
            paint::ACCENT,
            paint::ON_ACCENT,
            Message::AcceptTransfer(id.to_owned()),
        )
        .key(("accept", id.to_owned())),
        micro_action_button(
            tr!("deny"),
            paint::GLASS_CONTROL,
            Paint::Foreground(1.0),
            Message::DenyTransfer(id.to_owned()),
        )
        .key(("deny", id.to_owned())),
    ]
    .homogeneous()
    .spacing(4.0)
    .align(Align::Fill, Align::End)
    .into()
}

fn micro_action_button(text: String, bg: Paint, fg: Paint, pressed: Message) -> View<Message> {
    overlay![
        label(text)
            .font(Font::BODY.weight(Weight::SEMI_BOLD).size(8.8))
            .foreground(fg)
            .ellipsize()
            .align(Align::Center, Align::Center)
            .margin(Insets {
                top: 2.0,
                right: 4.0,
                bottom: 2.0,
                left: 4.0,
            })
    ]
    .min_size(0.0, 18.0)
    .radius(5.5)
    .background(bg)
    .on_press(pressed)
    .into()
}

fn tile_surface_style(state: TransferState, hovered: bool) -> (Paint, f32, Paint) {
    if state == TransferState::PendingApproval {
        (paint::GLASS_CONTROL_HOVER, 1.3, paint::WARNING)
    } else if hovered {
        (paint::GLASS_CONTROL_HOVER, 1.0, paint::INSET_RIM)
    } else {
        (paint::GLASS_CONTROL, 1.0, paint::INSET_RIM)
    }
}

fn attach_tile_drag(tile: View<Message>, transfer: &TransferInfo) -> View<Message> {
    if !transfer.is_draggable() {
        return tile;
    }
    let preview_title = transfer.title.clone();
    let preview_icons = transfer_icon_names(transfer);
    let preview_symbolic = transfer.kind == TransferKind::Link;
    let build_preview = move |_: &meridian_toolkit::DragPreview| {
        drag_preview_pill(&preview_title, &preview_icons, preview_symbolic)
    };
    let dragged = match transfer.kind {
        TransferKind::Link => {
            let Some(payload) = transfer.link_payload() else {
                return tile;
            };
            tile.draggable(payload.to_owned(), build_preview)
        }
        TransferKind::Files | TransferKind::Folder => {
            let uris: Vec<String> = transfer
                .saved_paths
                .iter()
                .map(|path| uri_of_path(path))
                .collect();
            if uris.is_empty() {
                return tile;
            }
            tile.draggable_files(uris, build_preview)
        }
    };
    dragged.on_drag(|drag| Message::TileDrag(drag.phase))
}

fn drag_preview_pill(title: &str, icons: &[String], symbolic: bool) -> View<Message> {
    let glyph: View<Message> = if symbolic {
        icon("insert-link-symbolic", 24.0)
            .align(Align::Center, Align::Center)
            .into()
    } else {
        themed_icon(icons.to_vec(), 28.0)
            .align(Align::Center, Align::Center)
            .into()
    };
    overlay![
        row![
            glyph,
            label(title.to_owned())
                .font(Font::HEADING.size(10.5))
                .ellipsize_in_middle()
                .max_text_width(170.0)
                .align(Align::Start, Align::Center),
        ]
        .spacing(8.0)
        .margin(Insets {
            top: 8.0,
            right: 12.0,
            bottom: 8.0,
            left: 10.0,
        })
    ]
    .radius(12.0)
    .part(Tier::Card)
    .into()
}

fn transfer_icon_view(transfer: &TransferInfo, size: f32) -> View<Message> {
    if transfer.kind == TransferKind::Link {
        return overlay![
            icon("insert-link-symbolic", size * 0.56)
                .foreground(paint::ON_ACCENT)
                .align(Align::Center, Align::Center)
        ]
        .min_size(size, size)
        .radius((size * 0.26).max(8.0))
        .background(paint::ACCENT)
        .into();
    }
    themed_icon(transfer_icon_names(transfer), size).into()
}

fn transfer_icon_names(transfer: &TransferInfo) -> Vec<String> {
    if transfer.kind == TransferKind::Folder {
        return vec!["folder".to_owned(), "folder-symbolic".to_owned()];
    }
    let types = apps::types();
    let probe = transfer
        .primary_path()
        .and_then(|path| path.file_name())
        .map_or_else(
            || transfer.title.clone(),
            |name| name.to_string_lossy().into_owned(),
        );
    let mime = types.guess(Some(probe.as_str()), None);
    vec![
        types.icon(&mime),
        types.generic_icon(&mime),
        "text-x-generic".to_owned(),
    ]
}

pub(super) fn has_pending_ask(snapshot: &ConnectSnapshot, dismissed: &HashSet<String>) -> bool {
    snapshot.pairing_prompt.is_some()
        || snapshot
            .visible_transfers(dismissed)
            .iter()
            .any(|transfer| transfer.state == TransferState::PendingApproval)
}
