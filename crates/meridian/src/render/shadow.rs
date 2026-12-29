//! Drop shadows of server-side frames and of the cards Meridian draws
//! itself: the outline blurred, baked on the GPU once for each look and each
//! scale outputs are at, and cut into the corners and one pixel wide edges
//! that every frame stretches to its own size. Nothing is drawn under the
//! frame, so a translucent one shows no dark slab.

use std::cell::RefCell;

use foldhash::HashMap;

use meridian_kms::drm::buffer::DrmFourcc;
use meridian_style::{ShadowLayer, WindowShadow};
use meridian_vulkan::{Renderer, Texture, VulkanError};

use super::OutputElement;
use crate::{
    geometry::{Buffer, Logical, Point, Rectangle, Scale, Transform},
    renderer::{
        self,
        programs::{shadow, shadow_blur, shadow_shape},
    },
    scene::{self, Draw, Element, Id, Sampled},
    window::CORNER_RADIUS,
};

/// The largest scale a shadow is baked at, which the blur's reach in the
/// shader is sized for: the widest look's three deviations at this scale.
const MAX_BAKED_SCALE: i32 = 3;

struct Layer {
    spread: f64,
    deviation: f64,
    alpha: f64,
}

struct Look {
    layers: [Layer; 2],
    radius: i32,
    drop: f64,
    tucked: f64,
}

const fn window(shadow: WindowShadow) -> Look {
    const fn layer(layer: ShadowLayer) -> Layer {
        Layer {
            spread: layer.spread as f64,
            deviation: layer.deviation as f64,
            alpha: layer.alpha as f64,
        }
    }
    Look {
        layers: [layer(shadow.layers[0]), layer(shadow.layers[1])],
        radius: CORNER_RADIUS,
        drop: 0.0,
        tucked: 1.0,
    }
}

const ACTIVE: Look = window(WindowShadow::ACTIVE);
const INACTIVE: Look = window(WindowShadow::INACTIVE);

impl Look {
    /// A card's: 0 4px 16px black at 0.2.
    const fn card(radius: i32) -> Self {
        // One layer; the second lets nothing through.
        Self {
            layers: [
                Layer {
                    spread: 0.0,
                    deviation: 8.0,
                    alpha: 0.2,
                },
                Layer {
                    spread: 0.0,
                    deviation: 8.0,
                    alpha: 0.0,
                },
            ],
            radius,
            drop: 4.0,
            tucked: 0.0,
        }
    }
}

/// Whose shadow it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Cast {
    /// A window's, the focused one's or another's, rounded by this much.
    Window { active: bool, radius: i32 },
    /// A card's rounded by this much.
    Card { radius: i32 },
}

impl Cast {
    fn look(self) -> Look {
        match self {
            Self::Window { active, radius } => Look {
                radius,
                ..if active { ACTIVE } else { INACTIVE }
            },
            Self::Card { radius } => Look::card(radius),
        }
    }
}

fn reach(layer: &Layer) -> i32 {
    (3.0 * layer.deviation).ceil() as i32
}

fn baked_scale(scale: f64) -> i32 {
    (scale.ceil() as i32).clamp(1, MAX_BAKED_SCALE)
}

/// How a shadow image, square, is laid out, in logical pixels: it is baked
/// at a whole number of pixels to each.
#[derive(Debug, Clone, PartialEq)]
pub struct Baked {
    pub size: i32,
    /// How far the shadow reaches past the frame.
    pub margin: i32,
    /// How far in from each frame corner the shadow still bends with it.
    pub corner: i32,
}

impl Baked {
    fn measure(look: &Look) -> Self {
        let reach_all = look.layers.iter().map(reach).max().unwrap_or(0);
        let drop = look.drop.ceil() as i32;
        let margin = look
            .layers
            .iter()
            .map(|layer| layer.spread.ceil() as i32 + reach(layer) + drop)
            .fold(1, i32::max);
        let bend = (f64::from(look.radius) * f64::from(meridian_style::CONTINUOUS)).ceil() as i32;
        let corner = bend + reach_all + drop;
        // Both corners and one pixel between them, where the edges are the
        // same all along.
        let size = 2 * corner + 1 + 2 * margin;
        Self {
            size,
            margin,
            corner,
        }
    }

