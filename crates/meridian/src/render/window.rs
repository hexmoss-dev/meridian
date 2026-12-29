use super::{
    BLACK, DIM, OutputElement, Painter, Place, Posing, conversions, edges, icon,
    rounded::{Radii, RoundedRect, rounded_surface},
    shadow::Cast,
    titlebar,
};
use crate::{
    animation::{MotionStyle, Pose, scale_rect_around_center},
    geometry::{Logical, Physical, Point, Rectangle, Scale, Size},
    outputs::Output,
    scene,
    settings::WindowBorder,
    shell::output_area,
    titlebar::SYMBOL,
    window::{CORNER_RADIUS, Window},
    workspaces::{ScratchpadPose, WorkspaceTravel, apply_scratchpad_pose},
    xdg::popups_of,
};

pub(super) struct Framing {
    pub(super) pose: Pose,
    decor: f64,
    titlebar: f64,
    content: Rectangle<f64, Logical>,
    pub(super) real_content: Rectangle<i32, Logical>,
    surface_offset: Point<i32, Logical>,
    live_corners: f64,
    pub(super) unstretched: bool,
}

impl Framing {
    pub(super) fn new(window: &Window, pose: Pose, live_corner_scale: Option<f32>) -> Self {
        Self::build(window, pose, live_corner_scale, false)
    }

    pub(super) fn unstretched(window: &Window, pose: Pose, live_corner_scale: Option<f32>) -> Self {
        Self::build(window, pose, live_corner_scale, true)
    }

    fn build(
        window: &Window,
        pose: Pose,
        live_corner_scale: Option<f32>,
        unstretched: bool,
    ) -> Self {
        let real = window.frame();
        let scale = |shown: f64, real: i32| {
            if real > 0 {
                shown / f64::from(real)
            } else {
                1.0
            }
        };
        let (decor, titlebar) = if unstretched {
            (1.0, f64::from(window.titlebar_height()))
        } else {
            (
                scale(pose.frame.size.w, real.size.w),
                // As tall a share of the frame as at rest, as in a picture of it.
                f64::from(window.titlebar_height()) * scale(pose.frame.size.h, real.size.h),
            )
        };
        let geometry = window.geometry();
        let corners = window.corner_radius();
        let live_corners = live_corner_scale.map_or_else(
            || f64::from(corners),
            |scale| f64::from(window.base_corner_radius()) * f64::from(scale),
        );
        Self {
            pose,
            decor,
            titlebar,
            content: Rectangle::new(
                pose.frame.loc + Point::from((0.0, titlebar)),
                (pose.frame.size.w, (pose.frame.size.h - titlebar).max(0.0)).into(),
            ),
            real_content: Rectangle::new(window.content_origin(), geometry.size),
            surface_offset: Point::default() - geometry.loc,
            live_corners,
            unstretched,
        }
    }

    pub(super) fn radius(&self) -> f64 {
        self.live_corners * self.decor * self.pose.round
    }
}

