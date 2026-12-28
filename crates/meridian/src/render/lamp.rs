//! A window minimizing bent down into its icon on a dock below, and coming
//! back out of it: a picture of it drawn warped, each point of the output
//! showing the part of the window that pours through there.

use std::{collections::VecDeque, ops::Range, rc::Rc, time::Instant};

use meridian_kms::drm::buffer::DrmFourcc;
use meridian_renderer::glass::{
    self,
    backdrop::Backdrop,
    pane::{Contrast, Optics},
};
use meridian_vulkan::{Renderer, Texture};

use super::{
    OutputElement, Place,
    snapshot::{BackdropPane, MAX_LAMP_BACKDROPS, Snapshot},
    target::Target,
    wallpaper,
};
use crate::{
    animation::{AnimatedRect, Spring, mix, smoothstep},
    color::{Conversion, NamedPrimaries},
    geometry::{Logical, Physical, Point, Rectangle, Scale, Size, Transform},
    outputs::Output,
    renderer::programs::{
        lamp, lamp_backdrop, lamp_backdrop_converted, lamp_converted, rounded_texture,
    },
    scene::{Content, Draw, Element, History, Id, Input, Sampled},
};

const BANDS: usize = 48;
// Maximum per-(output, format) dynamic backdrops kept on one warping window.
const MAX_LAMP_OUTPUT_BACKDROPS: usize = 4;
// Sample points along a behind-window pane's height when computing its warped
// screen-space bounding box.
const WARP_BOUNDS_SAMPLES: usize = 8;

#[derive(Debug)]
struct OutputBackdrop {
    output: String,
    fourcc: u32,
    backdrop: Backdrop,
}

struct LiveBackdrop {
    texture: Texture,
    area: Rectangle<i32, Physical>,
    history: Rc<History>,
}

pub(super) struct LampLayout {
    bounds: Rectangle<i32, Physical>,
    frame: Rectangle<f64, Physical>,
    icon: Rectangle<f64, Physical>,
    params: lamp::Params,
    bend: Bend,
    alpha: f32,
}

struct WarpedBounds {
    live: Option<Rectangle<i32, Physical>>,
    sweep: Option<Rectangle<i32, Physical>>,
    panes: [Option<Rectangle<i32, Physical>>; MAX_LAMP_BACKDROPS],
}

struct BackdropRegions {
    blur: (u32, f32),
    needed: Rectangle<i32, Physical>,
    sweep: Rectangle<i32, Physical>,
    warped_panes: [Option<Rectangle<i32, Physical>>; MAX_LAMP_BACKDROPS],
}

struct PaneUniforms {
    count: f32,
    rects: [[f32; 4]; MAX_LAMP_BACKDROPS],
    radii: [[f32; 4]; MAX_LAMP_BACKDROPS],
    meta: [[f32; 4]; MAX_LAMP_BACKDROPS],
}

struct BackdropUniforms {
    backdrop_origin: [f32; 2],
    backdrop_size: [f32; 2],
    backdrop_texel: [f32; 2],
    clip_rect: [f32; 4],
    clip_radii: [f32; 4],
    pane_count: f32,
    pane_rects: [[f32; 4]; MAX_LAMP_BACKDROPS],
    pane_radii: [[f32; 4]; MAX_LAMP_BACKDROPS],
    pane_meta: [[f32; 4]; MAX_LAMP_BACKDROPS],
    clarity: f32,
    white: f32,
}

/// A window on its way into its icon or out of it, as it showed at rest.
#[derive(Debug)]
pub struct Lamp {
    bands: [Id; BANDS],
    snapshot: Snapshot,
    icon: AnimatedRect,
    moved: Point<f64, Logical>,
    backdrops: VecDeque<OutputBackdrop>,
}

impl Lamp {
    pub fn new(snapshot: Snapshot, icon: Rectangle<f64, Logical>) -> Self {
        Self {
            bands: std::array::from_fn(|_| Id::new()),
            snapshot,
            icon: AnimatedRect::at(icon),
            moved: Point::default(),
            backdrops: VecDeque::new(),
        }
    }

    pub(crate) fn has_backdrop(&self) -> bool {
        !self.snapshot.backdrop().panes.is_empty()
    }