    fn frame(&self) -> i32 {
        self.size - 2 * self.margin
    }

    fn bake(
        &self,
        renderer: &mut Renderer,
        look: &Look,
        scale: i32,
    ) -> Result<Texture, VulkanError> {
        let side = self.size * scale;
        let scale = f64::from(scale);
        let layer = |layer: &Layer| {
            [
                (layer.spread * scale) as f32,
                (layer.deviation * scale) as f32,
                layer.alpha as f32,
            ]
        };
        let (first, second) = (layer(&look.layers[0]), layer(&look.layers[1]));
        let placed = shadow_shape::Params {
            image: side as f32,
            margin: (f64::from(self.margin) * scale) as f32,
            frame: (f64::from(self.frame()) * scale) as f32,
            radius: (f64::from(look.radius) * scale) as f32,
            first,
            second,
            drop: (look.drop * scale) as f32,
        };
        // Half floats hold each layer's shape and blur, for what is left of
        // them to be no coarser than the byte the shadow ends as.
        let shape = renderer::texture_of(
            renderer,
            "shadow bake",
            DrmFourcc::Abgr16161616f,
            (side, side),
        )?;
        let across = renderer::texture_of(
            renderer,
            "shadow bake",
            DrmFourcc::Abgr16161616f,
            (side, side),
        )?;
        let baked = renderer::texture(renderer, "shadow", (side, side))?;
        let (weights, reach) = weights([first[1], second[1]]);
        scene::pass(renderer, &shadow_shape::SHADER, &placed, None, &shape)?;
        scene::pass(
            renderer,
            &shadow_blur::SHADER,
            &shadow_blur::Params {
                image: side as f32,
                axis: [1.0, 0.0],
                weights,
                reach,
            },
            Some(&shape),
            &across,
        )?;
        let composed = shadow::Params {
            image: placed.image,
            margin: placed.margin,
            frame: placed.frame,
            radius: placed.radius,
            first,
            second,
            tucked: (look.tucked * scale) as f32,
            weights,
            reach,
        };
        scene::pass(renderer, &shadow::SHADER, &composed, Some(&across), &baked)?;
        Ok(baked)
    }

    fn corner_slices(
        &self,
        (width, height): (i32, i32),
        (left, right, top, bottom): (i32, i32, i32, i32),
    ) -> [Option<Slice>; 4] {
        let (margin, corner) = (self.margin, self.corner);
        let far = self.size - margin - corner;
        let rx = far + corner - right;
        let by = far + corner - bottom;
        [
            make_slice(
                rect(0, 0, margin + left, margin + top),
                rect(-margin, -margin, margin + left, margin + top),
            ),
            make_slice(
                rect(rx, 0, right + margin, margin + top),
                rect(width - right, -margin, right + margin, margin + top),
            ),
            make_slice(
                rect(0, by, margin + left, bottom + margin),
                rect(-margin, height - bottom, margin + left, bottom + margin),
            ),
            make_slice(
                rect(rx, by, right + margin, bottom + margin),
                rect(
                    width - right,
                    height - bottom,
                    right + margin,
                    bottom + margin,
                ),
            ),
        ]
    }

    fn edge_slices(
        &self,
        (width, height): (i32, i32),
        (left, right, top, bottom): (i32, i32, i32, i32),
    ) -> [Option<Slice>; 4] {
        let (margin, corner) = (self.margin, self.corner);
        let far = self.size - margin - corner;
        [
            make_slice(
                rect(margin + corner, 0, 1, margin),
                rect(left, -margin, width - left - right, margin),
            ),
            make_slice(
                rect(margin + corner, far + corner, 1, margin),
                rect(left, height, width - left - right, margin),
            ),
            make_slice(
                rect(0, margin + corner, margin, 1),
                rect(-margin, top, margin, height - top - bottom),
            ),
            make_slice(
                rect(far + corner, margin + corner, margin, 1),
                rect(width, top, margin, height - top - bottom),
            ),
        ]
    }

