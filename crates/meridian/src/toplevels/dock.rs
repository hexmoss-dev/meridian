//! What a dock is told of the windows wlr-foreign-toplevel-management lists
//! beyond what that protocol has words for: where each window is, the icon
//! it set, and a picture of it as it was minimized, then, when docks show
//! minimized windows live, drawn anew into buffers on the GPU as it changes.

use std::{
    collections::HashMap,
    fs::File,
    io::{self, Write},
    os::fd::{AsFd, OwnedFd},
    sync::Arc,
};

use calloop::{Interest, Mode, PostAction, RegistrationToken, generic::Generic};
use wayland_server::{Client, DataInit, DisplayHandle, New, Resource, backend::ClientId};

use super::{
    icon::{self, ToplevelIcon},
    management::window_of,
};
use crate::{
    control::Image,
    dispatch::{Binds, Requests},
    dmabuf::Dmabuf,
    geometry::{Logical, Rectangle, Size},
    layers::{BELOW, DOCK, Layer, layer_location, map_of, popup_accepts_input},
    protocols::{
        window_boxes::{
            meridian_window_box_v1::{self, MeridianWindowBoxV1},
            meridian_window_boxes_v1::{self, MeridianWindowBoxesV1},
        },
        window_icons::{
            meridian_window_icon_v1::{self, MeridianWindowIconV1},
            meridian_window_icons_v1::{self, MeridianWindowIconsV1},
        },
    },
    render::popup_bounds,
    security::unsandboxed,
    state::State,
    window::{Window, WindowId},
    workspaces::SCRATCHPAD,
    xdg::popups_of,
};

const BOXES_VERSION: u32 = 7;
const ICONS_VERSION: u32 = 4;
const LIVE_BUFFERS: usize = 3;

#[derive(Debug, Default)]
pub struct Dock {
    managers: Vec<(MeridianWindowBoxesV1, Option<Rectangle<i32, Logical>>)>,
    boxes: Vec<WindowBox>,
    icons: Vec<WindowIcon>,
    pending_previews: Vec<PendingPreview>,
    next_buffer: u32,
    next_preview_watch: u64,
}

#[derive(Debug)]
struct PendingPreview {
    id: u64,
    window: WindowId,
    minimizations: u64,
    readback: meridian_vulkan::Readback,
    watch: Option<RegistrationToken>,
}

#[derive(Debug)]
struct WindowBox {
    resource: MeridianWindowBoxV1,
    window: WindowId,
    told: Option<Rectangle<i32, Logical>>,
    told_corners: Option<i32>,
    told_tiled: Option<bool>,
    told_identifier: bool,
    told_workspace: Option<(String, String)>,
    told_content_size: Option<Size<i32, Logical>>,
}

#[derive(Debug)]
struct WindowIcon {
    resource: MeridianWindowIconV1,
    window: WindowId,
    told: Option<Icon>,
    told_attention: Option<bool>,
    previewed: u64,
    live: Vec<LiveBuffer>,
    drawn: u64,
}

#[derive(Debug)]
struct LiveBuffer {
    index: u32,
    dmabuf: Dmabuf,
    held: bool,
}

#[derive(Debug, Clone)]
struct Icon {
    set: Option<Arc<ToplevelIcon>>,
    program: Option<Arc<Image>>,
}

impl PartialEq for Icon {
    fn eq(&self, other: &Self) -> bool {
        fn same<T>(one: Option<&Arc<T>>, other: Option<&Arc<T>>) -> bool {
            match (one, other) {
                (Some(one), Some(other)) => Arc::ptr_eq(one, other),
                (one, other) => one.is_none() && other.is_none(),
            }
        }
        same(self.set.as_ref(), other.set.as_ref())
            && same(self.program.as_ref(), other.program.as_ref())
    }
}

impl Dock {
    pub fn new(display: &DisplayHandle) -> Self {
        display.create_global::<State, MeridianWindowBoxesV1, _>(BOXES_VERSION, BoxesGlobal);
        display.create_global::<State, MeridianWindowIconsV1, _>(ICONS_VERSION, IconsGlobal);
        Self::default()
    }

