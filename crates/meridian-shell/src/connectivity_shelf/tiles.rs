//! Spatial transfer grid and per-tile views for the Connectivity Shelf.

use std::collections::HashSet;

use meridian_desktop::exec::uri_of_path;
use meridian_locale::tr;
use meridian_toolkit::{
    Align, Axis, Font, Insets, Paint, Side, Trace, View, Weight, Widget, WidgetInput, WidgetLayout,
    WidgetLook, column, empty, grid, icon, label, overlay, paint, path, row, scroll, style::Tier,
    surface::WidgetMaterial, themed_icon,
};

use super::{
    Message,
    menus::{MenuAction, MenuTarget, tile_context_menu, tile_hover_popover},
    model::{
        ConnectSnapshot, PairedDeviceInfo, TransferDirection, TransferInfo, TransferKind,
        TransferState,
    },
};
use crate::{apps, transfers::view::arc_segments};

const GRID_COLUMNS: usize = 4;
const GRID_GAP: f32 = 8.0;
pub(super) const TILE_HEIGHT: f32 = 96.0;
const GRID_MAX_HEIGHT: f32 = TILE_HEIGHT * 2.0 + GRID_GAP;
const ICON_SLOT: f32 = 44.0;
const ICON_REST: f32 = 36.0;
const ICON_ACTIVE: f32 = 32.0;
const ICON_ASK: f32 = 32.0;
const RING_INSET: f32 = 0.08;
const RING_STROKE: f32 = 2.4;
const TAILSCALE_TEXT: [f32; 4] = [0.369, 0.612, 1.0, 1.0];

pub(super) struct GridViewState<'a> {
    pub(super) has_finished: bool,
    pub(super) hovered_tile: Option<&'a str>,
    pub(super) open_menu: Option<&'a MenuTarget>,
    pub(super) drag_active: bool,
}

pub(super) fn build_populated_grid(
    snapshot: &ConnectSnapshot,
    visible: &[&TransferInfo],
    state: &GridViewState<'_>,
) -> View<Message> {
    let mut cells: Vec<View<Message>> = visible
        .iter()
        .enumerate()
        .map(|(index, transfer)| {
            let hovered = state.hovered_tile == Some(transfer.id.as_str());
            let menu_open = state
                .open_menu
                .is_some_and(|target| matches!(target, MenuTarget::Tile(id) if id == &transfer.id));
            let show_hover = hovered && state.open_menu.is_none() && !state.drag_active;
            build_transfer_tile(
                transfer,
                snapshot,
                TileViewState {
                    has_finished: state.has_finished,
                    hovered,
                    menu_open,
                    show_hover,
                },
            )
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
    let name_label = label(&transfer.title)
        .font(Font::BODY.weight(Weight::SEMI_BOLD).size(9.8))
        .ellipsize_in_middle()
        .centered()
        .align(Align::Fill, Align::Center);
    let body: View<Message> = if transfer.state == TransferState::PendingApproval {
        column![
            tile_icon_center(transfer),
            name_label,
            ask_action_buttons(&transfer.id),
        ]
        .spacing(4.0)
        .align(Align::Fill, Align::Center)
        .margin(Insets {
            top: 6.0,
            right: 7.0,
            bottom: 6.0,
            left: 7.0,
        })
        .into()
    } else {
        column![tile_icon_center(transfer), name_label]
            .spacing(5.0)
            .align(Align::Fill, Align::Center)
            .margin(Insets {
                top: 8.0,
                right: 7.0,
                bottom: 8.0,
                left: 7.0,
            })
            .into()
    };
    let (fill, border_paint) = tile_surface_style(transfer.state, view_state.hovered);
    let hover_id = id.clone();
    let menu_target = MenuTarget::Tile(id.clone());
    let menu_target_touch = menu_target.clone();
    let mut tile: View<Message> = overlay![body]
        .min_size(0.0, TILE_HEIGHT)
        .max_height(TILE_HEIGHT)
        .radius(12.0)
        .background(fill)
        .border(1.0, border_paint)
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

fn tile_icon_center(transfer: &TransferInfo) -> View<Message> {
    let running = transfer.state == TransferState::Running;
    let pending_ask = transfer.state == TransferState::PendingApproval;
    let dimmed = matches!(
        transfer.state,
        TransferState::Declined | TransferState::Canceled | TransferState::Failed
    );
    let icon_size = if running {
        ICON_ACTIVE
    } else if pending_ask {
        ICON_ASK
    } else {
        ICON_REST
    };
    let mut glyph = transfer_icon_view(transfer, icon_size).align(Align::Center, Align::Center);
    if dimmed {
        glyph = glyph.opacity(0.65);
    }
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
            .min_size(ICON_SLOT, ICON_SLOT)
            .into(),
        );
        layers.push(
            path(
                arc_segments(transfer.progress().max(0.04), RING_INSET),
                Trace::Line(RING_STROKE, ring_color),
            )
            .min_size(ICON_SLOT, ICON_SLOT)
            .into(),
        );
    }
    layers.push(glyph);
    if transfer.kind == TransferKind::Folder && transfer.files_total > 0 {
        layers.push(folder_count_badge(transfer.files_total));
    }
    let box_size = if pending_ask { ICON_ASK } else { ICON_SLOT };
    overlay(layers)
        .min_size(box_size, box_size)
        .max_width(box_size)
        .max_height(box_size)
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
    .max_height(18.0)
    .radius(5.5)
    .background(bg)
    .on_press(pressed)
    .into()
}

fn tile_surface_style(state: TransferState, hovered: bool) -> (Paint, Paint) {
    if state == TransferState::PendingApproval {
        (paint::GLASS_CONTROL_HOVER, paint::WARNING)
    } else if hovered {
        (paint::GLASS_CONTROL_HOVER, paint::INSET_RIM)
    } else {
        (paint::GLASS_CONTROL, paint::INSET_RIM)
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
