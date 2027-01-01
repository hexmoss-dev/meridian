//! One shape of glass as the output draws it: the blur of what is behind,
//! cut to the shape and kept within the contrast what goes over it needs.

use std::rc::Rc;

use meridian_vulkan::Texture;

use crate::{
    OutputElement,
    color::NamedPrimaries,
    geometry::{Logical, Physical, Rectangle, Transform},
    gpu::programs::{glass, glass_inside},
    scene::{Content, Draw, Element, History, Id, Input, Sampled},
    target::Target,
};

/// What shows through glass is kept within reach of what goes over it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Contrast {
    #[default]
    None,
    /// Light content goes over it: what shows through is kept dark enough.
    Dark,
    /// Dark content goes over it: what shows through is kept light enough.
    Light,
    /// Continuous neutral optical transmission without dark-ceiling clamping
    /// or milky lifting.
    Adaptive,
    /// Unattenuated clear optical transmission for ink-free lenses and previews.
    Clear,
    /// Soft dark-scheme adaptive optical contrast with shadow floor lift and
    /// gentle highlight compression, keeping adaptive ink polarity.
    AdaptiveDark,
}

impl Contrast {
    /// Whether this glass probes backdrop luminance for adaptive foreground
    /// ink polarity and legibility shadows.
    #[must_use]
    pub const fn is_adaptive(self) -> bool {
        matches!(self, Self::Adaptive | Self::AdaptiveDark)
    }

    /// What keeps a blur drawn with no contrast within the bounds glass
    /// keeps, over any backdrop: black or white, premultiplied, laid over
    /// it.
    pub fn veil(self) -> Option<[f32; 4]> {
        match self {
            Self::None | Self::Adaptive | Self::Clear | Self::AdaptiveDark => None,
            Self::Dark => Some([0.0, 0.0, 0.0, 0.6]),
            Self::Light => Some([0.6, 0.6, 0.6, 0.6]),
        }
    }
}

/// Physical inward crown-glass bevel refraction derived smoothly from clarity:
/// gentle curvature at matte frost (`0.0`), lush bevel at default (`0.25`),
/// up to full crown-glass crystal bevel and catchlight (`1.0`).
#[must_use]
pub fn derived_refraction(clarity: f32) -> f32 {
    let c = clarity.clamp(0.0, 1.0);
    0.15 + 0.85 * c
}

/// Optical Beer-Lambert thickness factor for `glass.frag`: lighter (`0.0`) for
/// bar-level frost (`<= 2`), dense (`1.0`) for card and menu glass (`>= 3`).
#[must_use]
pub const fn glass_thickness(frost: u32) -> f32 {
    if frost <= 2 { 0.0 } else { 1.0 }
}

/// How glass shows what is behind it, as the desktop's settings have it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Optics {
    /// From 0, frosted, to 1, as clear as glass gets.
    pub clarity: f64,
}

impl Optics {
    /// Physical inward bevel refraction derived from [`Self::clarity`].
    #[must_use]
    pub fn refraction(self) -> f32 {
        derived_refraction(self.clarity as f32)
    }
}

impl Default for Optics {
    fn default() -> Self {
        Self { clarity: 0.25 }
    }
}

/// A rounded rectangle of glass, in the surface's coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shape {
    pub rect: Rectangle<i32, Logical>,
    /// Top left, top right, bottom right, bottom left. A negative one
    /// flares out along the edge the glass hangs from, as
    /// [`Placed::radii`] has it.
    pub radii: [i32; 4],
    /// Below 1, what is behind shows through the blur too.
    pub opacity: f32,
}

/// A shape of glass as it is drawn on the output.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
    /// In the output's pixels.
    pub rect: Rectangle<f64, Physical>,
    /// Top left, top right, bottom right, bottom left. A negative one
    /// flares out along the edge the glass hangs from: past the side,
    /// along the edge above or below, or, where both corners at its left
    /// or right flare, past the top or bottom, along the edge beside it.
    pub radii: [f64; 4],
    pub opacity: f32,
    /// How far up from its bottom edge it fades out, in the output's
    /// pixels.
    pub fade: f64,
    /// The output's pixels a logical pixel of the shape spans.
    pub scale: f64,
    /// Top, right, bottom, left: the sides at the edge of the display,
    /// which run on past it.
    pub at_edge: [bool; 4],
}

