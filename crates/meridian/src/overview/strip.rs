use std::{
    hash::{DefaultHasher, Hash, Hasher},
    time::Instant,
};

use meridian_vulkan::Texture;

use crate::{
    animation::{Kind, Motion},
    geometry::{Logical, Point, Rectangle},
    outputs::Output,
    render::stream::{CHIP_ROOM, close_button as stream_close_button},
    scene::Id,
    shell::output_area,
    state::{Shell, State},
    stream_workspaces::Streams,
    window::{Window, WindowId, center},
    workspaces::{WorkspaceId, Workspaces},
};

use super::{
    Overview, Place,
    drag::CARRY_WAIT,
    effect::Channel,
    layout::{self, CARD_RADIUS, placed_pose, spread_centered, stage, stream_frame, strip},
    row::View,
};

/// A workspace in the strip, as an output shows it.
#[derive(Debug)]
pub struct WorkspaceThumbnail {
    pub output: Output,
    pub workspace: WorkspaceId,
    pub frame: Rectangle<f64, Logical>,
    pub texture: Option<Texture>,
    /// New with each picture, for the output to see it changed.
    pub element: Id,
    pub ring: Id,
    pub ring_rim: Id,
    /// The dot of a workspace with a window wanting attention.
    pub mark: Id,
    pub(super) drawn: Option<u64>,
}

impl WorkspaceThumbnail {
    #[cfg(test)]
    pub(crate) fn for_test(output: Output, workspace: WorkspaceId) -> Self {
        Self {
            output,
            workspace,
            frame: Rectangle::new((0.0, 0.0).into(), (80.0, 60.0).into()),
            texture: None,
            element: Id::new(),
            ring: Id::new(),
            ring_rim: Id::new(),
            mark: Id::new(),
            drawn: None,
        }
    }

    pub(crate) fn picture_of(
        &self,
        frame: Rectangle<i32, Logical>,
    ) -> Option<Rectangle<f64, Logical>> {
        let area = output_area(&self.output);
        frame.overlaps(area).then(|| {
            let scale = self.frame.size.w / f64::from(area.size.w.max(1));
            Rectangle::new(
                self.frame.loc + (frame.loc - area.loc).to_f64().upscale(scale),
                frame.size.to_f64().upscale(scale),
            )
        })
    }
}

impl Overview {
    /// Shifted stream stage rectangle for `workspace` at `now`.
    pub(super) fn stream_rect(
        &self,
        workspace: WorkspaceId,
        now: Instant,
    ) -> Option<Rectangle<f64, Logical>> {
        self.views
            .iter()
            .find_map(|view| view.stream_rect(workspace, now))
    }

    /// Shifted stream stage rectangle on `output` for `workspace` at `now`.
    pub(super) fn stream_rect_on(
        &self,
        output: &Output,
        workspace: WorkspaceId,
        now: Instant,
    ) -> Option<Rectangle<f64, Logical>> {
        self.views
            .iter()
            .find(|view| view.output == *output)
            .and_then(|view| view.stream_rect(workspace, now))
    }

    /// How round stream windows are at `now`: square on the desktop, and as
    /// round as they get once open, or at once with reduced motion.
    pub fn card_radius(&self, now: Instant) -> f64 {
        if self.reduced {
            CARD_RADIUS
        } else {
            CARD_RADIUS * self.progress(now)
        }
    }

    /// Corner radius of a workspace thumbnail in the top strip.
    pub fn picture_radius(thumbnail: &WorkspaceThumbnail) -> f64 {
        (thumbnail.frame.size.h * 0.14).round().clamp(4.0, 12.0)
    }

    pub(super) fn workspace_shown(&self, workspace: WorkspaceId, now: Instant) -> bool {
        self.views.iter().any(|view| view.shows(workspace, now))
    }

    /// Drops cached GPU thumbnails so they are redrawn on a recreated device.
    pub fn drop_gpu_caches(&mut self) {
        for thumbnail in &mut self.strip {
            thumbnail.texture = None;
            thumbnail.drawn = None;
        }
    }

