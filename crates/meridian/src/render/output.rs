use std::time::Instant;

use meridian_vulkan::Renderer;

use super::{
    Assets, OutputElement, Painted, Painter, Place, cursor_for_output, layers::LayerParts,
    target::Target,
};
use crate::{
    animation::{MotionStyle, Pose},
    geometry::Rectangle,
    layers::Layer,
    outputs::Output,
    overview::Overview,
    scene::Id,
    shell::output_area,
    state::{Closing, Leaving, Shell},
    tiling::Snapping,
    window::{Window, WindowId},
    workspaces::SCRATCHPAD,
};

/// What an output shows, the cursor too when `cursor`.
#[expect(
    clippy::too_many_arguments,
    reason = "the renderer, the output, what it shows and what it is drawn in"
)]
pub fn output_elements(
    renderer: &mut Renderer,
    assets: &Assets,
    output: &Output,
    target: &Target,
    shell: &mut Shell,
    now: Instant,
    cursor: bool,
    blackout: Option<&[WindowId]>,
) -> Painted {
    let place = Place::of(output);
    assets.glyphs.prepare(shell.desktop.look.hinting);
    assets.theme_icons.prepare(&shell.desktop.look.icon_theme);
    renderer.simple_corners = shell.desktop.look.simple_corners;
    let mut painter = Painter::new(
        renderer,
        assets,
        (&shell.desktop.look, &shell.typesetter),
        target,
        place,
        now,
    );
    painter.corner_scale = shell.corner_scale(now);
    painter.live_corner_scale = shell.live_corner_scale(now);
    painter.blackout = blackout;
    painter.defer_glass_corners = true;
    painter.glass = shell.desktop.glass;
    painter.glass_apps_active_only = shell.desktop.glass_apps_active_only;
    painter.curtain(output, shell.curtain.as_ref());
    painter.idle_dim(output, shell.idle_dim.as_ref());
    let cursor_start = painter.elements.len();
    if cursor {
        let (image, at) = cursor_for_output(shell, output);
        painter.cursor_with(&shell.cursor, &image, at);
    }
    let cursor = cursor_start..painter.elements.len();
    painter.performance(
        output,
        shell.performance.panel.as_ref(),
        shell.desktop.glass,
    );
    painter.theme_fade(output, shell.theme_fade.as_ref());
    let shows_session = shell.stream_display.as_ref() == Some(output);
    let lock = shell
        .locked
        .as_ref()
        .filter(|locked| !(locked.monitors_only() && shows_session));
    if lock.is_some() {
        painter.keyboard_over_lock(output, shell);
    }
    if painter.lock(output, lock) {
        return Painted {
            wallpaper: painter.elements.len(),
            elements: painter.finished(),
            cursor,
        };
    }
    let mut under_glass = painter.paint_overlays(output, shell);
    let bounds = shell
        .outputs
        .iter()
        .map(output_area)
        .reduce(Rectangle::merge)
        .unwrap_or_default();
    let overview_clear = shell.overview_clear_area(output);
    let motion_style = shell.desktop.animations.effective_style();
    painter.paint_windows(
        output,
        SceneWindows {
            windows: &mut shell.windows,
            leaving: &shell.leaving,
            closing: &shell.closing,
            workspaces: &shell.workspaces,
            streams: &shell.streams,
            snapping: shell.snapping.as_ref(),
            overview: shell.overview.as_ref(),
            overview_clear,
            scratchpad_pane: &shell.scratchpad.pane,
            glass: shell.desktop.glass,
            motion_style,
        },
        &mut under_glass,
    );
    let wallpaper = painter.paint_backdrop_and_wallpaper(output, shell, bounds);
    let pending_lamps = std::mem::take(&mut painter.pending_lamps);
    let mut elements = painter.finished();
    resolve_lamp_backdrops(
        renderer,
        output,
        target,
        place,
        shell,
        now,
        pending_lamps,
        &mut elements,
    );
    Painted {
        elements,
        cursor,
        wallpaper,
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "resolves live screen-space blurred backdrops for warping lamp windows after painting the scene below"
)]
fn resolve_lamp_backdrops(
    renderer: &mut Renderer,
    output: &Output,
    target: &Target,
    place: Place,
    shell: &mut Shell,
    now: Instant,
    pending_lamps: Vec<super::PendingLamp>,
    elements: &mut [OutputElement],
) {
    if pending_lamps.is_empty() {
        return;
    }
    let clear = target.color(shell.desktop.look.wallpaper.primary);
    let optics = shell.desktop.app_optics;
    let glass = shell.desktop.glass;
    for entry in pending_lamps.into_iter().rev() {
        if let Some(window) = shell.windows.iter_mut().find(|w| w.id == entry.window)
            && let Some(lamp) = window.lamp.as_mut()
        {
            lamp.resolve_live_backdrop(
                renderer,
                output,
                target,
                place,
                (&entry.layout, now),
                (optics, clear, glass),
                entry.range,
                elements,
            );
        }
    }
}

