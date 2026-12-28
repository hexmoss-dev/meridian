use std::{
    os::{fd::OwnedFd, unix::fs::FileExt},
    sync::{Arc, Mutex},
    task::Waker,
};

use meridian_protocols::{
    app_menu::snapshot::{MAX_SNAPSHOT_BYTES, decode},
    idle_inhibit::client::{
        meridian_idle_inhibit_v1::MeridianIdleInhibitV1,
        meridian_idle_inhibitor_v1::MeridianIdleInhibitorV1,
    },
};
use meridian_toolkit::{Dmabuf, Image};
use wayland_client::{
    Connection, Dispatch, QueueHandle, WEnum, delegate_noop,
    globals::GlobalListContents,
    protocol::{
        wl_buffer::WlBuffer,
        wl_callback::{self, WlCallback},
        wl_registry::WlRegistry,
        wl_shm::WlShm,
        wl_shm_pool::WlShmPool,
    },
};
use wayland_protocols::{
    ext::workspace::v1::client::{
        ext_workspace_group_handle_v1::{self, ExtWorkspaceGroupHandleV1},
        ext_workspace_handle_v1::{self, ExtWorkspaceHandleV1},
        ext_workspace_manager_v1::{self, ExtWorkspaceManagerV1},
    },
    wp::idle_inhibit::zv1::client::{
        zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1,
        zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1,
    },
};
use wayland_protocols_wlr::foreign_toplevel::v1::client::{
    zwlr_foreign_toplevel_handle_v1::{self, ZwlrForeignToplevelHandleV1},
    zwlr_foreign_toplevel_manager_v1::{self, ZwlrForeignToplevelManagerV1},
};

use super::{OpenMenuRequest, PictureBuffer, Rect, State, Toplevel, Window, Workspace};
use crate::protocols::{
    app_menu::{
        meridian_app_menu_host_v1::MeridianAppMenuHostV1,
        meridian_app_menu_output_v1::MeridianAppMenuOutputV1,
        meridian_app_menu_window_v1::{self, MeridianAppMenuWindowV1},
    },
    window_boxes::{
        meridian_window_box_v1::{self, MeridianWindowBoxV1},
        meridian_window_boxes_v1::{self, MeridianWindowBoxesV1},
    },
    window_icons::{
        meridian_window_icon_v1::{self, MeridianWindowIconV1},
        meridian_window_icons_v1::MeridianWindowIconsV1,
    },
};

const STREAM_ID: &str = "stream-";

fn live_image(
    display: &meridian_toolkit::Display,
    buffer: &Arc<PictureBuffer>,
    release: impl FnOnce() + Send + 'static,
) -> Option<Image> {
    let planes = [meridian_toolkit::DmabufPlane {
        fd: std::os::fd::AsFd::as_fd(&buffer.fd),
        offset: buffer.offset,
        stride: buffer.stride,
    }];
    let dmabuf = Dmabuf::new(
        u32::try_from(buffer.width).ok()?,
        u32::try_from(buffer.height).ok()?,
        buffer.fourcc,
        buffer.modifier,
        &planes,
    );
    let kept = Arc::clone(buffer);
    display.image_from_dmabuf(dmabuf, move || {
        release();
        drop(kept);
    })
}

fn read_image(
    display: &meridian_toolkit::Display,
    fd: OwnedFd,
    width: u32,
    height: u32,
    stride: u32,
) -> Option<Image> {
    let file = std::fs::File::from(fd);
    let mut bytes = vec![0; stride as usize * height as usize];
    file.read_exact_at(&mut bytes, 0).ok()?;
    display.image_from_pixels(width, height, stride, &bytes)
}

impl State {
    fn toplevel(&mut self, handle: &ZwlrForeignToplevelHandleV1) -> Option<&mut Toplevel> {
        self.toplevels
            .iter_mut()
            .find(|toplevel| &toplevel.handle == handle)
    }