    pub(crate) fn has_pending_previews(&self) -> bool {
        !self.pending_previews.is_empty()
    }

    pub(crate) fn has_unwatched_pending_previews(&self) -> bool {
        self.pending_previews
            .iter()
            .any(|item| item.watch.is_none())
    }
}

impl State {
    pub(crate) fn publish_dock(&mut self) {
        if self.protocols.dock.managers.is_empty()
            && self.protocols.dock.boxes.is_empty()
            && self.protocols.dock.icons.is_empty()
            && self.protocols.dock.pending_previews.is_empty()
        {
            return;
        }
        if !self.protocols.dock.managers.is_empty() {
            let popup_box = self.active_window_popup_box();
            self.protocols.dock.managers.retain_mut(|(manager, told)| {
                if !manager.is_alive() {
                    return false;
                }
                if manager.version() >= 6 && *told != Some(popup_box) {
                    *told = Some(popup_box);
                    manager.popup(
                        popup_box.loc.x,
                        popup_box.loc.y,
                        popup_box.size.w,
                        popup_box.size.h,
                    );
                }
                true
            });
        }
        if !self.protocols.dock.boxes.is_empty() {
            let mut boxes = std::mem::take(&mut self.protocols.dock.boxes);
            boxes.retain_mut(|window_box| {
                let Some(window) = self.shell.window(window_box.window) else {
                    return false;
                };
                self.tell_box(window_box, window);
                true
            });
            self.protocols.dock.boxes = boxes;
        }
        self.poll_pending_previews();
        if !self.protocols.dock.icons.is_empty() {
            self.publish_dock_icons();
        }
    }

    fn unwatch_preview(&self, item: &mut PendingPreview) {
        if let Some(token) = item.watch.take() {
            self.loop_handle.remove(token);
        }
    }

    fn clear_pending_previews(&mut self) {
        let pending = std::mem::take(&mut self.protocols.dock.pending_previews);
        for mut item in pending {
            self.unwatch_preview(&mut item);
        }
    }

    fn queue_pending_preview(
        &mut self,
        window: WindowId,
        minimizations: u64,
        readback: meridian_vulkan::Readback,
    ) {
        self.protocols.dock.next_preview_watch =
            self.protocols.dock.next_preview_watch.wrapping_add(1);
        let id = self.protocols.dock.next_preview_watch;
        let watch = readback
            .sync_file()
            .and_then(|fence| fence.try_clone_to_owned().ok())
            .and_then(|fence| {
                self.loop_handle
                    .insert_source(
                        Generic::new(fence, Interest::READ, Mode::OneShot),
                        move |_, _, state| {
                            state.preview_fence_signaled(id);
                            Ok(PostAction::Remove)
                        },
                    )
                    .inspect_err(|error| {
                        tracing::warn!("cannot watch dock preview readback fence: {error}");
                    })
                    .ok()
            });
        self.protocols.dock.pending_previews.push(PendingPreview {
            id,
            window,
            minimizations,
            readback,
            watch,
        });
    }

    fn preview_fence_signaled(&mut self, id: u64) {
        if let Some(item) = self
            .protocols
            .dock
            .pending_previews
            .iter_mut()
            .find(|item| item.id == id)
        {
            // Calloop removes this OneShot source via PostAction::Remove.
            item.watch = None;
        }
        self.publish_dock();
        if !self.protocols.dock.has_pending_previews() {
            self.publish_toplevels();
        }
        self.backend.gpu_mut().renderer.cleanup();
        if self.keeps_moving() {
            self.queue_frame();
        }
        self.flush();
    }