impl Painter<'_> {
    pub(super) fn rotate_elements(&mut self, range: std::ops::Range<usize>, pose: Pose) {
        if pose.rotation.abs() <= 1e-4 {
            return;
        }
        let center = pose.frame.loc + pose.frame.size.downscale(2.0).to_point();
        let rotation = scene::Rotation::new(pose.rotation as f32, self.place.physical(center));
        for element in &mut self.elements[range] {
            element.compose_rotation(rotation);
        }
    }

    pub(super) fn window_on_workspace(
        &mut self,
        window: &mut Window,
        dimmed: f32,
        output: &Output,
        travel: WorkspaceTravel,
        scratchpad: Option<ScratchpadPose>,
        (opacity, style, depth): (f32, MotionStyle, f64),
    ) {
        let mut pose = window.pose(self.now);
        pose.frame.loc.x += travel.offset;
        pose.alpha *= opacity;
        if let Some(scratchpad) = scratchpad {
            apply_scratchpad_pose(&mut pose, scratchpad);
        }
        apply_workspace_travel(&mut pose, travel, style, depth);
        let start = self.elements.len();
        let covers_before = self.covered_frames.len();
        self.window(window, pose, dimmed);
        if travel.offset == 0.0 && travel.travel_factor <= 1e-4 && travel.lift <= 1e-4 {
            return;
        }
        let area = output_area(output).to_f64();
        let clip_rect = if style == MotionStyle::DepthPeel && !travel.incoming {
            area
        } else {
            Rectangle::new(area.loc + Point::from((travel.offset, 0.0)), area.size)
        };
        let mut idx = covers_before;
        while idx < self.covered_frames.len() {
            if let Some(clipped) = self.covered_frames[idx].0.intersection(clip_rect) {
                self.covered_frames[idx].0 = clipped;
                idx += 1;
            } else {
                self.covered_frames.swap_remove(idx);
            }
        }
        let bounds = edges(self.place.physical_rect(clip_rect));
        for element in &mut self.elements[start..] {
            element.clip_to(bounds);
        }
    }

    fn record_window_cover(
        &mut self,
        window: &Window,
        framing: &Framing,
        surfaces_start: usize,
        in_place: bool,
    ) {
        if framing.pose.alpha < 1.0 || self.rounded.is_some() || framing.pose.rotation.abs() > 1e-4
        {
            return;
        }
        let Some((cover_frame, cover_content)) = cover_region(window, framing, in_place) else {
            return;
        };
        let radius = framing.radius() * self.place.scale.x;
        let elements = &self.elements[surfaces_start..];
        if window_covers_interior(
            self.place.physical_rect(cover_content),
            radius,
            self.look.simple_corners,
            elements,
        ) {
            self.covered_frames.push((cover_frame, framing.radius()));
            return;
        }
        if framing.unstretched {
            let live_rect = Rectangle::new(cover_content.loc, framing.real_content.size.to_f64());
            if let Some(live_content) = cover_content.intersection(live_rect)
                && live_content != cover_content
                && window_covers_interior(
                    self.place.physical_rect(live_content),
                    radius,
                    self.look.simple_corners,
                    elements,
                )
            {
                let live_frame = Rectangle::new(
                    cover_frame.loc,
                    Size::from((live_content.size.w, live_content.size.h + framing.titlebar)),
                );
                self.covered_frames.push((live_frame, framing.radius()));
            }
        }
    }

    pub(super) fn window(&mut self, window: &mut Window, pose: Pose, dimmed: f32) {
        let pose = Pose {
            alpha: pose.alpha * window.opacity,
            ..pose
        };
        if pose.alpha <= 0.0 {
            return;
        }
        let window_start = self.elements.len();
        if self.blackout.is_some_and(|out| out.contains(&window.id)) {
            self.blacked_out(window, pose);
            self.rotate_elements(window_start..self.elements.len(), pose);
            return;
        }
        let bent = window.motion.and_then(|motion| motion.bent(self.now));
        if let (Some(lamp), Some(along)) = (&window.lamp, bent) {
            let start = self.elements.len();
            let layout = lamp.append_elements(
                self.place,
                along,
                self.now,
                self.target.sdr,
                &mut self.elements,
            );
            if lamp.has_backdrop() {
                self.pending_lamps.push(super::PendingLamp {
                    window: window.id,
                    range: start..self.elements.len(),
                    layout,
                });
            }
            return;
        }
        let reshaping = window.motion.and_then(|motion| motion.reshaping(self.now));
        if let (Some(before), Some(share)) = (&window.reshaped, reshaping) {
            self.picture(before.element(self.place, pose, share as f32));
        }
        let resizing = window.motion.is_some_and(|motion| motion.is_resize());
        let framing = if resizing {
            Framing::unstretched(window, pose, self.live_corner_scale)
        } else {
            Framing::new(window, pose, self.live_corner_scale)
        };
        let rotated = pose.rotation.abs() > 1e-4;
        let covered =
            !rotated && frame_covered_by(pose.frame, framing.radius(), &self.covered_frames);
        if dimmed > 0.0 {
            self.dim(window, &framing, dimmed);
        }
        let surfaces_start = self.elements.len();
        let rounded_frame = window.gets_shadow() && pose.round > 0.0 && self.rounded.is_none();
        let in_place = self.surfaces(window, &framing, false, rounded_frame && !covered);
        self.record_window_cover(window, &framing, surfaces_start, in_place);
        // One drawn as a card casts none, as cards do.
        if rounded_frame {
            // Keep the canvas floor behind this window's own border and shadow
            // so behind-window glass and gauges read the scene underneath, while
            // leaving `content_floor` right below the canvas' own elements so
            // intra-window glass excludes border, shadow, and desktop wallpaper.
            let floor = crate::canvas::floor_ids(window.wl_surface()).and_then(
                |(floor_id, content_floor_id)| {
                    let index = self
                        .elements
                        .iter()
                        .rposition(|element| element.id == floor_id)?;
                    let floor = self.elements[index].clone();
                    self.elements[index].id = content_floor_id;
                    Some(floor)
                },
            );
            if !covered {
                self.border(window, &framing);
                self.outer_rim(window, &framing);
                self.shadow(window, &framing);
            }
            if let Some(floor) = floor {
                self.elements.push(floor);
            }
        }
        self.rotate_elements(window_start..self.elements.len(), pose);
    }

    fn chrome_frame(&self, window: &Window, framing: &Framing) -> Rectangle<f64, Logical> {
        let in_place = !framing.unstretched && window_posing(self.place, framing).in_place();
        if !in_place {
            return framing.pose.frame;
        }
        let Some(asked) = window
            .asked_content()
            .and_then(|asked| framing.content.intersection(asked.to_f64()))
        else {
            return framing.pose.frame;
        };
        let asked_frame = Rectangle::new(
            Point::from((asked.loc.x, asked.loc.y - framing.titlebar)),
            Size::from((asked.size.w, asked.size.h + framing.titlebar)),
        );
        framing
            .pose
            .frame
            .intersection(asked_frame)
            .unwrap_or(framing.pose.frame)
    }

    fn inner_rim(&mut self, window: &Window, framing: &Framing) {
        if self.look.border.is_none_or(WindowBorder::is_custom) {
            return;
        }
        let alpha = framing.pose.alpha * framing.pose.round as f32;
        if alpha <= 0.0 {
            return;
        }
        let in_use = window.in_use.value(self.now) as f32;
        let active = meridian_style::WindowRim::of(true, self.look.dark);
        let inactive = meridian_style::WindowRim::of(false, self.look.dark);
        let top = inactive.top + (active.top - inactive.top) * in_use;
        let bottom = inactive.bottom + (active.bottom - inactive.bottom) * in_use;
        let frame = self.chrome_frame(window, framing);
        let area = Rectangle::new(frame.loc - self.place.origin.to_f64(), frame.size);
        let radii = Radii::all(framing.radius());
        self.shape_in(
            RoundedRect::new(window.ids.inner_rim, area, [top; 4], radii, alpha)
                .shaded_to([bottom; 4])
                .hollowed([1.0; 4]),
            frame,
        );
    }

    fn outer_rim(&mut self, window: &Window, framing: &Framing) {
        if self.look.border.is_none_or(WindowBorder::is_custom) {
            return;
        }
        let alpha = framing.pose.alpha * framing.pose.round as f32;
        if alpha <= 0.0 {
            return;
        }
        let in_use = window.in_use.value(self.now) as f32;
        let active = meridian_style::WindowShadow::of(true, self.look.dark).outline;
        let inactive = meridian_style::WindowShadow::of(false, self.look.dark).outline;
        let strength = inactive + (active - inactive) * in_use;
        if strength <= 0.0 {
            return;
        }
        let frame = self.chrome_frame(window, framing);
        let area = Rectangle::new(frame.loc - self.place.origin.to_f64(), frame.size);
        let radii = Radii::all(framing.radius());
        let factor = self.place.scale.x.min(self.place.scale.y).max(f64::EPSILON);
        let tucked = (1.0 / factor)
            .min(frame.size.w * 0.25)
            .min(frame.size.h * 0.25);
        self.shape_in(
            RoundedRect::new(
                window.ids.outer_rim,
                area,
                [0.0, 0.0, 0.0, strength],
                radii,
                alpha,
            )
            .outlined_hairline(1.0, tucked),
            frame,
        );
    }

    fn border(&mut self, window: &Window, framing: &Framing) {
        let Some(border) = self.look.border.filter(|border| border.is_custom()) else {
            return;
        };
        let width = f64::from(border.width) * framing.decor;
        let frame = self.chrome_frame(window, framing);
        let area = Rectangle::new(frame.loc - self.place.origin.to_f64(), frame.size);
        let radii = Radii::all(framing.radius());
        // Its inside runs a pixel under the window's edge: met edge to edge,
        // what lies behind would show between their smoothed curves.
        let tucked = 1.0 / self.place.scale.x;
        let alpha = framing.pose.alpha * framing.pose.round as f32;
        let looks = match border.colors {
            None => [
                (WindowBorder::neutral(self.look.dark), 1.0),
                (WindowBorder::neutral(self.look.dark), 0.0),
            ],
            Some([focused, others]) => {
                let in_use = window.in_use.value(self.now) as f32;
                [(focused, in_use), (others, 1.0 - in_use)]
            }
        };
        for ((gradient, share), id) in looks.into_iter().zip(window.ids.border) {
            if share <= 0.0 {
                continue;
            }
            self.shape_in(
                RoundedRect::new(id, area, gradient.start, radii, alpha * share)
                    .shaded_along(gradient.end, gradient.angle)
                    .outlined(width, tucked),
                frame,
            );
        }
    }

    /// Paints only `window`'s unstretched content (including any active
    /// receding resize strips) with square corners and no titlebar, border, or
    /// shadow for [`crate::render::snapshot::Resized`].
    pub(super) fn window_content_snapshot(&mut self, window: &mut Window, pose: Pose, dimmed: f32) {
        let framing = Framing::unstretched(window, pose, None);
        if dimmed > 0.0 {
            self.dim(window, &framing, dimmed);
        }
        self.surfaces(window, &framing, true, false);
    }

    fn blacked_out(&mut self, window: &Window, pose: Pose) {
        let framing = if window.motion.is_some_and(|motion| motion.is_resize()) {
            Framing::unstretched(window, pose, self.live_corner_scale)
        } else {
            Framing::new(window, pose, self.live_corner_scale)
        };
        let rotated = pose.rotation.abs() > 1e-4;
        let covered =
            !rotated && frame_covered_by(pose.frame, framing.radius(), &self.covered_frames);
        if !covered && window.gets_shadow() && pose.round > 0.0 && self.rounded.is_none() {
            self.inner_rim(window, &framing);
        }
        self.shape_in(
            RoundedRect::new(
                window.ids.blackout,
                Rectangle::new(pose.frame.loc - self.place.origin.to_f64(), pose.frame.size),
                BLACK,
                Radii::all(framing.radius()),
                pose.alpha,
            ),
            pose.frame,
        );
        if !rotated && pose.alpha >= 1.0 && self.rounded.is_none() {
            self.covered_frames.push((pose.frame, framing.radius()));
        }
        if !covered && window.gets_shadow() && pose.round > 0.0 {
            self.border(window, &framing);
            self.outer_rim(window, &framing);
            self.shadow(window, &framing);
        }
    }

    fn shadow(&mut self, window: &Window, framing: &Framing) {
        let alpha = framing.pose.alpha * framing.pose.round as f32;
        let in_use = window.in_use.value(self.now) as f32;
        let frame = self.chrome_frame(window, framing);
        let looks = [(true, in_use), (false, 1.0 - in_use)];
        for (active, share) in looks.into_iter().filter(|&(_, share)| share > 0.0) {
            let pieces = self.assets.shadows.elements(
                self.renderer,
                &window.ids.shadow[usize::from(active)],
                Cast::Window {
                    active,
                    radius: framing.live_corners.round().max(0.0) as i32,
                },
                frame,
                framing.decor,
                (self.place.origin, self.place.scale),
                alpha * share,
            );
            for piece in pieces {
                self.picture(piece);
            }
        }
    }

    fn dim(&mut self, window: &Window, framing: &Framing, dimmed: f32) {
        let frame = self.chrome_frame(window, framing);
        self.shape_in(
            RoundedRect::new(
                window.ids.dim,
                Rectangle::new(frame.loc - self.place.origin.to_f64(), frame.size),
                [0.0, 0.0, 0.0, DIM],
                Radii::all(framing.radius()),
                framing.pose.alpha * dimmed,
            ),
            frame,
        );
    }

    fn surfaces(
        &mut self,
        window: &mut Window,
        framing: &Framing,
        skip_titlebar: bool,
        draw_inner_rim: bool,
    ) -> bool {
        let place = self.place;
        let alpha = framing.pose.alpha;
        let posing = window_posing(place, framing);
        let surface_origin = |offset: Point<i32, Logical>| {
            (framing.real_content.loc - place.origin + offset)
                .to_physical_precise_round(place.scale)
                .to_f64()
        };

        for (popup, offset) in popups_of(window.wl_surface()) {
            if self.promoted_popups.contains(popup.wl_surface()) {
                continue;
            }
            let origin = surface_origin(offset);
            self.posed_surface_tree(popup.wl_surface(), origin, alpha, posing);
        }

        if draw_inner_rim {
            self.inner_rim(window, framing);
        }

        if !skip_titlebar {
            self.titlebar(window, framing);
        }

        let in_place = !framing.unstretched && posing.in_place();
        // A tile whose client has yet to take a smaller size asked of it is
        // cut to that size, not drawn over the tiles beside it.
        let asked = window
            .asked_content()
            .filter(|_| in_place)
            .and_then(|asked| framing.content.intersection(asked.to_f64()));
        let shape = if framing.unstretched {
            edges(place.physical_rect(framing.content)).to_f64()
        } else {
            place.physical_rect(asked.unwrap_or(framing.content))
        };
        // A window with glass of its own draws its own shape and shadow.
        let own_shape = !window.gets_shadow() && self.rounded.is_none();
        let radii = if let Some(radius) = self.rounded {
            Radii::all(radius)
        } else if own_shape {
            Radii::default()
        } else if window.decorated && framing.titlebar > 0.0 {
            Radii::bottom(framing.radius())
        } else {
            Radii::all(framing.radius())
        }
        .scaled(place.scale.x);
        let content_start = self.elements.len();
        let surfaces = self.shaped_tree(
            window.wl_surface(),
            surface_origin(framing.surface_offset),
            alpha,
            posing,
            (!own_shape || framing.unstretched).then_some((shape, radii)),
        );
        let canvas_shaped = (!own_shape || framing.unstretched)
            && crate::canvas::is_canvas_only(window.wl_surface());
        let conversions = conversions(window.wl_surface(), self.target);
        let own = scene::surface_id(window.wl_surface());
        let content = edges(place.physical_rect(framing.content));
        let clip = edges(shape);
        for element in surfaces {
            if canvas_shaped {
                self.elements.push(element.clipped(clip));
                continue;
            }
            let conversion = conversions
                .iter()
                .find(|(id, _)| *id == element.id)
                .map(|&(_, conversion)| conversion);
            // A surface reaching out of the window, a menu some clients draw
            // on a surface of its own, is not the window's to round or cut;
            // one over most of it is what the client draws its window on, as
            // browsers do, larger than it for a while as it shrinks.
            let reaching_out = element.id != own
                && !lies_within(element.geometry, content)
                && !covers_most(element.geometry, content);
            let radii = if reaching_out {
                Radii::default()
            } else {
                radii
            };
            let element = rounded_surface(
                element,
                shape,
                radii,
                in_place,
                self.look.simple_corners,
                conversion,
            );
            // What a client draws outside its geometry, a shadow or a
            // margin of its own, is not shown.
            self.elements
                .push(if (own_shape && !framing.unstretched) || reaching_out {
                    element
                } else {
                    element.clipped(clip)
                });
        }
        if framing.unstretched {
            self.insert_resized_strips(window, framing, content_start, clip, radii);
        }
        in_place
    }

    fn insert_resized_strips(
        &mut self,
        window: &Window,
        framing: &Framing,
        content_start: usize,
        clip: Rectangle<i32, Physical>,
        radii: Radii,
    ) {
        let Some(resized) = &window.resized else {
            return;
        };
        let strips = resized.elements(
            self.place,
            clip,
            framing.real_content.size,
            radii,
            framing.pose.alpha,
            self.look.simple_corners,
            self.target.sdr,
        );
        if strips.iter().all(Option::is_none) {
            return;
        }
        let insert_at = crate::canvas::floor_ids(window.wl_surface())
            .and_then(|(floor_id, _)| {
                self.elements[content_start..]
                    .iter()
                    .rposition(|element| element.id == floor_id)
                    .map(|offset| content_start + offset)
            })
            .unwrap_or(self.elements.len());
        self.elements
            .splice(insert_at..insert_at, strips.into_iter().flatten());
    }

    fn titlebar(&mut self, window: &mut Window, framing: &Framing) {
        if window.titlebar_height() == 0
            || framing.real_content.size.w <= 0
            || framing.titlebar <= 0.0
        {
            return;
        }
        let generation = window.metadata_generation();
        if !window.titlebar.has_title_generation(generation) {
            let title = window.title();
            window.titlebar.set_cached_title(generation, title);
        }
        let width = if framing.unstretched {
            (framing.pose.frame.size.w.round() as i32).max(1)
        } else {
            framing.real_content.size.w
        };
        let drawn = crate::titlebar::BarLayout {
            width,
            title_width: framing.real_content.size.w,
            active: window.in_use.value(self.now) as f32,
            maximized: window.maximized(),
            can_maximize: !window.no_maximize,
            round: framing.pose.round as f32,
            buttons: window.buttons.map(|button| button.value(self.now) as f32),
        };
        let frame = framing.pose.frame;
        let area = Rectangle::new(frame.loc, (frame.size.w, framing.titlebar).into());
        let bar = Size::from((f64::from(drawn.width), f64::from(crate::titlebar::HEIGHT)));
        let stretch = (area.size.w / bar.w, area.size.h / bar.h);
        let posed = !framing.unstretched && frame != window.frame().to_f64();
        let typesetter = self.typesetter;
        let titlebar_start = self.elements.len();
        let (paint, title) = window.titlebar.draw_cached(self.look, &drawn, typesetter);
        if let Some(drawn_title) = title {
            // Stretched only when posed, so that a title as it is is placed
            // on the pixels it was set for.
            let stretch = if posed { stretch } else { (1.0, 1.0) };
            let at = area.loc
                + Point::from((
                    drawn_title.title.at.x * stretch.0,
                    drawn_title.title.at.y * stretch.1,
                ));
            let text_start = self.elements.len();
            self.text(
                &drawn_title.title.text,
                at,
                stretch,
                drawn_title.color,
                framing.pose.alpha,
            );
            if framing.unstretched {
                let (slot_start, slot_end) = drawn_title.slot;
                let clip = edges(self.place.physical_rect(Rectangle::new(
                    area.loc + Point::from((slot_start, 0.0)),
                    ((slot_end - slot_start).max(0.0), framing.titlebar).into(),
                )));
                for element in &mut self.elements[text_start..] {
                    element.clip_to(clip);
                }
            }
        }
        let glyphs = self.titlebar_buttons(
            &window.ids.buttons,
            &paint,
            (area.loc, bar.h, stretch, framing.pose.alpha),
        );
        let mut paint = paint;
        paint.radius = (self.rounded(f64::from(CORNER_RADIUS)) * framing.pose.round) as f32;
        paint.background = self.target.color(paint.background);
        for colors in [&mut paint.fills, &mut paint.rims, &mut paint.symbols] {
            for color in colors {
                *color = self.target.color(*color);
            }
        }
        self.elements.push(titlebar::titlebar(
            window.ids.titlebar,
            (
                Rectangle::new(area.loc - self.place.origin.to_f64(), area.size),
                self.place.scale,
            ),
            bar,
            &paint,
            glyphs,
            framing.pose.alpha,
        ));
        let chrome = self.chrome_frame(window, framing);
        if chrome != frame {
            let clip = edges(self.place.physical_rect(chrome));
            for element in &mut self.elements[titlebar_start..] {
                element.clip_to(clip);
            }
        }
    }

    fn titlebar_buttons(
        &mut self,
        button_ids: &[scene::Id; 3],
        paint: &crate::titlebar::Paint,
        (bar_origin, bar_height, stretch, alpha): (Point<f64, Logical>, f64, (f64, f64), f32),
    ) -> [bool; 3] {
        let maximize = if paint.maximized {
            "window-restore-symbolic"
        } else {
            "window-maximize-symbolic"
        };
        let buttons = [
            (paint.close, "window-close-symbolic"),
            (paint.maximize, maximize),
            (paint.minimize, "window-minimize-symbolic"),
        ];
        let pixels = (SYMBOL * self.place.scale.x).ceil() as u32;
        let mut glyphs = [false; 3];
        for ((((center, name), id), glyph), color) in buttons
            .into_iter()
            .zip(button_ids)
            .zip(&mut glyphs)
            .zip(paint.symbols)
        {
            let Some(center) = center else {
                continue;
            };
            let Some(icon) = self
                .assets
                .theme_icons
                .icon(&[name], icon::Drawing::square(pixels, self.place.scale.x))
            else {
                *glyph = true;
                continue;
            };
            let middle = Point::<f64, Logical>::from((f64::from(center), bar_height / 2.0));
            let corner = middle - Point::from((SYMBOL / 2.0, SYMBOL / 2.0));
            let at = bar_origin - self.place.origin.to_f64()
                + Point::from((corner.x * stretch.0, corner.y * stretch.1));
            self.icon(
                *id,
                icon.texture,
                Rectangle::new(at, (SYMBOL * stretch.0, SYMBOL * stretch.1).into()),
                color,
                alpha,
            );
        }
        glyphs
    }
}