    pub(super) fn stream_close_at(
        &self,
        streams: &Streams,
        point: Point<f64, Logical>,
    ) -> Option<WorkspaceId> {
        self.strip
            .iter()
            .filter(|thumbnail| streams.of_workspace(thumbnail.workspace).is_some())
            .find(|thumbnail| stream_close_button(thumbnail.frame).contains(point))
            .map(|thumbnail| thumbnail.workspace)
    }

    pub(super) fn workspace_at(&self, point: Point<f64, Logical>) -> Option<WorkspaceId> {
        self.strip
            .iter()
            .find(|thumbnail| thumbnail.frame.contains(point))
            .map(|thumbnail| thumbnail.workspace)
    }

    pub(super) fn pictured_at(
        &self,
        windows: &[Window],
        workspaces: &Workspaces,
        point: Point<f64, Logical>,
    ) -> Option<(WindowId, WorkspaceId, Rectangle<f64, Logical>)> {
        let thumbnail = self
            .strip
            .iter()
            .find(|thumbnail| thumbnail.frame.contains(point))?;
        if workspaces.is_stream(thumbnail.workspace) {
            return None;
        }
        windows
            .iter()
            .rev()
            .filter(|window| workspaces.holds(window, thumbnail.workspace) && window.shown())
            .find_map(|window| {
                let pictured = thumbnail.picture_of(window.frame())?;
                pictured
                    .contains(point)
                    .then_some((window.id, thumbnail.workspace, pictured))
            })
    }
}

impl State {
    pub(super) fn stream_closer_follows(&mut self, point: Point<f64, Logical>) {
        let streams = &self.shell.streams;
        let Some(overview) = self.shell.overview.as_mut() else {
            return;
        };
        let over = overview
            .strip
            .iter()
            .filter(|thumbnail| streams.of_workspace(thumbnail.workspace).is_some())
            .find(|thumbnail| {
                thumbnail.frame.contains(point)
                    || stream_close_button(thumbnail.frame).contains(point)
            })
            .map(|thumbnail| thumbnail.workspace);
        if std::mem::replace(&mut overview.stream_closer, over) != over {
            self.queue_frame();
        }
    }

    pub(crate) fn draw_overview(&mut self) {
        let now = Instant::now();
        let due = self.shell.overview.as_ref().and_then(|overview| {
            let (workspace, since) = overview.waiting?;
            (!overview.is_stream(workspace) && now.duration_since(since) >= CARRY_WAIT)
                .then_some(workspace)
        });
        if let Some(workspace) =
            due.filter(|&workspace| !self.shell.workspaces.is_stream(workspace))
        {
            self.start_riding(workspace, now);
            self.overview_workspace(workspace);
        }
        self.ride(now);
        self.back_from_closing(now);
        if let Some(overview) = self.shell.overview.as_mut()
            && overview.landing(now).is_none()
        {
            overview.landing = None;
        }
        // What is under the pointer is found again as windows move under it
        // without it moving.
        if !self.pointer.pointer_away
            && self
                .shell
                .overview
                .as_ref()
                .is_some_and(|overview| overview.pressed.is_none())
        {
            self.overview_hover(self.shell.pointer);
        }
        let Some(mut overview) = self.shell.overview.take_if(|overview| overview.active) else {
            return;
        };
        overview
            .flights
            .retain(|flight| flight.carried || !flight.motion.done(now));
        let flying = overview.flying();
        self.lay_out_strip(&mut overview);
        let icons = self.backend.gpu().assets.theme_icons.taken();
        for thumbnail in &mut overview.strip {
            let stamp = workspace_stamp(&self.shell, thumbnail, &flying, icons);
            if thumbnail.drawn == Some(stamp) {
                continue;
            }
            let scale = thumbnail.output.current_scale();
            let size = thumbnail.frame.size.to_physical(scale).to_i32_round();
            let output = thumbnail.output.clone();
            if self.backend.gpu_mut().draw_workspace_texture(
                &mut self.shell,
                &output,
                thumbnail.workspace,
                &flying,
                size,
                &mut thumbnail.texture,
            ) {
                thumbnail.drawn = Some(stamp);
                thumbnail.element = Id::new();
            }
        }
        self.shell.overview = Some(overview);
    }