    fn add_toplevel(&mut self, handle: ZwlrForeignToplevelHandleV1) {
        let id = self.next_id;
        self.next_id += 1;
        let frame_watch = self
            .boxes
            .as_ref()
            .map(|boxes| boxes.get_box(&handle, &self.handle, id));
        let icon_watch = self
            .icons
            .as_ref()
            .map(|icons| icons.get_icon(&handle, &self.handle, id));
        let menu_watch = self
            .app_menu_host
            .as_ref()
            .map(|host| host.get_window_menu(&handle, &self.handle, id));
        self.toplevels.push(Toplevel {
            window: Window {
                id,
                title: String::new(),
                app_id: String::new(),
                activated: false,
                minimized: false,
                fullscreen: false,
                last_active: 0,
                frame: None,
                corners: 0,
                tiled: false,
                identifier: None,
                icon_name: None,
                icon_image: None,
                preview: None,
                attention: false,
                parent: None,
                workspace: None,
            },
            handle,
            frame_watch,
            icon_watch,
            menu_watch,
            pending_menu_bytes: Vec::new(),
            menu_snapshot: None,
            pending_icon_name: None,
            pending_icon_image: None,
            picture_buffers: Vec::new(),
            complete: false,
        });
    }

    fn by_id(&mut self, id: u32) -> Option<&mut Toplevel> {
        self.toplevels
            .iter_mut()
            .find(|toplevel| toplevel.window.id == id)
    }

