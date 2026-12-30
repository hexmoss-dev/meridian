//! Layer surface view for the frosted glass Connectivity Shelf plate.

use std::collections::HashSet;

use meridian_locale::tr;
use meridian_toolkit::{
    Align, Axis, DragData, DropEvent, DropPhase, Font, Insets, Keystroke, Keysym, Paint, Side,
    Spring, View, Weight, Widget, WidgetInput, WidgetLayout, WidgetLook, button, column, empty,
    icon, icon_button, label, overlay, paint, row, scroll,
    style::{DIM, Tier},
    surface::{Anchor, KeyboardInteractivity, Layer, LayerOptions, Surface, WidgetMaterial, layer},
};

use super::{
    DropTarget, Message, ShelfApp,
    menus::{
        MenuTarget, TAILSCALE_TEXT, device_context_menu, device_hover_popover,
        empty_grid_context_menu, status_dot,
    },
    model::{
        ConnectSnapshot, PairedDeviceInfo, PairingPrompt, TransportKind, format_pairing_code,
        summarize,
    },
    tiles::{GridViewState, TILE_HEIGHT, build_populated_grid},
};

pub(crate) const SHELF_WIDTH: f32 = 548.0;
pub(crate) const SHELF_GAP_BELOW_BAR: i32 = 6;
const SHELF_RADIUS: f32 = 18.0;
const SHELF_PADDING: Insets = Insets {
    top: 10.0,
    right: 12.0,
    bottom: 12.0,
    left: 12.0,
};
const SHADOW_ROOM: Insets = Insets {
    top: 0.0,
    right: 20.0,
    bottom: 24.0,
    left: 20.0,
};
const TOP_STRIP_HEIGHT: f32 = 32.0;
const PILL_HEIGHT: f32 = 28.0;
const EMPTY_DROP_HEIGHT: f32 = TILE_HEIGHT;

pub(super) struct ShelfCardState<'a> {
    pub(super) snapshot: &'a ConnectSnapshot,
    pub(super) dismissed: &'a HashSet<String>,
    pub(super) drag_target: Option<&'a DropTarget>,
    pub(super) hovered_device: Option<&'a str>,
    pub(super) hovered_tile: Option<&'a str>,
    pub(super) open_menu: Option<&'a MenuTarget>,
}

impl ShelfApp {
    pub(super) fn build_surfaces(
        &self,
        motion_style: meridian_motion::MotionStyle,
    ) -> Vec<Surface<Message>> {
        if self.machine.is_open() {
            vec![self.plate_surface(motion_style)]
        } else {
            Vec::new()
        }
    }

    fn plate_surface(&self, motion_style: meridian_motion::MotionStyle) -> Surface<Message> {
        let top_margin = crate::bar::thickness() + SHELF_GAP_BELOW_BAR;
        let width = self.plate_width();
        let surface_width = (width + SHADOW_ROOM.left + SHADOW_ROOM.right).ceil() as u32;
        let mut options = LayerOptions::new()
            .layer(Layer::Overlay)
            .anchor(Anchor::Top)
            .size(surface_width, 0)
            .exclusive_zone(-1)
            .margins([top_margin, 0, 0, 0])
            .keyboard(KeyboardInteractivity::OnDemand)
            .namespace("connectivity-shelf")
            .passive(true);
        if let Some(output) = &self.active_output {
            options = options.output(output);
        }
        let state = ShelfCardState {
            snapshot: &self.snapshot,
            dismissed: &self.dismissed,
            drag_target: self.drag_target.as_ref(),
            hovered_device: self.hovered_device.as_deref(),
            hovered_tile: self.hovered_tile.as_deref(),
            open_menu: self.open_menu.as_ref(),
        };
        let card = build_shelf_card(&state, width, motion_style);
        let framed = overlay![card].margin(SHADOW_ROOM);
        layer("connectivity-shelf", options, framed).fading(Spring::SWIFT)
    }

    fn plate_width(&self) -> f32 {
        let output_width = self
            .active_output
            .as_deref()
            .and_then(|name| self.outputs.iter().find(|output| output.name == name))
            .or_else(|| self.outputs.first())
            .map(|output| output.width as f32);
        match output_width {
            Some(screen) => SHELF_WIDTH.min((screen - 32.0).max(360.0)),
            None => SHELF_WIDTH,
        }
    }
}