    pub(crate) fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }

    /// Moves along with a window dragged by `by` on its way.
    pub fn shift(&mut self, by: Point<f64, Logical>) {
        self.moved += by;
    }

    /// Goes into the icon somewhere else, moving over to it on `spring`
    /// from where it goes now.
    pub fn retarget(&mut self, icon: Rectangle<f64, Logical>, spring: Spring, now: Instant) {
        self.icon = self.icon.toward(icon, spring, now);
    }

    /// Whether a window with this frame bends into the icon: only down,
    /// into one below its middle.
    pub fn bends_into(frame: Rectangle<i32, Logical>, icon: Rectangle<i32, Logical>) -> bool {
        icon.loc.y + icon.size.h / 2 > frame.loc.y + frame.size.h / 2
    }

    fn layout(&self, place: Place, along: f64, now: Instant) -> LampLayout {
        let mut frame = self.snapshot.pose().frame;
        frame.loc += self.moved;
        let icon = self.icon.value(now);
        // The shadow and what the client draws around the frame bend with
        // it, shrunk into the icon about as much as the frame is.
        let area = self.snapshot.area().to_f64();
        let around = |rect: Rectangle<f64, Logical>| {
            let shrunk = |to: f64, from: f64| if from > 0.0 { to / from } else { 1.0 };
            let (x, y) = (
                shrunk(rect.size.w, frame.size.w),
                shrunk(rect.size.h, frame.size.h),
            );
            Rectangle::new(
                rect.loc + Point::from((area.loc.x * x, area.loc.y * y)),
                Size::from((area.size.w * x, area.size.h * y)),
            )
        };
        let bounds = place
            .physical_rect(around(frame).merge(around(icon)))
            .to_i32_up();
        let frame = place.physical_rect(frame);
        let icon = place.physical_rect(icon);
        let picture = area.to_physical(place.scale);
        let edges = bounds.to_f64();
        let params = lamp::Params {
            bounds_origin: vec2(edges.loc.x, edges.loc.y),
            bounds_size: vec2(edges.size.w, edges.size.h),
            frame_origin: vec2(frame.loc.x, frame.loc.y),
            frame_size: vec2(frame.size.w, frame.size.h),
            icon_origin: vec2(icon.loc.x, icon.loc.y),
            icon_size: vec2(icon.size.w, icon.size.h),
            picture_origin: vec2(picture.loc.x, picture.loc.y),
            picture_size: vec2(picture.size.w, picture.size.h),
            along: along as f32,
            band_rows: [0.0; 2],
            band_downs: [0.0; 2],
        };
        let bend = Bend::of(&params);
        let alpha = 1.0 - smoothstep(0.85, 1.0, along) as f32;
        LampLayout {
            bounds,
            frame,
            icon,
            params,
            bend,
            alpha,
        }
    }

    fn primary_sampled(&self) -> Sampled<Texture> {
        let texture: &Texture = self.snapshot.texture();
        let (width, height) = texture.size();
        Sampled {
            image: texture.clone(),
            src: Rectangle::from_size((f64::from(width), f64::from(height)).into()),
            transform: Transform::Normal,
            content: None,
        }
    }

    pub(super) fn append_elements(
        &self,
        place: Place,
        along: f64,
        now: Instant,
        conversion: Option<Conversion>,
        out: &mut Vec<OutputElement>,
    ) -> LampLayout {
        let layout = self.layout(place, along, now);
        let input = Input::Texture(self.primary_sampled());
        let strips = strips(&layout.bend, layout.bounds);
        out.reserve(BANDS);
        for (id, strip) in self.bands.iter().zip(strips) {
            let Some(strip) = strip else {
                continue;
            };
            let params = band_params(&layout, strip);
            let draw = single_texture_draw(&params, conversion, input.clone());
            let mut element = Element::new(*id, strip, draw);
            element.alpha = layout.alpha;
            out.push(element);
        }
        layout
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "takes the renderer, output, target, animation state, glass optics, and scene elements"
    )]
    pub(super) fn resolve_live_backdrop(
        &mut self,
        renderer: &mut Renderer,
        output: &Output,
        target: &Target,
        place: Place,
        (layout, now): (&LampLayout, Instant),
        (optics, clear, glass_enabled): (Optics, [f32; 4], bool),
        range: Range<usize>,
        elements: &mut [OutputElement],
    ) {
        if !glass_enabled {
            self.backdrops.clear();
            return;
        }
        if !self.has_backdrop() || renderer.device_lost() || range.is_empty() {
            return;
        }
        let Some(whole) = place.area else {
            return;
        };
        let Some(BackdropRegions {
            blur,
            needed,
            sweep,
            warped_panes,
        }) = self.backdrop_regions(layout, place.scale, whole, optics.clarity)
        else {
            return;
        };
        let below = &elements[range.end..];
        let live = try_wallpaper_backdrop(renderer, output, target, below, needed, blur, now)
            .or_else(|| {
                self.dynamic_backdrop(
                    renderer,
                    output,
                    target,
                    (needed, sweep, whole),
                    (blur, clear),
                    below,
                )
            });
        let Some(live) = live else {
            return;
        };
        self.apply_backdrop_draws(
            layout,
            place.scale,
            target,
            optics,
            &live,
            &warped_panes,
            &mut elements[range],
        );
    }

    fn backdrop_regions(
        &self,
        layout: &LampLayout,
        scale: Scale<f64>,
        whole: Rectangle<i32, Physical>,
        clarity: f64,
    ) -> Option<BackdropRegions> {
        let frost = self
            .snapshot
            .backdrop()
            .panes
            .iter()
            .map(|pane| pane.frost)
            .max()
            .unwrap_or(0);
        let blur = glass::thinned(frost, clarity, scale.x);
        let blur_reach = glass::reach(blur.0, blur.1);
        let WarpedBounds {
            live: live_bounds,
            sweep: sweep_bounds,
            panes: warped_panes,
        } = self.warped_backdrop_bounds(layout, scale);
        let needed =
            live_bounds.and_then(|rect| glass::grown(rect, blur_reach).intersection(whole))?;
        let sweep = sweep_bounds
            .and_then(|rect| glass::grown(rect, blur_reach).intersection(whole))
            .unwrap_or(needed);
        Some(BackdropRegions {
            blur,
            needed,
            sweep,
            warped_panes,
        })
    }

    fn warped_backdrop_bounds(&self, layout: &LampLayout, scale: Scale<f64>) -> WarpedBounds {
        let mut live: Option<Rectangle<i32, Physical>> = None;
        let mut sweep: Option<Rectangle<i32, Physical>> = None;
        let mut panes = [None; MAX_LAMP_BACKDROPS];
        for (slot, pane) in panes.iter_mut().zip(&self.snapshot.backdrop().panes) {
            if let Some(rect) = warped_pane_bounds(&layout.bend, pane, scale) {
                *slot = Some(rect);
                live = Some(live.map_or(rect, |acc| acc.merge(rect)));
            }
            if let Some(rect) = sweep_pane_bounds(layout.frame, layout.icon, pane, scale) {
                sweep = Some(sweep.map_or(rect, |acc| acc.merge(rect)));
            }
        }
        WarpedBounds { live, sweep, panes }
    }

    fn dynamic_backdrop(
        &mut self,
        renderer: &mut Renderer,
        output: &Output,
        target: &Target,
        (needed, sweep, whole): (
            Rectangle<i32, Physical>,
            Rectangle<i32, Physical>,
            Rectangle<i32, Physical>,
        ),
        (blur, clear): ((u32, f32), [f32; 4]),
        below: &[OutputElement],
    ) -> Option<LiveBackdrop> {
        let fourcc = if *target == Target::SDR {
            DrmFourcc::Abgr8888
        } else {
            DrmFourcc::Abgr16161616f
        };
        let idx = self.fit_dynamic_backdrop(
            renderer,
            output.name(),
            fourcc,
            (needed, sweep, whole),
            blur,
        )?;
        let backdrop = &mut self.backdrops[idx].backdrop;
        if let Err(error) = backdrop.update(renderer, below, needed, clear) {
            if !error.is_device_lost() {
                tracing::warn!("cannot blur live lamp backdrop: {error}");
            }
            return None;
        }
        Some(LiveBackdrop {
            texture: backdrop.blurred().clone(),
            area: backdrop.area,
            history: Rc::clone(&backdrop.history),
        })
    }

    fn fit_dynamic_backdrop(
        &mut self,
        renderer: &mut Renderer,
        name: String,
        fourcc: DrmFourcc,
        (needed, sweep, whole): (
            Rectangle<i32, Physical>,
            Rectangle<i32, Physical>,
            Rectangle<i32, Physical>,
        ),
        blur: (u32, f32),
    ) -> Option<usize> {
        let fourcc_u32 = fourcc as u32;
        let slot = self
            .backdrops
            .iter()
            .position(|entry| entry.output == name && entry.fourcc == fourcc_u32);
        if let Some(idx) = slot {
            let backdrop = &mut self.backdrops[idx].backdrop;
            let fits = backdrop.blurred().on(renderer.device())
                && backdrop.area.contains_rect(needed)
                && backdrop.can_serve_blur(blur);
            if fits && backdrop.set_blur(renderer, blur).is_ok_and(|kept| kept) {
                return Some(idx);
            }
        }
        let area = glass::evened(sweep.merge(needed), glass::blur_unit(blur.0, blur.1), whole);
        let backdrop = match Backdrop::with_format(renderer, area, blur, fourcc) {
            Ok(backdrop) => backdrop,
            Err(error) => {
                if !error.is_device_lost() {
                    tracing::warn!("cannot allocate lamp backdrop: {error}");
                }
                return None;
            }
        };
        let fresh = OutputBackdrop {
            output: name,
            fourcc: fourcc_u32,
            backdrop,
        };
        if let Some(idx) = slot {
            self.backdrops[idx] = fresh;
            return Some(idx);
        }
        if self.backdrops.len() >= MAX_LAMP_OUTPUT_BACKDROPS {
            self.backdrops.pop_front();
        }
        self.backdrops.push_back(fresh);
        Some(self.backdrops.len() - 1)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "takes layout, scale, target, glass optics, live backdrop, warped pane bounds, and band elements"
    )]
    fn apply_backdrop_draws(
        &self,
        layout: &LampLayout,
        scale: Scale<f64>,
        target: &Target,
        optics: Optics,
        live: &LiveBackdrop,
        warped_panes: &[Option<Rectangle<i32, Physical>>],
        bands: &mut [OutputElement],
    ) {
        let primary = self.primary_sampled();
        let uniforms = self.backdrop_uniforms(layout, scale, target, optics, live);
        for element in bands {
            if !warped_panes
                .iter()
                .flatten()
                .any(|pane| element.geometry.overlaps(*pane))
            {
                continue;
            }
            let base = band_params(layout, element.geometry);
            let secondary = strip_secondary(live, element.geometry);
            let input = Input::DualTexture {
                primary: primary.clone(),
                secondary,
            };
            element.draw = backdrop_draw(&base, &uniforms, target.sdr, input);
        }
    }

    fn backdrop_uniforms(
        &self,
        layout: &LampLayout,
        scale: Scale<f64>,
        target: &Target,
        optics: Optics,
        live: &LiveBackdrop,
    ) -> BackdropUniforms {
        let (blur_w, blur_h) = live.texture.size();
        let backdrop = self.snapshot.backdrop();
        let (clip_rect, clip_radii) = clip_uniforms(backdrop.clip, layout.frame.size, scale);
        let panes = pane_uniforms(&backdrop.panes, scale);
        let bt2020 = target.description.named == Some(NamedPrimaries::Bt2020)
            || target.description.primaries == NamedPrimaries::Bt2020.primaries();
        let white = if bt2020 {
            -target.white()
        } else {
            target.white()
        };
        BackdropUniforms {
            backdrop_origin: [live.area.loc.x as f32, live.area.loc.y as f32],
            backdrop_size: [
                live.area.size.w.max(1) as f32,
                live.area.size.h.max(1) as f32,
            ],
            backdrop_texel: [1.0 / blur_w.max(1) as f32, 1.0 / blur_h.max(1) as f32],
            clip_rect,
            clip_radii,
            pane_count: panes.count,
            pane_rects: panes.rects,
            pane_radii: panes.radii,
            pane_meta: panes.meta,
            clarity: optics.clarity as f32,
            white,
        }
    }
}