pub(super) fn within_corners(
    shape: Rectangle<f64, Physical>,
    radius: f64,
    simple_corners: bool,
) -> Vec<Rectangle<i32, Physical>> {
    let (left, top) = (shape.loc.x.ceil() + 1.0, shape.loc.y.ceil() + 1.0);
    let right = (shape.loc.x + shape.size.w).floor() - 1.0;
    let bottom = (shape.loc.y + shape.size.h).floor() - 1.0;
    let shorter = shape.size.w.min(shape.size.h) / 2.0;
    let radius = radius.clamp(0.0, shorter);
    let span = if simple_corners || radius >= shorter - 0.01 {
        radius
    } else {
        (radius * f64::from(meridian_style::CONTINUOUS)).min(shorter)
    };
    let round = span.ceil();
    let rect = |left: f64, top: f64, right: f64, bottom: f64| {
        (right > left && bottom > top).then(|| {
            Rectangle::new(
                (left as i32, top as i32).into(),
                ((right - left) as i32, (bottom - top) as i32).into(),
            )
        })
    };
    [
        rect(left + round, top, right - round, bottom),
        rect(left, top + round, right, bottom - round),
    ]
    .into_iter()
    .flatten()
    .collect()
}

pub(super) fn window_covers_interior(
    content: Rectangle<f64, Physical>,
    radius: f64,
    simple_corners: bool,
    elements: &[OutputElement],
) -> bool {
    let uncut = within_corners(content, radius, simple_corners);
    if uncut.is_empty() {
        return false;
    }
    let opaque = elements
        .iter()
        .filter(|element| element.alpha >= 1.0 && element.hole.is_none())
        .flat_map(|element| {
            element.area().into_iter().flat_map(move |area| {
                element
                    .opaque
                    .iter()
                    .filter_map(move |&rect| rect.intersection(area))
            })
        });
    Rectangle::subtract_rects_many(uncut, opaque).is_empty()
}

