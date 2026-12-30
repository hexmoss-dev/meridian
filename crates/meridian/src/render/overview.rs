use super::{
    BLACK, Painter, edges, icon,
    rounded::{Radii, RoundedRect},
    stream,
    titlebar::ICON_SIZE,
    wallpaper,
    window::Framing,
};
use crate::{
    animation::Pose,
    geometry::{Logical, Point, Rectangle, Transform},
    outputs::Output,
    overview::{self, Overview, WorkspaceThumbnail},
    scene::{Draw, Element, Id, Sampled},
    state::Shell,
    window::{CORNER_RADIUS, Window, WindowId},
    workspaces::{Row, WorkspaceId},
};
use meridian_vulkan::Texture;

struct Covered {
    workspace: WorkspaceId,
    frame: Rectangle<i32, Logical>,
    id: Id,
}

// Cards targeting at most half their resting size bake stretched canvases at
// half resolution, keeping Overview cards sharp while quartering VRAM.
const HALF_RES_CARD_SCALE: f64 = 0.55;
// Snaps frosted overview veil opacity near 1.0 so the backdrop turns opaque
// early and lets dock/bar glass sample the pre-frosted wallpaper directly.
const FROST_OPAQUE_SNAP: f32 = 0.995;

type WallpaperTexture = Option<(Id, Texture)>;