impl Placed {
    /// Whether its flares go past its top and bottom, along an edge at its
    /// left or right: both corners at one of those sides flare.
    pub fn upright(&self) -> bool {
        let [top_left, top_right, bottom_right, bottom_left] = self.radii;
        (top_left < 0.0 && bottom_left < 0.0) || (top_right < 0.0 && bottom_right < 0.0)
    }

    /// Top, right, bottom, left: the sides that run on into what is beside
    /// them and bend nothing. Those at the edge of the display, those a
    /// flare at either end goes past or along, and the bottom where it
    /// fades out.
    pub fn runs_on(&self) -> [bool; 4] {
        let [top_left, top_right, bottom_right, bottom_left] =
            self.radii.map(|radius| radius < 0.0);
        let [top, right, bottom, left] = self.at_edge;
        [
            top || top_left || top_right,
            right || top_right || bottom_right,
            bottom || bottom_left || bottom_right || self.fade > 0.0,
            left || top_left || bottom_left,
        ]
    }

    /// The rectangle with the flares of its corners beside it.
    pub fn extent(&self) -> Rectangle<f64, Physical> {
        let [top_left, top_right, bottom_right, bottom_left] =
            self.radii.map(|radius| (-radius).max(0.0));
        let rect = self.rect;
        if self.upright() {
            let above = top_left.max(top_right);
            let below = bottom_left.max(bottom_right);
            return Rectangle::new(
                (rect.loc.x, rect.loc.y - above).into(),
                (rect.size.w, rect.size.h + above + below).into(),
            );
        }
        let left = top_left.max(bottom_left);
        let right = top_right.max(bottom_right);
        Rectangle::new(
            (rect.loc.x - left, rect.loc.y).into(),
            (rect.size.w + left + right, rect.size.h).into(),
        )
    }

    /// How deep the convex squircle bevel along its edge is and its physical
    /// slab thickness, both in the output's pixels, scaled smoothly by a curved
    /// refraction response (zero thickness at `refraction == 0`).
    ///
    /// Spans 35% of the shorter side clamped to 4..=28 logical pixels through
    /// 50% refraction (opening smoothly past 50% up to 40% / 34 logical px at
    /// full refraction), with slab thickness up to `min(3.2 * bezel, 96)`
    /// logical px (opening to `min(3.8 * bezel, 112)` at full refraction)
    /// scaled by `refraction^0.55`.
    pub fn bevel(&self, refraction: f32) -> (f64, f64) {
        let shorter = self.rect.size.w.min(self.rect.size.h);
        let scale = self.scale.max(f64::EPSILON);
        let logical = shorter / scale;
        let amount = f64::from(refraction.clamp(0.0, 1.0));
        let u = ((amount - 0.5) * 2.0).clamp(0.0, 1.0);
        let hi = u * u * (3.0 - 2.0 * u);
        let curve = if amount > 0.0 { amount.powf(0.55) } else { 0.0 };
        let bezel =
            ((logical * (0.35 + 0.05 * hi)).clamp(4.0, 28.0 + 6.0 * hi) * scale).min(shorter * 0.5);
        let thickness = (bezel * (3.2 + 0.6 * hi)).min((96.0 + 16.0 * hi) * scale) * curve;
        (bezel.max(0.0), thickness.max(0.0))
    }

    /// How far from where it is what its bent edge shows can lie, dispersion
    /// included, in the output's pixels.
    pub fn bend_reach(&self, refraction: f32) -> i32 {
        let (bezel, thickness) = self.bevel(refraction);
        if thickness > 0.0 {
            // Convex squircle IOR 1.5 displacement peaks <= (T + 0.35*min(B, T)) * 1.12;
            // 1.19 adds clear-lens corner dispersion (+5%) margin.
            ((thickness + 0.35 * bezel.min(thickness)) * 1.19).ceil() as i32 + 2
        } else {
            0
        }
    }

