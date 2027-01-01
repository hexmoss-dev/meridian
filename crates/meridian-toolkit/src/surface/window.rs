//! Windows, their states, controls and the keyboard shortcuts they inhibit.

use std::{
    cell::{Cell, RefCell},
    sync::{Arc, PoisonError},
    time::Instant,
};

use meridian_canvas::Edit;
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle,
    protocol::{wl_seat::WlSeat, wl_surface::WlSurface},
};
use wayland_protocols::{
    wp::keyboard_shortcuts_inhibit::zv1::client::{
        zwp_keyboard_shortcuts_inhibitor_v1,
        zwp_keyboard_shortcuts_inhibitor_v1::ZwpKeyboardShortcutsInhibitorV1,
    },
    xdg::{
        foreign::zv2::client::{zxdg_imported_v2, zxdg_imported_v2::ZxdgImportedV2},
        shell::client::{xdg_toplevel, xdg_toplevel::XdgToplevel},
    },
};

use super::{CORNER_REACH, Painted, Shared, Showing, WindowOptions, WindowState, WindowSurface};
#[cfg(feature = "own-drawing")]
use super::{Canvas, FRAME_ROOM};
#[cfg(feature = "own-drawing")]
use crate::drawing::Frame;
use crate::{
    display::{Display, Heard},
    protocol::app_menu::meridian_app_menu_v1::{self, MeridianAppMenuV1},
    seat::Input,
    view::{Cursor, Finger, Modifiers},
};

#[derive(Debug, Default)]
pub(super) struct AppMenuWire {
    last_sent: Option<Vec<u8>>,
    revision: u32,
}

impl Showing for WindowSurface {
    fn size(&self) -> Option<(u32, u32)> {
        self.painted.told().size
    }

    fn closed(&self) -> bool {
        self.painted.told().closed
    }

    fn pending(&self) -> bool {
        self.painted.told().awaits_commit()
    }

    fn take_settled(&self) -> Vec<u32> {
        std::mem::take(&mut self.painted.told().settled)
    }

    fn take_input(&self) -> Vec<(Input, Instant)> {
        let input = std::mem::take(&mut self.painted.told().input);
        let before = self.on_frame.borrow().clone();
        let input = input
            .into_iter()
            .filter(|(input, _)| match *input {
                Input::Down { x, y, .. } => {
                    let Some(edge) = self.edge_at((x, y)) else {
                        return true;
                    };
                    if let Some((seat, serial)) = self.painted.display.pressed() {
                        self.toplevel.resize(&seat, serial, edge);
                    }
                    false
                }
                Input::Moved {
                    by: Finger::Pointer,
                    x,
                    y,
                } => {
                    *self.on_frame.borrow_mut() = self.edge_at((x, y)).map(edge_cursor);
                    true
                }
                Input::Left => {
                    *self.on_frame.borrow_mut() = None;
                    true
                }
                _ => true,
            })
            .collect();
        if *self.on_frame.borrow() != before {
            let cursor = self.cursor.borrow().clone();
            self.want_cursor(cursor);
            self.painted.display.show_cursors();
        }
        input
    }

    fn put_back(&self, mut input: Vec<(Input, Instant)>) {
        let mut told = self.painted.told();
        input.append(&mut told.input);
        told.input = input;
    }

    fn edit(&self, edits: &[Edit]) {
        #[cfg(feature = "own-drawing")]
        if let Some(Canvas::Own(canvas)) = &self.painted.canvas {
            canvas.set_frame(self.frame());
            canvas.set_resizing(self.painted.told().resizing);
            self.set_geometry(self.content.get());
        }
        self.painted
            .edit(edits, |serial| self.xdg.ack_configure(serial));
    }

    fn take_frame(&self) -> bool {
        self.painted.take_frame()
    }

    fn await_frame(&self) {
        self.painted.await_frame();
    }

    fn wl_surface(&self) -> &WlSurface {
        &self.painted.surface
    }