impl Painter<'_> {
    pub(super) fn paint_overview_chrome(&mut self, output: &Output, shell: &Shell) {
        let Some(overview) = shell.overview.as_ref() else {
            return;
        };
        if let Some((workspace, card, shown)) = overview.asking(output, self.now)
            && let Some(stream) = shell.streams.of_workspace(workspace)
            && let Some(question) = &stream.question
        {
            let alpha = shown * overview.chrome_alpha(self.now);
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
        self.overview_strip(output, overview, shell, &ringed);
    }

    pub(super) fn paint_overview_backdrop(
        &mut self,
        output: &Output,
        shell: &Shell,
        bounds: Rectangle<i32, Logical>,
    ) {
        let Some(overview) = shell.overview.as_ref() else {
            return;
        };
        self.overview_backdrop(output, overview, shell, bounds);
    }

    pub(super) fn overview_title(
        &mut self,
        clear_area: Rectangle<i32, Logical>,
        overview: &Overview,
        pose: Pose,
        glass: bool,
    ) {
        let Some(title) = &overview.title else {
            return;
        };
        let size = title.size.to_f64();
        let pill = overview::title_pill_rect(pose.frame, size, clear_area);
        let at = pill.loc;
        let alpha = overview.chrome_alpha(self.now);
        let text = at
            + Point::from((
                overview::TITLE_PAD_X,
                ((size.h - title.text.size.h) / 2.0).max(0.0),
            ));
        let rect = Rectangle::new(at - self.place.origin.to_f64(), size);
        let radii = Radii::all(size.h / 2.0);
        if glass {
            let card = crate::glass::CardGlass::for_look(self.look);
            self.text(&title.text, text, (1.0, 1.0), card.ink, alpha);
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
        let chrome_start = self.elements.len();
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
        let chrome_end = self.elements.len();
        self.rotate_elements(chrome_start..chrome_end, pose);
        let prev_resolution = self.stretch_resolution;
        self.stretch_resolution =
            spread_stretch_resolution(overview, window.id, window.frame(), pose);
        self.window(window, pose, dimmed);
        self.stretch_resolution = prev_resolution;
    }

    fn overview_close_button(&mut self, overview: &Overview, pose: Pose, glass: bool) {
        let alpha = overview.chrome_alpha(self.now);
        let hovered = glass && overview.close_hovered();
        let pressed = glass && overview.close_pressed();
        let area = overview::close_button_area(pose.frame, hovered, pressed);
        let origin = self.place.origin.to_f64();
        let (tint, ink) = if glass {
            let card = crate::glass::CardGlass::for_look(self.look);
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
            self.icon(overview.close_icon, icon.texture, icon_area, ink, alpha);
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
        let shown = overview.chrome_alpha(self.now);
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

    fn load_overview_wallpaper(
        &mut self,
        output: &Output,
        shell: &Shell,
        bounds: Rectangle<i32, Logical>,
        scrim: [f32; 4],
    ) -> (WallpaperTexture, WallpaperTexture) {
        let backing = wallpaper::backing(
            self.renderer,
            &self.assets.wallpaper,
            shell.desktop.glass.then_some(scrim),
            output,
            &shell.wallpaper.look,
            shell.wallpaper.picture.as_ref(),
            bounds,
            1,
        )
        .unwrap_or_else(|error| {
            if !error.is_device_lost() {
                tracing::warn!("cannot draw the wallpaper: {error}");
            }
            None
        });
        match backing {
            Some(backing) => (
                backing
                    .cards
                    .first()
                    .copied()
                    .map(|id| (id, backing.texture)),
                backing.frosted,
            ),
            None => (None, None),
        }
    }

    fn overview_backdrop(
        &mut self,
        output: &Output,
        overview: &Overview,
        shell: &Shell,
        bounds: Rectangle<i32, Logical>,
    ) {
        let backdrop = overview.backdrop_pose(self.now);
        let zoomed = backdrop.wallpaper_scale > 1.0 + 1e-6;
        if backdrop.dim_alpha <= 0.0 && backdrop.blur_alpha <= 0.0 && !zoomed {
            return;
        }
        let physical_area = Rectangle::from_size(self.place.output_size(output));
        let scrim = overview::backdrop_color(self.look.shell_is_dark());
        let (sharp, frosted) = self.load_overview_wallpaper(output, shell, bounds, scrim);
        let mut covered_by_frosted = false;
        if let Some((_, texture)) = frosted {
            let alpha = if backdrop.blur_alpha >= FROST_OPAQUE_SNAP {
                1.0
            } else {
                backdrop.blur_alpha
            };
            if alpha > 0.0 {
                let mut element = Element::new(
                    overview.dim,
                    physical_area,
                    Draw::Texture(zoomed_sample(&texture, backdrop.wallpaper_scale)),
                );
                element.alpha = alpha;
                if alpha >= 1.0 {
                    element.opaque = vec![physical_area];
                    covered_by_frosted = true;
                }
                self.picture(element);
            }
        } else if backdrop.dim_alpha > 0.0 {
            self.solid(
                overview.dim,
                physical_area,
                scrim.map(|c| c * backdrop.dim_alpha),
            );
        }
        if zoomed
            && !covered_by_frosted
            && let Some((id, texture)) = sharp
        {
            let mut element = Element::new(
                id,
                physical_area,
                Draw::Texture(zoomed_sample(&texture, backdrop.wallpaper_scale)),
            );
            element.opaque = vec![physical_area];
            self.picture(element);
        }
    }

    fn strip_marks(
        &mut self,
        thumbnail: &WorkspaceThumbnail,
        drawn_frame: Rectangle<f64, Logical>,
        wanting: bool,
        covered: &[Covered],
        shown: f32,
    ) {
        let origin = self.place.origin.to_f64();
        let [r, g, b, _] = meridian_accent::rgba(self.look.accent);
        let sx = drawn_frame.size.w / thumbnail.frame.size.w.max(1.0);
        let sy = drawn_frame.size.h / thumbnail.frame.size.h.max(1.0);
        for covered in covered
            .iter()
            .filter(|covered| covered.workspace == thumbnail.workspace)
        {
            if let Some(picture) = thumbnail.picture_of(covered.frame) {
                let rel = picture.loc - thumbnail.frame.loc;
                let loc = drawn_frame.loc + Point::from((rel.x * sx, rel.y * sy));
                let size = (picture.size.w * sx, picture.size.h * sy).into();
                self.shape(RoundedRect::new(
                    covered.id,
                    Rectangle::new(loc - origin, size),
                    BLACK,
                    Radii::default(),
                    shown,
                ));
            }
        }
        if wanting {
            let scale = sx.min(sy);
            let (across, inset) = (
                overview::ATTENTION_MARK * scale,
                overview::ATTENTION_INSET * scale,
            );
            let corner = Point::from((
                drawn_frame.loc.x + drawn_frame.size.w - inset - across,
                drawn_frame.loc.y + inset,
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
        (drawn_frame, radius): (Rectangle<f64, Logical>, f64),
        overview: &Overview,
        shell: &Shell,
        (wanting, covered, ringed): (&[WorkspaceId], &[Covered], &[Option<WorkspaceId>]),
        (origin, accent, shown): (Point<f64, Logical>, [f32; 4], f32),
    ) {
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
                (drawn_frame, radius),
                (active, closer, color),
                (shell.desktop.glass, shown),
            );
        }
        self.strip_marks(
            thumbnail,
            drawn_frame,
            wanting.contains(&thumbnail.workspace),
            covered,
            shown,
        );
        if let Some(ring) = ringed
            .iter()
            .rposition(|&ringed| ringed == Some(thumbnail.workspace))
        {
            self.overview_strip_ring(
                thumbnail,
                drawn_frame,
                origin,
                radius,
                ring,
                shown,
                shell.desktop.glass,
            );
        }
        if let Some(texture) = &thumbnail.texture {
            self.rounded_texture(
                thumbnail.element,
                drawn_frame,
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
        let strip_clip = edges(
            self.place
                .physical_rect(shell.overview_clear_area(output).to_f64()),
        );
        for (global_idx, thumbnail) in overview
            .strip
            .iter()
            .enumerate()
            .filter(|(_, thumbnail)| &thumbnail.output == output && thumbnail.texture.is_some())
        {
            let pose = overview.strip_thumbnail_pose(global_idx, self.now);
            if pose.alpha <= 0.004 {
                continue;
            }
            let drawn_frame = pose.applied(thumbnail.frame);
            let radius =
                Overview::picture_radius(thumbnail) * pose.scale_x.min(pose.scale_y).max(0.1);
            let start = self.elements.len();
            self.paint_strip_thumbnail(
                thumbnail,
                (drawn_frame, radius),
                overview,
                shell,
                (&wanting, &covered, ringed),
                (origin, accent, pose.alpha),
            );
            if pose.offset_y < -0.5 {
                for element in &mut self.elements[start..] {
                    element.clip_to(strip_clip);
                }
            }
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "draws the hollow luminous active or drop-target ring around one animated strip thumbnail"
    )]
    fn overview_strip_ring(
        &mut self,
        thumbnail: &WorkspaceThumbnail,
        frame: Rectangle<f64, Logical>,
        origin: Point<f64, Logical>,
        radius: f64,
        ring: usize,
        shown: f32,
        glass: bool,
    ) {
        let [r, g, b, _] = meridian_accent::rgba(self.look.accent);
        let reach = Point::from((overview::WORKSPACE_RING, overview::WORKSPACE_RING));
        let area = Rectangle::new(
            frame.loc - origin - reach,
            frame.size + reach.to_size().upscale(2.0),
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

fn zoomed_sample(texture: &Texture, scale: f64) -> Sampled<Texture> {
    let (width, height) = texture.size();
    let (w, h) = (f64::from(width), f64::from(height));
    let scale = scale.max(1.0);
    let src_w = w / scale;
    let src_h = h / scale;
    Sampled {
        image: texture.clone(),
        src: Rectangle::new(
            ((w - src_w) * 0.5, (h - src_h) * 0.5).into(),
            (src_w, src_h).into(),
        ),
        transform: Transform::Normal,
        content: None,
    }
}

pub(crate) fn spread_stretch_resolution(
    overview: &Overview,
    id: WindowId,
    real: Rectangle<i32, Logical>,
    pose: Pose,
) -> f64 {
    if real.size.w <= 0 || real.size.h <= 0 {
        return 1.0;
    }
    if overview
        .card_scale(id, real)
        .is_none_or(|scale| scale > HALF_RES_CARD_SCALE)
    {
        return 1.0;
    }
    if overview.active && !overview.scrubbing() {
        return 0.5;
    }
    let pose_scale = (pose.frame.size.w / f64::from(real.size.w))
        .max(pose.frame.size.h / f64::from(real.size.h));
    if pose_scale <= HALF_RES_CARD_SCALE {
        0.5
    } else {
        1.0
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