fn clip_uniforms(
    clip: Option<(Rectangle<f64, Logical>, [f64; 4])>,
    frame_size: Size<f64, Physical>,
    scale: Scale<f64>,
) -> ([f32; 4], [f32; 4]) {
    match clip {
        Some((rect, radii)) => (
            [
                (rect.loc.x * scale.x) as f32,
                (rect.loc.y * scale.y) as f32,
                (rect.size.w * scale.x) as f32,
                (rect.size.h * scale.y) as f32,
            ],
            radii.map(|radius| (radius * scale.x) as f32),
        ),
        None => (
            [0.0, 0.0, frame_size.w as f32, frame_size.h as f32],
            [0.0; 4],
        ),
    }
}

fn pane_uniforms(panes: &[BackdropPane], scale: Scale<f64>) -> PaneUniforms {
    let mut rects = [[0.0; 4]; MAX_LAMP_BACKDROPS];
    let mut radii = [[0.0; 4]; MAX_LAMP_BACKDROPS];
    let mut meta = [[0.0; 4]; MAX_LAMP_BACKDROPS];
    let count = panes.len().min(MAX_LAMP_BACKDROPS);
    for (i, pane) in panes.iter().take(count).enumerate() {
        rects[i] = [
            (pane.rect.loc.x * scale.x) as f32,
            (pane.rect.loc.y * scale.y) as f32,
            (pane.rect.size.w * scale.x) as f32,
            (pane.rect.size.h * scale.y) as f32,
        ];
        radii[i] = pane.radii.map(|radius| (radius * scale.x) as f32);
        meta[i] = [
            pane.opacity,
            contrast_code(pane.contrast),
            meridian_renderer::glass::pane::glass_thickness(pane.frost),
            0.0,
        ];
    }
    PaneUniforms {
        count: count as f32,
        rects,
        radii,
        meta,
    }
}

