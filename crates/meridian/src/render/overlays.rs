use std::f64::consts::PI;

use wayland_server::{Resource, protocol::wl_surface::WlSurface};

use super::{
    BLACK, CardIds, Painter, SCRATCHPAD_DIM, icon,
    rounded::{Radii, RoundedRect},
    shadow::{Cast, SliceIds},
    wallpaper, whole,
};
use crate::{
    animation::MotionStyle,
    cursor::{self, Cursor},
    curtain::Curtain,
    geometry::{Logical, Point, Rectangle, Size},
    glass::CardGlass,
    idle_dim::IdleDim,
    layers::map_of,
    lock::Locked,
    outputs::Output,
    performance,
    scene::{Draw, Element, Id, Rotation},
    sensors::rotation,
    shell::output_area,
    snap_layouts::{self, SnapLayouts},
    state::{DragIcon, Shell},
    switcher::{self, Switcher},
    theme_fade::{self, ThemeFade},
    tiling::Snapping,
    window::CORNER_RADIUS,
};

const SNAP_PREVIEW: f32 = 0.35;

impl Painter<'_> {
    pub(super) fn rotate_button(&mut self, output: &Output, shell: &Shell) {
        let Some(area) = shell.rotate_button.shown(output, self.now) else {
            return;
        };
        let button = &shell.rotate_button;
        let pixels = (rotation::ICON * self.place.scale.x).ceil() as u32;
        if let Some(icon) = self.assets.theme_icons.icon(
            &[rotation::ICON_NAME],
            icon::Drawing::square(pixels, self.place.scale.x),
        ) {
            let inset = (rotation::SIZE - rotation::ICON) / 2.0;
            let at = area.loc - self.place.origin.to_f64() + Point::from((inset, inset));
            let icon_area = Rectangle::new(at, (rotation::ICON, rotation::ICON).into());
            let ink = CardGlass::for_look(self.look).ink;
            self.icon(button.icon, icon.texture, icon_area, ink, 1.0);
        }
        self.card(
            &button.ids,
            area,
            rotation::SIZE / 2.0,
            1.0,
            shell.desktop.glass,
        );
    }

    pub(super) fn glass_across(&mut self, output: &Output, (pane, alpha): (&Id, f32), glass: bool) {
        let area = Rectangle::from_size(output_area(output).size.to_f64());
        let tint = if glass {
            CardGlass::for_look(self.look).backdrop
        } else {
            SCRATCHPAD_DIM
        };
        self.shape(RoundedRect::new(*pane, area, tint, Radii::default(), alpha));
    }

    pub(super) fn snap_preview(&mut self, snapping: &Snapping, glass: bool) {
        let preview = snapping.preview(self.now);
        let area = Rectangle::new(preview.loc - self.place.origin.to_f64(), preview.size);
        let radius = self.rounded(f64::from(CORNER_RADIUS));
        let radii = Radii::all(radius);
        let opacity = snapping.opacity(self.now) as f32;
        if glass {
            let shadow_radius = self.look.rounded(f64::from(CORNER_RADIUS)).round() as i32;
            self.card_shadow(&snapping.shadow_ids, preview, shadow_radius, opacity);
            let card = CardGlass::for_look(self.look);
            self.shape(RoundedRect::new(
                snapping.id,
                area,
                card.tint,
                radii,
                opacity,
            ));
            return;
        }
        let [r, g, b, _] = meridian_accent::rgba(self.look.accent);
        let alpha = SNAP_PREVIEW;
        self.shape(RoundedRect::new(
            snapping.id,
            area,
            [r * alpha, g * alpha, b * alpha, alpha],
            radii,
            opacity,
        ));
    }

    fn switcher_thumbnails(
        &mut self,
        switcher: &Switcher,
        alpha: f32,
        pivot: Point<f64, Logical>,
        scale: f64,
        offset_y: f64,
        panel_rotating: bool,
    ) {
        let hl_pos = switcher.highlight_index.value(self.now);
        let hl_vel = switcher.highlight_index.velocity(self.now);
        for (index, thumbnail) in switcher.thumbnails.iter().enumerate() {
            let sel_dist = (1.0 - (hl_pos - index as f64).abs()).clamp(0.0, 1.0);
            self.switcher_thumbnail(
                switcher,
                thumbnail,
                (pivot, scale, offset_y, alpha),
                (sel_dist, hl_vel, panel_rotating),
            );
        }
    }

    fn switcher_thumbnail(
        &mut self,
        switcher: &Switcher,
        thumbnail: &switcher::Thumbnail,
        (pivot, scale, offset_y, alpha): (Point<f64, Logical>, f64, f64, f32),
        (sel_dist, hl_vel, panel_rotating): (f64, f64, bool),
    ) {
        let Some(texture) = &thumbnail.texture else {
            return;
        };
        let mut frame = transform_rect(thumbnail.frame, pivot, scale, offset_y);
        if !switcher.reduced && switcher.style == MotionStyle::StackLift {
            frame.loc.y -= 5.0 * sel_dist * f64::from(alpha);
        }
        let thumb_start = self.elements.len();
        if self
            .blackout
            .is_some_and(|out| out.contains(&thumbnail.window))
        {
            let origin = self.place.origin.to_f64();
            self.shape(RoundedRect::new(
                thumbnail.element,
                Rectangle::new(frame.loc - origin, frame.size),
                BLACK,
                Radii::default(),
                alpha,
            ));
        } else {
            self.texture(thumbnail.element, frame, texture, alpha);
        }
        let card_rot =
            if !switcher.reduced && !panel_rotating && switcher.style == MotionStyle::MagneticFan {
                ((hl_vel * 0.45).clamp(-2.0, 2.0) * sel_dist).to_radians()
            } else {
                0.0
            };
        if card_rot.abs() > 1e-4 {
            let center = frame.loc + frame.size.downscale(2.0).to_point();
            let rot = Rotation::new(card_rot as f32, self.place.physical(center));
            for element in &mut self.elements[thumb_start..] {
                element.set_rotation(rot);
            }
        }
    }

    fn switcher_highlight(
        &mut self,
        switcher: &Switcher,
        pivot: Point<f64, Logical>,
        scale: f64,
        offset_y: f64,
        alpha: f32,
        glass: bool,
    ) {
        if switcher.selected_slot().is_none() {
            return;
        }
        let origin = self.place.origin.to_f64();
        let card = CardGlass::for_look(self.look);
        let mut slot = transform_rect(switcher.highlight.value(self.now), pivot, scale, offset_y);
        if !switcher.reduced && switcher.style == MotionStyle::StackLift {
            slot.loc.y -= 5.0 * f64::from(alpha);
        }
        let reach = Point::from((switcher::HIGHLIGHT * scale, switcher::HIGHLIGHT * scale));
        let area = Rectangle::new(
            slot.loc - origin - reach,
            slot.size + reach.to_size().upscale(2.0),
        );
        let radii = Radii::all(self.rounded(switcher::HIGHLIGHT_RADIUS) * scale);
        if glass {
            self.shape(
                RoundedRect::new(
                    switcher.highlight_rim_id,
                    area,
                    card.inset_rim,
                    radii,
                    alpha,
                )
                .hollowed([1.0; 4]),
            );
        }
        self.shape(RoundedRect::new(
            switcher.highlight_id,
            area,
            card.selected,
            radii,
            alpha,
        ));
    }

    pub(super) fn switcher(&mut self, output: &Output, switcher: Option<&Switcher>, glass: bool) {
        let Some(switcher) = switcher.filter(|switcher| &switcher.output == output) else {
            return;
        };
        let progress = switcher.progress(self.now);
        let alpha = progress.clamp(0.0, 1.0) as f32;
        if alpha <= 0.0 {
            return;
        }
        let (scale, offset_y, rotation) = switcher_motion(
            switcher.style,
            switcher.reduced,
            progress,
            switcher.closing(),
        );
        let pivot = switcher.panel.loc + switcher.panel.size.downscale(2.0).to_point();
        let panel = transform_rect(switcher.panel, pivot, scale, offset_y);
        let panel_rotating = rotation.abs() > 1e-4;
        let start = self.elements.len();
        if let Some(title) = &switcher.title {
            let box_rect = Rectangle::new(
                switcher::title_at(switcher.panel, title.text.size),
                title.text.size,
            );
            let placed = transform_rect(box_rect, pivot, scale, offset_y);
            let ink = if glass {
                CardGlass::for_look(self.look).ink
            } else {
                title.ink
            };
            self.text(&title.text, placed.loc, (scale, scale), ink, alpha);
        }
        self.switcher_thumbnails(switcher, alpha, pivot, scale, offset_y, panel_rotating);
        self.switcher_highlight(switcher, pivot, scale, offset_y, alpha, glass);
        self.card_scaled(
            &switcher.card,
            panel,
            switcher::PANEL_RADIUS,
            scale,
            alpha,
            glass,
        );
        if panel_rotating {
            let rot = Rotation::new(
                rotation as f32,
                self.place
                    .physical(panel.loc + panel.size.downscale(2.0).to_point()),
            );
            for element in &mut self.elements[start..] {
                element.set_rotation(rot);
            }
        }
    }

    pub(super) fn card(
        &mut self,
        ids: &CardIds,
        frame: Rectangle<f64, Logical>,
        radius: f64,
        alpha: f32,
        glass: bool,
    ) {
        self.card_scaled(ids, frame, radius, 1.0, alpha, glass);
    }

    fn card_scaled(
        &mut self,
        ids: &CardIds,
        frame: Rectangle<f64, Logical>,
        resting_radius: f64,
        scale: f64,
        alpha: f32,
        glass: bool,
    ) {
        let shadow_radius = self.look.rounded(resting_radius) as i32;
        let radius = self.rounded(resting_radius) * scale;
        self.card_shadow_scaled(&ids.shadow, frame, shadow_radius, scale, alpha);
        let area = Rectangle::new(frame.loc - self.place.origin.to_f64(), frame.size);
        let radii = Radii::all(radius);
        if glass {
            let card = CardGlass::for_look(self.look);
            self.shape(RoundedRect::new(ids.fill, area, card.tint, radii, alpha));
        } else {
            self.plain_card((&ids.fill, &ids.rim), area, radii, alpha);
        }
    }

    pub(super) fn card_shadow(
        &mut self,
        ids: &SliceIds,
        frame: Rectangle<f64, Logical>,
        radius: i32,
        alpha: f32,
    ) {
        self.card_shadow_scaled(ids, frame, radius, 1.0, alpha);
    }

    fn card_shadow_scaled(
        &mut self,
        ids: &SliceIds,
        frame: Rectangle<f64, Logical>,
        radius: i32,
        scale: f64,
        alpha: f32,
    ) {
        let pieces = self.assets.shadows.elements(
            self.renderer,
            ids,
            Cast::Card { radius },
            frame,
            scale,
            (self.place.origin, self.place.scale),
            alpha,
        );
        for piece in pieces {
            self.picture(piece);
        }
    }

    fn plain_card(
        &mut self,
        (fill_id, rim): (&Id, &Id),
        area: Rectangle<f64, Logical>,
        radii: Radii,
        alpha: f32,
    ) {
        let look = CardGlass::for_look(self.look);
        self.shape(RoundedRect::new(*rim, area, look.plain_rim, radii, alpha).hollowed([1.0; 4]));
        self.shape(RoundedRect::new(*fill_id, area, look.plain, radii, alpha));
    }

    pub(super) fn snap_layouts(
        &mut self,
        output: &Output,
        layouts: Option<&SnapLayouts>,
        glass: bool,
    ) {
        let Some(layouts) = layouts.filter(|layouts| &layouts.output == output) else {
            return;
        };
        let progress = layouts.progress(self.now);
        let alpha = progress.clamp(0.0, 1.0) as f32;
        if alpha <= 0.0 {
            return;
        }
        let (scale, offset_y) =
            snap_layouts_motion(layouts.style, layouts.reduced, progress, layouts.closing());
        let pivot = layouts.panel.loc + layouts.panel.size.downscale(2.0).to_point();
        let panel = transform_rect(layouts.panel, pivot, scale, offset_y);
        let origin = self.place.origin.to_f64();
        let center_group = layouts.layout_count.saturating_sub(1) as f64 * 0.5;
        let [r, g, b, _] = meridian_accent::rgba(self.look.accent);
        for (index, part) in layouts.parts.iter().enumerate() {
            let hovered = layouts.hovered == Some(index);
            let color = if hovered {
                [r, g, b, 1.0]
            } else {
                snap_layouts::PART_COLOR
            };
            let mut area = transform_rect(part.area, pivot, scale, offset_y);
            if !layouts.reduced && layouts.style == MotionStyle::MagneticFan {
                area.loc.x += (1.0 - progress) * (part.group as f64 - center_group) * -10.0;
            }
            if !layouts.reduced && layouts.style == MotionStyle::StackLift {
                let hover_lift = part.hover_lift.value(self.now).max(0.0);
                area.loc.y -= 2.5 * hover_lift * f64::from(alpha);
            }
            self.shape(RoundedRect::new(
                part.id,
                Rectangle::new(area.loc - origin, area.size),
                color,
                Radii::all(self.rounded(snap_layouts::PART_RADIUS) * scale),
                alpha,
            ));
        }
        self.card_scaled(
            &layouts.card,
            panel,
            snap_layouts::PANEL_RADIUS,
            scale,
            alpha,
            glass,
        );
    }

    pub(super) fn curtain(&mut self, output: &Output, curtain: Option<&Curtain>) {
        let Some(curtain) = curtain else {
            return;
        };
        let alpha = curtain.alpha(self.now);
        let size = self.place.output_size(output);
        self.solid(
            curtain.id,
            Rectangle::from_size(size),
            [0.0, 0.0, 0.0, alpha],
        );
    }

    pub(super) fn idle_dim(&mut self, output: &Output, dim: Option<&IdleDim>) {
        let Some(dim) = dim else {
            return;
        };
        let size = self.place.output_size(output);
        self.solid(
            dim.id,
            Rectangle::from_size(size),
            [0.0, 0.0, 0.0, dim.alpha(self.now)],
        );
    }

    pub(super) fn theme_fade(&mut self, output: &Output, fade: Option<&ThemeFade>) {
        let Some((fade, alpha)) = fade.and_then(|fade| Some((fade, fade.alpha(self.now)?))) else {
            return;
        };
        let Some(picture) = fade
            .pictures
            .iter()
            .find(|picture| &picture.output == output)
        else {
            return;
        };
        let Some(transform) = theme_fade::turned(picture.transform, output.current_transform())
        else {
            return;
        };
        // Drawn in the display's colors already.
        let mut sampled = whole(&picture.texture);
        sampled.transform = transform;
        let mut element = Element::new(
            picture.id,
            Rectangle::from_size(self.place.output_size(output)),
            Draw::Texture(sampled),
        );
        element.alpha = alpha;
        self.elements.push(element);
    }

    pub(super) fn performance(
        &mut self,
        output: &Output,
        panel: Option<&performance::Panel>,
        glass: bool,
    ) {
        let Some(panel) = panel else {
            return;
        };
        let size = panel.card_size();
        let zone = map_of(output).usable().to_f64();
        let at = Point::from((
            (zone.loc.x + zone.size.w - size.w - performance::MARGIN).round(),
            zone.loc.y + performance::MARGIN,
        ));
        let ids = &panel.ids;
        let origin = self.place.origin.to_f64();
        let text = origin + at + Point::from((performance::PADDING, performance::PADDING));
        let glass_card = glass.then(|| CardGlass::for_look(self.look));
        let ink = glass_card.map_or(panel.ink, |card| card.ink);
        self.text(&panel.text, text, (1.0, 1.0), ink, 1.0);
        let shadow_radius = self.look.rounded(performance::RADIUS) as i32;
        let radius = self.rounded(performance::RADIUS);
        self.card_shadow(
            &ids.shadow,
            Rectangle::new(origin + at, size),
            shadow_radius,
            1.0,
        );
        let card = Rectangle::new(at, size);
        let radii = Radii::all(radius);
        if let Some(look) = glass_card {
            self.shape(RoundedRect::new(ids.tint, card, look.tint, radii, 1.0));
        } else {
            self.plain_card((&ids.tint, &ids.rim), card, radii, 1.0);
        }
    }

    pub(super) fn wallpaper(
        &mut self,
        output: &Output,
        shell: &Shell,
        bounds: Rectangle<i32, Logical>,
    ) {
        let fading = shell.wallpaper_fade.and_then(|fade| fade.alpha(self.now));
        match wallpaper::elements(
            self.renderer,
            &self.assets.wallpaper,
            output,
            &shell.wallpaper.look,
            shell.wallpaper.picture.as_ref(),
            bounds,
            fading,
        ) {
            Ok(elements) => {
                let target = Rectangle::from_size(self.place.output_size(output));
                for mut element in elements {
                    element.geometry = target;
                    if !element.opaque.is_empty() {
                        element.opaque = vec![target];
                    }
                    self.picture(element);
                }
            }
            Err(error) if !error.is_device_lost() => {
                tracing::warn!("cannot draw the wallpaper: {error}");
            }
            Err(_) => {}
        }
    }

    pub(super) fn lock(&mut self, output: &Output, locked: Option<&Locked>) -> bool {
        let Some(locked) = locked else {
            return false;
        };
        let shown = locked.shown(self.now);
        let size = self.place.output_size(output);
        if self.blackout.is_some() {
            self.solid(locked.cover, Rectangle::from_size(size), BLACK);
            return true;
        }
        if let Some(surface) = locked.surface_on(output) {
            self.surface_tree(surface, Point::default(), shown);
        }
        let cover = locked.cover_color().map(|channel| channel * shown);
        self.solid(locked.cover, Rectangle::from_size(size), cover);
        shown >= 1.0
    }

    pub(super) fn cursor(&mut self, cursor: &Cursor, pointer: Point<f64, Logical>) {
        self.cursor_with(cursor, &cursor.shown(), pointer);
    }

    pub(super) fn cursor_with(
        &mut self,
        cursor: &Cursor,
        image: &cursor::CursorImage,
        pointer: Point<f64, Logical>,
    ) {
        match image {
            cursor::CursorImage::Hidden => {}
            cursor::CursorImage::Surface(surface) => {
                if !surface.is_alive() {
                    return;
                }
                let hotspot = crate::seat::cursor::hotspot(surface);
                let origin = self
                    .place
                    .physical(pointer - hotspot.to_f64())
                    .to_i32_round()
                    .to_f64();
                self.surface_tree(surface, origin, 1.0);
            }
            cursor::CursorImage::Named(icon) => {
                let Some(frame) = cursor.frame(*icon, self.now) else {
                    return;
                };
                self.pixels(
                    &frame.buffer,
                    pointer - frame.hotspot,
                    Some(frame.size),
                    1.0,
                );
            }
        }
    }

    pub(super) fn drag_icon(&mut self, icon: &DragIcon, pointer: Point<f64, Logical>) {
        let place = self.place;
        let origin = (pointer - place.origin.to_f64() + icon.offset.to_f64())
            .to_physical_precise_round(place.scale)
            .to_f64();
        self.surface_tree(&icon.surface, origin, 1.0);
    }

    pub(super) fn method_popup(&mut self, surface: &WlSurface, at: Point<i32, Logical>) {
        let place = self.place;
        let origin = (at - place.origin)
            .to_physical_precise_round(place.scale)
            .to_f64();
        self.surface_tree(surface, origin, 1.0);
    }
}