    fn poll_pending_previews(&mut self) {
        if self.protocols.dock.pending_previews.is_empty() {
            return;
        }
        if self.protocols.dock.icons.is_empty() || self.backend.gpu().renderer.device_lost() {
            self.clear_pending_previews();
            return;
        }
        let kept_out = self.shell.kept_out();
        let pending = std::mem::take(&mut self.protocols.dock.pending_previews);
        for mut item in pending {
            let subscribed = self
                .protocols
                .dock
                .icons
                .iter()
                .any(|icon| icon.window == item.window);
            let active = subscribed
                && !kept_out.contains(&item.window)
                && self.shell.window(item.window).is_some_and(|window| {
                    window.minimized && window.minimizations == item.minimizations
                });
            if !active {
                self.unwatch_preview(&mut item);
                continue;
            }
            match item.readback.ready() {
                Ok(true) => {
                    self.unwatch_preview(&mut item);
                    if let Some(preview) =
                        crate::backend::Gpu::finish_readback(&item.readback).map(Arc::new)
                    {
                        if let Some(window) = self.shell.window_mut(item.window) {
                            window.preview = Some(preview);
                        }
                    } else {
                        self.mark_previewed(item.window, item.minimizations);
                    }
                }
                Ok(false) => self.protocols.dock.pending_previews.push(item),
                Err(_) => {
                    self.unwatch_preview(&mut item);
                    self.mark_previewed(item.window, item.minimizations);
                }
            }
        }
    }

    fn mark_previewed(&mut self, id: WindowId, minimizations: u64) {
        for window_icon in &mut self.protocols.dock.icons {
            if window_icon.window == id && window_icon.previewed < minimizations {
                window_icon.previewed = minimizations;
            }
        }
    }

    fn publish_dock_icons(&mut self) {
        // The dock draws what it is given, and is captured as it shows:
        // windows kept out of captures it is given no pictures of, live or
        // not.
        let mut kept_out: Option<Vec<WindowId>> = None;
        let live_previews = self.shell.desktop.live_previews;
        let mut icons = std::mem::take(&mut self.protocols.dock.icons);
        icons.retain_mut(|window_icon| {
            let Some(window) = self.shell.window(window_icon.window) else {
                return false;
            };
            let programs = self.runtime.x11.as_ref().map(|x11| &x11.icons);
            let icon = icon_of(window, programs);
            let attention = window.attention;
            let needs_preview = window.minimized && window.minimizations != window_icon.previewed;
            let (minimizations, commits, size) =
                (window.minimizations, window.commits, picture_size(window));
            if window_icon.told.as_ref() != Some(&icon) {
                Self::tell_icon(&window_icon.resource, &icon);
                window_icon.told = Some(icon);
            }
            if window_icon.resource.version() >= 4 && window_icon.told_attention != Some(attention)
            {
                window_icon.told_attention = Some(attention);
                window_icon.resource.attention(u32::from(attention));
            }
            if needs_preview {
                let kept_out = kept_out.get_or_insert_with(|| self.shell.kept_out());
                if !kept_out.contains(&window_icon.window) {
                    self.send_initial_preview(
                        window_icon,
                        (minimizations, commits, size),
                        live_previews,
                    );
                }
            }
            true
        });
        self.protocols.dock.icons = icons;
    }

    fn send_initial_preview(
        &mut self,
        window_icon: &mut WindowIcon,
        (minimizations, commits, size): (u64, u64, Size<i32, Logical>),
        live_previews: bool,
    ) {
        if live_previews
            && window_icon.resource.version() >= 3
            && self.draw_live_picture(window_icon, size, true)
        {
            window_icon.previewed = minimizations;
            window_icon.drawn = commits;
            return;
        }
        if let Some(existing) = self
            .shell
            .window(window_icon.window)
            .and_then(|window| window.preview.clone())
        {
            window_icon.previewed = minimizations;
            send_image(&existing, |fd, width, height, stride| {
                window_icon.resource.preview(fd, width, height, stride);
            });
            return;
        }
        if self
            .protocols
            .dock
            .pending_previews
            .iter()
            .any(|item| item.window == window_icon.window && item.minimizations == minimizations)
        {
            return;
        }
        let Some(readback) = self.start_preview_readback(window_icon.window, size) else {
            window_icon.previewed = minimizations;
            return;
        };
        match readback.ready() {
            Ok(true) => {
                window_icon.previewed = minimizations;
                if let Some(preview) = crate::backend::Gpu::finish_readback(&readback).map(Arc::new)
                {
                    if let Some(window) = self.shell.window_mut(window_icon.window) {
                        window.preview = Some(Arc::clone(&preview));
                    }
                    send_image(&preview, |fd, width, height, stride| {
                        window_icon.resource.preview(fd, width, height, stride);
                    });
                }
            }
            Ok(false) => {
                self.queue_pending_preview(window_icon.window, minimizations, readback);
            }
            Err(_) => window_icon.previewed = minimizations,
        }
    }