fn vec2(x: f64, y: f64) -> [f32; 2] {
    [x as f32, y as f32]
}

fn contrast_code(contrast: Contrast) -> f32 {
    match contrast {
        Contrast::None => 0.0,
        Contrast::Dark => 1.0,
        Contrast::Light => 2.0,
        Contrast::Adaptive => 3.0,
        Contrast::Clear => 4.0,
        Contrast::AdaptiveDark => 5.0,
    }
}

fn band_params(layout: &LampLayout, strip: Rectangle<i32, Physical>) -> lamp::Params {
    let edges = strip.to_f64();
    let rows = (edges.loc.y + 0.5, edges.loc.y + edges.size.h - 0.5);
    lamp::Params {
        bounds_origin: vec2(edges.loc.x, edges.loc.y),
        bounds_size: vec2(edges.size.w, edges.size.h),
        band_rows: vec2(rows.0, rows.1),
        band_downs: vec2(layout.bend.down_at(rows.0), layout.bend.down_at(rows.1)),
        ..layout.params
    }
}

fn single_texture_draw(
    params: &lamp::Params,
    conversion: Option<Conversion>,
    input: Input<Texture>,
) -> Draw<Texture> {
    match conversion {
        Some(conversion) => Draw::effect(
            &lamp_converted::SHADER,
            &lamp_converted::Params {
                bounds_origin: params.bounds_origin,
                bounds_size: params.bounds_size,
                frame_origin: params.frame_origin,
                frame_size: params.frame_size,
                icon_origin: params.icon_origin,
                icon_size: params.icon_size,
                picture_origin: params.picture_origin,
                picture_size: params.picture_size,
                along: params.along,
                band_rows: params.band_rows,
                band_downs: params.band_downs,
                tf: conversion.transfer.0,
                tf_power: conversion.transfer.1,
                source_lum: conversion.source,
                output_lum: conversion.output,
                output_luma: conversion.output_luma,
                to_output: conversion.to_output(),
            },
            input,
        ),
        None => Draw::effect(&lamp::SHADER, params, input),
    }
}