    pub(super) fn lay_out_strip(&self, overview: &mut Overview) {
        let mut old = std::mem::take(&mut overview.strip);
        for output in &self.shell.outputs {
            let Some(row) = self.shell.workspaces.row(&output.name()) else {
                continue;
            };
            let ids = row.ids();
            if ids.len() < 2 {
                continue;
            }
            let frames = strip(
                self.shell.overview_clear_area(output),
                output_area(output).size,
                ids.len(),
                row.ordinary(),
            );
            for (&workspace, frame) in ids.iter().zip(frames) {
                let kept = old.iter().position(|thumbnail| {
                    thumbnail.output == *output && thumbnail.workspace == workspace
                });
                overview.strip.push(match kept {
                    Some(index) => WorkspaceThumbnail {
                        frame,
                        ..old.swap_remove(index)
                    },
                    None => WorkspaceThumbnail {
                        output: output.clone(),
                        workspace,
                        frame,
                        texture: None,
                        element: Id::new(),
                        ring: Id::new(),
                        ring_rim: Id::new(),
                        mark: Id::new(),
                        drawn: None,
                    },
                });
            }
        }
        let settled = overview.progress(Instant::now());
        let now = Instant::now();
        overview
            .strip_channels
            .resize(overview.strip.len(), Channel::at(settled, now));
    }

    pub(super) fn stage_of(&self, output: &Output, strip: bool) -> Rectangle<f64, Logical> {
        stage(
            self.shell.overview_clear_area(output),
            strip,
            self.card_bottom_room(output),
        )
    }

    // Room kept below bottom-row overview cards inside the dock-clear area so
    // hover lift, hovered title pills, and remote stream chips clear the dock
    // and bottom screen edge.
    fn card_bottom_room(&self, output: &Output) -> f64 {
        let base = f64::from(layout::MARGIN).max(layout::BOTTOM_CLEARANCE);
        let streamed = self
            .shell
            .workspaces
            .row(&output.name())
            .is_some_and(|row| row.ordinary() < row.ids().len());
        if streamed { base.max(CHIP_ROOM) } else { base }
    }

    pub(crate) fn dock_reach_request(&mut self, reach: i32) -> crate::control::Response {
        if self.shell.dock_reach != reach {
            self.shell.dock_reach = reach;
            if self.overview_active() {
                self.lay_out_overview();
            }
        }
        crate::control::Response::Done
    }

    fn lay_out_card(
        &self,
        workspace: WorkspaceId,
        windows: Vec<(WindowId, Rectangle<i32, Logical>)>,
        stage_rect: Rectangle<f64, Logical>,
        stream_rect: Rectangle<f64, Logical>,
        hero: Option<WindowId>,
    ) -> (Vec<Spread>, Vec<Spread>) {
        if self.shell.streams.of_workspace(workspace).is_none() {
            return self.spread_over(windows, stage_rect.to_i32_round(), hero);
        }
        let card = stream_rect.to_i32_round();
        let placed = windows.into_iter().map(|(id, _)| (id, card, 0)).collect();
        (placed, Vec::new())
    }

