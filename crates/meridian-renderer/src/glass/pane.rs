//! One shape of glass as the output draws it: the blur of what is behind,
//! cut to the shape and kept within the contrast what goes over it needs.

use std::rc::Rc;

use meridian_vulkan::Texture;

use crate::{
    OutputElement,
    color::NamedPrimaries,
    geometry::{Logical, Physical, Rectangle, Transform},
    gpu::programs::{glass, glass_inside, glass_sharp},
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
}

impl Contrast {
    /// What keeps a blur drawn with no contrast within the bounds glass
    /// keeps, over any backdrop: black or white, premultiplied, laid over
    /// it. Dark glass shows white at most 0.4 as bright, light
    /// glass black at least 0.6 (glass.frag's `BRIGHTEST_UNDER_DARK` and
    /// `DARKEST_UNDER_LIGHT`, encoded), which a veil of 0.6 keeps however
    /// light or dark what is behind; heavier than glass over most
    /// backdrops, which measures what it darkens or lightens.
    pub fn veil(self) -> Option<[f32; 4]> {
        match self {
            Self::None => None,
            Self::Dark => Some([0.0, 0.0, 0.0, 0.6]),
            Self::Light => Some([0.6, 0.6, 0.6, 0.6]),
        }
    }
}

/// Which way the edge of glass bends what is behind into view.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Bend {
    /// The edge folds what lies further in along the squircle bevel.
    #[default]
    Inward,
    /// The edge shows what lies just outside it, compressed monotonically
    /// into the band along it.
    Outward,
}

impl Bend {
    /// Outward where `outward` is, inward otherwise.
    pub fn outward_if(outward: bool) -> Self {
        if outward { Self::Outward } else { Self::Inward }
    }
}

/// How glass shows what is behind it, as the desktop's settings have it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Optics {
    /// From 0, frosted, to 1, as clear as glass gets.
    pub clarity: f64,
    /// From 0, straight through, to 1, how far its edges bend what is
    /// behind, as [`Placed::bevel`] has it.
    pub refraction: f64,
    pub bend: Bend,
}