fn backdrop_draw(
    params: &lamp::Params,
    backdrop: &BackdropUniforms,
    conversion: Option<Conversion>,
    input: Input<Texture>,
) -> Draw<Texture> {
    if let Some(conversion) = conversion {
        let converted = backdrop_converted_params(params, backdrop, conversion);
        Draw::effect(&lamp_backdrop_converted::SHADER, &converted, input)
    } else {
        let sdr = backdrop_sdr_params(params, backdrop);
        Draw::effect(&lamp_backdrop::SHADER, &sdr, input)
    }
}

fn backdrop_sdr_params(
    params: &lamp::Params,
    backdrop: &BackdropUniforms,
) -> lamp_backdrop::Params {
    lamp_backdrop::Params {
        bounds_origin: params.bounds_origin,
        bounds_size: params.bounds_size,
        frame_origin: params.frame_origin,
        frame_size: params.frame_size,
        icon_origin: params.icon_origin,
        icon_size: params.icon_size,
        picture_origin: params.picture_origin,
        picture_size: params.picture_size,
        along: params.along,
        band_rows: params.band_rows,
        band_downs: params.band_downs,
        backdrop_origin: backdrop.backdrop_origin,
        backdrop_size: backdrop.backdrop_size,
        backdrop_texel: backdrop.backdrop_texel,
        clip_rect: backdrop.clip_rect,
        clip_radii: backdrop.clip_radii,
        pane_count: backdrop.pane_count,
        pane_rects: backdrop.pane_rects,
        pane_radii: backdrop.pane_radii,
        pane_meta: backdrop.pane_meta,
        backdrop_clarity: backdrop.clarity,
        backdrop_white: backdrop.white,
    }
}