    fn want_cursor(&self, cursor: Option<Cursor>) {
        let effective = self.on_frame.borrow().clone().or_else(|| cursor.clone());
        *self.cursor.borrow_mut() = cursor;
        self.painted.told().cursor = effective;
    }

    fn set_text_loupe(&self, loupe: Option<(f64, f64, f64)>) {
        self.painted.set_text_loupe(loupe);
    }

    fn supports_gauge(&self) -> bool {
        self.painted.supports_gauge()
    }

    fn stage_gauge_rect(&self, rect: Option<(f64, f64, f64, f64)>) {
        self.painted.stage_gauge_rect(rect);
    }

    fn gauge_rect(&self, rect: Option<(f64, f64, f64, f64)>) {
        self.painted.gauge_rect(rect);
    }

    fn behind(&self) -> Option<u32> {
        self.painted.told().behind
    }

    fn take_occluded(&self) -> Option<meridian_canvas::Rect> {
        let mut told = self.painted.told();
        if !told.occluded_dirty {
            return None;
        }
        told.occluded_dirty = false;
        told.occluded
    }

    fn ack_occlusion(&self, handled: bool) {
        self.painted.ack_occlusion(handled);
    }
}

impl WindowSurface {
    pub(crate) fn toplevel(&self) -> &XdgToplevel {
        &self.toplevel
    }

    pub(crate) fn output(&self) -> Option<wayland_client::protocol::wl_output::WlOutput> {
        self.painted.output()
    }

    pub(crate) fn new(
        display: &Display,
        options: &WindowOptions,
        least: (u32, u32),
        most: (u32, u32),
        parent_toplevel: Option<&XdgToplevel>,
    ) -> Self {
        let mut painted = Painted::new(display);
        let shared = display.shared();
        let handle = &shared.handle;
        let xdg = shared.globals.wm_base.get_xdg_surface(
            &painted.surface,
            handle,
            Arc::clone(&painted.told),
        );
        let toplevel = xdg.get_toplevel(handle, Arc::clone(&painted.told));
        toplevel.set_title(options.title.clone());
        toplevel.set_app_id(options.app_id.clone());
        if let Some(parent) = parent_toplevel {
            toplevel.set_parent(Some(parent));
        }
        let pixels = |length: u32| i32::try_from(length).unwrap_or(i32::MAX);
        toplevel.set_min_size(pixels(least.0), pixels(least.1));
        toplevel.set_max_size(pixels(most.0), pixels(most.1));
        if options.maximized && !is_fixed_limits(options.resizable, least, most) {
            toplevel.set_maximized();
        }
        let heard = shared.heard.borrow();
        let imported =
            options
                .parent
                .as_ref()
                .zip(heard.importer.as_ref())
                .map(|(parent, importer)| {
                    let imported =
                        importer.import_toplevel(parent.clone(), handle, Arc::clone(&painted.told));
                    imported.set_parent_of(&painted.surface);
                    imported
                });
        let dialog = heard
            .dialogs
            .as_ref()
            .filter(|_| options.modal)
            .map(|dialogs| {
                let dialog = dialogs.get_xdg_dialog(&toplevel, handle, ());
                dialog.set_modal();
                dialog
            });
        if let (Some(tags), Some(tag)) = (
            heard.toplevel_tags.as_ref(),
            options.tag.as_deref().filter(|tag| !tag.is_empty()),
        ) {
            tags.set_toplevel_tag(&toplevel, tag.to_owned());
        }
        let app_menu = heard
            .app_menus
            .as_ref()
            .map(|manager| manager.get_menu(&toplevel, handle, Arc::clone(&painted.told)));
        drop(heard);
        painted.paint();
        painted.told().compositor_constrained = toplevel.version() >= 7;
        painted.round(options.corners);
        painted.surface.commit();
        display.flush();
        Self {
            toplevel,
            xdg,
            dialog,
            imported,
            app_menu,
            app_menu_wire: RefCell::new(AppMenuWire::default()),
            inhibitor: RefCell::default(),
            pointer_lock: RefCell::default(),
            painted,
            corners: Cell::new(options.corners),
            least: Cell::new(least),
            most: Cell::new(most),
            resizable: Cell::new(options.resizable),
            content: Cell::default(),
            geometry: Cell::default(),
            opaque_region: RefCell::default(),
            cursor: RefCell::default(),
            on_frame: RefCell::default(),
        }
    }