    fn workspace(&mut self, handle: &ExtWorkspaceHandleV1) -> Option<&mut Workspace> {
        self.workspaces
            .iter_mut()
            .find(|workspace| &workspace.handle == handle)
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wayland_client::protocol::wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrForeignToplevelManagerV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZwlrForeignToplevelManagerV1,
        event: zwlr_foreign_toplevel_manager_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_foreign_toplevel_manager_v1::Event::Toplevel { toplevel } => {
                state.add_toplevel(toplevel);
            }
            zwlr_foreign_toplevel_manager_v1::Event::Finished => {
                state.toplevels.clear();
                state.changes.windows = true;
            }
            _ => {}
        }
    }

    wayland_client::event_created_child!(State, ZwlrForeignToplevelManagerV1, [
        zwlr_foreign_toplevel_manager_v1::EVT_TOPLEVEL_OPCODE => (ZwlrForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ZwlrForeignToplevelHandleV1, ()> for State {
    fn event(
        state: &mut Self,
        handle: &ZwlrForeignToplevelHandleV1,
        event: zwlr_foreign_toplevel_handle_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwlr_foreign_toplevel_handle_v1::Event;
        if let Event::Closed = event {
            if let Some(index) = state
                .toplevels
                .iter()
                .position(|toplevel| &toplevel.handle == handle)
            {
                let toplevel = state.toplevels.remove(index);
                if let Some(watch) = toplevel.frame_watch {
                    watch.destroy();
                }
                if let Some(watch) = toplevel.icon_watch {
                    watch.destroy();
                }
                if let Some(watch) = toplevel.menu_watch {
                    watch.destroy();
                }
            }
            handle.destroy();
            state.changes.windows = true;
            return;
        }
        if let Event::Parent { parent } = &event {
            let parent = parent
                .as_ref()
                .and_then(|parent| state.toplevel(parent))
                .map(|parent| parent.window.id);
            if let Some(toplevel) = state.toplevel(handle) {
                toplevel.window.parent = parent;
            }
            return;
        }
        let activations = state.activations;
        let Some(toplevel) = state.toplevel(handle) else {
            return;
        };
        let mut activated = false;
        let mut done = false;
        match event {
            Event::Title { title } => toplevel.window.title = title,
            Event::AppId { app_id } => toplevel.window.app_id = app_id,
            Event::State { state: states } => {
                let states: Vec<u32> = states
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|bytes| u32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
                    .collect();
                let has = |wanted: zwlr_foreign_toplevel_handle_v1::State| {
                    states.contains(&(wanted as u32))
                };
                let was_activated = toplevel.window.activated;
                toplevel.window.activated = has(zwlr_foreign_toplevel_handle_v1::State::Activated);
                toplevel.window.minimized = has(zwlr_foreign_toplevel_handle_v1::State::Minimized);
                toplevel.window.fullscreen =
                    has(zwlr_foreign_toplevel_handle_v1::State::Fullscreen);
                if toplevel.window.activated && !was_activated {
                    toplevel.window.last_active = activations + 1;
                    activated = true;
                }
            }
            Event::Done => {
                toplevel.complete = true;
                done = true;
            }
            _ => {}
        }
        if activated {
            state.activations += 1;
        }
        state.changes.windows |= done;
    }
}

impl Dispatch<MeridianWindowBoxV1, u32> for State {
    fn event(
        state: &mut Self,
        _: &MeridianWindowBoxV1,
        event: meridian_window_box_v1::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(toplevel) = state.by_id(*id) else {
            return;
        };
        match event {
            meridian_window_box_v1::Event::Box {
                x,
                y,
                width,
                height,
            } => {
                toplevel.window.frame = Some(Rect {
                    x,
                    y,
                    width,
                    height,
                });
            }
            meridian_window_box_v1::Event::Corners { radius } => toplevel.window.corners = radius,
            meridian_window_box_v1::Event::Tiled { tiled } => toplevel.window.tiled = tiled != 0,
            meridian_window_box_v1::Event::Identifier { identifier } => {
                toplevel.window.identifier = Some(identifier);
            }
            meridian_window_box_v1::Event::Workspace { output, name } => {
                toplevel.window.workspace =
                    (!output.is_empty() && !name.is_empty()).then_some((output, name));
                let complete = toplevel.complete;
                state.changes.windows |= complete;
                return;
            }
            _ => {}
        }
        let complete = toplevel.complete;
        state.changes.moved |= complete;
    }
}

impl Dispatch<MeridianWindowIconV1, u32> for State {
    fn event(
        state: &mut Self,
        watch: &MeridianWindowIconV1,
        event: meridian_window_icon_v1::Event,
        id: &u32,
        connection: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let display = state.display.clone();
        let Some(toplevel) = state.by_id(*id) else {
            return;
        };
        let complete = toplevel.complete;
        let changed = match event {
            meridian_window_icon_v1::Event::Name { name } => {
                toplevel.pending_icon_name = Some(name);
                false
            }
            meridian_window_icon_v1::Event::Image {
                fd,
                width,
                height,
                stride,
            } => {
                toplevel.pending_icon_image = read_image(&display, fd, width, height, stride);
                false
            }
            meridian_window_icon_v1::Event::Preview {
                fd,
                width,
                height,
                stride,
            } => {
                toplevel.window.preview = read_image(&display, fd, width, height, stride);
                state.changes.pictures |= complete;
                false
            }
            meridian_window_icon_v1::Event::PictureBuffer {
                index,
                fd,
                width,
                height,
                format,
                modifier_hi,
                modifier_lo,
                stride,
                offset,
            } => {
                let (Ok(width), Ok(height)) = (i32::try_from(width), i32::try_from(height)) else {
                    return;
                };
                // Buffers of another size are not drawn into again.
                toplevel
                    .picture_buffers
                    .retain(|(_, buffer)| (buffer.width, buffer.height) == (width, height));
                let buffer = PictureBuffer {
                    fd,
                    width,
                    height,
                    fourcc: format,
                    modifier: u64::from(modifier_hi) << 32 | u64::from(modifier_lo),
                    stride,
                    offset,
                };
                toplevel.picture_buffers.push((index, Arc::new(buffer)));
                false
            }
            meridian_window_icon_v1::Event::Picture { index } => {
                let Some((_, buffer)) = toplevel
                    .picture_buffers
                    .iter()
                    .find(|(given, _)| *given == index)
                else {
                    return;
                };
                let watch = watch.clone();
                let connection = connection.clone();
                let release = move || {
                    watch.release(index);
                    let _ = connection.flush();
                };
                if let Some(image) = live_image(&display, buffer, release) {
                    toplevel.window.preview = Some(image);
                    state.changes.pictures |= complete;
                }
                false
            }
            meridian_window_icon_v1::Event::Attention { wanted } => {
                toplevel.window.attention = wanted != 0;
                complete
            }
            meridian_window_icon_v1::Event::Done => {
                toplevel.window.icon_name = toplevel.pending_icon_name.take();
                toplevel.window.icon_image = toplevel.pending_icon_image.take();
                toplevel.complete
            }
            _ => return,
        };
        state.changes.windows |= changed;
    }
}

impl Dispatch<ExtWorkspaceManagerV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ExtWorkspaceManagerV1,
        event: ext_workspace_manager_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_workspace_manager_v1::Event::WorkspaceGroup { workspace_group } => {
                state.groups.push((workspace_group, Vec::new()));
            }
            ext_workspace_manager_v1::Event::Workspace { workspace } => {
                state.workspaces.push(Workspace {
                    id: String::new(),
                    name: String::new(),
                    position: 0,
                    active: false,
                    urgent: false,
                    stream: false,
                    handle: workspace,
                    group: None,
                });
            }
            ext_workspace_manager_v1::Event::Done => state.changes.workspaces = true,
            ext_workspace_manager_v1::Event::Finished => {
                state.workspaces.clear();
                state.groups.clear();
                state.changes.workspaces = true;
            }
            _ => {}
        }
    }

    wayland_client::event_created_child!(State, ExtWorkspaceManagerV1, [
        ext_workspace_manager_v1::EVT_WORKSPACE_GROUP_OPCODE => (ExtWorkspaceGroupHandleV1, ()),
        ext_workspace_manager_v1::EVT_WORKSPACE_OPCODE => (ExtWorkspaceHandleV1, ()),
    ]);
}