fn backdrop_converted_params(
    params: &lamp::Params,
    backdrop: &BackdropUniforms,
    conversion: Conversion,
) -> lamp_backdrop_converted::Params {
    lamp_backdrop_converted::Params {
        bounds_origin: params.bounds_origin,
        bounds_size: params.bounds_size,
        frame_origin: params.frame_origin,
        frame_size: params.frame_size,
        icon_origin: params.icon_origin,
        icon_size: params.icon_size,
        picture_origin: params.picture_origin,
        picture_size: params.picture_size,
        along: params.along,
        band_rows: params.band_rows,
        band_downs: params.band_downs,
        backdrop_origin: backdrop.backdrop_origin,
        backdrop_size: backdrop.backdrop_size,
        backdrop_texel: backdrop.backdrop_texel,
        clip_rect: backdrop.clip_rect,
        clip_radii: backdrop.clip_radii,
        pane_count: backdrop.pane_count,
        pane_rects: backdrop.pane_rects,
        pane_radii: backdrop.pane_radii,
        pane_meta: backdrop.pane_meta,
        backdrop_clarity: backdrop.clarity,
        backdrop_white: backdrop.white,
        tf: conversion.transfer.0,
        tf_power: conversion.transfer.1,
        source_lum: conversion.source,
        output_lum: conversion.output,
        output_luma: conversion.output_luma,
        to_output: conversion.to_output(),
    }
}

fn strip_secondary(live: &LiveBackdrop, strip: Rectangle<i32, Physical>) -> Sampled<Texture> {
    let (width, height) = live.texture.size();
    let across = f64::from(width) / f64::from(live.area.size.w.max(1));
    let down = f64::from(height) / f64::from(live.area.size.h.max(1));
    let src = Rectangle::new(
        (
            f64::from(strip.loc.x - live.area.loc.x) * across,
            f64::from(strip.loc.y - live.area.loc.y) * down,
        )
            .into(),
        (
            f64::from(strip.size.w) * across,
            f64::from(strip.size.h) * down,
        )
            .into(),
    );
    Sampled {
        image: live.texture.clone(),
        src,
        transform: Transform::Normal,
        content: Some(Content::of(&live.history)),
    }
}

fn warped_pane_bounds(
    bend: &Bend,
    pane: &BackdropPane,
    scale: Scale<f64>,
) -> Option<Rectangle<i32, Physical>> {
    let x0 = pane.rect.loc.x * scale.x;
    let x1 = (pane.rect.loc.x + pane.rect.size.w) * scale.x;
    let y0 = pane.rect.loc.y * scale.y;
    let y1 = (pane.rect.loc.y + pane.rect.size.h) * scale.y;
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let frame_w = bend.frame_size[0].max(1.0);
    let frame_h = bend.frame_size[1].max(1.0);
    let (mut left, mut top, mut right, mut bottom) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for step in 0..=WARP_BOUNDS_SAMPLES {
        let t = step as f64 / WARP_BOUNDS_SAMPLES as f64;
        let down = ((y0 + (y1 - y0) * t) / frame_h).clamp(0.0, 1.0);
        let row = bend.row_at(down);
        let sides = bend.sides_at(row);
        let squeeze = ((sides[1] - sides[0]) / frame_w).max(1e-3);
        left = left.min(sides[0] + x0 * squeeze);
        right = right.max(sides[0] + x1 * squeeze);
        top = top.min(row);
        bottom = bottom.max(row);
    }
    let x = left.floor() as i32 - 2;
    let y = top.floor() as i32 - 2;
    let w = right.ceil() as i32 + 2 - x;
    let h = bottom.ceil() as i32 + 2 - y;
    (w > 0 && h > 0).then(|| Rectangle::new((x, y).into(), (w, h).into()))
}

