use std::{
    hash::{DefaultHasher, Hash, Hasher},
    time::Instant,
};

use meridian_vulkan::Texture;

use crate::{
    animation::{Kind, Motion},
    geometry::{Logical, Point, Rectangle},
    layers::usable_area,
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
    CardShown, Overview, Place,
    drag::CARRY_WAIT,
    layout::{self, CARD_RADIUS, card, inside, lay_out, placed_pose, strip},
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
    /// The cards of `output`'s row as they are drawn at `now`: the one in the
    /// middle grows out of the output as the overview opens, or only fades
    /// in, and the ones at its sides slide in.
    pub fn cards(&self, output: &Output, now: Instant) -> Vec<CardShown> {
        let mut cards = self.resting_cards(output, now);
        for card in &mut cards {
            let (frame, left) = self.lowered(card.workspace, card.frame, now);
            card.frame = frame;
            card.alpha *= left;
        }
        cards
    }

    pub(super) fn resting_cards(&self, output: &Output, now: Instant) -> Vec<CardShown> {
        self.views
            .iter()
            .find(|view| view.output == *output)
            .map(|view| view.cards(self.progress(now), self.reduced, now))
            .unwrap_or_default()
    }

    pub(super) fn resting_card(&self, workspace: WorkspaceId, now: Instant) -> Option<CardShown> {
        self.views
            .iter()
            .flat_map(|view| view.cards(self.progress(now), self.reduced, now))
            .find(|card| card.workspace == workspace)
    }

    /// How round the cards are at `now`: square on the desktop, and as round
    /// as they get once open, or at once with reduced motion.
    pub fn card_radius(&self, now: Instant) -> f64 {
        if self.reduced {
            CARD_RADIUS
        } else {
            CARD_RADIUS * self.progress(now)
        }
    }

    /// How round a picture in the strip is: as round as the card it stands
    /// for, at its size.
    pub fn picture_radius(&self, thumbnail: &WorkspaceThumbnail) -> f64 {
        self.views
            .iter()
            .find(|view| view.output == thumbnail.output)
            .map_or(0.0, |view| {
                CARD_RADIUS * thumbnail.frame.size.w / view.frame.size.w.max(1.0)
            })
    }

    pub(super) fn peek_at(&self, point: Point<f64, Logical>, now: Instant) -> Option<WorkspaceId> {
        let progress = self.progress(now);
        self.views.iter().find_map(|view| {
            let area = output_area(&view.output).to_f64();
            if !area.contains(point) {
                return None;
            }
            view.cards(progress, self.reduced, now)
                .into_iter()
                .find(|card| card.workspace != view.active && card.frame.contains(point))
                .map(|card| card.workspace)
        })
    }

    pub(super) fn card_shows(&self, workspace: WorkspaceId, now: Instant) -> bool {
        let progress = self.progress(now);
        self.views.iter().any(|view| {
            let area = output_area(&view.output).to_f64();
            view.cards(progress, self.reduced, now)
                .iter()
                .any(|card| card.workspace == workspace && card.frame.overlaps(area))
        })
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
        if !self.pointer_away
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
                usable_area(output),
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
    }

    fn card_of(&self, output: &Output, strip: bool) -> Rectangle<f64, Logical> {
        let size = output_area(output).size;
        card(
            usable_area(output),
            size,
            strip,
            self.card_bottom_room(output),
        )
    }

    /// How far the cards keep above the foot of `output`, past what layer
    /// surfaces exclude: a margin, and more where the dock's plate reaches
    /// higher, so that it stays outside the cards and a stream's chip under
    /// its card.
    fn card_bottom_room(&self, output: &Output) -> f64 {
        let margin = f64::from(layout::MARGIN);
        let there = crate::layers::map_of(output)
            .layers()
            .any(|layer| layer.namespace() == "dock");
        if self.shell.dock_reach <= 0 || !there || self.shell.overview_hides("dock") {
            return margin;
        }
        let streamed = (self.shell.workspaces.row(&output.name()))
            .is_some_and(|row| row.ordinary() < row.ids().len());
        let gap = if streamed {
            layout::CARD_GAP.max(CHIP_ROOM)
        } else {
            layout::CARD_GAP
        };
        let (area, usable) = (output_area(output), usable_area(output));
        let excluded = (area.loc.y + area.size.h) - (usable.loc.y + usable.size.h);
        margin.max(f64::from(self.shell.dock_reach - excluded) + gap)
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
        frame: Rectangle<f64, Logical>,
    ) -> (Vec<Spread>, Vec<Spread>) {
        if self.shell.streams.of_workspace(workspace).is_none() {
            return self.spread_over(windows, inside(frame));
        }
        let card = frame.to_i32_round();
        let placed = windows.into_iter().map(|(id, _)| (id, card, 0)).collect();
        (placed, Vec::new())
    }

    fn spread_over(
        &self,
        windows: Vec<(WindowId, Rectangle<i32, Logical>)>,
        area: Rectangle<i32, Logical>,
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
        let placed = lay_out(&base, area);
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
        let mut laid = Vec::new();
        let mut views = Vec::new();
        for output in &self.shell.outputs {
            let Some(row) = self.shell.workspaces.row(&output.name()) else {
                continue;
            };
            let area = output_area(output);
            let frame = self.card_of(output, row.ids().len() > 1);
            let view = views.len();
            for &workspace in row.ids() {
                let shown = workspace == row.active();
                let windows = self.windows_in_card(workspace, shown, area);
                let first = laid.len();
                let (placed, over_parents) = self.lay_out_card(workspace, windows, frame);
                let group = first..first + placed.len();
                laid.extend(
                    placed
                        .into_iter()
                        .chain(over_parents)
                        .map(|(id, frame, row)| (id, frame, group.clone(), row, workspace, view)),
                );
            }
            let ids = row.ids().to_vec();
            views.push(View::new(
                output.clone(),
                ids,
                row.ordinary(),
                row.active(),
                frame,
            ));
        }
        let Some(mut overview) = self.shell.overview.take() else {
            return;
        };
        follow_overview_views(&mut overview, &mut views, now, speed);
        overview.views = views;
        self.lay_out_strip(&mut overview);
        let old = std::mem::take(&mut overview.places);
        for (id, frame, group, row, workspace, view) in laid {
            let Some(window) = self.shell.windows.iter().find(|window| window.id == id) else {
                continue;
            };
            let rest = window.pose(now);
            let to = placed_pose(frame.to_f64());
            let shown = overview.views[view].active == workspace;
            // Windows there when it opens go from where they are as it
            // opens, not by a motion of their own; one let go is where it
            // was let go, in the card it goes to.
            let from = overview
                .flight_pose(id, now, rest)
                .map(|mut pose| {
                    pose.frame.loc.x -= overview.views[view].shift(
                        workspace,
                        overview.progress(now),
                        overview.reduced,
                        now,
                    );
                    pose
                })
                .or_else(|| {
                    old.iter()
                        .find(|place| place.id == id)
                        .map(|place| place.motion.pose(now, rest))
                })
                .unwrap_or(if overview.laid && shown { rest } else { to });
            // A window in the hand stays where the hand has it.
            let to = if overview.dragged() == Some(id) {
                from
            } else {
                to
            };
            overview.places.push(Place {
                id,
                frame,
                laid_from: window.frame().size,
                group,
                row,
                workspace,
                view,
                motion: Motion::new(Kind::Spread, from, Some(to), now, speed),
            });
        }
        overview.laid = true;
        self.shell.overview = Some(overview);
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