    /// Minimum inward pixel distance from each free side (`[top, right, bottom, left]`)
    /// sampled by primary refracted rays.
    #[must_use]
    pub fn inward_sample_margin(&self, refraction: f32) -> [i32; 4] {
        if self.opacity < 1.0 {
            return [0; 4];
        }
        let (bezel, thickness) = self.bevel(refraction);
        if thickness <= 0.0 || bezel <= 0.0 {
            return [0; 4];
        }
        let k = thickness / bezel;
        // 0.5 px reserve covers the radial AA offset along the edge normal.
        let base = (bezel * (0.55 * k / (k + 0.6)) - 0.5).floor().max(0.0) as i32;
        if base == 0 {
            return [0; 4];
        }
        let runs_on = self.runs_on();
        let side_margin = |side: usize, (r_a, adj_a): (f64, usize), (r_b, adj_b): (f64, usize)| {
            if runs_on[side] {
                return 0;
            }
            let mut margin = base;
            if !runs_on[adj_a] {
                margin = margin.min(r_a.max(0.0).floor() as i32);
            }
            if !runs_on[adj_b] {
                margin = margin.min(r_b.max(0.0).floor() as i32);
            }
            margin
        };
        [
            side_margin(0, (self.radii[0], 3), (self.radii[1], 1)),
            side_margin(1, (self.radii[1], 0), (self.radii[2], 2)),
            side_margin(2, (self.radii[2], 1), (self.radii[3], 3)),
            side_margin(3, (self.radii[3], 2), (self.radii[0], 0)),
        ]
    }

    fn inside(&self, refraction: f32, rimmed: bool) -> Option<Rectangle<i32, Physical>> {
        let (bezel, bend) = self.bevel(refraction);
        let rim = if rimmed {
            5.0 * self.scale.max(1.0)
        } else {
            0.0
        };
        let inset = if bend > 0.0 { bezel.max(rim) } else { rim };
        let [top_on, right_on, bottom_on, left_on] = self.runs_on();
        let depth = |runs_on: bool| if runs_on { 0.0 } else { inset };
        let [top_left, top_right, bottom_right, bottom_left] =
            self.radii.map(|radius| radius.max(0.0));
        let rect = self.rect;
        let left = (rect.loc.x + top_left.max(bottom_left).max(depth(left_on)) + 1.0).ceil();
        let top = (rect.loc.y + top_left.max(top_right).max(depth(top_on)) + 1.0).ceil();
        let right =
            (rect.loc.x + rect.size.w - top_right.max(bottom_right).max(depth(right_on)) - 1.0)
                .floor();
        let bottom = (rect.loc.y + rect.size.h
            - (bottom_left.max(bottom_right).max(depth(bottom_on)) + 1.0).max(self.fade))
        .floor();
        (right > left && bottom > top).then(|| {
            Rectangle::new(
                (left as i32, top as i32).into(),
                ((right - left) as i32, (bottom - top) as i32).into(),
            )
        })
    }

    fn inside_with_clip(
        &self,
        refraction: f32,
        rimmed: bool,
        clip: Option<(Rectangle<f64, Physical>, [f64; 4])>,
    ) -> Option<Rectangle<i32, Physical>> {
        let inside = self.inside(refraction, rimmed)?;
        match clip {
            Some(clip) => trim_inside_for_clip(inside, clip),
            None => Some(inside),
        }
    }
}