    fn spread_over(
        &self,
        windows: Vec<(WindowId, Rectangle<i32, Logical>)>,
        area: Rectangle<i32, Logical>,
        hero: Option<WindowId>,
    ) -> (Vec<Spread>, Vec<Spread>) {
        let (dialogs, mut base): (Vec<_>, Vec<_>) = windows
            .into_iter()
            .partition(|&(id, _)| self.attached_to(id).is_some());
        let all_ids: Vec<WindowId> = base.iter().chain(&dialogs).map(|&(id, _)| id).collect();
        let mut attached = Vec::new();
        for entry in dialogs {
            let mut ancestor = self.attached_to(entry.0);
            let mut has_base = false;
            for _ in 0..all_ids.len() {
                let Some(parent) = ancestor else {
                    break;
                };
                if base.iter().any(|&(id, _)| id == parent) {
                    has_base = true;
                    break;
                }
                if !all_ids.contains(&parent) {
                    break;
                }
                ancestor = self.attached_to(parent);
            }
            if has_base {
                attached.push(entry);
            } else {
                base.push(entry);
            }
        }
        let placed = spread_centered(&base, hero, area);
        let mut over_parents: Vec<Spread> = Vec::with_capacity(attached.len());
        let mut remaining = attached;
        while !remaining.is_empty() {
            let before = remaining.len();
            let mut next = Vec::new();
            for (id, dialog) in remaining {
                let parent_placed = self.attached_to(id).and_then(|parent| {
                    let (_, rect, row) = placed
                        .iter()
                        .chain(&over_parents)
                        .find(|(placed_id, ..)| *placed_id == parent)?;
                    let real = self.shell.window(parent)?.frame();
                    Some((over_placed_parent(dialog, real, *rect), *row))
                });
                if let Some((rect, row)) = parent_placed {
                    over_parents.push((id, rect, row));
                } else {
                    next.push((id, dialog));
                }
            }
            if next.len() == before {
                break;
            }
            remaining = next;
        }
        (placed, over_parents)
    }

    fn windows_in_card(
        &self,
        workspace: WorkspaceId,
        shown: bool,
        area: Rectangle<i32, Logical>,
    ) -> Vec<(WindowId, Rectangle<i32, Logical>)> {
        let stream = self.shell.workspaces.is_stream(workspace);
        self.shell
            .windows
            .iter()
            .filter(|window| {
                if window.sticky {
                    !stream
                        && shown
                        && window.shown()
                        && self.shell.workspaces.holds(window, workspace)
                        && area.to_f64().contains(center(window.frame()))
                } else {
                    window.workspace == workspace && window.shown()
                }
            })
            .map(|window| (window.id, window.frame()))
            .collect()
    }

    pub(super) fn lay_out_overview(&mut self) {
        let now = Instant::now();
        let speed = self.spread_speed();
        let hero = match self.shell.overview.as_ref() {
            Some(overview) => overview.hero,
            None => return,
        };
        let (mut laid, mut views) = self.collect_output_places(hero);
        self.inherit_modal_timing(&mut laid);
        let Some(mut overview) = self.shell.overview.take() else {
            return;
        };
        follow_overview_views(&mut overview, &mut views, now, speed);
        overview.views = views;
        self.lay_out_strip(&mut overview);
        let old = std::mem::take(&mut overview.places);
        build_overview_places(&mut overview, &self.shell.windows, laid, &old, now, speed);
        overview.laid = true;
        self.shell.overview = Some(overview);
    }

    fn collect_workspace_places(
        &self,
        (workspace, shown, view): (WorkspaceId, bool, usize),
        (area, stage_rect, stream_rect): (
            Rectangle<i32, Logical>,
            Rectangle<f64, Logical>,
            Rectangle<f64, Logical>,
        ),
        hero: Option<WindowId>,
        laid: &mut Vec<LaidEntry>,
    ) {
        let windows = self.windows_in_card(workspace, shown, area);
        let z_order: Vec<WindowId> = windows.iter().map(|&(id, _)| id).collect();
        let ws_hero = hero
            .filter(|id| z_order.contains(id))
            .or_else(|| z_order.last().copied());
        let first = laid.len();
        let (placed, over_parents) =
            self.lay_out_card(workspace, windows, stage_rect, stream_rect, ws_hero);
        let group = first..first + placed.len();
        let z_max = z_order.len().saturating_sub(1);
        for (id, frame, row) in placed.into_iter().chain(over_parents) {
            let z_idx = z_order
                .iter()
                .position(|&win_id| win_id == id)
                .unwrap_or(z_max);
            let z_norm = if z_max == 0 {
                1.0
            } else {
                z_idx as f64 / z_max as f64
            };
            laid.push(LaidEntry {
                id,
                frame,
                group: group.clone(),
                row,
                workspace,
                view,
                z_norm,
                is_hero: ws_hero == Some(id),
                timing_center: center(frame),
            });
        }
    }