    fn start_preview_readback(
        &mut self,
        id: WindowId,
        size: Size<i32, Logical>,
    ) -> Option<meridian_vulkan::Readback> {
        let backdrop = self.shell.desktop.look.wallpaper.primary;
        let from_lamp = self
            .shell
            .window(id)
            .and_then(|window| window.lamp.as_ref())
            .and_then(|lamp| {
                self.backend
                    .gpu_mut()
                    .start_picture_from_snapshot(lamp.snapshot(), size, backdrop)
            });
        from_lamp.or_else(|| {
            self.backend
                .gpu_mut()
                .start_picture(&mut self.shell, id, size)
        })
    }

    #[cfg(test)]
    fn ensure_preview(&mut self, id: WindowId, size: Size<i32, Logical>) -> Option<Arc<Image>> {
        if let Some(existing) = self
            .shell
            .window(id)
            .and_then(|window| window.preview.clone())
        {
            return Some(existing);
        }
        let preview = self
            .start_preview_readback(id, size)
            .and_then(|readback| crate::backend::Gpu::finish_readback(&readback))
            .map(Arc::new);
        if let Some(window) = self.shell.window_mut(id) {
            window.preview.clone_from(&preview);
        }
        preview
    }

    fn tell_box(&self, window_box: &mut WindowBox, window: &Window) {
        let frame = self.box_of(window);
        let corners = if window.square() {
            0
        } else {
            window.corner_radius()
        };
        if window_box.resource.version() >= 2 && window_box.told_corners != Some(corners) {
            window_box.told_corners = Some(corners);
            window_box.resource.corners(corners);
        }
        let tiled = window.tile().is_some();
        if window_box.resource.version() >= 3 && window_box.told_tiled != Some(tiled) {
            window_box.told_tiled = Some(tiled);
            window_box.resource.tiled(u32::from(tiled));
        }
        if window_box.resource.version() >= 4
            && !window_box.told_identifier
            && let Some(identifier) = self.protocols.toplevels.identifier_of(window.id)
        {
            window_box.told_identifier = true;
            window_box.resource.identifier(identifier);
        }
        if window_box.resource.version() >= 5 {
            let workspace = self.window_box_workspace(window);
            if window_box.told_workspace.as_ref() != Some(&workspace) {
                window_box
                    .resource
                    .workspace(workspace.0.clone(), workspace.1.clone());
                window_box.told_workspace = Some(workspace);
            }
        }
        if window_box.resource.version() >= 7 {
            let content_size = window.geometry().size;
            if window_box.told_content_size != Some(content_size) {
                window_box.told_content_size = Some(content_size);
                window_box
                    .resource
                    .content_size(content_size.w, content_size.h);
            }
        }
        if window_box.told != Some(frame) {
            window_box.told = Some(frame);
            window_box
                .resource
                ._box(frame.loc.x, frame.loc.y, frame.size.w, frame.size.h);
        }
    }

    fn window_box_workspace(&self, window: &Window) -> (String, String) {
        if window.workspace == SCRATCHPAD {
            return (String::new(), String::new());
        }
        let Some(output) = self.shell.workspaces.output_of(window.workspace) else {
            return (String::new(), String::new());
        };
        if window.sticky {
            (output.to_owned(), "*".to_owned())
        } else {
            (output.to_owned(), self.workspace_number(window).to_string())
        }
    }

    fn box_of(&self, window: &Window) -> Rectangle<i32, Logical> {
        let frame = window.frame();
        if self.shell.workspaces.shows(window) && !window.aside {
            frame
        } else {
            Rectangle::new(frame.loc, (0, 0).into())
        }
    }