    #[cfg_attr(
        not(feature = "own-drawing"),
        expect(clippy::unused_self, reason = "uses self when own-drawing is enabled")
    )]
    pub(crate) fn frame_room(&self) -> u32 {
        #[cfg(feature = "own-drawing")]
        {
            let own = matches!(self.painted.canvas, Some(Canvas::Own(_)));
            let told = self.painted.told();
            let state = told.window.unwrap_or_default();
            if own && !told.tiled && !state.maximized && !state.fullscreen {
                FRAME_ROOM
            } else {
                0
            }
        }
        #[cfg(not(feature = "own-drawing"))]
        {
            0
        }
    }

    #[cfg(feature = "own-drawing")]
    fn frame(&self) -> Option<Frame> {
        let room = self.frame_room();
        (room > 0).then(|| Frame {
            room,
            radius: match self.corners.get() {
                0 => meridian_style::WINDOW_RADIUS,
                corners => corners as f32,
            },
            active: self.state().active,
            dark: match &self.painted.canvas {
                Some(Canvas::Own(canvas)) => canvas.dark(),
                _ => false,
            },
        })
    }

    #[cfg_attr(
        not(feature = "own-drawing"),
        expect(clippy::unused_self, reason = "uses self when own-drawing is enabled")
    )]
    fn corner_reach(&self) -> f32 {
        #[cfg(feature = "own-drawing")]
        {
            let radius = self
                .frame()
                .zip(match &self.painted.canvas {
                    Some(Canvas::Own(canvas)) => Some(canvas.corner_scale()),
                    _ => None,
                })
                .map_or(0.0, |(frame, scale)| frame.radius * scale);
            CORNER_REACH.max(radius)
        }
        #[cfg(not(feature = "own-drawing"))]
        {
            CORNER_REACH
        }
    }

    fn is_fixed_size(&self) -> bool {
        is_fixed_limits(self.resizable.get(), self.least.get(), self.most.get())
    }

    fn edge_at(&self, (x, y): (f32, f32)) -> Option<xdg_toplevel::ResizeEdge> {
        use xdg_toplevel::ResizeEdge;
        if self.is_fixed_size() {
            return None;
        }
        let room = self.frame_room() as f32;
        if room == 0.0 {
            return None;
        }
        let least = self.least.get();
        let most = self.most.get();
        let fixed_x = most.0 > 0 && least.0 == most.0;
        let fixed_y = most.1 > 0 && least.1 == most.1;
        let (width, height) = self.content.get();
        let (width, height) = (width as f32, height as f32);
        let (x, y) = (x - room, y - room);
        let (left, right, top, bottom) = (
            !fixed_x && x < 0.0,
            !fixed_x && x >= width,
            !fixed_y && y < 0.0,
            !fixed_y && y >= height,
        );
        let reach = self.corner_reach();
        let near = |at: f32, length: f32| (at < reach, at >= length - reach);
        let ((near_left, near_right), (near_top, near_bottom)) = (near(x, width), near(y, height));
        Some(
            if (top && near_left && !fixed_x) || (left && near_top && !fixed_y) {
                ResizeEdge::TopLeft
            } else if (top && near_right && !fixed_x) || (right && near_top && !fixed_y) {
                ResizeEdge::TopRight
            } else if (bottom && near_left && !fixed_x) || (left && near_bottom && !fixed_y) {
                ResizeEdge::BottomLeft
            } else if (bottom && near_right && !fixed_x) || (right && near_bottom && !fixed_y) {
                ResizeEdge::BottomRight
            } else if top {
                ResizeEdge::Top
            } else if bottom {
                ResizeEdge::Bottom
            } else if left {
                ResizeEdge::Left
            } else if right {
                ResizeEdge::Right
            } else {
                return None;
            },
        )
    }

    pub(crate) fn keep_shortcuts(&self, keep: bool) {
        let mut inhibitor = self.inhibitor.borrow_mut();
        if keep == inhibitor.is_some() {
            return;
        }
        if let Some(inhibitor) = inhibitor.take() {
            inhibitor.destroy();
            let mut told = self.painted.told();
            told.keeps_shortcuts = false;
            told.shortcuts_taken_back = None;
            return;
        }
        let shared = self.painted.display.shared();
        let made = shared
            .heard
            .borrow()
            .shortcuts_inhibit
            .clone()
            .zip(self.painted.display.seat())
            .map(|(manager, seat)| {
                manager.inhibit_shortcuts(
                    &self.painted.surface,
                    &seat,
                    &shared.handle,
                    Arc::clone(&self.painted.told),
                )
            });
        *inhibitor = made;
    }

    pub(crate) fn take_shortcuts_taken_back(&self) -> Option<Modifiers> {
        self.painted.told().shortcuts_taken_back.take()
    }

    pub(crate) fn lock_pointer(&self) {
        let mut slot = self.pointer_lock.borrow_mut();
        if slot.as_ref().is_some_and(|lock| !lock.is_released()) {
            return;
        }
        *slot = crate::seat::PointerLock::request(&self.painted.display, &self.painted.surface);
    }

    pub(crate) fn unlock_pointer(&self) -> bool {
        self.pointer_lock
            .borrow_mut()
            .take()
            .is_some_and(|lock| lock.unlock(&self.painted.display))
    }

    pub(crate) fn configured(&self) -> Option<(u32, u32)> {
        self.painted.told().size
    }

    pub(crate) fn configure_serial(&self) -> Option<u32> {
        self.painted.told().configure_serial
    }

    pub(crate) fn state(&self) -> WindowState {
        let mut state = self.painted.told().window.unwrap_or_default();
        if self.is_fixed_size() {
            state.no_maximize = true;
        }
        state
    }

    pub(crate) fn bounds(&self) -> Option<(u32, u32)> {
        self.painted.told().bounds
    }

    pub(crate) fn layout_tiled(&self) -> bool {
        self.painted.told().layout_tiled
    }

    #[cfg_attr(
        not(feature = "own-drawing"),
        expect(
            clippy::unused_self,
            reason = "inspects self when own-drawing is enabled"
        )
    )]
    pub(crate) fn blurs_behind_window(&self) -> bool {
        #[cfg(feature = "own-drawing")]
        if let Some(Canvas::Own(canvas)) = &self.painted.canvas {
            return canvas.blurs_behind_window();
        }
        true
    }

    pub(crate) fn layout_constrained(&self) -> bool {
        let told = self.painted.told();
        let state = told.window.unwrap_or_default();
        state.maximized || state.fullscreen || told.layout_tiled
    }

    pub(crate) fn allows_programmatic_resize(&self) -> bool {
        !self.layout_constrained() && !self.painted.told().resizing
    }

    pub(crate) fn mark_uncommitted(&self) {
        self.painted.told().uncommitted = true;
    }

    pub(crate) fn take_close_asked(&self) -> bool {
        let mut told = self.painted.told();
        std::mem::take(&mut told.close_asked) | std::mem::take(&mut told.orphaned)
    }

    pub(crate) fn reconfigure(
        &self,
        was: &WindowOptions,
        now: &WindowOptions,
        least: (u32, u32),
        most: (u32, u32),
    ) {
        if was.title != now.title {
            self.toplevel.set_title(now.title.clone());
        }
        let mut commit = false;
        if was.corners != now.corners {
            self.painted.round(now.corners);
            self.corners.set(now.corners);
            commit = true;
        }
        if self.resizable.replace(now.resizable) != now.resizable {
            commit = true;
        }
        self.set_limits(least, most);
        if commit {
            self.painted.told().uncommitted = true;
        }
    }

    pub(crate) fn set_limits(&self, least: (u32, u32), most: (u32, u32)) {
        let min_changed = self.least.replace(least) != least;
        let max_changed = self.most.replace(most) != most;
        if !min_changed && !max_changed {
            return;
        }
        let pixels = |length: u32| i32::try_from(length).unwrap_or(i32::MAX);
        if min_changed {
            self.toplevel.set_min_size(pixels(least.0), pixels(least.1));
        }
        if max_changed {
            self.toplevel.set_max_size(pixels(most.0), pixels(most.1));
        }
        self.painted.told().uncommitted = true;
    }

    pub(crate) fn set_geometry(&self, size: (u32, u32)) {
        self.content.set(size);
        let pixels = |length: u32| i32::try_from(length).unwrap_or(i32::MAX);
        let room = pixels(self.frame_room());
        let geometry = (room, room, pixels(size.0), pixels(size.1));
        if self.geometry.replace(Some(geometry)) != Some(geometry) {
            self.xdg
                .set_window_geometry(geometry.0, geometry.1, geometry.2, geometry.3);
        }
    }

    pub(crate) fn start_move(&self, seat: &WlSeat, serial: u32) {
        self.toplevel._move(seat, serial);
    }

    pub(crate) fn toggle_maximized(&self) {
        let state = self.state();
        if state.maximized {
            self.toplevel.unset_maximized();
        } else if !state.no_maximize {
            self.toplevel.set_maximized();
        }
    }

    pub(crate) fn set_fullscreen(&self, fullscreen: bool) {
        if fullscreen {
            self.toplevel.set_fullscreen(None);
        } else {
            self.toplevel.unset_fullscreen();
        }
    }

    pub(crate) fn minimize(&self) {
        self.toplevel.set_minimized();
    }

    pub(crate) fn show_menu(&self, seat: &WlSeat, serial: u32, at: (f32, f32)) {
        self.toplevel
            .show_window_menu(seat, serial, at.0.round() as i32, at.1.round() as i32);
    }

    pub(crate) fn app_menu_active(&self) -> Option<bool> {
        self.painted.told().app_menu_active
    }

    pub(crate) fn take_app_menu_activations(&self) -> Vec<u32> {
        std::mem::take(&mut self.painted.told().app_menu_activations)
    }

    pub(crate) fn sync_app_menu_snapshot(&self, encoded: Option<&[u8]>) {
        let Some(menu) = &self.app_menu else {
            return;
        };
        let mut wire = self.app_menu_wire.borrow_mut();
        let next = encoded.filter(|bytes| !bytes.is_empty());
        if wire.last_sent.as_deref() == next {
            return;
        }
        wire.revision = wire.revision.wrapping_add(1);
        let revision = wire.revision;
        if let Some(bytes) = next {
            let (chunks, last) = meridian_protocols::app_menu::snapshot::wire_chunks(bytes);
            for chunk in chunks {
                menu.snapshot_chunk(chunk.to_vec());
            }
            menu.set_snapshot(revision, last.to_vec());
            wire.last_sent = Some(bytes.to_vec());
        } else {
            menu.set_snapshot(revision, Vec::new());
            wire.last_sent = None;
        }
        drop(wire);
        self.painted.display.flush();
    }

    pub(crate) fn open_app_menu(&self, top_item_id: u32, serial: u32) {
        if let Some(menu) = &self.app_menu {
            menu.open_menu(top_item_id, serial);
            self.painted.display.flush();
        }
    }
}