    fn collect_output_places(&self, hero: Option<WindowId>) -> (Vec<LaidEntry>, Vec<View>) {
        let mut laid = Vec::new();
        let mut views = Vec::new();
        for output in &self.shell.outputs {
            let Some(row) = self.shell.workspaces.row(&output.name()) else {
                continue;
            };
            let area = output_area(output);
            let stage_rect = self.stage_of(output, row.ids().len() > 1);
            let stream_rect = stream_frame(stage_rect, area.size);
            let view = views.len();
            for &workspace in row.ids() {
                self.collect_workspace_places(
                    (workspace, workspace == row.active(), view),
                    (area, stage_rect, stream_rect),
                    hero,
                    &mut laid,
                );
            }
            views.push(View::new(
                output.clone(),
                row.ids().to_vec(),
                row.ordinary(),
                row.active(),
                stage_rect,
                stream_rect,
            ));
        }
        (laid, views)
    }

    fn inherit_modal_timing(&self, laid: &mut [LaidEntry]) {
        // Attached modal dialogs inherit their root parent's timing and hero status
        // so dialogs ride locked over their parent throughout staggered or arc transitions.
        let snapshot: Vec<(WindowId, f64, bool, Point<f64, Logical>)> = laid
            .iter()
            .map(|entry| (entry.id, entry.z_norm, entry.is_hero, entry.timing_center))
            .collect();
        for entry in laid {
            let mut ancestor = self.attached_to(entry.id);
            let mut root = None;
            for _ in 0..snapshot.len() {
                let Some(parent) = ancestor else {
                    break;
                };
                if snapshot.iter().any(|&(id, ..)| id == parent) {
                    root = Some(parent);
                }
                ancestor = self.attached_to(parent);
            }
            if let Some(root_id) = root
                && let Some(&(_, z_norm, is_hero, timing_center)) =
                    snapshot.iter().find(|&&(id, ..)| id == root_id)
            {
                entry.z_norm = z_norm;
                entry.is_hero = is_hero;
                entry.timing_center = timing_center;
            }
        }
    }
}

struct LaidEntry {
    id: WindowId,
    frame: Rectangle<i32, Logical>,
    group: std::ops::Range<usize>,
    row: usize,
    workspace: WorkspaceId,
    view: usize,
    z_norm: f64,
    is_hero: bool,
    timing_center: Point<f64, Logical>,
}

fn build_overview_places(
    overview: &mut Overview,
    windows: &[Window],
    laid: Vec<LaidEntry>,
    old: &[Place],
    now: Instant,
    speed: f64,
) {
    let settled = overview.progress(now);
    let effect = overview.effect;
    for entry in laid {
        let Some(window) = windows.iter().find(|window| window.id == entry.id) else {
            continue;
        };
        let rest = window.pose(now);
        let to = placed_pose(entry.frame.to_f64());
        let shown = overview.views[entry.view].active == entry.workspace;
        let prior = old.iter().find(|place| place.id == entry.id);
        let from = overview
            .flight_pose(entry.id, now, rest)
            .map(|mut pose| {
                pose.frame.loc.x -= overview.views[entry.view].shift(entry.workspace, now);
                pose
            })
            .or_else(|| prior.map(|place| place.motion.pose(now, rest)))
            .unwrap_or(if overview.laid && shown { rest } else { to });
        let to = if overview.dragged() == Some(entry.id) {
            from
        } else {
            to
        };
        let (enter, lift) = prior.map_or_else(
            || (Channel::at(settled, now), Channel::at(0.0, now)),
            |place| (place.enter, place.lift),
        );
        overview.places.push(Place {
            id: entry.id,
            frame: entry.frame,
            laid_from: window.frame().size,
            group: entry.group,
            row: entry.row,
            workspace: entry.workspace,
            view: entry.view,
            motion: Motion::new_styled(Kind::Spread, from, Some(to), effect, now, speed),
            z_norm: entry.z_norm,
            is_hero: entry.is_hero,
            timing_center: entry.timing_center,
            enter,
            lift,
        });
    }
}