fn sweep_pane_bounds(
    frame: Rectangle<f64, Physical>,
    icon: Rectangle<f64, Physical>,
    pane: &BackdropPane,
    scale: Scale<f64>,
) -> Option<Rectangle<i32, Physical>> {
    let x0 = pane.rect.loc.x * scale.x;
    let y0 = pane.rect.loc.y * scale.y;
    let w = pane.rect.size.w * scale.x;
    let h = pane.rect.size.h * scale.y;
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let sx = icon.size.w / frame.size.w.max(1.0);
    let sy = icon.size.h / frame.size.h.max(1.0);
    let at_rest =
        Rectangle::<f64, Physical>::new((frame.loc.x + x0, frame.loc.y + y0).into(), (w, h).into());
    let in_icon = Rectangle::new(
        (icon.loc.x + x0 * sx, icon.loc.y + y0 * sy).into(),
        (w * sx, h * sy).into(),
    );
    let merged = at_rest.merge(in_icon);
    let x = merged.loc.x.floor() as i32 - 2;
    let y = merged.loc.y.floor() as i32 - 2;
    let right = (merged.loc.x + merged.size.w).ceil() as i32 + 2;
    let bottom = (merged.loc.y + merged.size.h).ceil() as i32 + 2;
    (right > x && bottom > y).then(|| Rectangle::new((x, y).into(), (right - x, bottom - y).into()))
}

fn is_whole_wallpaper_draw(draw: &Draw<Texture>, texture: &Texture) -> bool {
    let sampled = match draw {
        Draw::Texture(sampled) => sampled,
        Draw::Effect {
            shader,
            input: Input::Texture(sampled),
            ..
        } if shader.name == rounded_texture::SHADER.name => sampled,
        _ => return false,
    };
    let (w, h) = texture.size();
    let whole = Rectangle::from_size((f64::from(w), f64::from(h)).into());
    sampled.image.same(texture) && sampled.transform == Transform::Normal && sampled.src == whole
}

fn try_wallpaper_backdrop(
    renderer: &mut Renderer,
    output: &Output,
    target: &Target,
    below: &[OutputElement],
    needed: Rectangle<i32, Physical>,
    blur: (u32, f32),
    now: Instant,
) -> Option<LiveBackdrop> {
    if *target != Target::SDR {
        return None;
    }
    let half_gaussian = glass::is_half_gaussian(blur.0, blur.1);
    if blur.0 == 0 && !half_gaussian {
        return None;
    }
    let info = wallpaper::painted_info(renderer, output)?;
    if info.fading {
        return None;
    }
    let (tex_w, tex_h) = info.texture.size();
    let expected_size = Size::from((tex_w.cast_signed(), tex_h.cast_signed()));
    let area = desktop_wallpaper_below(below, needed, &info, expected_size)?;
    match wallpaper::sample_blur(renderer, output, blur, now) {
        Ok(Some(sampled)) => Some(LiveBackdrop {
            texture: sampled.blur,
            area,
            history: sampled.history,
        }),
        Ok(None) => None,
        Err(error) => {
            if !error.is_device_lost() {
                tracing::warn!("cannot sample wallpaper pyramid for lamp: {error}");
            }
            None
        }
    }
}

fn desktop_wallpaper_below(
    below: &[OutputElement],
    needed: Rectangle<i32, Physical>,
    info: &wallpaper::PaintedInfo,
    expected_size: Size<i32, Physical>,
) -> Option<Rectangle<i32, Physical>> {
    for element in below {
        if element.alpha <= 0.0
            || matches!(element.draw, Draw::Solid([_, _, _, a]) if a * element.alpha <= 0.0)
        {
            continue;
        }
        let Some(bounds) = element.area() else {
            continue;
        };
        if !bounds.overlaps(needed) {
            continue;
        }
        let matches = element.id == info.desktop
            && element.alpha >= 1.0
            && element.geometry.size == expected_size
            && !element.hole.is_some_and(|hole| hole.overlaps(needed))
            && is_whole_wallpaper_draw(&element.draw, &info.texture)
            && Rectangle::subtract_rects_many([needed], element.opaque.iter().copied()).is_empty();
        return matches.then_some(element.geometry);
    }
    None
}