fn trim_inside_for_clip(
    mut rect: Rectangle<i32, Physical>,
    (clip, radii): (Rectangle<f64, Physical>, [f64; 4]),
) -> Option<Rectangle<i32, Physical>> {
    const CONTINUOUS: f64 = 1.4;
    let cx = clip.loc.x;
    let cy = clip.loc.y;
    let cr = clip.loc.x + clip.size.w;
    let cb = clip.loc.y + clip.size.h;
    let clip_inner = Rectangle::new(
        (cx.ceil() as i32, cy.ceil() as i32).into(),
        (
            (cr.floor() as i32 - cx.ceil() as i32).max(0),
            (cb.floor() as i32 - cy.ceil() as i32).max(0),
        )
            .into(),
    );
    rect = rect.intersection(clip_inner)?;
    let max_span = clip.size.w.min(clip.size.h) * 0.5;
    let span = |radius: f64| (radius.max(0.0) * CONTINUOUS).min(max_span).ceil() as i32;
    for (s, is_left, is_top) in [
        (span(radii[0]), true, true),
        (span(radii[1]), false, true),
        (span(radii[2]), false, false),
        (span(radii[3]), true, false),
    ] {
        if s <= 0 {
            continue;
        }
        let corner_x = if is_left {
            cx.floor() as i32
        } else {
            cr.ceil() as i32 - s
        };
        let corner_y = if is_top {
            cy.floor() as i32
        } else {
            cb.ceil() as i32 - s
        };
        let corner = Rectangle::new((corner_x, corner_y).into(), (s, s).into());
        if !rect.overlaps(corner) {
            continue;
        }
        let (l, t, r, b) = (
            rect.loc.x,
            rect.loc.y,
            rect.loc.x + rect.size.w,
            rect.loc.y + rect.size.h,
        );
        let h_cut = if is_left {
            let nl = l.max(corner_x + s + 1);
            (r > nl).then(|| Rectangle::new((nl, t).into(), (r - nl, b - t).into()))
        } else {
            let nr = r.min(corner_x - 1);
            (nr > l).then(|| Rectangle::new((l, t).into(), (nr - l, b - t).into()))
        };
        let v_cut = if is_top {
            let nt = t.max(corner_y + s + 1);
            (b > nt).then(|| Rectangle::new((l, nt).into(), (r - l, b - nt).into()))
        } else {
            let nb = b.min(corner_y - 1);
            (nb > t).then(|| Rectangle::new((l, t).into(), (r - l, nb - t).into()))
        };
        let area = |candidate: Option<Rectangle<i32, Physical>>| {
            candidate.map_or(0_i64, |c| i64::from(c.size.w) * i64::from(c.size.h))
        };
        rect = if area(h_cut) >= area(v_cut) {
            h_cut
        } else {
            v_cut
        }?;
    }
    Some(rect)
}

/// The blur behind one shape of glass.
#[derive(Debug, Clone)]
pub struct Pane {
    pub id: Id,
    /// Its inside's, drawn on its own clear of the corners.
    pub inside_id: Id,
    /// In light, over `area`: as large, or smaller and sampled up.
    pub blur: Texture,
    /// The blur's changes.
    pub history: Rc<History>,
    /// Where the blur is on the output, in its pixels.
    pub area: Rectangle<i32, Physical>,
    pub shape: Placed,
    pub contrast: Contrast,
    /// From 0, frosted, to 1, as clear as glass gets.
    pub clarity: f32,
    /// From 0, straight through, to 1, how far its edge bends what is
    /// behind.
    pub refraction: f32,
    /// Optical Beer-Lambert thickness: 0 for lighter bar glass, 1 for dense
    /// card and menu glass.
    pub thickness: f32,
    /// SDR white in the blur's light: 1, but for a display in HDR.
    pub white: f32,
    /// Whether the perimeter draws the optical glass rim.
    pub rimmed: bool,
    /// Whether this pane is a crystal-clear refractive optical lens over an
    /// unblurred gamma-encoded backdrop (`frost == 0`) with no frosted veiling.
    pub lens: bool,
    /// Optional enclosing rounded window clip in output pixels.
    pub clip: Option<(Rectangle<f64, Physical>, [f64; 4])>,
    /// Renormalize blurred premultiplied alpha when the backdrop cleared
    /// transparent outside the window's rounded corners.
    pub normalize_alpha: bool,
    /// The unblurred backdrop over `area`, when the pane is translucent on
    /// an opaque display target: placed opaque directly under `inside` so
    /// elements behind the fading glass are culled instead of redrawn.
    pub behind: Option<(Id, Texture, Rc<History>)>,
    /// Optional premultiplied surface tint blended over the glass inside the
    /// same anti-aliased mask.
    pub tint: [f32; 4],
}

impl Pane {
    /// Its edges and corners, and apart from them its inside, cheaper to
    /// draw.
    pub fn elements(self) -> Vec<OutputElement> {
        self.elements_with_luma(false)
    }