    /// Where each of the eight pieces is taken from and drawn to, around a
    /// frame of this size at the origin, at fixed slot indices so slice ids
    /// stay stable when narrow frames drop edge strips.
    pub fn slices(&self, width: i32, height: i32) -> [Option<Slice>; 8] {
        // A frame too small for two corners gets each cut at its middle.
        let left = self.corner.min(width / 2);
        let right = self.corner.min(width - left);
        let top = self.corner.min(height / 2);
        let bottom = self.corner.min(height - top);
        let corners = self.corner_slices((width, height), (left, right, top, bottom));
        let edges = self.edge_slices((width, height), (left, right, top, bottom));
        [
            corners[0], corners[1], corners[2], corners[3], edges[0], edges[1], edges[2], edges[3],
        ]
    }
}

fn make_slice(source: Rectangle<i32, Buffer>, dest: Rectangle<i32, Logical>) -> Option<Slice> {
    (dest.size.w > 0 && dest.size.h > 0).then_some(Slice { source, dest })
}

/// Each pixel's share of the Gaussian of each of two `deviations`, by how
/// many pixels it is from the one blurred, as the bake's blurs take them:
/// what of it lies between the pixel's edges, and none past three
/// deviations. Two distances to each four, the even one first; and how far
/// the wider reaches. Identical across pixels, so precomputed once here.
fn weights<const N: usize>(deviations: [f32; 2]) -> ([[f32; 4]; N], f32) {
    let most = 2 * N - 1;
    let reaches = deviations.map(|deviation| (3.0 * deviation).ceil().min(most as f32) as usize);
    let share = |layer: usize, away: usize| {
        if away > reaches[layer] {
            return 0.0;
        }
        let across = f64::from(deviations[layer]) * std::f64::consts::SQRT_2;
        let away = away as f64;
        (0.5 * (erfc(-(away + 0.5) / across) - erfc(-(away - 0.5) / across))) as f32
    };
    let mut weights = [[0.0; 4]; N];
    for (pair, four) in weights.iter_mut().enumerate() {
        let (even, odd) = (2 * pair, 2 * pair + 1);
        *four = [share(0, even), share(1, even), share(0, odd), share(1, odd)];
    }
    (weights, reaches[0].max(reaches[1]) as f32)
}

fn erfc(x: f64) -> f64 {
    let z = x.abs();
    let t = 1.0 / (1.0 + 0.5 * z);
    let polynomial = -1.265_512_23
        + t * (1.000_023_68
            + t * (0.374_091_96
                + t * (0.096_784_18
                    + t * (-0.186_288_06
                        + t * (0.278_868_07
                            + t * (-1.135_203_98
                                + t * (1.488_515_87 + t * (-0.822_152_23 + t * 0.170_872_77))))))));
    let value = t * (-z * z + polynomial).exp();
    if x >= 0.0 { value } else { 2.0 - value }
}

fn rect<Kind>(x: i32, y: i32, w: i32, h: i32) -> Rectangle<i32, Kind> {
    Rectangle::new((x, y).into(), (w, h).into())
}

/// A piece of the shadow image, and where it goes relative to the frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slice {
    pub source: Rectangle<i32, Buffer>,
    pub dest: Rectangle<i32, Logical>,
}

// Maximum baked shadow textures cached across window/card radii, scales, and
// corner modes; evicts least-recently-used entries on overflow.
const MAX_SHADOW_TEXTURES: usize = 32;

#[derive(Debug, Default)]
struct ShadowCache {
    entries: HashMap<(Cast, i32, bool), (Texture, u64)>,
    tick: u64,
}

/// The shadows of windows and cards, on the GPU.
#[derive(Debug, Default)]
pub struct Shadows {
    textures: RefCell<ShadowCache>,
}

/// The ids a shadow is drawn with, one for each piece, kept from frame to
/// frame so that only what changes is drawn again.
pub type SliceIds = [Id; 8];

impl Shadows {
    /// How far past a window's frame its shadow can reach.
    pub fn margin() -> i32 {
        Baked::measure(&ACTIVE)
            .margin
            .max(Baked::measure(&INACTIVE).margin)
    }