fn cover_region(
    window: &Window,
    framing: &Framing,
    in_place: bool,
) -> Option<(Rectangle<f64, Logical>, Rectangle<f64, Logical>)> {
    let Some(asked) = window.asked_content().filter(|_| in_place) else {
        return Some((framing.pose.frame, framing.content));
    };
    let content = framing.content.intersection(asked.to_f64())?;
    // Include the SSD titlebar only when it sits flush over the clipped
    // content; top-edge shrinks clip a gap below the old titlebar position.
    let titlebar_flush =
        framing.titlebar > 0.0 && (content.loc.y - framing.content.loc.y).abs() <= 0.5;
    let frame = if titlebar_flush {
        Rectangle::new(
            Point::from((content.loc.x, framing.pose.frame.loc.y)),
            Size::from((content.size.w, content.size.h + framing.titlebar)),
        )
    } else {
        content
    };
    Some((frame, content))
}

fn single_frame_covers(
    lower: Rectangle<f64, Logical>,
    lower_radius: f64,
    upper: Rectangle<f64, Logical>,
    upper_radius: f64,
) -> bool {
    const EPS: f64 = 0.5;
    let l_right = lower.loc.x + lower.size.w;
    let l_bottom = lower.loc.y + lower.size.h;
    let u_right = upper.loc.x + upper.size.w;
    let u_bottom = upper.loc.y + upper.size.h;
    if upper.loc.x > lower.loc.x + EPS
        || upper.loc.y > lower.loc.y + EPS
        || u_right < l_right - EPS
        || u_bottom < l_bottom - EPS
    {
        return false;
    }
    if upper_radius <= lower_radius + EPS {
        return true;
    }
    let near_left = lower.loc.x < upper.loc.x + upper_radius - EPS;
    let near_right = l_right > u_right - upper_radius + EPS;
    let near_top = lower.loc.y < upper.loc.y + upper_radius - EPS;
    let near_bottom = l_bottom > u_bottom - upper_radius + EPS;
    !((near_top || near_bottom) && (near_left || near_right))
}