impl Drop for WindowSurface {
    fn drop(&mut self) {
        if let Some(app_menu) = &self.app_menu {
            app_menu.destroy();
        }
        if let Some(dialog) = &self.dialog {
            dialog.destroy();
        }
        if let Some(imported) = &self.imported {
            imported.destroy();
        }
        if let Some(inhibitor) = self.inhibitor.take() {
            inhibitor.destroy();
        }
        drop(self.pointer_lock.borrow_mut().take());
        self.toplevel.destroy();
        self.xdg.destroy();
    }
}

fn is_fixed_limits(resizable: bool, least: (u32, u32), most: (u32, u32)) -> bool {
    !resizable || (most.0 > 0 && most.1 > 0 && least == most)
}

fn edge_cursor(edge: xdg_toplevel::ResizeEdge) -> Cursor {
    use xdg_toplevel::ResizeEdge;
    match edge {
        ResizeEdge::Top => Cursor::NorthResize,
        ResizeEdge::TopRight => Cursor::NorthEastResize,
        ResizeEdge::Right => Cursor::EastResize,
        ResizeEdge::BottomRight => Cursor::SouthEastResize,
        ResizeEdge::Bottom => Cursor::SouthResize,
        ResizeEdge::BottomLeft => Cursor::SouthWestResize,
        ResizeEdge::Left => Cursor::WestResize,
        _ => Cursor::NorthWestResize,
    }
}