impl Painter<'_> {
    fn paint_backdrop_and_wallpaper(
        &mut self,
        output: &Output,
        shell: &Shell,
        bounds: Rectangle<i32, crate::geometry::Logical>,
    ) -> usize {
        let output_covered = shell.overview.is_none()
            && super::window::frame_covered_by(
                output_area(output).to_f64(),
                0.0,
                &self.covered_frames,
            );
        self.paint_overview_chrome(output, shell);
        if !output_covered {
            self.layers(output, &[Layer::Bottom], shell);
        }
        self.paint_overview_backdrop(output, shell, bounds);
        if !output_covered {
            self.layers(output, &[Layer::Background], shell);
        }
        let wallpaper = self.elements.len();
        if !output_covered {
            self.wallpaper(output, shell, bounds);
        }
        wallpaper
    }

    fn leaving_over(&mut self, leaving: &[Leaving], window: Option<WindowId>) {
        let kept_out = self
            .blackout
            .is_some_and(|out| window.is_some_and(|over| out.contains(&over)));
        if kept_out {
            return;
        }
        for leaving in leaving
            .iter()
            .rev()
            .filter(|leaving| leaving.over == window)
        {
            let pose = leaving.motion.pose(self.now, leaving.snapshot.pose());
            if pose.alpha <= 0.0 {
                continue;
            }
            let start = self.elements.len();
            let element = leaving.snapshot.element(self.place, pose);
            self.picture(element);
            self.rotate_elements(start..self.elements.len(), pose);
        }
    }

    fn closings_under(
        &mut self,
        gone: &[Closing],
        windows_ids: &[WindowId],
        above: Option<WindowId>,
    ) {
        if gone.is_empty() {
            return;
        }
        let stays = |closing: &&Closing| match closing.under {
            Some(id) if windows_ids.contains(&id) => Some(id) == above,
            _ => above.is_none(),
        };
        let blackout = self.blackout.is_some();
        let shown = |closing: &&Closing| !blackout || !closing.kept_out;
        for closing in gone.iter().rev().filter(stays).filter(shown) {
            let pose = closing.motion.pose(self.now, closing.snapshot.pose());
            if pose.alpha <= 0.0 {
                continue;
            }
            let start = self.elements.len();
            self.picture(closing.snapshot.element(self.place, pose));
            self.rotate_elements(start..self.elements.len(), pose);
        }
    }

    fn paint_overlays(&mut self, output: &Output, shell: &Shell) -> Vec<OutputElement> {
        if let Some(icon) = &shell.drag_icon {
            self.drag_icon(icon, shell.drag_finger.map_or(shell.pointer, |(_, at)| at));
        }
        for placed in shell.method_popups() {
            self.method_popup(&placed.popup.surface, placed.place.loc);
        }
        if shell.overview.is_none() {
            for menu in shell.x11_menus.iter().rev() {
                if let Some(surface) = menu.wl_surface() {
                    self.method_popup(&surface, menu.last_configure().loc);
                }
            }
        }
        // A window's menu goes right over it, under what is over the window.
        self.leaving_over(&shell.leaving, None);
        self.switcher(output, shell.switcher.as_ref(), shell.desktop.glass);
        if !shell
            .switcher
            .as_ref()
            .is_some_and(|switcher| switcher.shown(self.now))
        {
            self.switcher(output, shell.switcher_leaving.as_ref(), shell.desktop.glass);
        }
        self.snap_layouts(output, shell.snap_layouts.as_ref(), shell.desktop.glass);
        if !shell
            .snap_layouts
            .as_ref()
            .is_some_and(|layouts| layouts.shown(self.now))
        {
            self.snap_layouts(
                output,
                shell.snap_layouts_leaving.as_ref(),
                shell.desktop.glass,
            );
        }
        if shell.desktop_shows(output) {
            self.desktop_menus(output, shell);
        }
        self.rotate_button(output, shell);
        let above = shell.layers_above(output);
        if above.contains(&Layer::Overlay) {
            self.layers(output, &[Layer::Overlay], shell);
        }
        if above.contains(&Layer::Top) {
            self.layers_parts(output, &[Layer::Top], shell, LayerParts::PopupsOnly);
        }
        if shell.overview.is_none() {
            self.window_menus(output, shell);
        }
        if above.contains(&Layer::Top) {
            self.layers_parts(output, &[Layer::Top], shell, LayerParts::SurfacesOnly);
        }
        // Under the scratchpad's glass, out of reach while it is called up.
        let under = shell.layers_under_scratchpad(output);
        if under.is_empty() {
            return Vec::new();
        }
        let before = self.elements.len();
        self.layers(output, under, shell);
        self.elements.drain(before..).collect()
    }

    fn paint_window_entry(
        &mut self,
        output: &Output,
        window: &mut Window,
        (workspaces, streams, overview): (
            &crate::workspaces::Workspaces,
            &crate::stream_workspaces::Streams,
            Option<&Overview>,
        ),
        (selected, glass, motion_style, depth): (Option<(WindowId, Pose)>, bool, MotionStyle, f64),
    ) {
        let now = self.now;
        let dimmed = window.dimmed.value(now) as f32;
        let spread = overview.and_then(|open| open.pose(window.id, now, window.pose(now)));
        let stream = streams.of_surface(window.wl_surface());
        if let (Some(pose), Some(overview)) = (spread, overview) {
            let lifted = selected.filter(|&(id, _)| id == window.id && stream.is_none());
            if pose.frame.overlaps(output_area(output).to_f64()) {
                if let Some(stream) = stream {
                    let shown = workspaces.is_active(window.workspace);
                    self.spread_stream(stream, window, pose, overview, (shown, glass));
                }
                self.spread_window(window, pose, dimmed, overview, lifted, glass);
                self.rounded = None;
            }
            return;
        }
        let Some(travel) = workspaces
            .window_travel(window, output, now)
            .filter(|_| window.drawn())
        else {
            return;
        };
        let opacity = workspaces.window_opacity(window, now);
        if let Some(stream) = stream {
            let mut pose = window.pose(now);
            pose.frame.loc.x += travel.offset;
            let accent = self.accent();
            self.stream_lost(stream, (pose.frame, 0.0, 1.0), accent, (glass, opacity));
        }
        let scratchpad_pose = (window.workspace == SCRATCHPAD)
            .then(|| workspaces.scratchpad_pose(now))
            .flatten();
        self.window_on_workspace(
            window,
            dimmed,
            output,
            travel,
            scratchpad_pose,
            (opacity, motion_style, depth),
        );
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "paints one ordered window with its surrounding leaving, snapping, closing, and scratchpad elements"
    )]
    fn paint_ordered_window(
        &mut self,
        output: &Output,
        window: &mut Window,
        (leaving, gone, windows_ids, snapping): (
            &[Leaving],
            &[Closing],
            &[WindowId],
            Option<&Snapping>,
        ),
        (workspaces, streams, overview): (
            &crate::workspaces::Workspaces,
            &crate::stream_workspaces::Streams,
            Option<&Overview>,
        ),
        (selected, glass, motion_style, depth): (Option<(WindowId, Pose)>, bool, MotionStyle, f64),
        scratchpad: &mut Option<(&Id, f32)>,
        under_glass: &mut Vec<OutputElement>,
    ) {
        if window.workspace != SCRATCHPAD
            && let Some(pane) = scratchpad.take()
        {
            self.covered_frames.clear();
            self.glass_across(output, pane, glass);
            self.elements.append(under_glass);
        }
        self.leaving_over(leaving, Some(window.id));
        self.paint_window_entry(
            output,
            window,
            (workspaces, streams, overview),
            (selected, glass, motion_style, depth),
        );
        if let Some(snapping) = snapping.filter(|snapping| snapping.window == window.id) {
            self.snap_preview(snapping, glass);
        }
        self.closings_under(gone, windows_ids, Some(window.id));
    }

    fn paint_windows(
        &mut self,
        output: &Output,
        scene: SceneWindows<'_>,
        under_glass: &mut Vec<OutputElement>,
    ) {
        let now = self.now;
        let SceneWindows {
            windows,
            leaving,
            closing: gone,
            workspaces,
            streams,
            snapping,
            overview,
            overview_clear,
            scratchpad_pane,
            glass,
            motion_style,
        } = scene;
        let windows_ids: Vec<WindowId> = if gone.is_empty() {
            Vec::new()
        } else {
            windows.iter().map(|window| window.id).collect()
        };
        let selected = selected_in_overview(overview, windows, now);
        if let Some(overview) = overview
            && let Some(id) = overview.title_window()
            && let Some(window) = windows.iter().find(|window| window.id == id)
            && streams.of_surface(window.wl_surface()).is_none()
            && let Some(pose) = overview.pose(id, now, window.pose(now))
            && pose.frame.overlaps(output_area(output).to_f64())
        {
            self.overview_title(overview_clear, overview, pose, glass);
        }
        // Topmost first, so each goes right after the window it stays under.
        self.closings_under(gone, &windows_ids, None);
        // The scratchpad's windows go over the rest, glass between.
        let mut scratchpad = workspaces
            .scratchpad_shown(&output.name(), now)
            .map(|alpha| (scratchpad_pane, alpha));
        let depth_peel_slide =
            overview.is_none() && motion_style == MotionStyle::DepthPeel && workspaces.sliding();
        let needs_sort = overview.is_some()
            || depth_peel_slide
            || windows
                .iter()
                .any(|window| window.workspace == SCRATCHPAD || window.minimize_front);
        let total = windows.len();
        let depth_of = |idx: usize| {
            if total <= 1 {
                1.0
            } else {
                1.0 - idx as f64 / (total - 1) as f64
            }
        };
        if needs_sort {
            for (idx, window) in order_windows(
                windows,
                overview,
                depth_peel_slide.then_some((workspaces, output)),
                now,
            )
            .into_iter()
            .enumerate()
            {
                self.paint_ordered_window(
                    output,
                    window,
                    (leaving, gone, &windows_ids, snapping),
                    (workspaces, streams, overview),
                    (selected, glass, motion_style, depth_of(idx)),
                    &mut scratchpad,
                    under_glass,
                );
            }
        } else {
            for (idx, window) in windows.iter_mut().rev().enumerate() {
                self.paint_ordered_window(
                    output,
                    window,
                    (leaving, gone, &windows_ids, snapping),
                    (workspaces, streams, overview),
                    (selected, glass, motion_style, depth_of(idx)),
                    &mut scratchpad,
                    under_glass,
                );
            }
        }
        if let Some(pane) = scratchpad {
            self.glass_across(output, pane, glass);
            self.elements.append(under_glass);
        }
    }
}