    fn texture(&self, renderer: &mut Renderer, cast: Cast, scale: i32) -> Option<Texture> {
        if renderer.device_lost() {
            return None;
        }
        let mut cache = self.textures.borrow_mut();
        let tick = cache.tick.wrapping_add(1);
        cache.tick = tick;
        let key = (cast, scale, renderer.simple_corners);
        if let Some((texture, used)) = cache.entries.get_mut(&key)
            && texture.on(renderer.device())
        {
            *used = tick;
            return Some(texture.clone());
        }
        let look = cast.look();
        match Baked::measure(&look).bake(renderer, &look, scale) {
            Ok(texture) => {
                cache
                    .entries
                    .retain(|_, (tex, _)| tex.on(renderer.device()));
                while cache.entries.len() >= MAX_SHADOW_TEXTURES {
                    let Some(&evict) = cache
                        .entries
                        .iter()
                        .min_by_key(|(_, (_, used))| *used)
                        .map(|(k, _)| k)
                    else {
                        break;
                    };
                    cache.entries.remove(&evict);
                }
                cache.entries.insert(key, (texture.clone(), tick));
                Some(texture)
            }
            Err(error) => {
                if !error.is_device_lost() {
                    tracing::warn!("cannot bake a shadow at scale {scale}: {error}");
                }
                None
            }
        }
    }

    /// The pieces of a shadow around a frame, as a picture of it scaled by
    /// `scale` from its top left: the frame's own size is `frame.size /
    /// scale`.
    #[expect(
        clippy::too_many_arguments,
        reason = "the frame, its look and where the shadow lands"
    )]
    pub fn elements(
        &self,
        renderer: &mut Renderer,
        ids: &SliceIds,
        cast: Cast,
        frame: Rectangle<f64, Logical>,
        scale: f64,
        output: (Point<i32, Logical>, Scale<f64>),
        alpha: f32,
    ) -> Vec<OutputElement> {
        let (origin, output_scale) = output;
        let bake = baked_scale(output_scale.x.max(output_scale.y));
        let Some(texture) = self.texture(renderer, cast, bake) else {
            return Vec::new();
        };
        let look = cast.look();
        let baked = Baked::measure(&look);
        let size = (frame.size.to_f64().downscale(scale)).to_i32_round();
        let x_axis = SliceAxis {
            far: size.w,
            from: frame.loc.x,
            span: frame.size.w,
            origin: origin.x,
            scale,
            out_scale: output_scale.x,
        };
        let y_axis = SliceAxis {
            far: size.h,
            from: frame.loc.y,
            span: frame.size.h,
            origin: origin.y,
            scale,
            out_scale: output_scale.y,
        };
        baked
            .slices(size.w, size.h)
            .into_iter()
            .zip(ids)
            .filter_map(|(slice, id)| {
                let slice = slice?;
                let left = x_axis.place(slice.dest.loc.x);
                let top = y_axis.place(slice.dest.loc.y);
                let right = x_axis.place(slice.dest.loc.x + slice.dest.size.w);
                let bottom = y_axis.place(slice.dest.loc.y + slice.dest.size.h);
                if right <= left || bottom <= top {
                    return None;
                }
                let start = Point::from((left, top));
                let end = Point::from((right, bottom));
                let mut element = Element::new(
                    *id,
                    Rectangle::new(start, (end - start).to_size()),
                    Draw::Texture(Sampled {
                        image: texture.clone(),
                        src: slice.source.to_f64().upscale(f64::from(bake)),
                        transform: Transform::Normal,
                        content: None,
                    }),
                );
                element.alpha = alpha;
                Some(element)
            })
            .collect()
    }
}

struct SliceAxis {
    far: i32,
    from: f64,
    span: f64,
    origin: i32,
    scale: f64,
    out_scale: f64,
}

impl SliceAxis {
    fn place(&self, at: i32) -> i32 {
        let start = (self.from - f64::from(self.origin)) * self.out_scale;
        let end = (self.from + self.span - f64::from(self.origin)) * self.out_scale;
        let placed = if at == 0 {
            start
        } else if at == self.far {
            end
        } else if at > self.far / 2 {
            end + f64::from(at - self.far) * self.scale * self.out_scale
        } else {
            start + f64::from(at) * self.scale * self.out_scale
        };
        placed.round() as i32
    }
}

#[cfg(test)]
mod tests;