impl Dispatch<ZwpKeyboardShortcutsInhibitorV1, Shared> for Heard {
    fn event(
        heard: &mut Self,
        _: &ZwpKeyboardShortcutsInhibitorV1,
        event: zwp_keyboard_shortcuts_inhibitor_v1::Event,
        told: &Shared,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let mut told = told.lock().unwrap_or_else(PoisonError::into_inner);
        match event {
            zwp_keyboard_shortcuts_inhibitor_v1::Event::Active => told.keeps_shortcuts = true,
            zwp_keyboard_shortcuts_inhibitor_v1::Event::Inactive => {
                if std::mem::take(&mut told.keeps_shortcuts) {
                    told.shortcuts_taken_back = Some(heard.keys.modifiers());
                }
            }
            _ => return,
        }
        heard.changed = true;
    }
}

impl Dispatch<XdgToplevel, Shared> for Heard {
    fn event(
        heard: &mut Self,
        _: &XdgToplevel,
        event: xdg_toplevel::Event,
        told: &Shared,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let mut told = told.lock().unwrap_or_else(PoisonError::into_inner);
        match event {
            xdg_toplevel::Event::Configure {
                width,
                height,
                states,
            } => {
                let side = |side: i32| u32::try_from(side).unwrap_or(0);
                let prev_window = told.window.unwrap_or_default();
                let prev_resizing = told.resizing;
                let prev_size = told.size;
                let prev_layout_tiled = told.layout_tiled;
                let new_size = (side(width), side(height));
                told.size = Some(new_size);
                let mut state = WindowState {
                    no_maximize: told.no_maximize,
                    ..WindowState::default()
                };
                told.tiled = false;
                told.constrained = false;
                told.suspended = false;
                told.resizing = false;
                for named in states
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|&bytes| u32::from_ne_bytes(bytes))
                    .filter_map(|named| xdg_toplevel::State::try_from(named).ok())
                {
                    match named {
                        xdg_toplevel::State::Activated => state.active = true,
                        xdg_toplevel::State::Maximized => state.maximized = true,
                        xdg_toplevel::State::Fullscreen => state.fullscreen = true,
                        xdg_toplevel::State::Resizing => told.resizing = true,
                        xdg_toplevel::State::TiledLeft
                        | xdg_toplevel::State::TiledRight
                        | xdg_toplevel::State::TiledTop
                        | xdg_toplevel::State::TiledBottom => told.tiled = true,
                        xdg_toplevel::State::ConstrainedLeft
                        | xdg_toplevel::State::ConstrainedRight
                        | xdg_toplevel::State::ConstrainedTop
                        | xdg_toplevel::State::ConstrainedBottom => told.constrained = true,
                        xdg_toplevel::State::Suspended => {
                            told.suspended = true;
                            state.suspended = true;
                        }
                        _ => {}
                    }
                }
                if told.tiled && (new_size.0 == 0 || new_size.1 == 0) {
                    told.shadow_tiled = true;
                }
                told.layout_tiled = if told.compositor_constrained || told.constrained {
                    told.constrained && !state.maximized && !state.fullscreen
                } else {
                    classify_layout_tiled(ConfigureTransition {
                        tiled: told.tiled,
                        shadow_tiled: told.shadow_tiled,
                        prev_layout_tiled,
                        prev_window,
                        next_window: state,
                        prev_resizing,
                        next_resizing: told.resizing,
                        prev_size,
                        next_size: new_size,
                    })
                };
                state.tiled = told.layout_tiled;
                told.window = Some(state);
            }
            xdg_toplevel::Event::ConfigureBounds { width, height } => {
                let side = |side: i32| u32::try_from(side).unwrap_or(0);
                let bounds = (side(width), side(height));
                told.bounds = (bounds.0 > 0 || bounds.1 > 0).then_some(bounds);
            }
            xdg_toplevel::Event::WmCapabilities { capabilities } => {
                let maximize = u32::from(xdg_toplevel::WmCapabilities::Maximize);
                let no_maximize = !capabilities
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|&bytes| u32::from_ne_bytes(bytes) == maximize);
                told.no_maximize = no_maximize;
                if let Some(window) = &mut told.window {
                    window.no_maximize = no_maximize;
                }
            }
            xdg_toplevel::Event::Close => told.close_asked = true,
            _ => return,
        }
        heard.changed = true;
    }
}

