use wayland_server::{Resource, protocol::wl_surface::WlSurface};

use super::{
    BLACK, CardIds, Painter, SCRATCHPAD_DIM, icon,
    rounded::{Radii, RoundedRect},
    shadow::{Cast, SliceIds},
    wallpaper, whole,
};
use crate::{
    cursor::{self, Cursor},
    curtain::Curtain,
    geometry::{Logical, Point, Rectangle, Size},
    glass::CardGlass,
    idle_dim::IdleDim,
    layers::map_of,
    lock::Locked,
    outputs::Output,
    overview, performance,
    scene::{Draw, Element, Id},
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
            if shell.desktop.glass {
                let ink = self.adaptive_glass(button.ids.fill).ink;
                self.icon_on_glass(button.icon, icon.texture, icon_area, ink, 1.0);
            } else {
                let ink = CardGlass::for_look(self.look).ink;
                self.icon(button.icon, icon.texture, icon_area, ink, 1.0);
            }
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

    fn switcher_thumbnails(&mut self, switcher: &Switcher, alpha: f32) {
        let origin = self.place.origin.to_f64();
        for thumbnail in &switcher.thumbnails {
            let Some(texture) = &thumbnail.texture else {
                continue;
            };
            if self
                .blackout
                .is_some_and(|out| out.contains(&thumbnail.window))
            {
                self.shape(RoundedRect::new(
                    thumbnail.element,
                    Rectangle::new(thumbnail.frame.loc - origin, thumbnail.frame.size),
                    BLACK,
                    Radii::default(),
                    alpha,
                ));
                continue;
            }
            self.texture(thumbnail.element, thumbnail.frame, texture, alpha);
        }
    }

    pub(super) fn switcher(&mut self, output: &Output, switcher: Option<&Switcher>, glass: bool) {
        let Some(switcher) = switcher.filter(|switcher| &switcher.output == output) else {
            return;
        };
        let alpha = switcher.alpha(self.now);
        if alpha <= 0.0 {
            return;
        }
        let origin = self.place.origin.to_f64();
        let card = if glass {
            self.adaptive_glass(switcher.card.fill)
        } else {
            CardGlass::for_look(self.look)
        };
        if let Some(title) = &switcher.title {
            let text = title.size.to_f64()
                - Size::from((2.0 * overview::TITLE_PAD_X, 2.0 * overview::TITLE_PAD_Y));
            let at = switcher::title_at(switcher.panel, text);
            if glass {
                self.text_on_glass(&title.text, at, (1.0, 1.0), card.ink, alpha);
            } else {
                self.text(&title.text, at, (1.0, 1.0), title.ink, alpha);
            }
        }
        self.switcher_thumbnails(switcher, alpha);
        if switcher.selected_slot().is_some() {
            let slot = switcher.highlight.value(self.now);
            let reach = Point::from((switcher::HIGHLIGHT, switcher::HIGHLIGHT));
            let area = Rectangle::new(
                slot.loc - origin - reach,
                slot.size + reach.to_size().upscale(2.0),
            );
            let radii = Radii::all(self.rounded(switcher::HIGHLIGHT_RADIUS));
            let tint = card.selected;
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
                tint,
                radii,
                alpha,
            ));
        }
        self.card(
            &switcher.card,
            switcher.panel,
            switcher::PANEL_RADIUS,
            alpha,
            glass,
        );
    }

    pub(super) fn card(
        &mut self,
        ids: &CardIds,
        frame: Rectangle<f64, Logical>,
        radius: f64,
        alpha: f32,
        glass: bool,
    ) {
        let shadow_radius = self.look.rounded(radius) as i32;
        let radius = self.rounded(radius);
        self.card_shadow(&ids.shadow, frame, shadow_radius, alpha);
        let area = Rectangle::new(frame.loc - self.place.origin.to_f64(), frame.size);
        let radii = Radii::all(radius);
        if glass {
            let card = self.adaptive_glass(ids.fill);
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
        let pieces = self.assets.shadows.elements(
            self.renderer,
            ids,
            Cast::Card { radius },
            frame,
            1.0,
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
        let alpha = layouts.alpha(self.now);
        if alpha <= 0.0 {
            return;
        }
        let origin = self.place.origin.to_f64();
        let [r, g, b, _] = meridian_accent::rgba(self.look.accent);
        for (index, part) in layouts.parts.iter().enumerate() {
            let color = if layouts.hovered == Some(index) {
                [r, g, b, 1.0]
            } else {
                snap_layouts::PART_COLOR
            };
            self.shape(RoundedRect::new(
                part.id,
                Rectangle::new(part.area.loc - origin, part.area.size),
                color,
                Radii::all(self.rounded(snap_layouts::PART_RADIUS)),
                alpha,
            ));
        }
        self.card(
            &layouts.card,
            layouts.panel,
            snap_layouts::PANEL_RADIUS,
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
        let adaptive = glass.then(|| self.adaptive_glass(ids.tint));
        if let Some(card) = adaptive {
            self.text_on_glass(&panel.text, text, (1.0, 1.0), card.ink, 1.0);
        } else {
            self.text(&panel.text, text, (1.0, 1.0), panel.ink, 1.0);
        }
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
        if let Some(look) = adaptive {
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