struct SceneWindows<'a> {
    windows: &'a mut [Window],
    leaving: &'a [Leaving],
    closing: &'a [Closing],
    workspaces: &'a crate::workspaces::Workspaces,
    streams: &'a crate::stream_workspaces::Streams,
    snapping: Option<&'a Snapping>,
    overview: Option<&'a Overview>,
    overview_clear: Rectangle<i32, crate::geometry::Logical>,
    scratchpad_pane: &'a Id,
    glass: bool,
    motion_style: MotionStyle,
}

fn selected_in_overview(
    overview: Option<&Overview>,
    windows: &[Window],
    now: Instant,
) -> Option<(WindowId, Pose)> {
    let overview = overview?;
    let id = overview.selected()?;
    let window = windows.iter().find(|window| window.id == id)?;
    let pose = overview.pose(id, now, window.pose(now))?;
    Some((id, pose))
}

fn order_windows<'a>(
    windows: &'a mut [Window],
    overview: Option<&Overview>,
    depth_peel: Option<(&crate::workspaces::Workspaces, &Output)>,
    now: Instant,
) -> Vec<&'a mut Window> {
    let rank = |id| overview.map_or(3, |overview| overview.window_layer_rank(id, now));
    let mut order: Vec<_> = windows.iter_mut().rev().collect();
    order.sort_by_key(|window| {
        let tier = rank(window.id);
        let outgoing_workspace = depth_peel.is_some_and(|(workspaces, output)| {
            workspaces
                .window_travel(window, output, now)
                .is_some_and(|travel| !travel.incoming)
        });
        (
            window.workspace != SCRATCHPAD,
            tier > 0 && !window.above,
            outgoing_workspace,
            tier,
            !window.minimize_front,
        )
    });
    order
}