fn cover_opaque_rects(
    upper: Rectangle<f64, Logical>,
    upper_radius: f64,
) -> [Option<Rectangle<i32, Logical>>; 2] {
    const EPS: f64 = 0.5;
    let left = upper.loc.x.ceil();
    let top = upper.loc.y.ceil();
    let right = (upper.loc.x + upper.size.w).floor();
    let bottom = (upper.loc.y + upper.size.h).floor();
    let box_i32 = |x0: f64, y0: f64, x1: f64, y1: f64| {
        (x1 > x0 && y1 > y0).then(|| {
            Rectangle::new(
                (x0 as i32, y0 as i32).into(),
                ((x1 - x0) as i32, (y1 - y0) as i32).into(),
            )
        })
    };
    if upper_radius <= EPS {
        return [box_i32(left, top, right, bottom), None];
    }
    let shorter = upper.size.w.min(upper.size.h) / 2.0;
    let round = (upper_radius.clamp(0.0, shorter) * f64::from(meridian_style::CONTINUOUS))
        .min(shorter)
        .ceil();
    [
        box_i32(left + round, top, right - round, bottom),
        box_i32(left, top + round, right, bottom - round),
    ]
}

pub(super) fn frame_covered_by(
    lower: Rectangle<f64, Logical>,
    lower_radius: f64,
    covers: &[(Rectangle<f64, Logical>, f64)],
) -> bool {
    if covers
        .iter()
        .any(|&(upper, upper_radius)| single_frame_covers(lower, lower_radius, upper, upper_radius))
    {
        return true;
    }
    if covers.len() < 2 {
        return false;
    }
    let left = lower.loc.x.floor() as i32;
    let top = lower.loc.y.floor() as i32;
    let right = (lower.loc.x + lower.size.w).ceil() as i32;
    let bottom = (lower.loc.y + lower.size.h).ceil() as i32;
    if right <= left || bottom <= top {
        return true;
    }
    let target = Rectangle::new((left, top).into(), (right - left, bottom - top).into());
    let opaque = covers
        .iter()
        .flat_map(|&(upper, upper_radius)| cover_opaque_rects(upper, upper_radius))
        .flatten();
    Rectangle::subtract_rects_many([target], opaque).is_empty()
}