impl Dispatch<MeridianAppMenuV1, Shared> for Heard {
    fn event(
        heard: &mut Self,
        _: &MeridianAppMenuV1,
        event: meridian_app_menu_v1::Event,
        told: &Shared,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let mut told = told.lock().unwrap_or_else(PoisonError::into_inner);
        match event {
            meridian_app_menu_v1::Event::Active { active } => {
                told.app_menu_active = Some(active != 0);
            }
            meridian_app_menu_v1::Event::Activate { item_id, .. } => {
                told.app_menu_activations.push(item_id);
            }
            _ => return,
        }
        heard.changed = true;
    }
}

impl Dispatch<ZxdgImportedV2, Shared> for Heard {
    fn event(
        heard: &mut Self,
        _: &ZxdgImportedV2,
        event: zxdg_imported_v2::Event,
        told: &Shared,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zxdg_imported_v2::Event::Destroyed = event {
            told.lock().unwrap_or_else(PoisonError::into_inner).orphaned = true;
            heard.changed = true;
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ConfigureTransition {
    pub(crate) tiled: bool,
    pub(crate) shadow_tiled: bool,
    pub(crate) prev_layout_tiled: bool,
    pub(crate) prev_window: WindowState,
    pub(crate) next_window: WindowState,
    pub(crate) prev_resizing: bool,
    pub(crate) next_resizing: bool,
    pub(crate) prev_size: Option<(u32, u32)>,
    pub(crate) next_size: (u32, u32),
}

pub(crate) fn classify_layout_tiled(transition: ConfigureTransition) -> bool {
    if !transition.tiled {
        return false;
    }
    if !transition.shadow_tiled {
        return true;
    }
    if transition.next_size.0 == 0 || transition.next_size.1 == 0 {
        return false;
    }
    if transition.next_window.maximized
        || transition.next_window.fullscreen
        || transition.prev_window.maximized
        || transition.prev_window.fullscreen
    {
        return false;
    }
    if transition.prev_resizing
        || transition.next_resizing
        || transition.prev_size == Some(transition.next_size)
    {
        return transition.prev_layout_tiled;
    }
    true
}

#[cfg(test)]
impl WindowSurface {
    pub(crate) fn set_suspended(told: &super::Shared, suspended: bool) {
        told.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .suspended = suspended;
    }
}

#[cfg(test)]
pub(crate) mod tests;
