use super::{
    BLACK, Painter, icon,
    rounded::{Radii, RoundedRect},
    stream,
    titlebar::ICON_SIZE,
    wallpaper, whole,
    window::Framing,
};
use crate::{
    animation::Pose,
    geometry::{Logical, Point, Rectangle},
    outputs::Output,
    overview::{self, Overview, WorkspaceThumbnail},
    scene::{Draw, Element, Id},
    state::Shell,
    window::{CORNER_RADIUS, Window, WindowId},
    workspaces::{Row, WorkspaceId},
};

struct Covered {
    workspace: WorkspaceId,
    frame: Rectangle<i32, Logical>,
    id: Id,
}

impl Painter<'_> {
    pub(super) fn paint_overview_backdrop(
        &mut self,
        output: &Output,
        shell: &Shell,
        bounds: Rectangle<i32, Logical>,
    ) {
        let Some(overview) = shell.overview.as_ref() else {
            return;
        };
        if let Some((workspace, card, shown)) = overview.asking(output, self.now)
            && let Some(stream) = shell.streams.of_workspace(workspace)
            && let Some(question) = &stream.question
        {
            let alpha = shown * overview.progress(self.now) as f32;
            self.stream_question(
                stream,
                (question, question.places(card)),
                shell.desktop.glass,
                alpha,
            );
        }
        let ringed = [
            shell.workspaces.row(&output.name()).map(Row::active),
            overview.drop_target(shell.pointer, self.now),
        ];
        self.overview_backdrop(output, overview, shell, bounds, &ringed);
    }
    pub(super) fn overview_title(
        &mut self,
        output: &Output,
        overview: &Overview,
        pose: Pose,
        glass: bool,
    ) {
        let Some(title) = &overview.title else {
            return;
        };
        let size = title.size.to_f64();
        let pill = overview::title_pill_rect(pose.frame, size, crate::layers::usable_area(output));
        let at = pill.loc;
        let alpha = overview.progress(self.now) as f32;
        let text = at
            + Point::from((
                overview::TITLE_PAD_X,
                ((size.h - title.text.size.h) / 2.0).max(0.0),
            ));
        let rect = Rectangle::new(at - self.place.origin.to_f64(), size);
        let radii = Radii::all(size.h / 2.0);
        if glass {
            let card = self.adaptive_glass(overview.title_pill);
            self.text_on_glass(&title.text, text, (1.0, 1.0), card.ink, alpha);
            self.card_shadow(
                &overview.title_shadow,
                pill,
                (size.h / 2.0).round() as i32,
                alpha,
            );
            self.shape(RoundedRect::new(
                overview.title_pill,
                rect,
                card.bar_tint,
                radii,
                alpha,
            ));
        } else {
            self.text(&title.text, text, (1.0, 1.0), title.ink, alpha);
            self.shape(RoundedRect::new(
                overview.title_pill,
                rect,
                overview::TITLE_PILL,
                radii,
                alpha,
            ));
        }
    }

    pub(super) fn spread_window(
        &mut self,
        window: &mut Window,
        pose: Pose,
        dimmed: f32,
        overview: &Overview,
        selected: Option<(WindowId, Pose)>,
        glass: bool,
    ) {
        if overview.closer() == Some(window.id) && self.rounded.is_none() {
            self.overview_close_button(overview, pose, glass);
        }
        let rim = overview.close_rim(window.id, self.now);
        if rim > 0.0 && self.rounded.is_none() {
            self.overview_close_rim(overview, pose, window.frame().size.w, rim);
        }
        if self.rounded.is_none() {
            self.overview_highlight(overview, window, selected, glass);
        }
        self.window(window, pose, dimmed);
    }

    fn overview_close_button(&mut self, overview: &Overview, pose: Pose, glass: bool) {
        let alpha = overview.progress(self.now) as f32;
        let hovered = glass && overview.close_hovered();
        let pressed = glass && overview.close_pressed();
        let area = overview::close_button_area(pose.frame, hovered, pressed);
        let origin = self.place.origin.to_f64();
        let (tint, ink) = if glass {
            let card = self.adaptive_glass(overview.close_button);
            if pressed {
                (card.destructive_pressed, overview::WHITE_INK)
            } else if hovered {
                (card.destructive, overview::WHITE_INK)
            } else {
                (card.bar_tint, card.ink)
            }
        } else {
            (overview::CLOSE_COLOR, overview::WHITE_INK)
        };
        let pixels = (ICON_SIZE * self.place.scale.x).ceil() as u32;
        let icon = self.assets.theme_icons.icon(
            &["window-close-symbolic"],
            icon::Drawing::square(pixels, self.place.scale.x),
        );
        if let Some(icon) = icon {
            let inset = (area.size.w - ICON_SIZE) / 2.0;
            let icon_area = Rectangle::new(
                area.loc - origin + Point::from((inset, inset)),
                (ICON_SIZE, ICON_SIZE).into(),
            );
            if glass && !hovered && !pressed {
                self.icon_on_glass(overview.close_icon, icon.texture, icon_area, ink, alpha);
            } else {
                self.icon(overview.close_icon, icon.texture, icon_area, ink, alpha);
            }
        }
        let radius = area.size.h / 2.0;
        if glass {
            self.card_shadow(&overview.close_shadow, area, radius as i32, alpha);
        }
        self.shape(RoundedRect::new(
            overview.close_button,
            Rectangle::new(area.loc - origin, area.size),
            tint,
            Radii::all(radius),
            alpha,
        ));
    }

    fn overview_close_rim(&mut self, overview: &Overview, pose: Pose, width: i32, alpha: f32) {
        let scale = if width > 0 {
            pose.frame.size.w / f64::from(width)
        } else {
            1.0
        };
        let reach = Point::from((overview::CLOSE_RIM, overview::CLOSE_RIM));
        let area = Rectangle::new(
            pose.frame.loc - self.place.origin.to_f64() - reach,
            pose.frame.size + reach.to_size().upscale(2.0),
        );
        let radius =
            self.rounded(f64::from(CORNER_RADIUS)) * scale * pose.round + overview::CLOSE_RIM;
        self.shape(
            RoundedRect::new(
                overview.close_rim,
                area,
                overview::CLOSE_RIM_COLOR,
                Radii::all(radius),
                alpha * pose.alpha,
            )
            .hollowed([overview::CLOSE_RIM; 4]),
        );
    }

    fn overview_highlight(
        &mut self,
        overview: &Overview,
        window: &Window,
        selected: Option<(WindowId, Pose)>,
        glass: bool,
    ) {
        let Some((_, pose)) = selected else {
            return;
        };
        let shown = overview.progress(self.now) as f32;
        let inner_radius = Framing::new(window, pose, self.live_corner_scale).radius();
        let dark = self.look.shell_is_dark();
        for shape in overview_highlight_shapes(
            (overview.highlight, overview.highlight_rim),
            pose.frame,
            self.place.origin.to_f64(),
            inner_radius,
            (dark, shown, glass),
        ) {
            self.shape(shape);
        }
    }

    fn overview_backdrop(
        &mut self,
        output: &Output,
        overview: &Overview,
        shell: &Shell,
        bounds: Rectangle<i32, Logical>,
        ringed: &[Option<WorkspaceId>],
    ) {
        let shown = overview.progress(self.now) as f32;
        self.overview_strip(output, overview, shell, ringed, shown);
        let glass = shell.desktop.glass;
        let cards = overview.cards(output, self.now);
        let backing = wallpaper::backing(
            self.renderer,
            &self.assets.wallpaper,
            glass,
            output,
            &shell.wallpaper.look,
            shell.wallpaper.picture.as_ref(),
            bounds,
            cards.iter().map(|card| card.index + 1).max().unwrap_or(0),
        )
        .unwrap_or_else(|error| {
            if !error.is_device_lost() {
                tracing::warn!("cannot draw the wallpaper: {error}");
            }
            None
        });
        for card in cards {
            self.card_layers(output, shell, &card, 1.0);
            if let Some(backing) = &backing {
                self.rounded_texture(
                    backing.cards[card.index],
                    card.frame,
                    &backing.texture,
                    (card.radius, true),
                    card.alpha,
                );
            }
        }
        let physical_area = Rectangle::from_size(self.place.output_size(output));
        let frosted = backing.and_then(|backing| backing.frosted);
        // The middle card grows out of the output, so what is under it
        // needs no fade of its own; with reduced motion the card only fades.
        let alpha = if shell.desktop.animations.reduced {
            shown
        } else {
            1.0
        };
        let color = overview::backdrop_color(self.look.shell_is_dark(), frosted.is_some());
        self.solid(overview.dim, physical_area, color.map(|c| c * alpha));
        if let Some((id, texture)) = frosted {
            let mut element = Element::new(id, physical_area, Draw::Texture(whole(&texture)));
            element.alpha = alpha;
            if alpha >= 1.0 {
                element.opaque = vec![physical_area];
            }
            self.picture(element);
        }
    }

    fn strip_marks(
        &mut self,
        thumbnail: &WorkspaceThumbnail,
        wanting: bool,
        covered: &[Covered],
        shown: f32,
    ) {
        let origin = self.place.origin.to_f64();
        let [r, g, b, _] = meridian_accent::rgba(self.look.accent);
        for covered in covered
            .iter()
            .filter(|covered| covered.workspace == thumbnail.workspace)
        {
            if let Some(picture) = thumbnail.picture_of(covered.frame) {
                self.shape(RoundedRect::new(
                    covered.id,
                    Rectangle::new(picture.loc - origin, picture.size),
                    BLACK,
                    Radii::default(),
                    shown,
                ));
            }
        }
        if wanting {
            let (across, inset) = (overview::ATTENTION_MARK, overview::ATTENTION_INSET);
            let frame = thumbnail.frame;
            let corner = Point::from((
                frame.loc.x + frame.size.w - inset - across,
                frame.loc.y + inset,
            ));
            self.shape(RoundedRect::new(
                thumbnail.mark,
                Rectangle::new(corner - origin, (across, across).into()),
                [r, g, b, 1.0],
                Radii::all(across / 2.0),
                shown,
            ));
        }
    }

    fn paint_strip_thumbnail(
        &mut self,
        thumbnail: &WorkspaceThumbnail,
        overview: &Overview,
        shell: &Shell,
        (wanting, covered, ringed): (&[WorkspaceId], &[Covered], &[Option<WorkspaceId>]),
        (origin, accent, shown): (Point<f64, Logical>, [f32; 4], f32),
    ) {
        let radius = overview.picture_radius(thumbnail);
        if let Some(stream) = shell.streams.of_workspace(thumbnail.workspace) {
            let active = shell.workspaces.is_active(thumbnail.workspace);
            let thrown = shell
                .windows
                .iter()
                .find(|window| window.workspace == thumbnail.workspace)
                .map_or(0.0, |window| overview.close_rim(window.id, self.now));
            let color = stream::ring_color([accent[0], accent[1], accent[2], 1.0], thrown);
            let closer = overview.stream_closer() == Some(thumbnail.workspace);
            self.stream_in_strip(
                stream,
                (thumbnail, radius),
                (active, closer, color),
                (shell.desktop.glass, shown),
            );
        }
        self.strip_marks(
            thumbnail,
            wanting.contains(&thumbnail.workspace),
            covered,
            shown,
        );
        if let Some(ring) = ringed
            .iter()
            .rposition(|&ringed| ringed == Some(thumbnail.workspace))
        {
            self.overview_strip_ring(thumbnail, origin, radius, ring, shown, shell.desktop.glass);
        }
        if let Some(texture) = &thumbnail.texture {
            self.rounded_texture(
                thumbnail.element,
                thumbnail.frame,
                texture,
                (radius, false),
                shown,
            );
        }
    }

    fn overview_strip(
        &mut self,
        output: &Output,
        overview: &Overview,
        shell: &Shell,
        ringed: &[Option<WorkspaceId>],
        shown: f32,
    ) {
        let wanting: Vec<WorkspaceId> = shell
            .windows
            .iter()
            .filter(|window| window.attention)
            .map(|window| window.workspace)
            .collect();
        let covered: Vec<Covered> = self.blackout.map_or_else(Vec::new, |out| {
            shell
                .windows
                .iter()
                .filter(|window| out.contains(&window.id))
                .map(|window| Covered {
                    workspace: window.workspace,
                    frame: window.frame(),
                    id: window.ids.blackout_picture,
                })
                .collect()
        });
        let origin = self.place.origin.to_f64();
        let accent = meridian_accent::rgba(self.look.accent);
        for thumbnail in overview
            .strip
            .iter()
            .filter(|thumbnail| &thumbnail.output == output && thumbnail.texture.is_some())
        {
            self.paint_strip_thumbnail(
                thumbnail,
                overview,
                shell,
                (&wanting, &covered, ringed),
                (origin, accent, shown),
            );
        }
    }

    fn overview_strip_ring(
        &mut self,
        thumbnail: &WorkspaceThumbnail,
        origin: Point<f64, Logical>,
        radius: f64,
        ring: usize,
        shown: f32,
        glass: bool,
    ) {
        let [r, g, b, _] = meridian_accent::rgba(self.look.accent);
        let reach = Point::from((overview::WORKSPACE_RING, overview::WORKSPACE_RING));
        let area = Rectangle::new(
            thumbnail.frame.loc - origin - reach,
            thumbnail.frame.size + reach.to_size().upscale(2.0),
        );
        let radii = Radii::all(radius + overview::WORKSPACE_RING);
        let dark = self.look.shell_is_dark();
        if glass {
            let (fill, rim) = if ring == 0 {
                (
                    overview::glass_highlight_fill(dark),
                    overview::glass_highlight_rim(dark),
                )
            } else {
                ([r * 0.72, g * 0.72, b * 0.72, 0.72], [r, g, b, 1.0])
            };
            self.shape(
                RoundedRect::new(thumbnail.ring_rim, area, rim, radii, shown)
                    .hollowed([overview::HIGHLIGHT_RIM; 4]),
            );
            self.shape(
                RoundedRect::new(thumbnail.ring, area, fill, radii, shown)
                    .hollowed([overview::WORKSPACE_RING; 4]),
            );
        } else {
            let color = if ring == 0 {
                overview::highlight_color(dark)
            } else {
                [r, g, b, 1.0]
            };
            self.shape(
                RoundedRect::new(thumbnail.ring, area, color, radii, shown)
                    .hollowed([overview::WORKSPACE_RING; 4]),
            );
        }
    }
}

