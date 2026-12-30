//! Top-center Connectivity Shelf: thin edge sensor revealing a frosted glass
//! plate for drag-first file, folder, and link sharing with paired devices.

pub(crate) mod client;
mod menus;
pub(crate) mod model;
pub(crate) mod state;
mod tiles;
mod transfers_bridge;
mod view;

#[cfg(test)]
mod tests;

use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
    time::Duration,
};

use meridian_config::groups;
use meridian_desktop::exec::uri_of_path;
use meridian_locale::tr;
use meridian_toolkit::{
    Context, DragPhase, DropData, Sender, Timer,
    files::{Asked, open as open_file_chooser},
    style::Choices,
    surface::{Component, Output, Running, Surface},
};

use self::{
    client::ShelfCommand,
    menus::{MenuAction, MenuTarget},
    model::{
        ConnectNotice, ConnectSnapshot, TransferKind, extract_drop_link, is_http_url,
        parse_drop_uris,
    },
    state::{ShelfConfig, ShelfStateMachine, ShelfSuppression, ShelfTimer, ShelfTransition},
    tiles::has_pending_ask,
};
use crate::{
    Shell, apps, config,
    wayland::{Change, ListenerId, Rect},
};

pub(crate) const ACTION: &str = "connectivity-shelf";
/// Settle window after window-frame movement before top-edge hover re-arms.
const WINDOW_DRAG_SETTLE: Duration = Duration::from_millis(350);

pub struct ConnectivityShelf {
    _app: Running<ShelfApp>,
    listeners: Listeners,
    shell: Rc<Shell>,
    application: crate::actions::Actions,
}

struct Listeners {
    wayland: ListenerId,
    connect: u64,
    dock_bridge: u64,
    _control_lock: Option<meridian_control::Follower>,
    _following: [config::Following; 3],
}

impl ConnectivityShelf {
    pub fn install(shell: &Rc<Shell>, application: &crate::actions::Actions) -> Self {
        let app = Running::new(&shell.display, |sender| ShelfApp::new(sender, shell));
        let sender = app.sender();
        let hook_sender = sender.clone();
        shell
            .connectivity
            .register_shelf_hook(move |command| match command {
                ShelfCommand::Open(output) => hook_sender.send(Message::Open(output)),
                ShelfCommand::EdgeHover(output, hovered) => {
                    hook_sender.send(Message::SensorHover(output, hovered));
                }
                ShelfCommand::EdgeDragEnter(output) => {
                    hook_sender.send(Message::SensorDragOver(output));
                }
                ShelfCommand::EdgeDragLeave => hook_sender.send(Message::SensorDragLeft),
                ShelfCommand::EdgeDrop(output, data) => {
                    hook_sender.send(Message::SensorDrop(output, data));
                }
            });
        let action_sender = sender.clone();
        application.add(ACTION, None, move |_| {
            let sender = action_sender.clone();
            meridian_loop::spawn(async move {
                let output = crate::session::pointer_output().await.ok();
                sender.send(Message::Toggle(output));
            });
        });
        let dock_bridge = transfers_bridge::install(&shell.transfers, &shell.connectivity);
        let listeners = follow(shell, &sender, dock_bridge);
        Self {
            _app: app,
            listeners,
            shell: Rc::clone(shell),
            application: application.clone(),
        }
    }
}

impl Drop for ConnectivityShelf {
    fn drop(&mut self) {
        self.shell.wayland.disconnect(self.listeners.wayland);
        self.shell.connectivity.unsubscribe(self.listeners.connect);
        self.shell
            .connectivity
            .unsubscribe(self.listeners.dock_bridge);
        transfers_bridge::clear(&self.shell.transfers);
        self.application.remove(ACTION);
    }
}