fn strips(
    bend: &Bend,
    bounds: Rectangle<i32, Physical>,
) -> [Option<Rectangle<i32, Physical>>; BANDS] {
    let rows = bounds.size.h.max(0);
    let count = i32::try_from(BANDS).unwrap_or(i32::MAX);
    let band_rows = (rows + count - 1) / count;
    let mut index = 0;
    std::array::from_fn(|_| {
        let first = bounds.loc.y + index * band_rows;
        index += 1;
        let last = (first + band_rows).min(bounds.loc.y + rows);
        let (left, right) = (first..last)
            .filter_map(|row| bend.across(f64::from(row) + 0.5))
            .reduce(|(left, right), (l, r)| (left.min(l), right.max(r)))?;
        // A pixel past the edge is still partly covered.
        let left = (left.floor() as i32 - 2).max(bounds.loc.x);
        let right = (right.ceil() as i32 + 2).min(bounds.loc.x + bounds.size.w);
        (right > left)
            .then(|| Rectangle::new((left, first).into(), (right - left, last - first).into()))
    })
}

struct Bend {
    frame_origin: [f64; 2],
    frame_size: [f64; 2],
    icon_origin: [f64; 2],
    icon_size: [f64; 2],
    picture_origin: [f64; 2],
    picture_size: [f64; 2],
    funnel: f64,
    pour: f64,
}

impl Bend {
    fn of(params: &lamp::Params) -> Self {
        let wide = |pair: [f32; 2]| pair.map(f64::from);
        let along = f64::from(params.along);
        Self {
            frame_origin: wide(params.frame_origin),
            frame_size: wide(params.frame_size),
            icon_origin: wide(params.icon_origin),
            icon_size: wide(params.icon_size),
            picture_origin: wide(params.picture_origin),
            picture_size: wide(params.picture_size),
            funnel: smoothstep(0.0, 0.4, along),
            pour: smoothstep(0.2, 1.0, along),
        }
    }

    fn row_at(&self, down: f64) -> f64 {
        let moved = smoothstep(0.0, 1.0, self.pour * 1.6 - (1.0 - down) * 0.6);
        mix(
            self.frame_origin[1] + down * self.frame_size[1],
            self.icon_origin[1] + down * self.icon_size[1],
            moved,
        )
    }

    fn down_at(&self, y: f64) -> f64 {
        let (mut above, mut below) = (0.0, 1.0);
        for _ in 0..52 {
            let middle = f64::midpoint(above, below);
            if self.row_at(middle) < y {
                above = middle;
            } else {
                below = middle;
            }
        }
        f64::midpoint(above, below)
    }

    fn sides_at(&self, row: f64) -> [f64; 2] {
        let reach = (self.icon_origin[1] + self.icon_size[1] * 0.5 - self.frame_origin[1]).max(1.0);
        let narrowed = smoothstep(0.0, 1.0, (row - self.frame_origin[1]) / reach) * self.funnel;
        [
            mix(self.frame_origin[0], self.icon_origin[0], narrowed),
            mix(
                self.frame_origin[0] + self.frame_size[0],
                self.icon_origin[0] + self.icon_size[0],
                narrowed,
            ),
        ]
    }

    fn across(&self, y: f64) -> Option<(f64, f64)> {
        let (top, bottom) = (self.row_at(0.0), self.row_at(1.0));
        let row = y.clamp(top, bottom);
        let sides = self.sides_at(row);
        let next = self.sides_at(row + 1.0);
        let lean = [next[0] - sides[0], next[1] - sides[1]];
        let squeeze = ((sides[1] - sides[0]) / self.frame_size[0]).max(1e-3);
        let [x, y_origin] = self.picture_origin;
        let [w, h] = self.picture_size;
        // Past the frame's top and bottom only the picture's margins show,
        // shrunk with the row nearest.
        let down = if y < top {
            (y - top) / squeeze
        } else if y > bottom {
            self.frame_size[1] + (y - bottom) / squeeze
        } else {
            0.0
        };
        if down < y_origin - 1.0 || down > y_origin + h + 1.0 {
            return None;
        }
        let beside = |past: f64, lean: f64| past * squeeze * (1.0 + lean * lean).sqrt();
        let left = if x < 0.0 {
            sides[0] + beside(x, lean[0])
        } else {
            sides[0] + x * squeeze
        };
        let right = if x + w > self.frame_size[0] {
            sides[1] + beside(x + w - self.frame_size[0], lean[1])
        } else {
            sides[0] + (x + w) * squeeze
        };
        Some((left, right))
    }
}

#[cfg(test)]
mod tests;