impl Dispatch<ExtWorkspaceGroupHandleV1, ()> for State {
    fn event(
        state: &mut Self,
        group: &ExtWorkspaceGroupHandleV1,
        event: ext_workspace_group_handle_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let outputs = state
            .groups
            .iter_mut()
            .find(|(kept, _)| kept == group)
            .map(|(_, outputs)| outputs);
        match event {
            ext_workspace_group_handle_v1::Event::OutputEnter { output } => {
                if let Some(outputs) = outputs {
                    outputs.push(output);
                }
            }
            ext_workspace_group_handle_v1::Event::OutputLeave { output } => {
                if let Some(outputs) = outputs {
                    outputs.retain(|kept| *kept != output);
                }
            }
            ext_workspace_group_handle_v1::Event::WorkspaceEnter { workspace } => {
                if let Some(workspace) = state.workspace(&workspace) {
                    workspace.group = Some(group.clone());
                }
            }
            ext_workspace_group_handle_v1::Event::WorkspaceLeave { workspace } => {
                if let Some(workspace) = state.workspace(&workspace) {
                    workspace.group = None;
                }
            }
            ext_workspace_group_handle_v1::Event::Removed => {
                state.groups.retain(|(kept, _)| kept != group);
                group.destroy();
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtWorkspaceHandleV1, ()> for State {
    fn event(
        state: &mut Self,
        handle: &ExtWorkspaceHandleV1,
        event: ext_workspace_handle_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_workspace_handle_v1::Event::Removed = event {
            state
                .workspaces
                .retain(|workspace| &workspace.handle != handle);
            handle.destroy();
            return;
        }
        let Some(workspace) = state.workspace(handle) else {
            return;
        };
        match event {
            ext_workspace_handle_v1::Event::Name { name } => workspace.name = name,
            ext_workspace_handle_v1::Event::Id { id } => {
                workspace.stream = id.starts_with(STREAM_ID);
                workspace.id = id;
            }
            ext_workspace_handle_v1::Event::Coordinates { coordinates } => {
                if let Some(bytes) = coordinates.first_chunk::<4>() {
                    workspace.position = u32::from_ne_bytes(*bytes);
                }
            }
            ext_workspace_handle_v1::Event::State { state: flags } => {
                let flags = match flags {
                    WEnum::Value(flags) => flags,
                    WEnum::Unknown(_) => ext_workspace_handle_v1::State::empty(),
                };
                workspace.active = flags.contains(ext_workspace_handle_v1::State::Active);
                workspace.urgent = flags.contains(ext_workspace_handle_v1::State::Urgent);
            }
            _ => {}
        }
    }
}

#[derive(Default)]
pub(super) struct CaughtUp {
    pub(super) done: bool,
    pub(super) waker: Option<Waker>,
}

impl Dispatch<WlCallback, Arc<Mutex<CaughtUp>>> for State {
    fn event(
        _: &mut Self,
        _: &WlCallback,
        event: wl_callback::Event,
        caught_up: &Arc<Mutex<CaughtUp>>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { .. } = event {
            let mut caught_up = caught_up
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            caught_up.done = true;
            if let Some(waker) = caught_up.waker.take() {
                waker.wake();
            }
        }
    }
}

impl Dispatch<MeridianWindowBoxesV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &MeridianWindowBoxesV1,
        event: meridian_window_boxes_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let meridian_window_boxes_v1::Event::Popup {
            x,
            y,
            width,
            height,
        } = event
        {
            let next = (width > 0 && height > 0).then_some(Rect {
                x,
                y,
                width,
                height,
            });
            if state.popup != next {
                state.popup = next;
                state.changes.windows = true;
            }
        }
    }
}

impl Dispatch<MeridianAppMenuWindowV1, u32> for State {
    fn event(
        state: &mut Self,
        _: &MeridianAppMenuWindowV1,
        event: meridian_app_menu_window_v1::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(toplevel) = state.by_id(*id) else {
            return;
        };
        match event {
            meridian_app_menu_window_v1::Event::SnapshotChunk { data } => {
                if toplevel
                    .pending_menu_bytes
                    .len()
                    .checked_add(data.len())
                    .is_none_or(|total| total > MAX_SNAPSHOT_BYTES)
                {
                    toplevel.pending_menu_bytes.clear();
                    return;
                }
                toplevel.pending_menu_bytes.extend_from_slice(&data);
            }
            meridian_app_menu_window_v1::Event::Snapshot { data, .. } => {
                let mut assembled = std::mem::take(&mut toplevel.pending_menu_bytes);
                if assembled
                    .len()
                    .checked_add(data.len())
                    .is_none_or(|total| total > MAX_SNAPSHOT_BYTES)
                {
                    return;
                }
                assembled.extend_from_slice(&data);
                if assembled.is_empty() {
                    toplevel.menu_snapshot = None;
                } else {
                    match decode(&assembled) {
                        Ok(snapshot) => {
                            toplevel.menu_snapshot =
                                (!snapshot.menus.is_empty()).then(|| Arc::new(snapshot));
                        }
                        Err(error) => {
                            tracing::warn!(
                                "ignoring invalid app menu snapshot for window {id}: {error}"
                            );
                            return;
                        }
                    }
                }
                state.changes.app_menu = true;
            }
            meridian_app_menu_window_v1::Event::OpenMenu {
                top_item_id,
                serial,
                output,
            } => {
                state.open_menu = Some(OpenMenuRequest {
                    window_id: *id,
                    top_item_id,
                    serial,
                    output,
                });
                state.changes.app_menu = true;
            }
            _ => {}
        }
    }
}

delegate_noop!(State: ignore MeridianWindowIconsV1);
delegate_noop!(State: ignore MeridianAppMenuHostV1);
delegate_noop!(State: ignore MeridianAppMenuOutputV1);
delegate_noop!(State: ignore MeridianIdleInhibitV1);
delegate_noop!(State: ignore MeridianIdleInhibitorV1);
delegate_noop!(State: ignore ZwpIdleInhibitManagerV1);
delegate_noop!(State: ignore ZwpIdleInhibitorV1);
delegate_noop!(State: ignore WlShm);
delegate_noop!(State: WlShmPool);
delegate_noop!(State: ignore WlBuffer);