type Spread = (WindowId, Rectangle<i32, Logical>, usize);

fn follow_overview_views(overview: &mut Overview, views: &mut [View], now: Instant, speed: f64) {
    for view in views {
        let Some(old) = overview.views.iter().find(|old| old.output == view.output) else {
            continue;
        };
        let shift = view.follows(old, now, speed);
        if let Some(riding) = overview
            .riding
            .as_mut()
            .filter(|riding| riding.output == view.output)
        {
            if view.index(riding.workspace).is_some() {
                riding.offset += shift;
            } else {
                overview.riding = None;
            }
        }
        if let Some(hold) = overview
            .hold
            .as_mut()
            .filter(|hold| hold.output == view.output)
        {
            hold.raw += shift;
            hold.start = old
                .at_place(hold.start)
                .and_then(|id| view.index(id))
                .unwrap_or_else(|| view.active_index());
        }
    }
}

fn over_placed_parent(
    dialog: Rectangle<i32, Logical>,
    parent: Rectangle<i32, Logical>,
    placed: Rectangle<i32, Logical>,
) -> Rectangle<i32, Logical> {
    let scale = f64::from(placed.size.w) / f64::from(parent.size.w.max(1));
    let offset = (dialog.loc - parent.loc).to_f64().upscale(scale);
    Rectangle::new(
        placed.loc + offset.to_i32_round(),
        dialog.size.to_f64().upscale(scale).to_i32_round(),
    )
}

fn hash_wallpaper_and_look(shell: &Shell, hasher: &mut DefaultHasher) {
    let wallpaper = &shell.wallpaper;
    for rgba in [wallpaper.look.primary, wallpaper.look.secondary] {
        rgba.map(f32::to_bits).hash(hasher);
    }
    std::mem::discriminant(&wallpaper.look.shading).hash(hasher);
    std::mem::discriminant(&wallpaper.look.placement).hash(hasher);
    wallpaper.uri.hash(hasher);
    wallpaper
        .picture
        .as_ref()
        .map(|picture| std::sync::Arc::as_ptr(picture) as usize)
        .hash(hasher);
    let look = &shell.desktop.look;
    (
        look.dark,
        look.accent,
        look.corner_scale.to_bits(),
        look.simple_corners,
        look.colored_window_buttons,
        look.surface_tint.to_bits(),
    )
        .hash(hasher);
    look.border
        .map(|border| {
            (
                border.width,
                border.colors.map(|pair| {
                    pair.map(|grad| {
                        (
                            grad.start.map(f32::to_bits),
                            grad.end.map(f32::to_bits),
                            grad.angle.to_bits(),
                        )
                    })
                }),
            )
        })
        .hash(hasher);
}

pub(super) fn workspace_stamp(
    shell: &Shell,
    thumbnail: &WorkspaceThumbnail,
    flying: &[WindowId],
    icons: u64,
) -> u64 {
    let mut hasher = DefaultHasher::new();
    let size = thumbnail.frame.size;
    let scale = thumbnail.output.current_scale();
    (size.w.to_bits(), size.h.to_bits(), scale.to_bits(), icons).hash(&mut hasher);
    hash_wallpaper_and_look(shell, &mut hasher);
    for window in shell.windows.iter().filter(|window| {
        shell.workspaces.holds(window, thumbnail.workspace)
            && window.shown()
            && !flying.contains(&window.id)
    }) {
        let at = window.frame();
        (window.id, window.commits, window.activated).hash(&mut hasher);
        (at.loc.x, at.loc.y, at.size.w, at.size.h).hash(&mut hasher);
    }
    hasher.finish()
}