fn covers_most(surface: Rectangle<i32, Physical>, content: Rectangle<i32, Physical>) -> bool {
    let area = |rect: Rectangle<i32, Physical>| i64::from(rect.size.w) * i64::from(rect.size.h);
    surface
        .intersection(content)
        .is_some_and(|both| 2 * area(both) > area(content))
}

fn lies_within(surface: Rectangle<i32, Physical>, content: Rectangle<i32, Physical>) -> bool {
    Rectangle::new(
        content.loc - Point::from((1, 1)),
        content.size + Size::from((2, 2)),
    )
    .contains_rect(surface)
}

pub(super) fn window_posing(place: Place, framing: &Framing) -> Posing {
    let real_origin = place
        .physical(framing.real_content.loc.to_f64())
        .to_i32_round();
    let stretch = if framing.unstretched {
        Scale::from((1.0, 1.0))
    } else {
        let size = framing.real_content.size;
        Scale::from((
            framing.content.size.w / f64::from(size.w.max(1)),
            framing.content.size.h / f64::from(size.h.max(1)),
        ))
    };
    Posing {
        origin: real_origin.to_f64(),
        stretch,
        moved: (place.physical(framing.content.loc).to_i32_round() - real_origin).to_f64(),
    }
}

pub(super) fn apply_workspace_travel(
    pose: &mut Pose,
    travel: WorkspaceTravel,
    style: MotionStyle,
    depth: f64,
) {
    if travel.reduced || (travel.travel_factor <= 1e-4 && travel.lift <= 1e-4) {
        return;
    }
    match style {
        MotionStyle::DepthPeel => {
            if !travel.incoming {
                let dist = travel.apart.abs().clamp(0.0, 1.0);
                pose.frame = scale_rect_around_center(pose.frame, 1.0 - 0.10 * dist);
                pose.alpha *= (1.0 - 0.40 * dist) as f32;
                pose.frame.loc.x -= travel.offset * 0.28;
            }
        }
        MotionStyle::MagneticFan => {
            let speed = if travel.speed.is_finite() && travel.speed > 0.0 {
                travel.speed.max(0.01)
            } else {
                1.0
            };
            let norm_vel = (travel.velocity / speed).clamp(-6.0, 6.0);
            let dir = if travel.direction != 0.0 {
                travel.direction
            } else if norm_vel.abs() > 1e-4 {
                norm_vel.signum()
            } else {
                0.0
            };
            let drive = (dir + 0.18 * norm_vel).clamp(-1.5, 1.5);
            let bank_deg = (-2.6 * (drive / 1.45) * travel.travel_factor).clamp(-2.8, 2.8);
            pose.rotation += bank_deg.to_radians();
            pose.frame = scale_rect_around_center(pose.frame, 1.0 - 0.03 * travel.travel_factor);
            pose.frame.loc.y -= (8.0 + 4.0 * depth) * travel.travel_factor;
            pose.frame.loc.x += travel.apart * (28.0 * (depth - 0.5)) * travel.travel_factor;
        }
        MotionStyle::StackLift => {
            let up = travel.lift.max(travel.travel_factor).clamp(0.0, 1.25);
            pose.frame = scale_rect_around_center(pose.frame, 1.0 - 0.055 * up);
            pose.frame.loc.y -= 11.0 * up;
        }
    }
}