pub(super) fn build_shelf_card(
    state: &ShelfCardState<'_>,
    width: f32,
    motion_style: meridian_motion::MotionStyle,
) -> View<Message> {
    let summary = summarize(state.snapshot, state.dismissed);
    let mut sections = vec![build_top_strip(
        device_pills_strip(state),
        summary.has_finished,
    )];
    if let Some(prompt) = &state.snapshot.pairing_prompt {
        sections.push(pairing_banner(prompt));
    }
    sections.push(divider());
    sections.push(items_grid(state, summary.has_finished));

    crate::motion::apply_card_pose(
        overlay![column(sections).spacing(8.0).margin(SHELF_PADDING)]
            .min_size(width, 0.0)
            .max_width(width)
            .radius(SHELF_RADIUS)
            .part(Tier::Card)
            .on_hover(Message::PlateHover)
            .on_key(plate_escape)
            .input_region()
            .key("shelf-card"),
        motion_style,
        crate::motion::SurfaceAnchor::Top,
        Spring::SWIFT,
    )
    .into()
}

fn device_pills_strip(state: &ShelfCardState<'_>) -> View<Message> {
    if state.snapshot.devices.is_empty() {
        return overlay![
            label(tr!("connectivity-shelf-no-paired"))
                .font(Font::SMALL.size(9.8))
                .opacity(DIM)
                .ellipsize()
                .align(Align::Start, Align::Center)
        ]
        .min_size(0.0, PILL_HEIGHT)
        .max_height(PILL_HEIGHT)
        .align(Align::Fill, Align::Center)
        .into();
    }
    let pills: Vec<View<Message>> = state
        .snapshot
        .devices
        .iter()
        .map(|device| device_pill(state, device))
        .collect();
    scroll(
        Axis::Across,
        row(pills).spacing(7.0).align(Align::Start, Align::Center),
    )
    .hide_scrollbar()
    .min_size(0.0, PILL_HEIGHT)
    .max_height(PILL_HEIGHT)
    .align(Align::Fill, Align::Center)
    .into()
}

fn device_pill(state: &ShelfCardState<'_>, device: &PairedDeviceInfo) -> View<Message> {
    let id = device.id.clone();
    let drop_lit = device.online
        && state
            .drag_target
            .is_some_and(|target| matches!(target, DropTarget::Device(tid) if tid == &id));
    let hovered = state.hovered_device == Some(id.as_str());
    let menu_open = state
        .open_menu
        .is_some_and(|target| matches!(target, MenuTarget::Device(tid) if tid == &id));
    let inner = device_pill_content(device, drop_lit);
    let pill = style_device_pill(overlay![inner].into(), device.online, drop_lit, hovered);
    let hover_id = id.clone();
    let menu_target = MenuTarget::Device(id.clone());
    let menu_target_touch = menu_target.clone();
    let mut view: View<Message> = pill
        .on_hover(move |on| Message::DeviceHover(hover_id.clone(), on))
        .on_secondary_press(move |_, _| Message::OpenMenu(menu_target.clone()))
        .on_touch_long_press(Message::OpenMenu(menu_target_touch));
    if device.online {
        let drop_id = id.clone();
        view = view.on_drop(move |event| device_drop_event(&drop_id, event));
    }
    if menu_open {
        view = view
            .popover(Side::Bottom, device_context_menu(device))
            .popover_offset(0.0, 6.0)
            .on_popover_dismissed(Message::MenuClosed);
    } else if hovered && state.open_menu.is_none() && state.drag_target.is_none() {
        view = view
            .popover(Side::Bottom, device_hover_popover(device))
            .popover_offset(0.0, 8.0)
            .passive_popover();
    }
    view.key(("device", id))
}

fn items_grid(state: &ShelfCardState<'_>, has_finished: bool) -> View<Message> {
    let visible = state.snapshot.visible_transfers(state.dismissed);
    if visible.is_empty() {
        return empty_drop_zone(state, has_finished);
    }
    build_populated_grid(
        state.snapshot,
        &visible,
        &GridViewState {
            has_finished,
            hovered_tile: state.hovered_tile,
            open_menu: state.open_menu,
            drag_active: state.drag_target.is_some(),
        },
    )
}