    fn active_window_popup_box(&self) -> Rectangle<i32, Logical> {
        if self.shell.overview.is_some() {
            return Rectangle::default();
        }
        let mut union: Option<Rectangle<i32, Logical>> = None;
        let mut include = |rect: Rectangle<i32, Logical>| {
            union = Some(union.map_or(rect, |acc| acc.merge(rect)));
        };
        for window in &self.shell.windows {
            if !self.shell.shows(window) || self.shell.modal_child(window.id).is_some() {
                continue;
            }
            let origin = window.content_origin();
            for (popup, offset) in popups_of(window.wl_surface()) {
                if let Some(rect) = popup_bounds(&popup, origin, offset) {
                    include(rect);
                }
            }
        }
        for output in &self.shell.outputs {
            if !self.shell.desktop_shows(output) {
                continue;
            }
            let map = map_of(output);
            for &layer in &BELOW {
                self.include_layer_popups(output, map.stacked(layer), false, &mut include);
            }
            self.include_layer_popups(output, map.stacked(Layer::Top), true, &mut include);
        }
        for menu in &self.shell.x11_menus {
            if menu.wl_surface().is_none() {
                continue;
            }
            let rect = menu.last_configure();
            if rect.size.w > 0 && rect.size.h > 0 {
                include(rect);
            }
        }
        union.unwrap_or_default()
    }

    fn include_layer_popups(
        &self,
        output: &crate::outputs::Output,
        surfaces: &[crate::layers::LayerSurface],
        top_layer: bool,
        include: &mut impl FnMut(Rectangle<i32, Logical>),
    ) {
        for surface in surfaces {
            if (top_layer && surface.namespace() == DOCK)
                || self.shell.layer_hidden(surface.namespace(), output)
            {
                continue;
            }
            let Some(origin) = layer_location(output, surface) else {
                continue;
            };
            for (popup, offset) in popups_of(surface.wl_surface()) {
                if top_layer && !popup_accepts_input(&popup) {
                    continue;
                }
                if let Some(rect) = popup_bounds(&popup, origin, offset) {
                    include(rect);
                }
            }
        }
    }

    fn tell_icon(resource: &MeridianWindowIconV1, icon: &Icon) {
        if let Some(name) = icon.set.as_ref().and_then(|set| set.name.as_ref()) {
            resource.name(name.clone());
        }
        let image = icon
            .set
            .as_ref()
            .and_then(|set| set.picture.as_ref())
            .or(icon.program.as_ref());
        if let Some(image) = image {
            send_image(image, |fd, width, height, stride| {
                resource.image(fd, width, height, stride);
            });
        }
        resource.done();
    }

    /// Draws each minimized window that changed since it was last drawn
    /// into a buffer of each dock showing it live. True while there are
    /// such windows: then they may draw again.
    pub(crate) fn draw_live_pictures(&mut self) -> bool {
        if !self.shell.desktop.live_previews {
            return false;
        }
        let kept_out = self.shell.kept_out();
        let mut live = false;
        let mut icons = std::mem::take(&mut self.protocols.dock.icons);
        for window_icon in &mut icons {
            let Some(window) = self.shell.window(window_icon.window) else {
                continue;
            };
            if window_icon.resource.version() < 3
                || !window.mapped
                || !window.minimized
                || kept_out.contains(&window.id)
            {
                continue;
            }
            // Live, so that it keeps drawing, though the picture as it was
            // minimized goes first, sent after this frame.
            live = true;
            if window.motion.is_none()
                && window.minimizations == window_icon.previewed
                && window.commits != window_icon.drawn
            {
                window_icon.drawn = window.commits;
                let size = picture_size(window);
                self.draw_live_picture(window_icon, size, false);
            }
        }
        self.protocols.dock.icons = icons;
        live
    }