    /// As [`Self::elements`], selecting BT.2020 luma weights when `target`
    /// uses BT.2020 primaries.
    pub fn elements_for(self, target: &Target) -> Vec<OutputElement> {
        let bt2020 = target.description.named == Some(NamedPrimaries::Bt2020)
            || target.description.primaries == NamedPrimaries::Bt2020.primaries();
        self.elements_with_luma(bt2020)
    }

    fn params_for(&self, bt2020: bool) -> glass::Params {
        let origin = self.shape.rect.loc - self.area.loc.to_f64();
        let size = self.shape.rect.size;
        let (bezel, bend) = self.shape.bevel(self.refraction);
        let (clip_origin, clip_size, clip_radii) = match self.clip {
            Some((clip_rect, clip_radii)) => {
                let clip_loc = clip_rect.loc - self.area.loc.to_f64();
                (
                    [clip_loc.x as f32, clip_loc.y as f32],
                    [clip_rect.size.w as f32, clip_rect.size.h as f32],
                    clip_radii.map(|radius| radius as f32),
                )
            }
            None => ([0.0; 2], [0.0; 2], [0.0; 4]),
        };
        glass::Params {
            bezel: bezel as f32,
            bend: bend as f32,
            runs_on: self
                .shape
                .runs_on()
                .map(|runs_on| if runs_on { 1.0 } else { 0.0 }),
            upright: if self.shape.upright() { 1.0 } else { 0.0 },
            scale: self.shape.scale.max(1.0) as f32,
            rimmed: if self.rimmed { 1.0 } else { 0.0 },
            lens: if self.lens { 1.0 } else { 0.0 },
            refraction: self.refraction.clamp(0.0, 1.0),
            normalize_alpha: if self.normalize_alpha { 1.0 } else { 0.0 },
            thickness: self.thickness.clamp(0.0, 1.0),
            clip_origin,
            clip_size,
            clip_radii,
            surface_tint: self.tint,
            ..pane_params_in(
                self.area.size.to_f64(),
                (origin.x, origin.y),
                (size.w, size.h),
                (self.shape.radii, self.shape.fade),
                self.contrast,
                self.clarity,
                self.white,
                bt2020,
            )
        }
    }

    fn sampled_in(
        &self,
        image: &Texture,
        history: &Rc<History>,
        drawn: Rectangle<i32, Physical>,
    ) -> Sampled<Texture> {
        let (width, height) = image.size();
        let across = f64::from(width) / f64::from(self.area.size.w.max(1));
        let down = f64::from(height) / f64::from(self.area.size.h.max(1));
        let src = Rectangle::new(
            (
                f64::from(drawn.loc.x - self.area.loc.x) * across,
                f64::from(drawn.loc.y - self.area.loc.y) * down,
            )
                .into(),
            (
                f64::from(drawn.size.w) * across,
                f64::from(drawn.size.h) * down,
            )
                .into(),
        );
        Sampled {
            image: image.clone(),
            src,
            transform: Transform::Normal,
            content: Some(Content::of(history)),
        }
    }

    fn magnification_reach(&self) -> i32 {
        if !self.lens {
            return 0;
        }
        let r = self.refraction.clamp(0.0, 1.0);
        let mag_k = 0.20 * r.max(0.5);
        if mag_k <= 0.0 {
            return 0;
        }
        let [top_on, right_on, bottom_on, left_on] = self.shape.runs_on();
        let half_w = if !left_on && !right_on {
            self.shape.rect.size.w * 0.5
        } else {
            0.0
        };
        let half_h = if !top_on && !bottom_on {
            self.shape.rect.size.h * 0.5
        } else {
            0.0
        };
        let max_axis = half_w.max(half_h);
        if max_axis > 0.0 {
            (max_axis * f64::from(mag_k)).ceil() as i32 + 1
        } else {
            0
        }
    }

    fn rimmed_element(
        &self,
        geometry: Rectangle<i32, Physical>,
        inside: Option<Rectangle<i32, Physical>>,
        params: &glass::Params,
    ) -> OutputElement {
        let rim_draw = Draw::effect(
            &glass::SHADER,
            params,
            Input::Texture(self.sampled_in(&self.blur, &self.history, geometry)),
        );
        let mut rimmed = Element::new(self.id, geometry, rim_draw);
        rimmed.alpha = self.shape.opacity;
        rimmed.hole = inside;
        rimmed.reach = self
            .shape
            .bend_reach(self.refraction)
            .max(self.magnification_reach());
        rimmed
    }