fn empty_drop_zone(state: &ShelfCardState<'_>, has_finished: bool) -> View<Message> {
    let over_empty = state.drag_target == Some(&DropTarget::EmptyGrid);
    let menu_open = state.open_menu == Some(&MenuTarget::EmptyGrid);
    let first_online = state.snapshot.online_devices().first().copied();
    let headline = match (over_empty, first_online) {
        (true, Some(device)) => tr!("connectivity-shelf-drop-to", device = &device.name),
        _ => tr!("connectivity-shelf-drop-hint"),
    };
    let (fill, border_paint) = if over_empty {
        (paint::ACCENT_SOFT, paint::ACCENT)
    } else {
        (paint::GLASS_CONTROL, paint::INSET_RIM)
    };
    let mut zone: View<Message> = overlay![empty_drop_content(over_empty, headline)]
        .min_size(0.0, EMPTY_DROP_HEIGHT)
        .max_height(EMPTY_DROP_HEIGHT)
        .radius(12.0)
        .background(fill)
        .border(1.0, border_paint)
        .on_drop(empty_drop_event)
        .on_secondary_press(|_, _| Message::OpenMenu(MenuTarget::EmptyGrid))
        .on_touch_long_press(Message::OpenMenu(MenuTarget::EmptyGrid))
        .into();
    if menu_open {
        zone = zone
            .popover(Side::Bottom, empty_grid_context_menu(has_finished))
            .popover_offset(0.0, 6.0)
            .on_popover_dismissed(Message::MenuClosed);
    }
    zone
}

fn empty_drop_content(over_empty: bool, headline: String) -> View<Message> {
    let (icon_fg, label_fg) = if over_empty {
        (paint::ACCENT_TEXT, paint::ACCENT_TEXT)
    } else {
        (Paint::Foreground(DIM), Paint::Foreground(1.0))
    };
    column![
        icon("file-transfer-symbolic", 20.0)
            .foreground(icon_fg)
            .align(Align::Center, Align::Center),
        label(headline)
            .font(Font::BODY.weight(Weight::SEMI_BOLD).size(10.5))
            .foreground(label_fg)
            .ellipsize()
            .centered()
            .align(Align::Fill, Align::Center),
    ]
    .spacing(6.0)
    .margin(Insets {
        top: 0.0,
        right: 12.0,
        bottom: 0.0,
        left: 12.0,
    })
    .align(Align::Fill, Align::Center)
    .into()
}

fn device_pill_content(device: &PairedDeviceInfo, drop_lit: bool) -> View<Message> {
    let (dot, name_fg, tag_fg) = if drop_lit {
        let dot = empty()
            .min_size(6.0, 6.0)
            .radius(3.0)
            .background(paint::ON_ACCENT)
            .align(Align::Center, Align::Center);
        (dot, paint::ON_ACCENT, paint::ON_ACCENT)
    } else {
        let tag_color = match device.transport {
            TransportKind::Lan => paint::ACCENT_TEXT,
            TransportKind::Tailscale => TAILSCALE_TEXT,
            TransportKind::Offline => Paint::Foreground(DIM),
        };
        (
            status_dot(device.transport, 6.0),
            Paint::Foreground(1.0),
            tag_color,
        )
    };
    row![
        dot,
        label(&device.name)
            .font(Font::BODY.weight(Weight::SEMI_BOLD).size(10.5))
            .foreground(name_fg)
            .ellipsize()
            .max_text_width(110.0)
            .align(Align::Start, Align::Center),
        label(device.transport.tag())
            .font(Font::MONOSPACE.size(8.8).weight(Weight::SEMI_BOLD))
            .foreground(tag_fg)
            .align(Align::End, Align::Center),
    ]
    .spacing(6.0)
    .margin(Insets {
        top: 0.0,
        right: 10.0,
        bottom: 0.0,
        left: 10.0,
    })
    .align(Align::Center, Align::Center)
    .into()
}

fn style_device_pill(
    pill: View<Message>,
    online: bool,
    drop_lit: bool,
    hovered: bool,
) -> View<Message> {
    let (fill, border_paint) = if drop_lit {
        (paint::ACCENT, paint::ACCENT)
    } else {
        (
            if hovered && online {
                paint::GLASS_CONTROL_HOVER
            } else {
                paint::GLASS_CONTROL
            },
            paint::INSET_RIM,
        )
    };
    let pill = pill
        .min_size(0.0, PILL_HEIGHT)
        .max_height(PILL_HEIGHT)
        .radius(PILL_HEIGHT / 2.0)
        .background(fill)
        .border(1.0, border_paint);
    if online { pill } else { pill.opacity(0.55) }
}