fn transform_rect(
    rect: Rectangle<f64, Logical>,
    pivot: Point<f64, Logical>,
    scale: f64,
    offset_y: f64,
) -> Rectangle<f64, Logical> {
    Rectangle::new(
        Point::from((
            pivot.x + (rect.loc.x - pivot.x) * scale,
            pivot.y + (rect.loc.y - pivot.y) * scale + offset_y,
        )),
        Size::from((
            (rect.size.w * scale).max(1.0),
            (rect.size.h * scale).max(1.0),
        )),
    )
}

fn switcher_motion(
    style: MotionStyle,
    reduced: bool,
    progress: f64,
    closing: bool,
) -> (f64, f64, f64) {
    if reduced {
        return (1.0, 0.0, 0.0);
    }
    let bell = (PI * progress.clamp(0.0, 1.0)).sin();
    match style {
        MotionStyle::DepthPeel => (0.94 + 0.06 * progress, 0.0, 0.0),
        MotionStyle::MagneticFan => {
            let tilt_dir = if closing { -1.0 } else { 1.0 };
            (
                0.92 + 0.08 * progress,
                (1.0 - progress) * 14.0,
                (1.2 * bell * tilt_dir).to_radians(),
            )
        }
        MotionStyle::StackLift if closing => (0.96 + 0.04 * progress, (1.0 - progress) * 8.0, 0.0),
        MotionStyle::StackLift => (0.95 + 0.05 * progress + 0.025 * bell, -12.0 * bell, 0.0),
    }
}

fn snap_layouts_motion(
    style: MotionStyle,
    reduced: bool,
    progress: f64,
    closing: bool,
) -> (f64, f64) {
    if reduced {
        return (1.0, 0.0);
    }
    let bell = (PI * progress.clamp(0.0, 1.0)).sin();
    match style {
        MotionStyle::DepthPeel => (0.95 + 0.05 * progress, 0.0),
        MotionStyle::MagneticFan => (0.90 + 0.10 * progress, (1.0 - progress) * -10.0),
        MotionStyle::StackLift if closing => (0.96 + 0.04 * progress, (1.0 - progress) * -8.0),
        MotionStyle::StackLift => (1.0, (1.0 - progress) * -14.0 - 5.0 * bell),
    }
}