fn follow(shell: &Rc<Shell>, sender: &Sender<Message>, dock_bridge: u64) -> Listeners {
    let told = sender.clone();
    let connect = shell
        .connectivity
        .subscribe(move |notice| told.send(Message::Connect(notice)));
    let told = sender.clone();
    let wayland = shell.wayland.connect_changed(move |change| match change {
        Change::Windows => told.send(Message::WindowsChanged),
        Change::Moved => told.send(Message::WindowsMoved),
        Change::Pictures | Change::Workspaces | Change::Copied | Change::AppMenu => {}
    });
    let told = sender.clone();
    shell
        .open_card
        .follow(move || told.send(Message::SuppressionChanged));
    let told = sender.clone();
    shell
        .display
        .on_outputs(move |outputs| told.send(Message::Outputs(outputs.to_vec())));
    let told = sender.clone();
    let control_lock = meridian_control::follow(&["lock", "overview"], move |event| {
        match event["event"].as_str() {
            Some("lock") => told.send(Message::SessionLock(event["locked"] == true)),
            Some("overview") => told.send(Message::Overview(event["open"] == true)),
            _ => {}
        }
    });
    let told = sender.clone();
    let conn_cfg = config::follow::<groups::Connectivity>(move |_| {
        told.send(Message::ConfigChanged);
    });
    let told = sender.clone();
    let toggles_cfg = config::follow::<groups::Toggles>(move |_| {
        told.send(Message::SuppressionChanged);
    });
    let told = sender.clone();
    let panel_cfg = config::follow::<groups::Panel>(move |_| {
        told.send(Message::PanelChanged);
    });
    Listeners {
        wayland,
        connect,
        dock_bridge,
        _control_lock: control_lock,
        _following: [conn_cfg, toggles_cfg, panel_cfg],
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DropTarget {
    Device(String),
    EmptyGrid,
}

#[derive(Clone)]
enum Message {
    Connect(ConnectNotice),
    ConfigChanged,
    PanelChanged,
    SuppressionChanged,
    WindowsChanged,
    WindowsMoved,
    WindowDragSettled,
    SessionLock(bool),
    Overview(bool),
    Outputs(Vec<Output>),
    SensorHover(Option<String>, bool),
    SensorDragOver(Option<String>),
    SensorDragLeft,
    SensorDrop(Option<String>, DropData),
    DwellElapsed,
    HideGraceElapsed,
    PlateHover(bool),
    PlateInteracted,
    PlateScrolled(f32),
    DragTarget(Option<DropTarget>),
    DragLeft(DropTarget),
    DeviceDrop(String, DropData),
    EmptyDrop(DropData),
    DeviceHover(String, bool),
    TileHover(String, bool),
    TileDrag(DragPhase),
    OpenMenu(MenuTarget),
    MenuClosed,
    MenuAction(MenuAction),
    AcceptTransfer(String),
    DenyTransfer(String),
    ClearFinished,
    Toggle(Option<String>),
    Open(Option<String>),
    Close,
}

struct ShelfApp {
    sender: Sender<Message>,
    shell: Rc<Shell>,
    machine: ShelfStateMachine,
    snapshot: ConnectSnapshot,
    dismissed: HashSet<String>,
    outputs: Vec<Output>,
    active_output: Option<String>,
    drag_target: Option<DropTarget>,
    hovered_device: Option<String>,
    hovered_tile: Option<String>,
    open_menu: Option<MenuTarget>,
    session_locked: bool,
    overview_active: bool,
    window_drag_active: bool,
    window_frames: HashMap<u32, Option<Rect>>,
    dwell_timer: Option<Timer>,
    hide_timer: Option<Timer>,
    drag_settle_timer: Option<Timer>,
}

impl ShelfApp {
    fn new(sender: Sender<Message>, shell: &Rc<Shell>) -> Self {
        let conn = config::get::<groups::Connectivity>();
        let snapshot = shell.connectivity.snapshot();
        let dismissed = shell.connectivity.dismissed();
        let outputs = shell.display.outputs();
        let active_output = outputs.first().map(|output| output.name.clone());
        let mut app = Self {
            sender,
            shell: Rc::clone(shell),
            machine: ShelfStateMachine::new(ShelfConfig::from(&conn)),
            snapshot,
            dismissed,
            outputs,
            active_output,
            drag_target: None,
            hovered_device: None,
            hovered_tile: None,
            open_menu: None,
            session_locked: false,
            overview_active: false,
            window_drag_active: false,
            window_frames: HashMap::new(),
            dwell_timer: None,
            hide_timer: None,
            drag_settle_timer: None,
        };
        app.sync_suppression();
        app.sync_pending_ask();
        app
    }

    fn apply_transition(&mut self, transition: ShelfTransition) -> bool {
        for timer in transition.timers {
            match timer {
                ShelfTimer::Dwell(wait) => {
                    self.dwell_timer = Some(self.sender.after(wait, Message::DwellElapsed));
                }
                ShelfTimer::CancelDwell => self.dwell_timer = None,
                ShelfTimer::HideGrace(wait) => {
                    self.hide_timer = Some(self.sender.after(wait, Message::HideGraceElapsed));
                }
                ShelfTimer::CancelHideGrace => self.hide_timer = None,
            }
        }
        if !self.machine.is_open() {
            self.drag_target = None;
            self.hovered_device = None;
            self.hovered_tile = None;
            self.open_menu = None;
        }
        self.shell
            .connectivity
            .set_shelf_open(self.machine.is_open());
        transition.changed || transition.opened
    }

    fn current_suppression(&self) -> ShelfSuppression {
        let windows = self.shell.wayland.windows();
        let fullscreen = windows
            .iter()
            .any(|window| window.fullscreen && !window.minimized && window.activated);
        let bar_menu_open =
            self.shell.open_card.bar_menu_open() || self.shell.wayland.popup().is_some();
        let dnd = config::get::<groups::Toggles>().do_not_disturb;
        ShelfSuppression {
            fullscreen,
            overview: self.overview_active,
            bar_menu_open,
            window_drag_active: self.window_drag_active,
            dnd,
            locked: self.session_locked || self.snapshot.locked,
        }
    }

    fn sync_suppression(&mut self) -> bool {
        let suppression = self.current_suppression();
        let transition = self.machine.set_suppression(suppression);
        self.apply_transition(transition)
    }

    fn sync_pending_ask(&mut self) -> bool {
        let pending = has_pending_ask(&self.snapshot, &self.dismissed);
        let transition = self.machine.set_has_pending_ask(pending);
        self.apply_transition(transition)
    }

    fn handle_connect_notice(&mut self, notice: ConnectNotice) -> bool {
        self.snapshot = self.shell.connectivity.snapshot();
        self.dismissed = self.shell.connectivity.dismissed();
        let mut changed = true;
        changed |= self.sync_suppression();
        changed |= self.sync_pending_ask();
        if matches!(notice, ConnectNotice::IncomingTransfer) {
            let transition = self.machine.incoming_activity();
            changed |= self.apply_transition(transition);
        }
        changed
    }

    fn handle_windows_moved(&mut self) -> bool {
        let windows = self.shell.wayland.windows();
        let mut active_moved = false;
        let mut next_frames = HashMap::with_capacity(windows.len());
        for window in &windows {
            if window.activated
                && let Some(prev) = self.window_frames.get(&window.id)
                && *prev != window.frame
            {
                active_moved = true;
            }
            next_frames.insert(window.id, window.frame);
        }
        self.window_frames = next_frames;
        if active_moved {
            self.window_drag_active = true;
            self.drag_settle_timer = Some(
                self.sender
                    .after(WINDOW_DRAG_SETTLE, Message::WindowDragSettled),
            );
            return self.sync_suppression();
        }
        false
    }

    fn handle_drop_on_device(&mut self, device_id: String, data: DropData) -> bool {
        self.drag_target = None;
        let transition = self.machine.set_plate_drag_over(false);
        self.apply_transition(transition);
        let online = self
            .snapshot
            .device(&device_id)
            .is_some_and(|device| device.online);
        if !online {
            return true;
        }
        match data {
            DropData::Files(uris) => {
                let paths = parse_drop_uris(&uris);
                self.shell.connectivity.send_files(device_id, paths);
            }
            DropData::Text(text) => {
                if let Some((url, snippet)) = extract_drop_link(&text) {
                    self.shell.connectivity.send_link(device_id, url, snippet);
                }
            }
            _ => {}
        }
        true
    }

    fn handle_empty_drop(&mut self, data: DropData) -> bool {
        let Some(first_online) = self
            .snapshot
            .online_devices()
            .first()
            .map(|device| device.id.clone())
        else {
            self.drag_target = None;
            let transition = self.machine.set_plate_drag_over(false);
            self.apply_transition(transition);
            return true;
        };
        self.handle_drop_on_device(first_online, data)
    }

    fn handle_menu_action(&mut self, action: MenuAction) -> bool {
        self.close_menu();
        match action {
            MenuAction::SendFiles(device_id) => self.pick_files_to_send(device_id),
            MenuAction::SendClipboard => self.send_current_clipboard(),
            MenuAction::OpenSettings => {
                let transition = self.machine.close();
                self.apply_transition(transition);
                apps::open_settings_page("connectivity");
            }
            MenuAction::AcceptTransfer(id) => self.shell.connectivity.accept_transfer(id),
            MenuAction::DenyTransfer(id) => self.shell.connectivity.deny_transfer(id),
            MenuAction::CancelTransfer(id) => self.shell.connectivity.cancel_transfer(id),
            MenuAction::OpenTransfer(id) => self.open_transfer(&id),
            MenuAction::ShowInFolder(id) => self.show_transfer_in_folder(&id),
            MenuAction::CopyTransfer(id) => self.copy_transfer(&id),
            MenuAction::SendTransferTo {
                transfer_id,
                device_id,
            } => self.forward_transfer(&transfer_id, device_id),
            MenuAction::RemoveTransfer(id) => self.shell.connectivity.dismiss_transfer(&id),
            MenuAction::ClearFinished => self.shell.connectivity.clear_finished_transfers(),
        }
        true
    }

    fn pick_files_to_send(&mut self, device_id: String) {
        let Some(device) = self
            .snapshot
            .device(&device_id)
            .filter(|device| device.online)
        else {
            return;
        };
        let title = tr!("connectivity-shelf-send-files-title", device = &device.name);
        let accept = tr!("connectivity-shelf-send");
        let transition = self.machine.close();
        self.apply_transition(transition);
        let connectivity = Rc::clone(&self.shell.connectivity);
        meridian_loop::spawn(async move {
            let request = Asked::new(title).multiple(true).accept_label(accept);
            match open_file_chooser(request).await {
                Ok(paths) if !paths.is_empty() => connectivity.send_files(device_id, paths),
                Ok(_) => {}
                Err(error) => tracing::warn!("Send Files chooser failed: {error}"),
            }
        });
    }

    fn open_transfer(&self, transfer_id: &str) {
        let Some(transfer) = self.find_transfer(transfer_id) else {
            return;
        };
        if transfer.kind == TransferKind::Link {
            if let Some(url) = transfer.link_url.as_deref().filter(|url| is_http_url(url)) {
                apps::open_uri(url);
            }
        } else if let Some(path) = transfer.primary_path() {
            apps::open_uri(&uri_of_path(path));
        }
    }

    fn show_transfer_in_folder(&self, transfer_id: &str) {
        let Some(path) = self
            .find_transfer(transfer_id)
            .and_then(|transfer| transfer.primary_path())
        else {
            return;
        };
        apps::show_in_files(uri_of_path(path));
    }

    fn copy_transfer(&self, transfer_id: &str) {
        let Some(transfer) = self.find_transfer(transfer_id) else {
            return;
        };
        if transfer.kind == TransferKind::Link {
            if let Some(payload) = transfer.link_payload() {
                self.shell.wayland.copy(payload);
            }
        } else if let Some(path) = transfer.primary_path() {
            self.shell.wayland.copy(&path.display().to_string());
        }
    }

    fn forward_transfer(&self, transfer_id: &str, device_id: String) {
        let Some(transfer) = self.find_transfer(transfer_id) else {
            return;
        };
        if transfer.kind == TransferKind::Link {
            let url = transfer.link_url.clone().unwrap_or_default();
            let text = transfer.link_text.clone().unwrap_or_default();
            self.shell.connectivity.send_link(device_id, url, text);
        } else if !transfer.saved_paths.is_empty() {
            self.shell
                .connectivity
                .send_files(device_id, transfer.saved_paths.clone());
        }
    }

    fn send_current_clipboard(&self) {
        let settings = config::get::<groups::Connectivity>();
        let max_bytes = usize::try_from(settings.clipboard_max_mib)
            .unwrap_or(16)
            .saturating_mul(1024 * 1024);
        let Some(reading) = self
            .shell
            .wayland
            .read_clipboard(settings.clipboard_images, max_bytes)
        else {
            return;
        };
        let connectivity = Rc::clone(&self.shell.connectivity);
        meridian_loop::spawn(async move {
            if let Some((mime_type, payload)) = reading.await {
                connectivity.push_clipboard(mime_type, payload);
            }
        });
    }

    fn find_transfer(&self, transfer_id: &str) -> Option<&model::TransferInfo> {
        self.snapshot
            .transfers
            .iter()
            .find(|transfer| transfer.id == transfer_id)
    }

    fn close_menu(&mut self) -> bool {
        if self.open_menu.take().is_none() {
            return false;
        }
        let transition = self.machine.set_context_menu_open(false);
        self.apply_transition(transition);
        true
    }
    fn handle_system_message(&mut self, message: Message) -> Option<bool> {
        Some(match message {
            Message::Connect(notice) => self.handle_connect_notice(notice),
            Message::ConfigChanged => {
                let conn = config::get::<groups::Connectivity>();
                let transition = self.machine.set_config(ShelfConfig::from(&conn));
                self.apply_transition(transition)
            }
            Message::PanelChanged => self.machine.is_open(),
            Message::SuppressionChanged | Message::WindowsChanged => self.sync_suppression(),
            Message::WindowsMoved => self.handle_windows_moved(),
            Message::WindowDragSettled => {
                self.window_drag_active = false;
                self.drag_settle_timer = None;
                self.sync_suppression()
            }
            Message::SessionLock(locked) => {
                self.session_locked = locked;
                self.sync_suppression()
            }
            Message::Overview(open) => {
                self.overview_active = open;
                self.sync_suppression()
            }
            Message::Outputs(outputs) => {
                self.outputs = outputs;
                if self
                    .active_output
                    .as_deref()
                    .is_none_or(|name| !self.outputs.iter().any(|output| output.name == name))
                {
                    self.active_output = self.outputs.first().map(|output| output.name.clone());
                }
                self.machine.is_open()
            }
            _ => return None,
        })
    }

    fn handle_pointer_message(&mut self, message: Message) -> Option<bool> {
        if let Some(changed) = self.handle_sensor_message(&message) {
            return Some(changed);
        }
        Some(match message {
            Message::SensorDrop(output, data) => {
                if output.is_some() {
                    self.active_output = output;
                }
                self.handle_empty_drop(data)
            }
            Message::DwellElapsed => {
                self.dwell_timer = None;
                let transition = self.machine.dwell_elapsed();
                self.apply_transition(transition)
            }
            Message::HideGraceElapsed => {
                self.hide_timer = None;
                let transition = self.machine.hide_grace_elapsed();
                self.apply_transition(transition)
            }
            Message::PlateHover(hovered) => {
                let transition = self.machine.set_plate_hovered(hovered);
                self.apply_transition(transition)
            }
            Message::DragTarget(target) => {
                let over = target.is_some();
                self.drag_target = target;
                let transition = self.machine.set_plate_drag_over(over);
                self.apply_transition(transition);
                true
            }
            Message::DragLeft(target) => self.clear_drag_target(&target),
            Message::DeviceHover(id, on) => self.set_device_hover(id, on),
            Message::TileHover(id, on) => self.set_tile_hover(id, on),
            Message::TileDrag(phase) => {
                let dragging = matches!(phase, DragPhase::Began | DragPhase::Moved);
                let transition = self.machine.set_dragging_out(dragging);
                self.apply_transition(transition)
            }
            _ => return None,
        })
    }

    fn handle_sensor_message(&mut self, message: &Message) -> Option<bool> {
        Some(match message {
            Message::SensorHover(output, hovered) => {
                if *hovered && output.is_some() {
                    self.active_output.clone_from(output);
                }
                let transition = self.machine.sensor_hover(*hovered);
                self.apply_transition(transition)
            }
            Message::SensorDragOver(output) => {
                if output.is_some() {
                    self.active_output.clone_from(output);
                }
                let transition = self.machine.sensor_drag_enter();
                self.apply_transition(transition)
            }
            Message::SensorDragLeft => {
                let transition = self.machine.sensor_drag_leave();
                self.apply_transition(transition)
            }
            _ => return None,
        })
    }

    fn clear_drag_target(&mut self, target: &DropTarget) -> bool {
        if self.drag_target.as_ref() != Some(target) {
            return false;
        }
        self.drag_target = None;
        let transition = self.machine.set_plate_drag_over(false);
        self.apply_transition(transition);
        true
    }

    fn set_device_hover(&mut self, id: String, on: bool) -> bool {
        if on {
            self.hovered_device = Some(id);
        } else if self.hovered_device.as_deref() == Some(id.as_str()) {
            self.hovered_device = None;
        }
        true
    }

    fn set_tile_hover(&mut self, id: String, on: bool) -> bool {
        if on {
            self.hovered_tile = Some(id);
        } else if self.hovered_tile.as_deref() == Some(id.as_str()) {
            self.hovered_tile = None;
        }
        true
    }

    fn handle_command_message(&mut self, message: Message) -> bool {
        match message {
            Message::DeviceDrop(device_id, data) => self.handle_drop_on_device(device_id, data),
            Message::EmptyDrop(data) => self.handle_empty_drop(data),
            Message::OpenMenu(target) => {
                self.hovered_device = None;
                self.hovered_tile = None;
                self.open_menu = Some(target);
                let transition = self.machine.set_context_menu_open(true);
                self.apply_transition(transition);
                true
            }
            Message::MenuClosed => self.close_menu(),
            Message::MenuAction(action) => self.handle_menu_action(action),
            Message::Toggle(_) | Message::Open(_) | Message::Close => {
                self.handle_visibility_message(message)
            }
            other => {
                self.handle_connect_action(other);
                false
            }
        }
    }

    fn handle_visibility_message(&mut self, message: Message) -> bool {
        let transition = match message {
            Message::Toggle(output) => {
                if output.is_some() {
                    self.active_output = output;
                }
                self.machine.toggle()
            }
            Message::Open(output) => {
                if output.is_some() {
                    self.active_output = output;
                }
                self.machine.open()
            }
            Message::Close => self.machine.close(),
            _ => return false,
        };
        self.apply_transition(transition)
    }

    fn handle_plate_interaction(&mut self, message: &Message) -> Option<bool> {
        let transition = touch_interaction_transition(&mut self.machine, message)?;
        Some(self.apply_transition(transition))
    }

    fn handle_connect_action(&self, message: Message) {
        match message {
            Message::AcceptTransfer(id) => self.shell.connectivity.accept_transfer(id),
            Message::DenyTransfer(id) => self.shell.connectivity.deny_transfer(id),
            Message::ClearFinished => self.shell.connectivity.clear_finished_transfers(),
            _ => {}
        }
    }
}

fn touch_interaction_transition(
    machine: &mut ShelfStateMachine,
    message: &Message,
) -> Option<ShelfTransition> {
    let interacted = match message {
        Message::PlateInteracted => true,
        // `Scroll::on_scrolled` reports offset 0.0 on initial layout; ignore
        // zero offsets so auto-shown shelves are not pinned before user input.
        Message::PlateScrolled(offset) => *offset > 0.0,
        _ => return None,
    };
    Some(if interacted {
        machine.touch_interacted()
    } else {
        ShelfTransition::default()
    })
}

impl Component for ShelfApp {
    type Message = Message;

    fn choices(&self, session: Choices) -> Choices {
        session.for_shell()
    }

    fn update(&mut self, message: Message) {
        let _ = self.update_changed(message);
    }

    fn update_changed(&mut self, message: Message) -> bool {
        if let Some(changed) = self.handle_system_message(message.clone()) {
            return changed;
        }
        if let Some(changed) = self.handle_plate_interaction(&message) {
            return changed;
        }
        if let Some(changed) = self.handle_pointer_message(message.clone()) {
            return changed;
        }
        self.handle_command_message(message)
    }

    fn view(&self, cx: &Context) -> Vec<Surface<Message>> {
        self.build_surfaces(cx.style().motion_style)
    }
}