fn pairing_banner(prompt: &PairingPrompt) -> View<Message> {
    let content = match &prompt.code {
        Some(code) => pairing_code_row(&prompt.session_id, &prompt.peer_name, code),
        None => pairing_request_row(&prompt.session_id, &prompt.peer_name),
    };
    overlay![content.margin(Insets {
        top: 7.0,
        right: 10.0,
        bottom: 7.0,
        left: 10.0,
    })]
    .radius(10.0)
    .background(paint::ACCENT_SOFT)
    .border(1.0, paint::ACCENT)
    .into()
}

fn pairing_code_row(session_id: &str, peer_name: &str, code: &str) -> View<Message> {
    let formatted = format_pairing_code(code);
    row![
        column![
            label(tr!(
                "connectivity-shelf-pairing-code",
                code = &formatted,
                device = peer_name
            ))
            .font(Font::SMALL.size(9.8))
            .ellipsize(),
            label(formatted)
                .font(Font::MONOSPACE.size(16.0).bold())
                .foreground(paint::ACCENT_TEXT),
        ]
        .spacing(2.0)
        .expand_width(),
        button(tr!("cancel"))
            .small()
            .on_press(Message::CancelPairing(session_id.to_owned()))
            .align(Align::End, Align::Center),
    ]
    .spacing(8.0)
    .align(Align::Fill, Align::Center)
    .into()
}

fn pairing_request_row(session_id: &str, peer_name: &str) -> View<Message> {
    row![
        label(tr!(
            "connectivity-shelf-pairing-request",
            device = peer_name
        ))
        .font(Font::BODY.weight(Weight::SEMI_BOLD).size(10.5))
        .ellipsize()
        .expand_width()
        .align(Align::Start, Align::Center),
        button(tr!("connectivity-shelf-accept"))
            .small()
            .suggested()
            .on_press(Message::AcceptPairing(session_id.to_owned())),
        button(tr!("deny"))
            .small()
            .destructive()
            .on_press(Message::CancelPairing(session_id.to_owned())),
    ]
    .spacing(6.0)
    .align(Align::Fill, Align::Center)
    .into()
}

pub(super) fn build_top_strip(pills: View<Message>, has_finished: bool) -> View<Message> {
    let mut actions: Vec<View<Message>> = Vec::new();
    if has_finished {
        actions.push(
            button(tr!("connectivity-shelf-clear-finished"))
                .flat()
                .small()
                .on_press(Message::ClearFinished)
                .into(),
        );
    }
    actions.push(
        icon_button("window-close-symbolic", tr!("close"))
            .flat()
            .small()
            .on_press(Message::Close)
            .into(),
    );
    row![
        pills.expand_width().align(Align::Fill, Align::Center),
        row(actions).spacing(4.0).align(Align::End, Align::Center),
    ]
    .spacing(8.0)
    .min_size(0.0, TOP_STRIP_HEIGHT)
    .max_height(TOP_STRIP_HEIGHT)
    .align(Align::Fill, Align::Center)
    .into()
}

fn divider() -> View<Message> {
    empty()
        .min_size(0.0, 1.0)
        .expand_width()
        .background(paint::LIST_SEPARATOR)
}

fn plate_escape(keystroke: &Keystroke) -> Option<Message> {
    (keystroke.pressed && keystroke.keysym == Keysym::Escape).then_some(Message::Close)
}

fn accepts_drag(data: &DragData) -> bool {
    matches!(data, DragData::Files | DragData::Text(_))
}

fn device_drop_event(device_id: &str, event: DropEvent) -> Option<Message> {
    if !accepts_drag(&event.carried) {
        return None;
    }
    Some(match event.phase {
        DropPhase::Over => Message::DragTarget(Some(DropTarget::Device(device_id.to_owned()))),
        DropPhase::Left => Message::DragLeft(DropTarget::Device(device_id.to_owned())),
        DropPhase::Dropped(data) => Message::DeviceDrop(device_id.to_owned(), data),
    })
}

fn empty_drop_event(event: DropEvent) -> Option<Message> {
    if !accepts_drag(&event.carried) {
        return None;
    }
    Some(match event.phase {
        DropPhase::Over => Message::DragTarget(Some(DropTarget::EmptyGrid)),
        DropPhase::Left => Message::DragLeft(DropTarget::EmptyGrid),
        DropPhase::Dropped(data) => Message::EmptyDrop(data),
    })
}