pub(super) fn overview_highlight_shapes(
    (highlight, highlight_rim): (Id, Id),
    frame: Rectangle<f64, Logical>,
    origin: Point<f64, Logical>,
    inner_radius: f64,
    (dark, shown, glass): (bool, f32, bool),
) -> Vec<RoundedRect> {
    let reach = Point::from((overview::HIGHLIGHT, overview::HIGHLIGHT));
    let area = Rectangle::new(
        frame.loc - origin - reach,
        frame.size + reach.to_size().upscale(2.0),
    );
    let radii = Radii::all(inner_radius + overview::HIGHLIGHT);
    if glass {
        vec![
            RoundedRect::new(
                highlight_rim,
                area,
                overview::glass_highlight_rim(dark),
                radii,
                shown,
            )
            .hollowed([overview::HIGHLIGHT_RIM; 4]),
            RoundedRect::new(
                highlight,
                area,
                overview::glass_highlight_fill(dark),
                radii,
                shown,
            )
            .hollowed([overview::HIGHLIGHT; 4]),
        ]
    } else {
        vec![
            RoundedRect::new(
                highlight,
                area,
                overview::highlight_color(dark),
                radii,
                shown,
            )
            .hollowed([overview::HIGHLIGHT; 4]),
        ]
    }
}