    fn inside_element(
        &self,
        inside: Rectangle<i32, Physical>,
        params: &glass::Params,
    ) -> OutputElement {
        let mut element = Element::new(
            self.inside_id,
            inside,
            Draw::effect(
                &glass_inside::SHADER,
                params,
                Input::Texture(self.sampled_in(&self.blur, &self.history, inside)),
            ),
        );
        element.alpha = self.shape.opacity;
        element.reach = self.magnification_reach();
        // What is behind is drawn on the wallpaper's color, so its
        // blur hides all under it.
        if self.shape.opacity >= 1.0 {
            element.opaque = vec![inside];
        }
        element
    }

    fn elements_with_luma(self, bt2020: bool) -> Vec<OutputElement> {
        let geometry = self.shape.extent().to_i32_up();
        let params = self.params_for(bt2020);
        let inside = self
            .shape
            .inside_with_clip(self.refraction, self.rimmed, self.clip)
            .filter(|inside| geometry.contains_rect(*inside));
        let rimmed = self.rimmed_element(geometry, inside, &params);
        let inside = inside.map(|rect| self.inside_element(rect, &params));
        let sharp_behind = inside
            .as_ref()
            .filter(|_| self.shape.opacity > 0.0 && self.shape.opacity < 1.0)
            .zip(self.behind)
            .and_then(|(inside_el, behind)| sharp_behind(inside_el.geometry, self.area, behind));
        [rimmed]
            .into_iter()
            .chain(inside)
            .chain(sharp_behind)
            .collect()
    }
}

fn sharp_behind(
    inside: Rectangle<i32, Physical>,
    area: Rectangle<i32, Physical>,
    (id, texture, history): (Id, Texture, Rc<History>),
) -> Option<OutputElement> {
    let covered = inside.intersection(area)?;
    let (width, height) = texture.size();
    let across = f64::from(width) / f64::from(area.size.w.max(1));
    let down = f64::from(height) / f64::from(area.size.h.max(1));
    let src = Rectangle::new(
        (
            f64::from(covered.loc.x - area.loc.x) * across,
            f64::from(covered.loc.y - area.loc.y) * down,
        )
            .into(),
        (
            f64::from(covered.size.w) * across,
            f64::from(covered.size.h) * down,
        )
            .into(),
    );
    let mut element = Element::new(
        id,
        covered,
        Draw::Texture(Sampled {
            image: texture,
            src,
            transform: Transform::Normal,
            content: Some(Content::of(&history)),
        }),
    );
    element.opaque = vec![covered];
    Some(element)
}

/// What glass.frag takes, all in the blur's pixels: its size, where the
/// shape is on it, how its corners round and how far up it fades out; how
/// clear it is, and where SDR white is in its light; glass that bends
/// nothing.
pub fn pane_params(
    blur: crate::geometry::Size<f64, Physical>,
    origin: (f64, f64),
    size: (f64, f64),
    (radii, fade): ([f64; 4], f64),
    contrast: Contrast,
    clarity: f32,
    white: f32,
) -> glass::Params {
    pane_params_in(
        blur,
        origin,
        size,
        (radii, fade),
        contrast,
        clarity,
        white,
        false,
    )
}