    fn draw_live_picture(
        &mut self,
        window_icon: &mut WindowIcon,
        size: Size<i32, Logical>,
        reuse_lamp: bool,
    ) -> bool {
        let fits = |dmabuf: &Dmabuf| dmabuf.size() == Size::new(size.w, size.h);
        window_icon.live.retain(|buffer| fits(&buffer.dmabuf));
        let free = match window_icon.live.iter().position(|buffer| !buffer.held) {
            Some(free) => free,
            None if window_icon.live.len() < LIVE_BUFFERS => {
                let Some(dmabuf) = self.backend.gpu_mut().picture_buffer(size) else {
                    return false;
                };
                let index = self.protocols.dock.next_buffer;
                self.protocols.dock.next_buffer += 1;
                give_buffer(&window_icon.resource, index, &dmabuf);
                window_icon.live.push(LiveBuffer {
                    index,
                    dmabuf,
                    held: false,
                });
                window_icon.live.len() - 1
            }
            None => return false,
        };
        let backdrop = self.shell.desktop.look.wallpaper.primary;
        let buffer = &mut window_icon.live[free];
        let drawn = reuse_lamp
            .then(|| {
                let snapshot = self
                    .shell
                    .window(window_icon.window)?
                    .lamp
                    .as_ref()?
                    .snapshot();
                self.backend.gpu_mut().draw_snapshot_picture_into(
                    snapshot,
                    size,
                    backdrop,
                    &buffer.dmabuf,
                )
            })
            .flatten()
            .or_else(|| {
                self.backend.gpu_mut().draw_picture_into(
                    &mut self.shell,
                    window_icon.window,
                    size,
                    &buffer.dmabuf,
                )
            });
        if drawn.is_some() {
            buffer.held = true;
            window_icon.resource.picture(buffer.index);
            return true;
        }
        false
    }

    pub(crate) fn take_preview(&mut self, id: WindowId) {
        let pending = std::mem::take(&mut self.protocols.dock.pending_previews);
        for mut item in pending {
            if item.window == id {
                self.unwatch_preview(&mut item);
            } else {
                self.protocols.dock.pending_previews.push(item);
            }
        }
        if let Some(window) = self.shell.window_mut(id) {
            window.minimizations += 1;
            window.preview = None;
        }
    }
}

fn picture_size(window: &Window) -> Size<i32, Logical> {
    const LARGEST: f64 = 256.0;
    let frame = window.frame();
    let longest = f64::from(frame.size.w.max(frame.size.h).max(1));
    let scale = (LARGEST / longest).min(1.0);
    (
        ((f64::from(frame.size.w) * scale).round() as i32).max(1),
        ((f64::from(frame.size.h) * scale).round() as i32).max(1),
    )
        .into()
}

fn give_buffer(resource: &MeridianWindowIconV1, index: u32, dmabuf: &Dmabuf) {
    let Some(plane) = dmabuf.planes().first() else {
        return;
    };
    let (format, size) = (dmabuf.format(), dmabuf.size());
    resource.picture_buffer(
        index,
        plane.fd.as_fd(),
        size.w.cast_unsigned(),
        size.h.cast_unsigned(),
        format.fourcc,
        (format.modifier >> 32) as u32,
        format.modifier as u32,
        plane.stride,
        plane.offset,
    );
}

fn icon_of(window: &Window, programs: Option<&HashMap<u32, Arc<Image>>>) -> Icon {
    let program = programs
        .and_then(|programs| window.x11().and_then(|x11| programs.get(&x11.window_id())))
        .cloned();
    Icon {
        set: icon::icon_of(window.wl_surface()),
        program,
    }
}