impl Default for Optics {
    fn default() -> Self {
        Self {
            clarity: 0.5,
            refraction: 0.5,
            bend: Bend::Inward,
        }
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

    /// How deep the band along its edge that bends what is behind is, and
    /// how far from where it is what its outermost pixel shows lies, in the
    /// output's pixels, as far as the refraction has it of the most.
    ///
    /// Bent inward, a quarter of its shorter side from 4 to 20 logical
    /// pixels deep through 50% refraction (opening smoothly past 50% up to
    /// 32% / 28 logical px at full refraction), and up to
    /// `min(0.8 * shorter, 80)` logical pixels in at balanced scale (opening
    /// to `min(1.1 * shorter, 116)` at full refraction). Bent outward, a
    /// quarter of its shorter side from 4 to 18 logical pixels deep (up to
    /// 30% / 24 logical px at full refraction), reaching 1.8x to 2.25x that
    /// past the edge.
    pub fn bevel(&self, refraction: f32, bend: Bend) -> (f64, f64) {
        let shorter = self.rect.size.w.min(self.rect.size.h);
        let scale = self.scale.max(f64::EPSILON);
        let logical = shorter / scale;
        let amount = f64::from(refraction.clamp(0.0, 1.0));
        let u = ((amount - 0.5) * 2.0).clamp(0.0, 1.0);
        let hi = u * u * (3.0 - 2.0 * u);
        let (bezel, reach) = match bend {
            Bend::Inward => {
                let bezel = ((logical * (0.25 + 0.07 * hi)).clamp(4.0, 20.0 + 8.0 * hi) * scale)
                    .min(shorter * 0.5);
                let reach = (logical * (0.8 + 0.30 * hi)).min(80.0 + 36.0 * hi) * scale * amount;
                (bezel, reach)
            }
            Bend::Outward => {
                let bezel = ((logical * (0.25 + 0.05 * hi)).clamp(4.0, 18.0 + 6.0 * hi) * scale)
                    .min(shorter * 0.5);
                let reach = bezel * (1.8 + 0.45 * hi) * amount;
                (bezel, reach)
            }
        };
        (bezel.max(0.0), reach.max(0.0))
    }

    /// How far from where it is what its bent edge shows can lie, dispersion
    /// included, in the output's pixels.
    pub fn bend_reach(&self, refraction: f32, bend: Bend) -> i32 {
        let (_, bend) = self.bevel(refraction, bend);
        if bend > 0.0 {
            (bend * 1.07).ceil() as i32 + 2
        } else {
            0
        }
    }

    fn inside(
        &self,
        refraction: f32,
        bend: Bend,
        rimmed: bool,
    ) -> Option<Rectangle<i32, Physical>> {
        let (bezel, bend) = self.bevel(refraction, bend);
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
        bend: Bend,
        rimmed: bool,
        clip: Option<(Rectangle<f64, Physical>, [f64; 4])>,
    ) -> Option<Rectangle<i32, Physical>> {
        let inside = self.inside(refraction, bend, rimmed)?;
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
    pub bend: Bend,
    /// SDR white in the blur's light: 1, but for a display in HDR.
    pub white: f32,
    /// Whether the perimeter draws the optical glass rim and edge light spill.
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
}

impl Pane {
    /// Its edges and corners, and apart from them its inside, cheaper to
    /// draw.
    pub fn elements(self) -> Vec<OutputElement> {
        self.elements_with_luma(false, None)
    }

    /// As [`Self::elements`], binding `sharp` (`backdrop.behind()`) inside the
    /// refractive outer bevel when frosted (`!lens`).
    pub fn elements_with_sharp(self, sharp: Option<(Texture, Rc<History>)>) -> Vec<OutputElement> {
        self.elements_with_luma(false, sharp)
    }

    /// As [`Self::elements`], selecting BT.2020 luma weights when `target`
    /// uses BT.2020 primaries.
    pub fn elements_for(self, target: &Target) -> Vec<OutputElement> {
        self.elements_for_sharp(target, None)
    }

    /// As [`Self::elements_for`], binding `sharp` (`backdrop.behind()`) inside
    /// the refractive outer bevel when frosted (`!lens`).
    pub fn elements_for_sharp(
        self,
        target: &Target,
        sharp: Option<(Texture, Rc<History>)>,
    ) -> Vec<OutputElement> {
        let bt2020 = target.description.named == Some(NamedPrimaries::Bt2020)
            || target.description.primaries == NamedPrimaries::Bt2020.primaries();
        self.elements_with_luma(bt2020, sharp)
    }

    fn params_for(&self, bt2020: bool) -> (glass::Params, f64, f64) {
        let origin = self.shape.rect.loc - self.area.loc.to_f64();
        let size = self.shape.rect.size;
        let (bezel, bend) = self.shape.bevel(self.refraction, self.bend);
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
        let params = glass::Params {
            bezel: bezel as f32,
            bend: bend as f32,
            runs_on: self
                .shape
                .runs_on()
                .map(|runs_on| if runs_on { 1.0 } else { 0.0 }),
            upright: if self.shape.upright() { 1.0 } else { 0.0 },
            bends_outward: if self.bend == Bend::Outward { 1.0 } else { 0.0 },
            scale: self.shape.scale.max(1.0) as f32,
            rimmed: if self.rimmed { 1.0 } else { 0.0 },
            lens: if self.lens { 1.0 } else { 0.0 },
            refraction: self.refraction.clamp(0.0, 1.0),
            normalize_alpha: if self.normalize_alpha { 1.0 } else { 0.0 },
            clip_origin,
            clip_size,
            clip_radii,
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
        };
        (params, bezel, bend)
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

    fn rimmed_element(
        &self,
        geometry: Rectangle<i32, Physical>,
        inside: Option<Rectangle<i32, Physical>>,
        (params, bezel, bend): (&glass::Params, f64, f64),
        sharp: Option<(Texture, Rc<History>)>,
    ) -> OutputElement {
        // Matches `smoothstep(0.30, 1.0, c)` in `glass.frag`'s `bevel_sharp_weight`.
        const SHARP_CLARITY_START: f32 = 0.30;
        let rim_draw = match sharp.filter(|_| {
            !self.lens
                && bend > 0.0
                && self.clarity > SHARP_CLARITY_START
                && !self.shape.runs_on().iter().all(|&r| r)
        }) {
            Some((sharp_texture, sharp_history)) => Draw::effect(
                &glass_sharp::SHADER,
                params,
                Input::DualTexture {
                    primary: self.sampled_in(&self.blur, &self.history, geometry),
                    secondary: self.sampled_in(&sharp_texture, &sharp_history, geometry),
                },
            ),
            None => Draw::effect(
                &glass::SHADER,
                params,
                Input::Texture(self.sampled_in(&self.blur, &self.history, geometry)),
            ),
        };
        let mut rimmed = Element::new(self.id, geometry, rim_draw);
        rimmed.alpha = self.shape.opacity;
        rimmed.hole = inside;
        // Its edge shows what lies up to the bend plus dispersion away, and
        // rimmed glass with refraction also spills light from just outside the
        // edge across the bezel: a change there changes the edge too.
        let mut reach = self.shape.bend_reach(self.refraction, self.bend);
        if self.rimmed && bend > 0.0 && bezel > 0.0 {
            reach = reach.max((bezel + 4.0 * self.shape.scale.max(1.0)).ceil() as i32 + 1);
        }
        rimmed.reach = reach;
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
        // What is behind is drawn on the wallpaper's color, so its
        // blur hides all under it.
        if self.shape.opacity >= 1.0 {
            element.opaque = vec![inside];
        }
        element
    }

    fn elements_with_luma(
        self,
        bt2020: bool,
        sharp: Option<(Texture, Rc<History>)>,
    ) -> Vec<OutputElement> {
        let geometry = self.shape.extent().to_i32_up();
        let (params, bezel, bend) = self.params_for(bt2020);
        let inside = self
            .shape
            .inside_with_clip(self.refraction, self.bend, self.rimmed, self.clip)
            .filter(|inside| geometry.contains_rect(*inside));
        let rimmed = self.rimmed_element(geometry, inside, (&params, bezel, bend), sharp);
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
        bends_outward: 0.0,
        scale: 1.0,
        rimmed: 0.0,
        lens: 0.0,
        refraction: 0.0,
        normalize_alpha: 0.0,
        clip_origin: [0.0; 2],
        clip_size: [0.0; 2],
        clip_radii: [0.0; 4],
    }
}

#[cfg(test)]
mod tests {
    use std::fs::File;

    use meridian_vulkan::{Region, Renderer};

    use super::*;

    fn placed(size: f64, radius: f64, opacity: f32) -> Placed {
        Placed {
            rect: Rectangle::new((0.0, 0.0).into(), (size, size).into()),
            radii: [radius; 4],
            opacity,
            fade: 0.0,
            scale: 1.0,
            at_edge: [false; 4],
        }
    }

    #[test]
    fn flared_corners_reach_out_past_the_sides_and_round_none() {
        let flared = Placed {
            rect: Rectangle::new((100.0, 0.0).into(), (400.0, 32.0).into()),
            radii: [-12.0, -12.0, 12.0, 12.0],
            opacity: 1.0,
            fade: 0.0,
            scale: 1.0,
            at_edge: [false; 4],
        };
        assert_eq!(
            flared.extent(),
            Rectangle::new((88.0, 0.0).into(), (424.0, 32.0).into())
        );
        assert_eq!(
            placed(400.0, 16.0, 1.0).extent(),
            placed(400.0, 16.0, 1.0).rect
        );
    }

    #[test]
    fn the_inside_keeps_clear_of_the_corners_at_the_ends_of_each_side() {
        let shape = Placed {
            rect: Rectangle::new((10.5, 20.0).into(), (400.0, 300.0).into()),
            radii: [24.0, 24.0, 0.0, 0.0],
            opacity: 1.0,
            fade: 0.0,
            scale: 1.0,
            at_edge: [false; 4],
        };
        let inside = shape.inside(0.5, Bend::Inward, false).expect("an inside");
        // Rounded at the top, square below: in by the top corners at the
        // top and both sides, and by the band that bends, 20 deep, at the
        // bottom.
        assert_eq!(
            inside,
            Rectangle::new((36, 45).into(), (349, 254).into()),
            "{inside:?}"
        );
        // Bent outward, the band is 18 deep.
        assert_eq!(
            shape.inside(0.5, Bend::Outward, false),
            Some(Rectangle::new((36, 45).into(), (349, 256).into()))
        );
        let bar = Placed {
            rect: Rectangle::new((100.0, 0.0).into(), (400.0, 32.0).into()),
            radii: [-12.0, -12.0, 12.0, 12.0],
            opacity: 1.0,
            fade: 0.0,
            scale: 1.0,
            at_edge: [false; 4],
        };
        // Flared at the top, its top corners are square, and its top edge
        // runs on into what is above and bends nothing.
        assert_eq!(
            bar.inside(0.5, Bend::Outward, false),
            Some(Rectangle::new((113, 1).into(), (374, 18).into()))
        );
        let small = placed(20.0, 16.0, 1.0);
        assert_eq!(small.inside(0.5, Bend::Inward, false), None);
        // Square corners still keep the band that bends out of the inside.
        assert_eq!(
            placed(400.0, 0.0, 1.0).inside(0.5, Bend::Inward, false),
            Some(Rectangle::new((21, 21).into(), (358, 358).into()))
        );
        // Glass that bends nothing and has no rim is all inside but the blended pixel.
        assert_eq!(
            placed(400.0, 0.0, 1.0).inside(0.0, Bend::Inward, false),
            Some(Rectangle::new((1, 1).into(), (398, 398).into()))
        );
        // Rimmed glass with no refraction keeps only the 5px optical rim band out of the inside.
        assert_eq!(
            placed(400.0, 0.0, 1.0).inside(0.0, Bend::Inward, true),
            Some(Rectangle::new((6, 6).into(), (388, 388).into()))
        );
        let scaled = Placed {
            scale: 2.0,
            ..placed(400.0, 0.0, 1.0)
        };
        assert_eq!(
            scaled.inside(0.0, Bend::Inward, true),
            Some(Rectangle::new((11, 11).into(), (378, 378).into()))
        );
    }

    fn assert_bevel(shape: &Placed, refraction: f32, bend: Bend, expected: (f64, f64)) {
        let bevel = shape.bevel(refraction, bend);
        assert!(
            (bevel.0 - expected.0).abs() < 1e-9 && (bevel.1 - expected.1).abs() < 1e-9,
            "{bevel:?} at {refraction} {bend:?}, not {expected:?}"
        );
    }

    #[test]
    fn the_band_that_bends_inward_scales_with_the_shape_up_to_its_limit() {
        let pill = Placed {
            rect: Rectangle::new((0.0, 0.0).into(), (200.0, 36.0).into()),
            radii: [18.0; 4],
            opacity: 1.0,
            fade: 0.0,
            scale: 1.0,
            at_edge: [false; 4],
        };
        assert_bevel(&pill, 1.0, Bend::Inward, (36.0 * 0.32, 36.0 * 1.10));
        assert_bevel(&pill, 0.5, Bend::Inward, (9.0, 36.0 * 0.4));
        let card = placed(400.0, 16.0, 1.0);
        assert_bevel(&card, 1.0, Bend::Inward, (28.0, 116.0));
        assert_bevel(&card, 0.5, Bend::Inward, (20.0, 40.0));
        assert_bevel(&card, 0.0, Bend::Inward, (20.0, 0.0));
    }

    #[test]
    fn the_band_that_bends_outward_grows_with_the_glass_and_the_scale_up_to_a_limit() {
        let pill = Placed {
            rect: Rectangle::new((0.0, 0.0).into(), (200.0, 36.0).into()),
            radii: [18.0; 4],
            opacity: 1.0,
            fade: 0.0,
            scale: 1.0,
            at_edge: [false; 4],
        };
        assert_bevel(&pill, 1.0, Bend::Outward, (36.0 * 0.30, 36.0 * 0.30 * 2.25));
        assert_bevel(&pill, 0.5, Bend::Outward, (9.0, 9.0 * 0.9));
        assert_bevel(&pill, 0.25, Bend::Outward, (9.0, 9.0 * 0.45));
        let doubled = Placed {
            rect: Rectangle::new((0.0, 0.0).into(), (400.0, 72.0).into()),
            scale: 2.0,
            ..pill
        };
        assert_bevel(&doubled, 0.5, Bend::Outward, (18.0, 18.0 * 0.9));
        let card = placed(400.0, 16.0, 1.0);
        assert_bevel(&card, 1.0, Bend::Outward, (24.0, 24.0 * 2.25));
        assert_bevel(&card, 0.5, Bend::Outward, (18.0, 18.0 * 0.9));
        assert_bevel(&card, 0.0, Bend::Outward, (18.0, 0.0));
        assert!((placed(6.0, 0.0, 1.0).bevel(0.5, Bend::Outward).0 - 3.0).abs() < 1e-9);
    }

    #[test]
    fn a_side_at_the_edge_of_the_display_or_by_a_flare_bends_nothing() {
        // Hung from the top: its top runs on into the edge, and its sides
        // into the flares beside them; only its bottom bends.
        let bar = Placed {
            rect: Rectangle::new((100.0, 0.0).into(), (400.0, 32.0).into()),
            radii: [-12.0, -12.0, 12.0, 12.0],
            opacity: 1.0,
            fade: 0.0,
            scale: 1.0,
            at_edge: [true, false, false, false],
        };
        assert_eq!(bar.runs_on(), [true, true, false, true]);
        // Across all of the display, none of it bends.
        let across = Placed {
            at_edge: [true; 4],
            ..placed(400.0, 0.0, 1.0)
        };
        assert_eq!(across.runs_on(), [true; 4]);
        assert_eq!(
            across.inside(0.5, Bend::Inward, true),
            Some(Rectangle::new((1, 1).into(), (398, 398).into()))
        );
        // Fading out at its bottom, it runs on there.
        let fading = Placed {
            fade: 40.0,
            ..placed(400.0, 0.0, 1.0)
        };
        assert_eq!(fading.runs_on(), [false, false, true, false]);
    }

    #[test]
    fn flares_at_both_corners_of_a_side_go_past_the_top_and_bottom() {
        // Hung from the left edge, its flares go along it, above and below.
        let dock = Placed {
            rect: Rectangle::new((0.0, 100.0).into(), (64.0, 400.0).into()),
            radii: [-12.0, 12.0, 12.0, -12.0],
            opacity: 1.0,
            fade: 0.0,
            scale: 1.0,
            at_edge: [false, false, false, true],
        };
        assert!(dock.upright());
        assert_eq!(
            dock.extent(),
            Rectangle::new((0.0, 88.0).into(), (64.0, 424.0).into())
        );
        assert_eq!(dock.runs_on(), [true, false, true, true]);
        // Hung from the top, they go along it, to the left and right.
        let bar = Placed {
            radii: [-12.0, -12.0, 12.0, 12.0],
            ..dock
        };
        assert!(!bar.upright());
    }

    fn renderer() -> Renderer {
        let node = crate::gpu::testing::test_node().map(|path| {
            let file = File::open(path).expect("the node opens");
            rustix::fs::fstat(&file).expect("the node stats").st_rdev
        });
        crate::gpu::open(node, true).expect("a renderer")
    }

    fn through_dark_glass(renderer: &mut Renderer, light: u16) -> [u8; 4] {
        const SIZE: u32 = 8;
        let texel: Vec<u8> = [light, light, light, 0x3c00]
            .iter()
            .flat_map(|half| half.to_le_bytes())
            .collect();
        let bytes = texel.repeat((SIZE * SIZE) as usize);
        let behind = renderer
            .import_memory(
                &bytes,
                u32::from_le_bytes(*b"AB4H"),
                (SIZE, SIZE),
                SIZE as usize * 8,
                false,
            )
            .expect("the light uploads");
        let shown = crate::gpu::texture(renderer, "glass", (8, 8)).expect("a target");
        let size = f64::from(SIZE);
        let params = pane_params(
            (size, size).into(),
            (0.0, 0.0),
            (size, size),
            ([0.0; 4], 0.0),
            Contrast::Dark,
            0.0,
            0.25,
        );
        crate::scene::pass(renderer, &glass::SHADER, &params, Some(&behind), &shown)
            .expect("the glass draws");
        let region = Region {
            x: 4,
            y: 4,
            width: 1,
            height: 1,
        };
        let pixel = renderer
            .read(&shown, region)
            .and_then(|readback| readback.rgba())
            .expect("the glass reads back");
        [pixel[0], pixel[1], pixel[2], pixel[3]]
    }

    fn across_the_left_edge(renderer: &mut Renderer, bend: Bend) -> Vec<[u8; 4]> {
        const SIZE: u32 = 128;
        let bytes: Vec<u8> = (0..SIZE)
            .flat_map(|_| {
                (0..SIZE).flat_map(|x| [(x * 2) as u8, (x * 2) as u8, (x * 2) as u8, 255])
            })
            .collect();
        let behind = renderer
            .import_memory(
                &bytes,
                u32::from_le_bytes(*b"AB24"),
                (SIZE, SIZE),
                SIZE as usize * 4,
                false,
            )
            .expect("the ramp uploads");
        let shown =
            crate::gpu::texture(renderer, "glass", (SIZE.cast_signed(), SIZE.cast_signed()))
                .expect("a target");
        let size = f64::from(SIZE);
        let (bezel, reach) = placed(size, 0.0, 1.0).bevel(1.0, bend);
        let params = glass::Params {
            bezel: bezel as f32,
            bend: reach as f32,
            bends_outward: if bend == Bend::Outward { 1.0 } else { 0.0 },
            ..pane_params(
                (size, size).into(),
                (0.0, 0.0),
                (size, size),
                ([0.0; 4], 0.0),
                Contrast::None,
                0.0,
                1.0,
            )
        };
        crate::scene::pass(renderer, &glass::SHADER, &params, Some(&behind), &shown)
            .expect("the glass draws");
        let region = Region {
            x: 0,
            y: SIZE / 2,
            width: 40,
            height: 1,
        };
        let row = renderer
            .read(&shown, region)
            .and_then(|readback| readback.rgba())
            .expect("the glass reads back");
        row.chunks(4)
            .map(|pixel| [pixel[0], pixel[1], pixel[2], pixel[3]])
            .collect()
    }

    #[test]
    fn outward_stays_in_order_and_inward_folds_the_bevel() {
        let mut renderer = renderer();
        let inward = across_the_left_edge(&mut renderer, Bend::Inward);
        let outward = across_the_left_edge(&mut renderer, Bend::Outward);
        // Outward stays strictly monotonic across every color channel.
        for channel in 0..3 {
            for (at, pair) in outward.windows(2).enumerate().skip(1) {
                assert!(
                    pair[1][channel] >= pair[0][channel],
                    "Outward: channel {channel} turns back at {at}: {outward:?}"
                );
            }
        }
        // Inward Snell fold pulls bright interior pixels out to the edge,
        // so the outer edge is brighter than the inner edge of the bevel.
        assert!(inward[1][1] > inward[15][1], "{inward:?}");
        assert!(inward[1][1] > outward[1][1], "{inward:?} {outward:?}");
        assert_eq!(inward[30], outward[30]);
    }

    #[test]
    fn dark_glass_over_black_keeps_a_smoky_charcoal_floor() {
        const SIZE: u32 = 16;
        let mut renderer = renderer();
        let bytes = [0u8, 0, 0, 255].repeat((SIZE * SIZE) as usize);
        let behind = renderer
            .import_memory(
                &bytes,
                u32::from_le_bytes(*b"AB24"),
                (SIZE, SIZE),
                SIZE as usize * 4,
                false,
            )
            .expect("black uploads");
        let size = f64::from(SIZE);
        let mut sample = |clarity: f32| -> u8 {
            let shown = crate::gpu::texture(&mut renderer, "dark_floor", (16, 16)).expect("target");
            let params = pane_params(
                (size, size).into(),
                (0.0, 0.0),
                (size, size),
                ([0.0; 4], 0.0),
                Contrast::Dark,
                clarity,
                1.0,
            );
            crate::scene::pass(
                &mut renderer,
                &glass::SHADER,
                &params,
                Some(&behind),
                &shown,
            )
            .expect("draws");
            renderer
                .read(
                    &shown,
                    Region {
                        x: SIZE / 2,
                        y: SIZE / 2,
                        width: 1,
                        height: 1,
                    },
                )
                .and_then(|r| r.rgba())
                .expect("reads")[0]
        };
        let frosted = sample(0.0);
        let clear = sample(1.0);
        assert!(
            (4..=18).contains(&frosted),
            "frosted dark glass over black should stay deep obsidian: got {frosted}"
        );
        assert!(
            clear <= 8 && clear < frosted,
            "clear dark glass over black should stay deeper than frosted: got {clear} vs {frosted}"
        );
    }

    fn sample_glass(
        renderer: &mut Renderer,
        rgba: [u8; 4],
        contrast: Contrast,
        clarity: f32,
    ) -> [u8; 4] {
        const SIZE: u32 = 16;
        let size = f64::from(SIZE);
        let bytes = rgba.repeat((SIZE * SIZE) as usize);
        let behind = renderer
            .import_memory(
                &bytes,
                u32::from_le_bytes(*b"AB24"),
                (SIZE, SIZE),
                SIZE as usize * 4,
                false,
            )
            .expect("backdrop uploads");
        let shown = crate::gpu::texture(renderer, "glass_sample", (16, 16)).expect("target");
        let params = pane_params(
            (size, size).into(),
            (0.0, 0.0),
            (size, size),
            ([0.0; 4], 0.0),
            contrast,
            clarity,
            1.0,
        );
        crate::scene::pass(renderer, &glass::SHADER, &params, Some(&behind), &shown)
            .expect("draws");
        let px = renderer
            .read(
                &shown,
                Region {
                    x: SIZE / 2,
                    y: SIZE / 2,
                    width: 1,
                    height: 1,
                },
            )
            .and_then(|r| r.rgba())
            .expect("reads");
        [px[0], px[1], px[2], px[3]]
    }

    #[test]
    fn opposite_polarity_backdrops_stay_clean_smoked_and_pearly_frosted() {
        let mut renderer = renderer();
        // Pure white under dark glass stays smoked & WCAG AA at 0%-50% clarity
        // and opens smoothly toward clear crystal at 75%-100%.
        let white_dark_frosted =
            sample_glass(&mut renderer, [255, 255, 255, 255], Contrast::Dark, 0.0);
        let white_dark_default =
            sample_glass(&mut renderer, [255, 255, 255, 255], Contrast::Dark, 0.5);
        let white_dark_three_quarter =
            sample_glass(&mut renderer, [255, 255, 255, 255], Contrast::Dark, 0.75);
        let white_dark_clear =
            sample_glass(&mut renderer, [255, 255, 255, 255], Contrast::Dark, 1.0);
        assert!(
            white_dark_frosted[0] <= 86
                && white_dark_default[0] <= 104
                && (164..=184).contains(&white_dark_clear[0])
                && white_dark_frosted[0] < white_dark_default[0]
                && white_dark_default[0] < white_dark_three_quarter[0]
                && white_dark_three_quarter[0] < white_dark_clear[0],
            "white under dark glass should scale smoothly from frosted to crystal: {white_dark_frosted:?} {white_dark_default:?} {white_dark_three_quarter:?} {white_dark_clear:?}"
        );
        // Warm cream under frosted dark glass stays clean without muddying or
        // exceeding readable contrast.
        let warm_dark = sample_glass(&mut renderer, [252, 236, 196, 255], Contrast::Dark, 0.0);
        assert!(
            warm_dark[0] <= 104 && warm_dark[0].abs_diff(warm_dark[2]) <= 40,
            "warm cream under dark glass should stay clean smoked: {warm_dark:?}"
        );
        // Black under light glass lifts into luminous pearl frost at 0%-50%
        // clarity and opens cleanly toward translucent crystal at 75%-100%.
        let black_light_frosted = sample_glass(&mut renderer, [0, 0, 0, 255], Contrast::Light, 0.0);
        let black_light_default = sample_glass(&mut renderer, [0, 0, 0, 255], Contrast::Light, 0.5);
        let black_light_three_quarter =
            sample_glass(&mut renderer, [0, 0, 0, 255], Contrast::Light, 0.75);
        let black_light_clear = sample_glass(&mut renderer, [0, 0, 0, 255], Contrast::Light, 1.0);
        assert!(
            (196..=214).contains(&black_light_frosted[0]),
            "frosted light glass over black should read luminous frost: {black_light_frosted:?}"
        );
        assert!(
            (162..=182).contains(&black_light_default[0])
                && black_light_default[0] < black_light_frosted[0],
            "balanced light glass over black should read airy translucent: {black_light_default:?} vs {black_light_frosted:?}"
        );
        assert!(
            (80..=98).contains(&black_light_clear[0])
                && black_light_clear[0] < black_light_three_quarter[0]
                && black_light_three_quarter[0] < black_light_default[0],
            "clear light glass over black should open monotonically into crystal: {black_light_clear:?} < {black_light_three_quarter:?} < {black_light_default:?}"
        );
        // Vivid purple (sRGB #6c28c8 -> linear [38, 4, 150]) and sky blue
        // (sRGB #4fa3f7 -> linear [19, 95, 238]) preserve rich chroma through
        // dark glass and glow brightly through crystal dark glass at 100%.
        let purple_dark = sample_glass(&mut renderer, [38, 4, 150, 255], Contrast::Dark, 0.5);
        assert!(
            purple_dark[2] > purple_dark[1].saturating_add(130)
                && purple_dark[0] > purple_dark[1].saturating_add(60),
            "vivid purple under dark glass must stay vibrant violet: {purple_dark:?}"
        );
        let sky_dark = sample_glass(&mut renderer, [19, 95, 238, 255], Contrast::Dark, 1.0);
        assert!(
            sky_dark[2] > 220 && sky_dark[1] > 140 && sky_dark[2] > sky_dark[0].saturating_add(140),
            "clear dark glass over blue sky must glow luminous azure: {sky_dark:?}"
        );
    }

    #[test]
    fn light_glass_stays_monotonic_across_backdrop_luminances() {
        let mut renderer = renderer();
        let levels = [0.0f32, 0.15, 0.30, 0.42, 0.50, 0.65, 0.80, 1.0];
        let cases = [(0.0f32, 196u8, 232u8), (0.5, 162, 224), (1.0, 76, 210)];
        for (clarity, min_floor, max_bright) in cases {
            let samples: Vec<(f32, [u8; 4])> = levels
                .iter()
                .map(|&el| {
                    let v = (el.powf(2.2) * 255.0).round() as u8;
                    (
                        el,
                        sample_glass(&mut renderer, [v, v, v, 255], Contrast::Light, clarity),
                    )
                })
                .collect();
            let black_floor = samples[0].1;
            assert!(
                black_floor[1] >= min_floor,
                "clarity {clarity}: black floor {black_floor:?} below {min_floor}"
            );
            let bright_sample = samples[6].1;
            assert!(
                bright_sample[1] <= max_bright,
                "clarity {clarity}: bright backdrop el=0.80 over-veiled: {bright_sample:?} > {max_bright}"
            );
            for pair in samples.windows(2) {
                let (el_a, px_a) = pair[0];
                let (el_b, px_b) = pair[1];
                for ch in 0..3 {
                    assert!(
                        px_b[ch] >= px_a[ch],
                        "clarity {clarity}: channel {ch} dropped from el={el_a} ({px_a:?}) to el={el_b} ({px_b:?})"
                    );
                }
            }
        }
    }

    #[test]
    fn dark_glass_shows_what_is_brighter_than_white_as_white() {
        let mut renderer = renderer();
        // SDR white, and a highlight sixteen times as bright, in halves.
        let white = through_dark_glass(&mut renderer, 0x3400);
        let highlight = through_dark_glass(&mut renderer, 0x4400);
        assert!(
            white
                .iter()
                .zip(highlight)
                .all(|(white, highlight)| white.abs_diff(highlight) <= 2),
            "a highlight shows as {highlight:?}, white as {white:?}"
        );
    }

    #[test]
    fn optical_rim_lights_the_top_darkens_the_outer_side_and_stops_on_attached_edges() {
        const SIZE: u32 = 128;
        let mut renderer = renderer();
        let bytes = [90u8, 120, 140, 255].repeat((SIZE * SIZE) as usize);
        let behind = renderer
            .import_memory(
                &bytes,
                u32::from_le_bytes(*b"AB24"),
                (SIZE, SIZE),
                SIZE as usize * 4,
                false,
            )
            .expect("backdrop uploads");
        let size = f64::from(SIZE);
        let mut draw = |runs_on: [f32; 4], contrast: Contrast| {
            let shown = crate::gpu::texture(
                &mut renderer,
                "optical_rim",
                (SIZE.cast_signed(), SIZE.cast_signed()),
            )
            .expect("target");
            let params = glass::Params {
                rimmed: 1.0,
                scale: 1.0,
                bezel: 14.0,
                bend: 0.0,
                refraction: 0.5,
                runs_on,
                ..pane_params(
                    (size, size).into(),
                    (0.0, 0.0),
                    (size, size),
                    ([16.0; 4], 0.0),
                    contrast,
                    0.5,
                    1.0,
                )
            };
            crate::scene::pass(
                &mut renderer,
                &glass::SHADER,
                &params,
                Some(&behind),
                &shown,
            )
            .expect("draws");
            let mut at = |x: u32, y: u32| -> [u8; 4] {
                let px = renderer
                    .read(
                        &shown,
                        Region {
                            x,
                            y,
                            width: 1,
                            height: 1,
                        },
                    )
                    .and_then(|r| r.rgba())
                    .expect("reads");
                [px[0], px[1], px[2], px[3]]
            };
            (at(64, 0), at(0, 64), at(64, 64))
        };
        let (top, edge, center) = draw([0.0; 4], Contrast::Dark);
        assert!(
            top[1] > center[1] + 10 && top[1] > edge[1] + 8,
            "top rim should catch specular light: top={top:?}, edge={edge:?}, center={center:?}"
        );
        let (_, light_outer, light_center) = draw([0.0; 4], Contrast::Light);
        assert!(
            light_outer[1] < light_center[1],
            "light glass outer grazing bevel should separate cleanly: outer={light_outer:?}, center={light_center:?}"
        );
        let (attached_top, _, attached_center) = draw([1.0, 0.0, 0.0, 0.0], Contrast::Dark);
        assert!(
            attached_top[1].abs_diff(attached_center[1]) <= 2,
            "attached top edge should suppress rim: top={attached_top:?}, center={attached_center:?}"
        );
    }

    #[test]
    fn directional_bevel_rim_peaks_on_top_left_and_bottom_right_arcs() {
        const SIZE: u32 = 128;
        let mut renderer = renderer();
        let bytes = [60u8, 90, 140, 255].repeat((SIZE * SIZE) as usize);
        let behind = renderer
            .import_memory(
                &bytes,
                u32::from_le_bytes(*b"AB24"),
                (SIZE, SIZE),
                SIZE as usize * 4,
                false,
            )
            .expect("backdrop uploads");
        let size = f64::from(SIZE);
        let shown = crate::gpu::texture(
            &mut renderer,
            "diagonal_rim",
            (SIZE.cast_signed(), SIZE.cast_signed()),
        )
        .expect("target");
        // Circle of radius 64 so 45-degree perimeter arcs sit at ~19 px from each corner.
        let params = glass::Params {
            rimmed: 1.0,
            scale: 1.0,
            bezel: 14.0,
            bend: 0.0,
            refraction: 0.5,
            ..pane_params(
                (size, size).into(),
                (0.0, 0.0),
                (size, size),
                ([64.0; 4], 0.0),
                Contrast::Dark,
                0.5,
                1.0,
            )
        };
        crate::scene::pass(
            &mut renderer,
            &glass::SHADER,
            &params,
            Some(&behind),
            &shown,
        )
        .expect("draws");
        let mut luma_at = |x: u32, y: u32| -> u16 {
            let px = renderer
                .read(
                    &shown,
                    Region {
                        x,
                        y,
                        width: 1,
                        height: 1,
                    },
                )
                .and_then(|r| r.rgba())
                .expect("reads");
            u16::from(px[0]) + u16::from(px[1]) + u16::from(px[2])
        };
        // Along the 45-degree diagonals of a 128 px circle, r = 63.5 puts pixels at ~19 and ~108.
        let top_left = luma_at(19, 19);
        let bottom_right = luma_at(108, 108);
        let top_right = luma_at(108, 19);
        let bottom_left = luma_at(19, 108);
        assert!(
            top_left > top_right + 75 && top_left > bottom_left + 75,
            "top-left bevel arc should sparkle much brighter than off-diagonal arcs: tl={top_left}, br={bottom_right}, tr={top_right}, bl={bottom_left}"
        );
        assert!(
            bottom_right > top_right + 60 && bottom_right > bottom_left + 60,
            "bottom-right bevel arc should catch opposing diagonal highlight: tl={top_left}, br={bottom_right}, tr={top_right}, bl={bottom_left}"
        );
    }

    #[test]
    fn rimmed_reach_covers_edge_spill_at_low_refraction() {
        let mut renderer = renderer();
        let blur = crate::gpu::texture(&mut renderer, "reach", (200, 200)).expect("texture");
        let shape = placed(200.0, 16.0, 1.0);
        let elements = Pane {
            id: Id::new(),
            inside_id: Id::new(),
            blur,
            history: Rc::new(History::default()),
            area: Rectangle::from_size((200, 200).into()),
            shape,
            contrast: Contrast::Dark,
            clarity: 0.5,
            refraction: 0.05,
            bend: Bend::Inward,
            white: 1.0,
            rimmed: true,
            lens: false,
            clip: None,
            normalize_alpha: false,
            behind: None,
        }
        .elements();
        assert!(
            elements[0].reach >= 25,
            "expected reach to cover bezel + 4px spill, got {}",
            elements[0].reach
        );
    }

    fn expected_light_glass(linear: [f32; 3], clarity: f32, white: f32) -> [u8; 3] {
        expected_light_glass_with_luma(linear, clarity, white, [0.2126, 0.7152, 0.0722])
    }

    fn sample_half_glass(
        renderer: &mut Renderer,
        shader: &'static meridian_vulkan::Shader,
        halves: [u16; 4],
        clarity: f32,
        white: f32,
    ) -> [u8; 4] {
        const SIZE: u32 = 16;
        let texel: Vec<u8> = halves.iter().flat_map(|h| h.to_le_bytes()).collect();
        let behind = renderer
            .import_memory(
                &texel.repeat((SIZE * SIZE) as usize),
                u32::from_le_bytes(*b"AB4H"),
                (SIZE, SIZE),
                SIZE as usize * 8,
                false,
            )
            .expect("half backdrop uploads");
        let shown = crate::gpu::texture(renderer, "light_parity", (16, 16)).expect("target");
        let size = f64::from(SIZE);
        let params = pane_params(
            (size, size).into(),
            (0.0, 0.0),
            (size, size),
            ([0.0; 4], 0.0),
            Contrast::Light,
            clarity,
            white,
        );
        crate::scene::pass(renderer, shader, &params, Some(&behind), &shown).expect("draws");
        let px = renderer
            .read(
                &shown,
                Region {
                    x: SIZE / 2,
                    y: SIZE / 2,
                    width: 1,
                    height: 1,
                },
            )
            .and_then(|r| r.rgba())
            .expect("reads");
        [px[0], px[1], px[2], px[3]]
    }

    #[test]
    fn light_glass_direct_encoding_matches_reference_in_sdr_and_hdr() {
        let mut renderer = renderer();
        let cases: [([u16; 3], [f32; 3], f32, f32); 5] = [
            ([0x0000, 0x0000, 0x0000], [0.0, 0.0, 0.0], 0.0, 1.0),
            ([0x2800, 0x2c00, 0x3400], [0.03125, 0.0625, 0.25], 0.5, 1.0),
            ([0x3400, 0x3800, 0x3000], [0.25, 0.5, 0.125], 0.5, 1.0),
            ([0x3c00, 0x3c00, 0x3c00], [1.0, 1.0, 1.0], 1.0, 1.0),
            ([0x2c00, 0x3000, 0x3400], [0.0625, 0.125, 0.25], 0.5, 0.25),
        ];
        for (halves, linear, clarity, white) in cases {
            let expected = expected_light_glass(linear, clarity, white);
            for shader in [&glass::SHADER, &glass_inside::SHADER] {
                let got = sample_half_glass(
                    &mut renderer,
                    shader,
                    [halves[0], halves[1], halves[2], 0x3c00],
                    clarity,
                    white,
                );
                for ch in 0..3 {
                    assert!(
                        got[ch].abs_diff(expected[ch]) <= 1,
                        "{} clarity={clarity} white={white} ch={ch}: got {got:?}, expected {expected:?}",
                        shader.name
                    );
                }
            }
        }
    }

    #[test]
    fn transparent_corners_outside_shape_exit_to_zero() {
        const SIZE: u32 = 64;
        let mut renderer = renderer();
        let behind = renderer
            .import_memory(
                &[200u8, 120, 40, 255].repeat((SIZE * SIZE) as usize),
                u32::from_le_bytes(*b"AB24"),
                (SIZE, SIZE),
                SIZE as usize * 4,
                false,
            )
            .expect("backdrop uploads");
        let shown = crate::gpu::texture(&mut renderer, "corner_exit", (64, 64)).expect("target");
        let size = f64::from(SIZE);
        let params = glass::Params {
            bezel: 12.0,
            bend: 10.0,
            rimmed: 1.0,
            ..pane_params(
                (size, size).into(),
                (0.0, 0.0),
                (size, size - 8.0),
                ([24.0; 4], 8.0),
                Contrast::Light,
                0.5,
                1.0,
            )
        };
        crate::scene::pass(
            &mut renderer,
            &glass::SHADER,
            &params,
            Some(&behind),
            &shown,
        )
        .expect("draws");
        for (x, y) in [(0, 0), (SIZE - 1, 0), (SIZE / 2, SIZE - 2)] {
            let px = renderer
                .read(
                    &shown,
                    Region {
                        x,
                        y,
                        width: 1,
                        height: 1,
                    },
                )
                .and_then(|r| r.rgba())
                .expect("reads");
            assert_eq!(px, vec![0, 0, 0, 0], "pixel ({x}, {y}) should exit to zero");
        }
    }

    fn expected_light_glass_with_luma(
        linear: [f32; 3],
        clarity: f32,
        white: f32,
        luma: [f32; 3],
    ) -> [u8; 3] {
        let enc = linear.map(|c| (c / white).clamp(0.0, 1.0).powf(1.0 / 2.2));
        let el = luma[0] * enc[0] + luma[1] * enc[1] + luma[2] * enc[2];
        let c = clarity.clamp(0.0, 1.0);
        let u = ((c - 0.5) * 2.0).clamp(0.0, 1.0);
        let hi_c = u * u * (3.0 - 2.0 * u);
        let bright_curve_t = c * (0.28 + 0.72 * c);
        let floor_l = 0.80 + (0.53 - 0.80) * c + (0.35 - 0.53) * hi_c;
        let bright_veil = 0.10 + (0.01 - 0.10) * bright_curve_t + (0.005 - 0.01) * hi_c;
        let floor_curve = floor_l + 0.10 * el;
        let bright_curve = el + (1.0 - el) * bright_veil;
        let h = (0.10 - (floor_curve - bright_curve).abs()).max(0.0) / 0.10;
        let target_l = (floor_curve.max(bright_curve) + 0.25 * 0.10 * h * h).min(1.0);
        let veil = if el < 0.9999 {
            ((target_l - el) / (1.0 - el)).clamp(bright_veil, 1.0)
        } else {
            bright_veil
        };
        let lift = ((veil - bright_veil) / (floor_l - bright_veil).max(1e-4)).clamp(0.0, 1.0);
        let pearl_raw = [0.992_f32, 0.996, 1.0];
        let pearl_luma = luma[0] * pearl_raw[0] + luma[1] * pearl_raw[1] + luma[2] * pearl_raw[2];
        let pearl_tint = pearl_raw.map(|ch| ch / pearl_luma);
        let base = pearl_tint.map(|t| target_l + ((target_l * t).min(1.0) - target_l) * veil);
        let bright_sat = (1.16 + (1.08 - 1.16) * c) * (1.0 - bright_veil);
        let dark_chroma = 1.14 + (1.24 - 1.14) * c;
        let mut chroma_gain = bright_sat + (dark_chroma - bright_sat) * lift;
        let least = enc[0].min(enc[1]).min(enc[2]);
        if least < el {
            chroma_gain = chroma_gain.min(((el - 0.5 * least) / (el - least)).max(1.0));
        }
        let raw = [0, 1, 2].map(|ch| base[ch] + chroma_gain * (enc[ch] - el));
        let excess = (raw[0].max(raw[1]).max(raw[2]) - 1.0).max(0.0);
        let pull_cap = 0.08 * (1.0 - c);
        let pullback = (0.30 * excess).min(pull_cap);
        let white_enc = white.max(1e-6).powf(1.0 / 2.2);
        [0, 1, 2].map(|ch| {
            let mixed = (raw[ch] - pullback).clamp(0.0, 1.0);
            (mixed * white_enc * 255.0).round() as u8
        })
    }

    #[test]
    fn bt2020_glass_uses_bt2020_luma_weights_while_sdr_keeps_rec709() {
        const BT2020: [f32; 3] = [0.2627, 0.6780, 0.0593];
        const REC709: [f32; 3] = [0.2126, 0.7152, 0.0722];
        let mut renderer = renderer();
        let cases: [([u16; 3], [f32; 3], f32, f32); 2] = [
            ([0x3400, 0x0000, 0x0000], [0.25, 0.0, 0.0], 0.5, 0.25),
            ([0x3c00, 0x0000, 0x0000], [1.0, 0.0, 0.0], 0.5, 1.0),
        ];
        for (halves, linear, clarity, white) in cases {
            let expected_709 = expected_light_glass_with_luma(linear, clarity, white, REC709);
            let expected_2020 = expected_light_glass_with_luma(linear, clarity, white, BT2020);
            assert_ne!(
                expected_709, expected_2020,
                "test color must distinguish BT.2020 from Rec. 709"
            );
            for shader in [&glass::SHADER, &glass_inside::SHADER] {
                let got_709 = sample_half_glass(
                    &mut renderer,
                    shader,
                    [halves[0], halves[1], halves[2], 0x3c00],
                    clarity,
                    white,
                );
                let got_2020 = sample_half_glass(
                    &mut renderer,
                    shader,
                    [halves[0], halves[1], halves[2], 0x3c00],
                    clarity,
                    -white,
                );
                for ch in 0..3 {
                    assert!(
                        got_709[ch].abs_diff(expected_709[ch]) <= 1,
                        "{} Rec. 709 white={white} ch={ch}: got {got_709:?}, expected {expected_709:?}",
                        shader.name
                    );
                    assert!(
                        got_2020[ch].abs_diff(expected_2020[ch]) <= 1,
                        "{} BT.2020 white={white} ch={ch}: got {got_2020:?}, expected {expected_2020:?}",
                        shader.name
                    );
                }
            }
        }
    }

    fn sample_clear_lens(
        renderer: &mut Renderer,
        ground: [u8; 4],
        stripe: [u8; 4],
        contrast: Contrast,
        shader: &'static meridian_vulkan::Shader,
    ) -> ([u8; 4], [u8; 4], [u8; 4], [u8; 4]) {
        const WIDTH: u32 = 96;
        const HEIGHT: u32 = 48;
        let mut bytes = Vec::with_capacity((WIDTH * HEIGHT * 4) as usize);
        for y in 0..HEIGHT {
            let color = if (HEIGHT / 2 - 4..HEIGHT / 2 + 4).contains(&y) {
                stripe
            } else {
                ground
            };
            for _ in 0..WIDTH {
                bytes.extend_from_slice(&color);
            }
        }
        let behind = renderer
            .import_memory(
                &bytes,
                u32::from_le_bytes(*b"AB24"),
                (WIDTH, HEIGHT),
                WIDTH as usize * 4,
                false,
            )
            .expect("lens backdrop uploads");
        let shown = crate::gpu::texture(
            renderer,
            "clear_lens",
            (WIDTH.cast_signed(), HEIGHT.cast_signed()),
        )
        .expect("target");
        let size = (f64::from(WIDTH), f64::from(HEIGHT));
        let shape = Placed {
            rect: Rectangle::new((0.0, 0.0).into(), size.into()),
            radii: [f64::from(HEIGHT) * 0.5; 4],
            opacity: 1.0,
            fade: 0.0,
            scale: 1.0,
            at_edge: [false; 4],
        };
        let (bezel, bend) = shape.bevel(0.5, Bend::Inward);
        let params = glass::Params {
            bezel: bezel as f32,
            bend: bend as f32,
            scale: 1.0,
            rimmed: 1.0,
            lens: 1.0,
            refraction: 0.5,
            ..pane_params(
                size.into(),
                (0.0, 0.0),
                size,
                (shape.radii, 0.0),
                contrast,
                0.0,
                1.0,
            )
        };
        crate::scene::pass(renderer, shader, &params, Some(&behind), &shown).expect("lens draws");
        let mut at = |x: u32, y: u32| -> [u8; 4] {
            let px = renderer
                .read(
                    &shown,
                    Region {
                        x,
                        y,
                        width: 1,
                        height: 1,
                    },
                )
                .and_then(|r| r.rgba())
                .expect("reads");
            [px[0], px[1], px[2], px[3]]
        };
        (
            at(WIDTH / 2, HEIGHT / 2),
            at(WIDTH / 2, 0),
            at(WIDTH / 2, 1),
            at(WIDTH / 2, 14),
        )
    }

    #[test]
    fn clear_optical_lens_preserves_sharp_content_and_draws_rim_in_light_and_dark() {
        let mut renderer = renderer();
        let light_ground = [242u8, 244, 248, 255];
        let dark_ground = [28u8, 30, 36, 255];
        let accent_stripe = [20u8, 122, 216, 255];

        let (light_center, light_outer_top, _, light_ground_inside) = sample_clear_lens(
            &mut renderer,
            light_ground,
            accent_stripe,
            Contrast::Light,
            &glass::SHADER,
        );
        for ch in 0..3 {
            assert!(
                light_center[ch].abs_diff(accent_stripe[ch]) <= 2,
                "light clear lens clouded interior stripe: got {light_center:?}, expected {accent_stripe:?}"
            );
        }
        assert!(
            light_outer_top[1] < light_ground_inside[1],
            "light clear lens outer edge should separate against bright ground: outer={light_outer_top:?}, ground={light_ground_inside:?}"
        );
        let (light_inside_center, _, _, _) = sample_clear_lens(
            &mut renderer,
            light_ground,
            accent_stripe,
            Contrast::Light,
            &glass_inside::SHADER,
        );
        assert_eq!(light_inside_center, accent_stripe);

        let (dark_center, dark_top, dark_rim_inner, dark_ground_inside) = sample_clear_lens(
            &mut renderer,
            dark_ground,
            accent_stripe,
            Contrast::Dark,
            &glass::SHADER,
        );
        for ch in 0..3 {
            assert!(
                dark_center[ch].abs_diff(accent_stripe[ch]) <= 2,
                "dark clear lens darkened interior stripe: got {dark_center:?}, expected {accent_stripe:?}"
            );
        }
        assert!(
            dark_top[1].max(dark_rim_inner[1]) > dark_ground_inside[1] + 15,
            "dark clear lens top rim should catch specular light: top={dark_top:?}, inner={dark_rim_inner:?}, ground={dark_ground_inside:?}"
        );
        let (dark_inside_center, _, _, _) = sample_clear_lens(
            &mut renderer,
            dark_ground,
            accent_stripe,
            Contrast::Dark,
            &glass_inside::SHADER,
        );
        assert_eq!(dark_inside_center, accent_stripe);
    }

    #[test]
    fn clear_optical_lens_refracts_and_disperses_along_the_curved_bevel() {
        const RAMP: u32 = 128;
        let mut renderer = renderer();
        let ramp_bytes: Vec<u8> = (0..RAMP)
            .flat_map(|_| {
                (0..RAMP).flat_map(|x| {
                    let v = (x * 2).min(255) as u8;
                    [v, v, v, 255]
                })
            })
            .collect();
        let ramp = renderer
            .import_memory(
                &ramp_bytes,
                u32::from_le_bytes(*b"AB24"),
                (RAMP, RAMP),
                RAMP as usize * 4,
                false,
            )
            .expect("ramp uploads");
        let shown = crate::gpu::texture(
            &mut renderer,
            "lens_ramp",
            (RAMP.cast_signed(), RAMP.cast_signed()),
        )
        .expect("target");
        let size = f64::from(RAMP);
        let (bezel, bend) = placed(size, 0.0, 1.0).bevel(0.8, Bend::Inward);
        let params = glass::Params {
            bezel: bezel as f32,
            bend: bend as f32,
            rimmed: 0.0,
            lens: 1.0,
            ..pane_params(
                (size, size).into(),
                (0.0, 0.0),
                (size, size),
                ([0.0; 4], 0.0),
                Contrast::Dark,
                0.0,
                1.0,
            )
        };
        crate::scene::pass(&mut renderer, &glass::SHADER, &params, Some(&ramp), &shown)
            .expect("lens ramp draws");
        let row = renderer
            .read(
                &shown,
                Region {
                    x: 0,
                    y: RAMP / 2,
                    width: 40,
                    height: 1,
                },
            )
            .and_then(|r| r.rgba())
            .expect("reads");
        let px = |x: usize| &row[x * 4..x * 4 + 4];
        assert!(
            px(1)[1] > px(15)[1],
            "clear lens bevel should refract interior brightness to lip: x1={:?}, x15={:?}",
            px(1),
            px(15)
        );
        assert!(
            px(1)[0] > px(1)[2],
            "clear lens bevel should show subtle prismatic dispersion: x1={:?}",
            px(1)
        );
        assert_eq!(px(30)[0], px(30)[2]);
        assert!(px(30)[1].abs_diff(60) <= 1, "x30={:?}", px(30));
    }

    fn wcag_contrast(a: [u8; 3], b: [u8; 3]) -> f32 {
        meridian_accent::contrast_ratio(
            a.map(|ch| f32::from(ch) / 255.0),
            b.map(|ch| f32::from(ch) / 255.0),
        )
    }

    #[test]
    fn cross_polarity_frosted_and_default_keep_wcag_aa_while_crystal_opens() {
        let mut renderer = renderer();
        let dark_ink = [0x10u8, 0x12, 0x16];
        let light_ink = [0xffu8, 0xff, 0xff];

        // Strictly >= 4.5:1 WCAG AA at 0% (frosted) and 50% (default).
        for clarity in [0.0_f32, 0.5] {
            let teal_light =
                sample_glass(&mut renderer, [1, 24, 30, 255], Contrast::Light, clarity);
            let teal_cr = wcag_contrast(dark_ink, [teal_light[0], teal_light[1], teal_light[2]]);
            assert!(
                teal_cr >= 4.5,
                "light glass over #0d5661 at clarity={clarity} unreadable: {teal_light:?} ({teal_cr:.2}:1)"
            );
            assert!(
                teal_light[2] > teal_light[0].saturating_add(40),
                "light glass over #0d5661 at clarity={clarity} lost teal chroma: {teal_light:?}"
            );

            let black_light = sample_glass(&mut renderer, [0, 0, 0, 255], Contrast::Light, clarity);
            let black_cr =
                wcag_contrast(dark_ink, [black_light[0], black_light[1], black_light[2]]);
            assert!(
                black_cr >= 4.5,
                "light glass over #000000 at clarity={clarity} unreadable: {black_light:?} ({black_cr:.2}:1)"
            );

            let white_dark =
                sample_glass(&mut renderer, [255, 255, 255, 255], Contrast::Dark, clarity);
            let white_cr = wcag_contrast(light_ink, [white_dark[0], white_dark[1], white_dark[2]]);
            assert!(
                white_cr >= 4.5,
                "dark glass over #ffffff at clarity={clarity} unreadable: {white_dark:?} ({white_cr:.2}:1)"
            );
        }

        // Above 50%, clarity opens monotonically toward crystal transmission.
        let teal_50 = sample_glass(&mut renderer, [1, 24, 30, 255], Contrast::Light, 0.5);
        let teal_100 = sample_glass(&mut renderer, [1, 24, 30, 255], Contrast::Light, 1.0);
        assert!(
            teal_100[2] < teal_50[2].saturating_sub(45)
                && teal_100[2] > teal_100[0].saturating_add(45),
            "light glass at 100% clarity should transmit rich crystal teal: c50={teal_50:?}, c100={teal_100:?}"
        );
        let white_50 = sample_glass(&mut renderer, [255, 255, 255, 255], Contrast::Dark, 0.5);
        let white_100 = sample_glass(&mut renderer, [255, 255, 255, 255], Contrast::Dark, 1.0);
        assert!(
            white_100[1] > white_50[1].saturating_add(65),
            "dark glass at 100% clarity should open cleanly above 50%: c50={white_50:?}, c100={white_100:?}"
        );
    }

    #[test]
    fn optical_rim_scales_specular_width_with_object_size() {
        let mut renderer = renderer();
        let measure_top_profile = |renderer: &mut Renderer, side: u32, radius: f64| -> Vec<u8> {
            let bytes = [40u8, 60, 80, 255].repeat((side * side) as usize);
            let behind = renderer
                .import_memory(
                    &bytes,
                    u32::from_le_bytes(*b"AB24"),
                    (side, side),
                    side as usize * 4,
                    false,
                )
                .expect("backdrop uploads");
            let shown = crate::gpu::texture(
                renderer,
                "size_rim",
                (side.cast_signed(), side.cast_signed()),
            )
            .expect("target");
            let sz = f64::from(side);
            let params = glass::Params {
                rimmed: 1.0,
                scale: 1.0,
                bezel: 0.0,
                bend: 0.0,
                refraction: 0.5,
                ..pane_params(
                    (sz, sz).into(),
                    (0.0, 0.0),
                    (sz, sz),
                    ([radius; 4], 0.0),
                    Contrast::Dark,
                    0.5,
                    1.0,
                )
            };
            crate::scene::pass(renderer, &glass::SHADER, &params, Some(&behind), &shown)
                .expect("draws");
            let col = renderer
                .read(
                    &shown,
                    Region {
                        x: side / 2,
                        y: 0,
                        width: 1,
                        height: 6,
                    },
                )
                .and_then(|r| r.rgba())
                .expect("reads");
            col.chunks(4).map(|px| px[1]).collect()
        };
        let small = measure_top_profile(&mut renderer, 32, 16.0);
        let large = measure_top_profile(&mut renderer, 240, 24.0);
        // Large card's specular rim extends cleanly into pixel 1-2 whereas a compact 32px pill stays razor-thin.
        let small_lift = small[1].saturating_sub(small[5]);
        let large_lift = large[1].saturating_sub(large[5]);
        assert!(
            large_lift > small_lift + 10,
            "large glass surface should have a richer rim than a small pill: small={small:?} (lift {small_lift}), large={large:?} (lift {large_lift})"
        );
    }

    #[test]
    fn optical_rim_modulates_with_clarity_and_refraction() {
        let mut renderer = renderer();
        let side = 160u32;
        let bytes = [40u8, 60, 80, 255].repeat((side * side) as usize);
        let behind = renderer
            .import_memory(
                &bytes,
                u32::from_le_bytes(*b"AB24"),
                (side, side),
                side as usize * 4,
                false,
            )
            .expect("backdrop uploads");
        let shown = crate::gpu::texture(
            &mut renderer,
            "rim_mod",
            (side.cast_signed(), side.cast_signed()),
        )
        .expect("dst");
        let sz = f64::from(side);
        let sample = |renderer: &mut Renderer, clarity: f32, refraction: f32| -> (u8, u8) {
            let (bezel, bend) = placed(sz, 24.0, 1.0).bevel(refraction, Bend::Inward);
            let params = glass::Params {
                rimmed: 1.0,
                scale: 1.0,
                bezel: bezel as f32,
                bend: bend as f32,
                refraction,
                ..pane_params(
                    (sz, sz).into(),
                    (0.0, 0.0),
                    (sz, sz),
                    ([24.0; 4], 0.0),
                    Contrast::Dark,
                    clarity,
                    1.0,
                )
            };
            crate::scene::pass(renderer, &glass::SHADER, &params, Some(&behind), &shown)
                .expect("draws");
            let col = renderer
                .read(
                    &shown,
                    Region {
                        x: side / 2,
                        y: 0,
                        width: 1,
                        height: 16,
                    },
                )
                .and_then(|r| r.rgba())
                .expect("reads");
            let peak = col.chunks(4).take(4).map(|p| p[1]).max().unwrap_or(0);
            let lip_shoulder = col[2 * 4 + 1];
            let inner = col[15 * 4 + 1];
            (
                peak.saturating_sub(inner),
                lip_shoulder.saturating_sub(inner),
            )
        };

        let (frosted_flat, flat_shoulder) = sample(&mut renderer, 0.0, 0.0);
        let (balanced, _) = sample(&mut renderer, 0.5, 0.5);
        let (clear_curved, curved_shoulder) = sample(&mut renderer, 1.0, 1.0);
        let (frosted_curved, _) = sample(&mut renderer, 0.0, 1.0);
        let (clear_flat, clear_flat_shoulder) = sample(&mut renderer, 1.0, 0.0);

        assert!(
            clear_curved > balanced + 45 && balanced > frosted_flat + 10,
            "rim specular should ramp from calm frosted/balanced to luminous crystal: c0r0={frosted_flat}, c50r50={balanced}, c100r100={clear_curved}"
        );
        assert!(
            clear_flat > frosted_flat + 8,
            "clarity must modulate rim specular: c0r0={frosted_flat}, c100r0={clear_flat}"
        );
        assert!(
            frosted_curved > frosted_flat + 6,
            "refraction must modulate rim specular: c0r0={frosted_flat}, c0r100={frosted_curved}"
        );
        assert!(
            balanced < 105,
            "default 50%/50% rim lift should stay refined instead of harsh white: lift={balanced}"
        );
        assert!(
            curved_shoulder > clear_flat_shoulder + 2 && flat_shoulder <= 2,
            "curved bevel Fresnel should roll smoothly past the 1 px hairline while r=0 stays flat: c100r100={curved_shoulder}, c100r0={clear_flat_shoulder}, c0r0={flat_shoulder}"
        );
    }

    #[test]
    fn pane_uses_dual_texture_only_for_refracted_frosted_rim() {
        let mut renderer = renderer();
        let blur = crate::gpu::texture(&mut renderer, "blur", (200, 200)).expect("blur");
        let sharp = crate::gpu::texture(&mut renderer, "sharp", (200, 200)).expect("sharp");
        let make_pane = |refraction: f32, lens: bool| {
            Pane {
                id: Id::new(),
                inside_id: Id::new(),
                blur: blur.clone(),
                history: Rc::new(History::default()),
                area: Rectangle::from_size((200, 200).into()),
                shape: placed(200.0, 16.0, 1.0),
                contrast: Contrast::Dark,
                clarity: 0.5,
                refraction,
                bend: Bend::Inward,
                white: 1.0,
                rimmed: true,
                lens,
                clip: None,
                normalize_alpha: false,
                behind: None,
            }
            .elements_with_sharp(Some((sharp.clone(), Rc::new(History::default()))))
        };

        let dual = make_pane(0.5, false);
        assert_eq!(dual.len(), 2);
        assert!(matches!(
            dual[0].draw,
            Draw::Effect {
                shader,
                input: Input::DualTexture { .. },
                ..
            } if shader.name == glass_sharp::SHADER.name
        ));
        assert!(matches!(
            dual[1].draw,
            Draw::Effect {
                shader,
                input: Input::Texture(_),
                ..
            } if shader.name == glass_inside::SHADER.name
        ));

        let clear_lens = make_pane(0.5, true);
        assert!(matches!(
            clear_lens[0].draw,
            Draw::Effect {
                shader,
                input: Input::Texture(_),
                ..
            } if shader.name == glass::SHADER.name
        ));

        let calm = make_pane(0.0, false);
        assert!(matches!(
            calm[0].draw,
            Draw::Effect {
                shader,
                input: Input::Texture(_),
                ..
            } if shader.name == glass::SHADER.name
        ));
    }

    fn assert_uniform_bevel_parity(
        renderer: &mut Renderer,
        label: &str,
        blur_tex: &Texture,
        sharp_tex: &Texture,
        white: f32,
        size: u32,
    ) {
        let size_f = f64::from(size);
        let (bezel, bend) = placed(size_f, 0.0, 1.0).bevel(1.0, Bend::Inward);
        let shown_sharp = crate::gpu::texture(
            renderer,
            "bevel_parity_sharp",
            (size.cast_signed(), size.cast_signed()),
        )
        .expect("target sharp");
        let shown_blur = crate::gpu::texture(
            renderer,
            "bevel_parity_blur",
            (size.cast_signed(), size.cast_signed()),
        )
        .expect("target blur");
        let shown_inside = crate::gpu::texture(
            renderer,
            "bevel_parity_inside",
            (size.cast_signed(), size.cast_signed()),
        )
        .expect("target inside");

        for contrast in [Contrast::Dark, Contrast::Light] {
            for clarity in [0.0f32, 0.5, 1.0] {
                let params = glass::Params {
                    bezel: bezel as f32,
                    bend: bend as f32,
                    rimmed: 0.0,
                    refraction: 1.0,
                    ..pane_params(
                        (size_f, size_f).into(),
                        (0.0, 0.0),
                        (size_f, size_f),
                        ([0.0; 4], 0.0),
                        contrast,
                        clarity,
                        white,
                    )
                };
                crate::scene::pass_dual(
                    renderer,
                    &glass_sharp::SHADER,
                    &params,
                    blur_tex,
                    sharp_tex,
                    &shown_sharp,
                )
                .expect("glass_sharp pass");
                crate::scene::pass(
                    renderer,
                    &glass::SHADER,
                    &params,
                    Some(blur_tex),
                    &shown_blur,
                )
                .expect("glass pass");
                crate::scene::pass(
                    renderer,
                    &glass_inside::SHADER,
                    &params,
                    Some(blur_tex),
                    &shown_inside,
                )
                .expect("glass_inside pass");
                let split = bezel.ceil() as usize;
                let region = Region {
                    x: 0,
                    y: size / 2,
                    width: (split + 8).min(size as usize) as u32,
                    height: 1,
                };
                let row_s = renderer
                    .read(&shown_sharp, region)
                    .and_then(|r| r.rgba())
                    .expect("read sharp");
                let row_b = renderer
                    .read(&shown_blur, region)
                    .and_then(|r| r.rgba())
                    .expect("read blur");
                let row_i = renderer
                    .read(&shown_inside, region)
                    .and_then(|r| r.rgba())
                    .expect("read inside");
                for x in [1usize, 5, 10, split - 2, split, split + 1, split + 4] {
                    let s = &row_s[x * 4..x * 4 + 3];
                    let b = &row_b[x * 4..x * 4 + 3];
                    let i = &row_i[x * 4..x * 4 + 3];
                    for ch in 0..3 {
                        assert!(
                            s[ch].abs_diff(b[ch]) <= 2,
                            "{label} {contrast:?} c={clarity} x={x} ch={ch}: sharp={s:?} blur={b:?}"
                        );
                        if x >= split {
                            assert!(
                                s[ch].abs_diff(i[ch]) <= 1,
                                "{label} {contrast:?} c={clarity} x={x} ch={ch}: sharp={s:?} inside={i:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn sharp_bevel_color_space_matches_blur_in_sdr_and_hdr_without_seam() {
        use crate::glass::chain::Chain;

        const SIZE: u32 = 128;
        let mut renderer = renderer();
        let whole = Rectangle::from_size((SIZE.cast_signed(), SIZE.cast_signed()).into());

        let sdr_sharp = renderer
            .import_memory(
                &[180u8, 96, 210, 255].repeat((SIZE * SIZE) as usize),
                u32::from_le_bytes(*b"AB24"),
                (SIZE, SIZE),
                SIZE as usize * 4,
                false,
            )
            .expect("sdr sharp");
        let mut sdr_chain = Chain::new(&mut renderer, whole.size, 3, 1.0, true).expect("sdr chain");
        sdr_chain
            .blur(&mut renderer, &sdr_sharp, &[whole])
            .expect("sdr blur");

        let hdr_texel: Vec<u8> = [0x3800u16, 0x3400, 0x3600, 0x3c00]
            .iter()
            .flat_map(|h| h.to_le_bytes())
            .collect();
        let hdr_sharp = renderer
            .import_memory(
                &hdr_texel.repeat((SIZE * SIZE) as usize),
                u32::from_le_bytes(*b"AB4H"),
                (SIZE, SIZE),
                SIZE as usize * 8,
                false,
            )
            .expect("hdr sharp");
        let mut hdr_chain = Chain::new(&mut renderer, whole.size, 3, 1.0, true).expect("hdr chain");
        hdr_chain
            .blur(&mut renderer, &hdr_sharp, &[whole])
            .expect("hdr blur");

        for (label, blur_tex, sharp_tex, white) in [
            ("sdr", sdr_chain.blurred(), &sdr_sharp, 1.0f32),
            ("hdr-rec709", hdr_chain.blurred(), &hdr_sharp, 0.25),
            ("hdr-bt2020", hdr_chain.blurred(), &hdr_sharp, -0.25),
        ] {
            assert_uniform_bevel_parity(&mut renderer, label, blur_tex, sharp_tex, white, SIZE);
        }
    }

    fn row_edge_energy(renderer: &mut Renderer, tex: &Texture, y: u32) -> u32 {
        let row = renderer
            .read(
                tex,
                Region {
                    x: 30,
                    y,
                    width: 100,
                    height: 1,
                },
            )
            .and_then(|r| r.rgba())
            .expect("read row");
        row.as_chunks::<4>()
            .0
            .windows(2)
            .map(|pair| {
                u32::from(pair[0][0].abs_diff(pair[1][0]))
                    + u32::from(pair[0][1].abs_diff(pair[1][1]))
                    + u32::from(pair[0][2].abs_diff(pair[1][2]))
            })
            .sum()
    }

    fn vertical_stripes(renderer: &mut Renderer, width: u32) -> Texture {
        let mut bytes = Vec::with_capacity((width * width * 4) as usize);
        for _y in 0..width {
            for x in 0..width {
                let color = match (x / 10) % 4 {
                    0 => [235u8, 45, 35, 255],
                    1 => [20, 22, 30, 255],
                    2 => [30, 120, 245, 255],
                    _ => [245, 245, 248, 255],
                };
                bytes.extend_from_slice(&color);
            }
        }
        renderer
            .import_memory(
                &bytes,
                u32::from_le_bytes(*b"AB24"),
                (width, width),
                width as usize * 4,
                false,
            )
            .expect("stripes upload")
    }

    #[test]
    fn sharp_bevel_preserves_stripe_contrast_and_matches_inside_at_split_boundary() {
        use crate::glass::chain::Chain;

        const WIDTH: u32 = 160;
        let mut renderer = renderer();
        let extent = (WIDTH.cast_signed(), WIDTH.cast_signed());
        let whole = Rectangle::from_size(extent.into());
        let sharp = vertical_stripes(&mut renderer, WIDTH);
        let mut chain = Chain::new(&mut renderer, whole.size, 4, 1.0, false).expect("blur chain");
        chain.blur(&mut renderer, &sharp, &[whole]).expect("blur");

        let dim = f64::from(WIDTH);
        let (bezel, bend) = placed(dim, 0.0, 1.0).bevel(0.8, Bend::Inward);
        let target_dual = crate::gpu::texture(&mut renderer, "dual_stripes", extent).expect("dual");
        let target_blur = crate::gpu::texture(&mut renderer, "blur_stripes", extent).expect("blur");
        let target_inside =
            crate::gpu::texture(&mut renderer, "inside_stripes", extent).expect("inside");
        let seam_region = Region {
            x: 30,
            y: bezel.ceil() as u32,
            width: 100,
            height: 2,
        };

        for (clarity, min_ratio, min_gain) in [(0.5_f32, 1u32, 100u32), (0.85, 3, 300)] {
            let params = glass::Params {
                bezel: bezel as f32,
                bend: bend as f32,
                rimmed: 0.0,
                refraction: 0.8,
                ..pane_params(
                    (dim, dim).into(),
                    (0.0, 0.0),
                    (dim, dim),
                    ([0.0; 4], 0.0),
                    Contrast::Dark,
                    clarity,
                    1.0,
                )
            };
            crate::scene::pass_dual(
                &mut renderer,
                &glass_sharp::SHADER,
                &params,
                chain.blurred(),
                &sharp,
                &target_dual,
            )
            .expect("dual pass");
            crate::scene::pass(
                &mut renderer,
                &glass::SHADER,
                &params,
                Some(chain.blurred()),
                &target_blur,
            )
            .expect("blur pass");
            crate::scene::pass(
                &mut renderer,
                &glass_inside::SHADER,
                &params,
                Some(chain.blurred()),
                &target_inside,
            )
            .expect("inside pass");

            let dual_bevel = row_edge_energy(&mut renderer, &target_dual, 3);
            let blur_bevel = row_edge_energy(&mut renderer, &target_blur, 3);
            let dual_interior = row_edge_energy(&mut renderer, &target_dual, 40);
            assert!(
                dual_bevel > blur_bevel * min_ratio + min_gain
                    && dual_bevel > dual_interior * min_ratio + min_gain,
                "clarity={clarity} sharp bevel must preserve crisper stripe edges: dual={dual_bevel}, blur={blur_bevel}, interior={dual_interior}"
            );

            let seam_dual = renderer
                .read(&target_dual, seam_region)
                .and_then(|r| r.rgba())
                .expect("seam dual");
            let seam_inside = renderer
                .read(&target_inside, seam_region)
                .and_then(|r| r.rgba())
                .expect("seam inside");
            let max_diff = seam_dual
                .iter()
                .zip(&seam_inside)
                .map(|(a, b)| a.abs_diff(*b))
                .max()
                .unwrap_or(0);
            assert!(
                max_diff <= 1,
                "clarity={clarity} glass_sharp must match glass_inside seamlessly at depth == bezel: max diff {max_diff}"
            );
        }
    }

    #[test]
    fn sharp_bevel_glides_smoothly_over_thin_scrolling_strokes_without_lip_jumps() {
        use crate::glass::chain::Chain;

        const SIZE: u32 = 128;
        let mut renderer = renderer();
        let extent = (SIZE.cast_signed(), SIZE.cast_signed());
        let whole = Rectangle::from_size(extent.into());
        let dim = f64::from(SIZE);
        let (bezel, bend) = placed(dim, 0.0, 1.0).bevel(0.8, Bend::Inward);
        let params = glass::Params {
            bezel: bezel as f32,
            bend: bend as f32,
            rimmed: 0.0,
            refraction: 0.8,
            ..pane_params(
                (dim, dim).into(),
                (0.0, 0.0),
                (dim, dim),
                ([0.0; 4], 0.0),
                Contrast::Dark,
                0.5,
                1.0,
            )
        };
        let target = crate::gpu::texture(&mut renderer, "bevel_scroll", extent).expect("target");
        let band_h = bezel.ceil() as u32;
        let mut prev_col: Option<Vec<u8>> = None;
        let mut max_step = 0u8;
        for row_y in 20..56u32 {
            let mut bytes = vec![0u8; (SIZE * SIZE * 4) as usize];
            for px in bytes.as_chunks_mut::<4>().0 {
                px[0] = 16;
                px[1] = 18;
                px[2] = 24;
                px[3] = 255;
            }
            // 2 px bright horizontal text stroke scrolling 1 px per frame across the top bevel.
            for y in row_y..row_y + 2 {
                for x in 0..SIZE {
                    let at = ((y * SIZE + x) * 4) as usize;
                    bytes[at..at + 4].copy_from_slice(&[255, 255, 255, 255]);
                }
            }
            let sharp = renderer
                .import_memory(
                    &bytes,
                    u32::from_le_bytes(*b"AB24"),
                    (SIZE, SIZE),
                    SIZE as usize * 4,
                    false,
                )
                .expect("stroke uploads");
            let mut chain = Chain::new(&mut renderer, whole.size, 3, 0.656, true).expect("chain");
            chain.blur(&mut renderer, &sharp, &[whole]).expect("blur");
            crate::scene::pass_dual(
                &mut renderer,
                &glass_sharp::SHADER,
                &params,
                chain.blurred(),
                &sharp,
                &target,
            )
            .expect("glass_sharp pass");
            let col = renderer
                .read(
                    &target,
                    Region {
                        x: SIZE / 2,
                        y: 1,
                        width: 1,
                        height: band_h - 1,
                    },
                )
                .and_then(|r| r.rgba())
                .expect("read bevel column");
            if let Some(prev) = &prev_col {
                for (a, b) in col.as_chunks::<4>().0.iter().zip(prev.as_chunks::<4>().0) {
                    max_step = max_step.max(a[1].abs_diff(b[1]));
                }
            }
            prev_col = Some(col);
        }
        assert!(
            max_step <= 32,
            "thin 2 px stroke jumped by {max_step}/255 in a single 1 px scroll step across glass_sharp bevel"
        );
    }

    #[test]
    fn frosted_clarity_emits_single_texture_glass_and_clear_emits_sharp_bevel() {
        let mut renderer = renderer();
        let blur = crate::gpu::texture(&mut renderer, "c_blur_tex", (200, 200)).expect("blur");
        let sharp = crate::gpu::texture(&mut renderer, "c_sharp_tex", (200, 200)).expect("sharp");
        let make_pane = |clarity: f32| {
            Pane {
                id: Id::new(),
                inside_id: Id::new(),
                blur: blur.clone(),
                history: Rc::new(History::default()),
                area: Rectangle::from_size((200, 200).into()),
                shape: placed(200.0, 16.0, 1.0),
                contrast: Contrast::Dark,
                clarity,
                refraction: 0.8,
                bend: Bend::Inward,
                white: 1.0,
                rimmed: true,
                lens: false,
                clip: None,
                normalize_alpha: false,
                behind: None,
            }
            .elements_with_sharp(Some((sharp.clone(), Rc::new(History::default()))))
        };

        for clarity in [0.0_f32, 0.25, 0.30] {
            let els = make_pane(clarity);
            assert!(
                matches!(
                    els[0].draw,
                    Draw::Effect {
                        shader,
                        input: Input::Texture(_),
                        ..
                    } if shader.name == glass::SHADER.name
                ),
                "clarity={clarity} must emit single-texture glass without glass_sharp"
            );
        }
        for clarity in [0.50_f32, 1.0] {
            let els = make_pane(clarity);
            assert!(
                matches!(
                    els[0].draw,
                    Draw::Effect {
                        shader,
                        input: Input::DualTexture { .. },
                        ..
                    } if shader.name == glass_sharp::SHADER.name
                ),
                "clarity={clarity} must emit dual-texture glass_sharp"
            );
        }
    }

    #[test]
    fn frosted_clarity_shader_has_zero_sharp_bevel_leak_and_clear_stays_seamless() {
        use crate::glass::chain::Chain;

        const WIDTH: u32 = 160;
        let mut renderer = renderer();
        let extent = (WIDTH.cast_signed(), WIDTH.cast_signed());
        let whole = Rectangle::from_size(extent.into());
        let sharp = vertical_stripes(&mut renderer, WIDTH);
        let mut chain = Chain::new(&mut renderer, whole.size, 4, 1.0, false).expect("blur chain");
        chain.blur(&mut renderer, &sharp, &[whole]).expect("blur");

        let dim = f64::from(WIDTH);
        let (bezel, bend) = placed(dim, 0.0, 1.0).bevel(0.8, Bend::Inward);
        let target_dual = crate::gpu::texture(&mut renderer, "c_dual", extent).expect("dual");
        let target_other = crate::gpu::texture(&mut renderer, "c_other", extent).expect("other");
        let params_at = |clarity: f32| glass::Params {
            bezel: bezel as f32,
            bend: bend as f32,
            rimmed: 0.0,
            refraction: 0.8,
            ..pane_params(
                (dim, dim).into(),
                (0.0, 0.0),
                (dim, dim),
                ([0.0; 4], 0.0),
                Contrast::Dark,
                clarity,
                1.0,
            )
        };
        let compare = |renderer: &mut Renderer,
                       clarity: f32,
                       other: &'static meridian_vulkan::Shader,
                       region: Region| {
            let p = params_at(clarity);
            crate::scene::pass_dual(
                renderer,
                &glass_sharp::SHADER,
                &p,
                chain.blurred(),
                &sharp,
                &target_dual,
            )
            .expect("dual");
            crate::scene::pass(renderer, other, &p, Some(chain.blurred()), &target_other)
                .expect("other");
            let a = renderer
                .read(&target_dual, region)
                .and_then(|r| r.rgba())
                .expect("read dual");
            let b = renderer
                .read(&target_other, region)
                .and_then(|r| r.rgba())
                .expect("read other");
            a.iter()
                .zip(&b)
                .map(|(x, y)| x.abs_diff(*y))
                .max()
                .unwrap_or(0)
        };

        let bevel_band = Region {
            x: 30,
            y: 1,
            width: 100,
            height: bezel.ceil() as u32,
        };
        let leak = compare(&mut renderer, 0.25, &glass::SHADER, bevel_band);
        assert!(
            leak <= 1,
            "clarity=0.25 leaked sharp stripes into bevel (max diff {leak})"
        );

        let seam_region = Region {
            x: 30,
            y: bezel.ceil() as u32,
            width: 100,
            height: 2,
        };
        for clarity in [0.50_f32, 1.0] {
            let seam_diff = compare(&mut renderer, clarity, &glass_inside::SHADER, seam_region);
            assert!(
                seam_diff <= 1,
                "clarity={clarity} glass_sharp must match glass_inside at depth == bezel (diff {seam_diff})"
            );
        }
    }
}