/// As [`pane_params`], using BT.2020 luma weights when `bt2020` is true.
#[expect(
    clippy::too_many_arguments,
    reason = "mirrors pane_params with an explicit BT.2020 luma flag"
)]
pub fn pane_params_in(
    blur: crate::geometry::Size<f64, Physical>,
    origin: (f64, f64),
    size: (f64, f64),
    (radii, fade): ([f64; 4], f64),
    contrast: Contrast,
    clarity: f32,
    white: f32,
    bt2020: bool,
) -> glass::Params {
    let contrast: f32 = match contrast {
        Contrast::None => 0.0,
        Contrast::Dark => 1.0,
        Contrast::Light => 2.0,
        Contrast::Adaptive => 3.0,
        Contrast::Clear => 4.0,
        Contrast::AdaptiveDark => 5.0,
    };
    let white = if bt2020 { -white.abs() } else { white };
    glass::Params {
        blur_size: [blur.w as f32, blur.h as f32],
        shape_origin: [origin.0 as f32, origin.1 as f32],
        shape_size: [size.0 as f32, size.1 as f32],
        radii: radii.map(|radius| radius as f32),
        fade: fade as f32,
        contrast,
        clarity,
        white,
        bezel: 0.0,
        bend: 0.0,
        runs_on: [0.0; 4],
        upright: 0.0,
        scale: 1.0,
        rimmed: 0.0,
        lens: 0.0,
        refraction: 0.0,
        normalize_alpha: 0.0,
        thickness: 1.0,
        clip_origin: [0.0; 2],
        clip_size: [0.0; 2],
        clip_radii: [0.0; 4],
        surface_tint: [0.0; 4],
    }
}

fn eligible_for_glass_tint(
    fill: &OutputElement,
    shape: &Placed,
    clip: Option<Rectangle<i32, Physical>>,
) -> bool {
    shape.opacity >= 1.0
        && shape.fade <= 0.0
        && fill.alpha >= 1.0
        && fill.clip == clip
        && fill.hole.is_none()
        && shape.radii.iter().all(|&radius| radius >= 0.0)
}

fn rect_matches_within(a: Rectangle<f64, Physical>, b: Rectangle<f64, Physical>, tol: f64) -> bool {
    (a.loc.x - b.loc.x).abs() <= tol
        && (a.loc.y - b.loc.y).abs() <= tol
        && ((a.loc.x + a.size.w) - (b.loc.x + b.size.w)).abs() <= tol
        && ((a.loc.y + a.size.h) - (b.loc.y + b.size.h)).abs() <= tol
}

/// Returns the premultiplied fill color when `fill` is a uniform translucent
/// fill matching `shape` and `clip` on an opaque non-fading glass pane, so
/// the glass shader can blend the tint under one anti-aliased mask.
#[must_use]
pub fn match_glass_tint(
    fill: &OutputElement,
    shape: &Placed,
    clip: Option<Rectangle<i32, Physical>>,
) -> Option<[f32; 4]> {
    if !eligible_for_glass_tint(fill, shape, clip) {
        return None;
    }
    let (color, fill_radii) = match &fill.draw {
        Draw::Solid(color) => (*color, [0.0; 4]),
        draw => crate::rounded::uniform_rounded_fill_with_radii(draw)?,
    };
    let tol = 0.55;
    if color[3] <= 0.0
        || color[3] >= 1.0
        || !rect_matches_within(fill.geometry.to_f64(), shape.rect, tol)
    {
        return None;
    }
    let same_radii = fill_radii
        .into_iter()
        .zip(shape.radii)
        .all(|(a, b)| (f64::from(a) - b).abs() <= tol);
    same_radii.then_some(color)
}

/// Composites a matching preceding translucent glass tint element onto an
/// opaque `fallback` backing, zeroing out the consumed tint element so only
/// one anti-aliased rounded rectangle renders.
#[must_use]
pub fn fuse_glass_fallback(
    elements: &mut [OutputElement],
    index: Option<usize>,
    placed: &Placed,
    clip: Option<Rectangle<i32, Physical>>,
    fallback: [f32; 4],
) -> [f32; 4] {
    let Some(index) = index.filter(|&i| i > 0) else {
        return fallback;
    };
    let Some(tint) = match_glass_tint(&elements[index - 1], placed, clip) else {
        return fallback;
    };
    let fill = &mut elements[index - 1];
    fill.geometry.size = (0, 0).into();
    fill.opaque.clear();
    fill.hole = None;
    fill.alpha = 0.0;
    let inv = 1.0 - tint[3];
    [
        tint[0] + fallback[0] * inv,
        tint[1] + fallback[1] * inv,
        tint[2] + fallback[2] * inv,
        tint[3] + fallback[3] * inv,
    ]
}

#[cfg(test)]
mod tests;