fn send_image(image: &Image, send: impl FnOnce(std::os::fd::BorrowedFd<'_>, u32, u32, u32)) {
    let expected = image
        .width
        .checked_mul(image.height)
        .and_then(|pixels| pixels.checked_mul(4))
        .and_then(|bytes| usize::try_from(bytes).ok());
    if image.width == 0 || image.height == 0 || expected != Some(image.pixels.len()) {
        return;
    }
    match image_file(image) {
        Ok(fd) => send(fd.as_fd(), image.width, image.height, image.width * 4),
        Err(error) => tracing::warn!("could not hand a dock a picture: {error}"),
    }
}

fn image_file(image: &Image) -> io::Result<OwnedFd> {
    let fd = rustix::fs::memfd_create(c"meridian-picture", rustix::fs::MemfdFlags::CLOEXEC)?;
    let mut file = File::from(fd);
    let pixels = crate::renderer::rgba_to_bgra(&image.pixels, false);
    file.write_all(&pixels)?;
    Ok(file.into())
}

#[derive(Debug)]
struct BoxesGlobal;

impl Binds<MeridianWindowBoxesV1> for BoxesGlobal {
    fn bind(
        &self,
        state: &mut State,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<MeridianWindowBoxesV1>,
        data_init: &mut DataInit<'_, State>,
    ) {
        let manager = data_init.init(resource, Boxes);
        let mut told = None;
        if manager.version() >= 6 {
            let popup_box = state.active_window_popup_box();
            manager.popup(
                popup_box.loc.x,
                popup_box.loc.y,
                popup_box.size.w,
                popup_box.size.h,
            );
            told = Some(popup_box);
        }
        state.protocols.dock.managers.push((manager, told));
    }

    fn can_view(&self, client: &Client) -> bool {
        unsandboxed(client)
    }
}

#[derive(Debug)]
struct Boxes;

impl Requests<MeridianWindowBoxesV1> for Boxes {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        _resource: &MeridianWindowBoxesV1,
        request: meridian_window_boxes_v1::Request,
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        let (id, window) = match request {
            meridian_window_boxes_v1::Request::GetBox { id, toplevel } => {
                (id, window_of(state, &toplevel))
            }
            meridian_window_boxes_v1::Request::GetForToplevel { id, toplevel } => {
                (id, state.protocols.toplevels.window_of(&toplevel))
            }
            _ => return,
        };
        let resource = data_init.init(id, BoxData);
        if let Some(window) = window {
            let mut window_box = WindowBox {
                resource,
                window,
                told: None,
                told_corners: None,
                told_tiled: None,
                told_identifier: false,
                told_workspace: None,
                told_content_size: None,
            };
            // Sent immediately without waiting for the next frame, which may
            // be a long way off when nothing moves.
            if let Some(window) = state.shell.window(window) {
                state.tell_box(&mut window_box, window);
            }
            state.protocols.dock.boxes.push(window_box);
        }
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, resource: &MeridianWindowBoxesV1) {
        state
            .protocols
            .dock
            .managers
            .retain(|(manager, _)| manager != resource);
    }
}

#[derive(Debug)]
struct BoxData;

impl Requests<MeridianWindowBoxV1> for BoxData {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        _resource: &MeridianWindowBoxV1,
        _request: meridian_window_box_v1::Request,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, resource: &MeridianWindowBoxV1) {
        state
            .protocols
            .dock
            .boxes
            .retain(|window_box| window_box.resource != *resource);
    }
}

#[derive(Debug)]
struct IconsGlobal;

impl Binds<MeridianWindowIconsV1> for IconsGlobal {
    fn bind(
        &self,
        _state: &mut State,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<MeridianWindowIconsV1>,
        data_init: &mut DataInit<'_, State>,
    ) {
        data_init.init(resource, Icons);
    }

    fn can_view(&self, client: &Client) -> bool {
        unsandboxed(client)
    }
}

#[derive(Debug)]
struct Icons;

impl Requests<MeridianWindowIconsV1> for Icons {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        _resource: &MeridianWindowIconsV1,
        request: meridian_window_icons_v1::Request,
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        if let meridian_window_icons_v1::Request::GetIcon { id, toplevel } = request {
            let resource = data_init.init(id, IconData);
            if let Some(window) = window_of(state, &toplevel) {
                state.protocols.dock.icons.push(WindowIcon {
                    resource,
                    window,
                    told: None,
                    told_attention: None,
                    previewed: 0,
                    live: Vec::new(),
                    drawn: 0,
                });
            }
        }
    }
}

#[derive(Debug)]
struct IconData;

impl Requests<MeridianWindowIconV1> for IconData {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        resource: &MeridianWindowIconV1,
        request: meridian_window_icon_v1::Request,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        let meridian_window_icon_v1::Request::Release { index } = request else {
            return;
        };
        if let Some(buffer) = state
            .protocols
            .dock
            .icons
            .iter_mut()
            .filter(|window_icon| window_icon.resource == *resource)
            .flat_map(|window_icon| &mut window_icon.live)
            .find(|buffer| buffer.index == index)
        {
            buffer.held = false;
        }
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, resource: &MeridianWindowIconV1) {
        state
            .protocols
            .dock
            .icons
            .retain(|window_icon| window_icon.resource != *resource);
    }
}

#[cfg(test)]
mod tests;
