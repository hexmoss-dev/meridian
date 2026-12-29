use std::rc::Rc;

use drm_fourcc::DrmFourcc;
use meridian_vulkan::{Renderer, Texture, VulkanError};

use crate::{
    OutputElement,
    geometry::{Buffer, Physical, Rectangle, Size, Transform},
    gpu::{
        self,
        programs::{
            filtered, filtered_light, gaussian, gaussian_first, halved, halved_first, symbolic,
        },
    },
    rounded::faded,
    scene::{self, Draw, Element, History, Id, Input, Sampled},
};

use super::{Drawn, Look, sampled, sampled_area};

pub(super) const MAX_DEVIATION: f64 = 8.0;

// Caps blur downsampling levels so `1_i32 << halvings` and blur pyramid
// dimensions stay bounded under scaled deviations.
const MAX_HALVINGS: u32 = 10;

// Largest physical blur deviation handled by the pyramid without exceeding
// `MAX_DEVIATION` texels at `MAX_HALVINGS`.
pub(in crate::canvas) const MAX_BLUR_DEVIATION: f64 =
    MAX_DEVIATION * (1_u32 << MAX_HALVINGS) as f64;

/// Deviations past which a blur leaves less than a byte of alpha.
pub(super) const REACH: f64 = 4.0;

#[derive(Debug)]
pub(super) struct Passes {
    pub(super) look: Look,
    pub(super) size: Size<i32, Physical>,
    pub(super) simple_corners: bool,
    pub(super) cut: Option<Texture>,
    pub(super) blur: Option<Blur>,
    pub(super) shadows: Vec<Option<Blur>>,
    pub(super) history: Rc<History>,
}

#[derive(Debug)]
pub(super) struct Blur {
    halves: Vec<Texture>,
    across: Texture,
    pub(super) done: Texture,
}

impl Blur {
    fn bytes(&self) -> u64 {
        self.halves
            .iter()
            .map(Texture::bytes)
            .fold(0u64, u64::saturating_add)
            .saturating_add(self.across.bytes())
            .saturating_add(self.done.bytes())
    }

    fn new(
        renderer: &mut Renderer,
        size: Size<i32, Physical>,
        halvings: u32,
    ) -> Result<Self, VulkanError> {
        let sized = |level: u32| Size::from((size.w >> level, size.h >> level));
        let halves = (1..=halvings)
            .map(|level| light(renderer, sized(level)))
            .collect::<Result<_, _>>()?;
        Ok(Self {
            halves,
            across: light(renderer, sized(halvings))?,
            done: light(renderer, sized(halvings))?,
        })
    }

    fn run(
        &self,
        renderer: &mut Renderer,
        picture: &Texture,
        deviation: (f64, f64),
    ) -> Result<(), VulkanError> {
        let halvings = self.halves.len() as u32;
        let mut from = picture;
        for (index, half) in self.halves.iter().enumerate() {
            if index == 0 {
                scene::pass(renderer, &halved_first::SHADER, &(), Some(from), half)?;
            } else {
                scene::pass(renderer, &halved::SHADER, &(), Some(from), half)?;
            }
            from = half;
        }
        let (width, height) = from.size();
        let texel = [1.0 / width as f32, 1.0 / height as f32];
        // A deviation of nothing is a pass that takes each texel as it is.
        let across = left(clamped_deviation(deviation.0), halvings).max(1e-3) as f32;
        let down = left(clamped_deviation(deviation.1), halvings).max(1e-3) as f32;
        if halvings == 0 {
            let params = crate::glass::chain::gaussian_params(texel, [1.0, 0.0], across, false);
            scene::pass(
                renderer,
                &gaussian_first::SHADER,
                &params,
                Some(from),
                &self.across,
            )?;
        } else {
            let params = crate::glass::chain::gaussian_params(texel, [1.0, 0.0], across, true);
            scene::pass(
                renderer,
                &gaussian::SHADER,
                &params,
                Some(from),
                &self.across,
            )?;
        }
        let down_params = crate::glass::chain::gaussian_params(texel, [0.0, 1.0], down, true);
        scene::pass(
            renderer,
            &gaussian::SHADER,
            &down_params,
            Some(&self.across),
            &self.done,
        )?;
        Ok(())
    }
}

impl Passes {
    pub(super) fn bytes(&self) -> u64 {
        let cut = self.cut.as_ref().map_or(0, Texture::bytes);
        let blur = self.blur.as_ref().map_or(0, Blur::bytes);
        let shadows = self
            .shadows
            .iter()
            .flatten()
            .map(Blur::bytes)
            .fold(0u64, u64::saturating_add);
        cut.saturating_add(blur).saturating_add(shadows)
    }

    pub(super) fn new(
        renderer: &mut Renderer,
        look: &Look,
        size: Size<i32, Physical>,
    ) -> Result<Self, VulkanError> {
        // The clip is cut before the picture is blurred or casts shadows;
        // alone, it cuts the picture as it is drawn.
        let cut = (look.clip.is_some()
            && (look.blurred() || look.colored() || !look.shadows.is_empty()))
        .then(|| gpu::texture(renderer, "group cut", (size.w, size.h)))
        .transpose()?;
        let blur = look
            .blurred()
            .then(|| Blur::new(renderer, size, halvings_of(look.blur)))
            .transpose()?;
        let shadows = look
            .shadows
            .iter()
            .map(|shadow| {
                let deviation = shadow.through(look.blur);
                (deviation.0 > 0.0 || deviation.1 > 0.0)
                    .then(|| Blur::new(renderer, size, halvings_of(deviation)))
                    .transpose()
            })
            .collect::<Result<_, _>>()?;
        Ok(Self {
            look: look.passes(),
            size,
            simple_corners: renderer.simple_corners,
            cut,
            blur,
            shadows,
            history: Rc::new(History::default()),
        })
    }

    pub(super) fn run(
        &mut self,
        renderer: &mut Renderer,
        picture: &Texture,
        area: Rectangle<i32, Physical>,
    ) -> Result<(), VulkanError> {
        let source = match (&self.cut, self.look.clip) {
            (Some(cut), Some((shape, radii))) => {
                let shape = Rectangle::new(
                    (
                        shape.loc.x - f64::from(area.loc.x),
                        shape.loc.y - f64::from(area.loc.y),
                    )
                        .into(),
                    shape.size,
                );
                let whole = Rectangle::from_size(area.size);
                let (width, height) = picture.size();
                let cutting = Element::new(
                    Id::new(),
                    whole,
                    faded(
                        Sampled {
                            image: picture.clone(),
                            src: Rectangle::from_size((f64::from(width), f64::from(height)).into()),
                            transform: Transform::Normal,
                            content: None,
                        },
                        whole,
                        Some((shape, radii)),
                        self.look.fade,
                        None,
                    ),
                );
                scene::record_into(
                    renderer,
                    cut,
                    vec![cutting],
                    area.size,
                    Transform::Normal,
                    [0.0; 4],
                )?;
                cut
            }
            _ => picture,
        };
        if let Some(blur) = &self.blur {
            blur.run(renderer, source, self.look.blur)?;
        }
        for (shadow, blur) in self.look.shadows.iter().zip(&self.shadows) {
            if let Some(blur) = blur {
                blur.run(renderer, source, shadow.through(self.look.blur))?;
            }
        }
        self.history
            .changed(vec![Rectangle::from_size(Size::<i32, Buffer>::from((
                area.size.w,
                area.size.h,
            )))]);
        Ok(())
    }
}

pub(super) fn clamped_deviation(deviation: f64) -> f64 {
    if deviation.is_nan() || deviation <= 0.0 {
        0.0
    } else {
        deviation.min(MAX_BLUR_DEVIATION)
    }
}

pub(super) fn halvings(deviation: f64) -> u32 {
    let deviation = clamped_deviation(deviation);
    let mut halvings = 0;
    while halvings < MAX_HALVINGS && deviation / f64::from(1_u32 << halvings) > MAX_DEVIATION {
        halvings += 1;
    }
    halvings
}

pub(super) fn left(deviation: f64, halvings: u32) -> f64 {
    let texel = f64::from(1_u32 << halvings.min(MAX_HALVINGS));
    let halved = (texel * texel - 1.0) / 12.0;
    let doubled = if halvings > 0 {
        texel * texel / 6.0
    } else {
        0.0
    };
    ((deviation * deviation - halved - doubled).max(0.0)).sqrt() / texel
}

fn light(renderer: &mut Renderer, size: Size<i32, Physical>) -> Result<Texture, VulkanError> {
    // Half floats: light needs more than a byte to keep dark tones apart,
    // and a soft shadow's alpha bands in eight bits.
    gpu::texture_of(
        renderer,
        "group blur",
        DrmFourcc::Abgr16161616f,
        (size.w, size.h),
    )
}

fn halvings_of((across, down): (f64, f64)) -> u32 {
    halvings(across.max(down))
}

pub(super) fn picture(
    id: Id,
    passes: Option<&Passes>,
    drawn: &Drawn,
    look: &Look,
    area: Rectangle<i32, Physical>,
) -> OutputElement {
    let colors = |light: bool, sampled: Sampled<Texture>| {
        let input = Input::Texture(sampled);
        if light {
            Draw::effect(
                &filtered_light::SHADER,
                &filtered::Params {
                    brightness: look.brightness,
                    saturation: look.saturation,
                },
                input,
            )
        } else {
            Draw::effect(
                &filtered::SHADER,
                &filtered::Params {
                    brightness: look.brightness,
                    saturation: look.saturation,
                },
                input,
            )
        }
    };
    let draw = match passes {
        Some(Passes {
            blur: Some(blur),
            history,
            ..
        }) => colors(true, sampled(&blur.done, history, (0.0, 0.0))),
        Some(Passes {
            cut: Some(cut),
            history,
            ..
        }) => {
            let sampled = sampled(cut, history, (0.0, 0.0));
            if look.colored() {
                colors(false, sampled)
            } else {
                Draw::Texture(sampled)
            }
        }
        _ => {
            let sampled = sampled_area(&drawn.texture, &drawn.history, area.size, (0.0, 0.0));
            match look.clip {
                _ if look.colored() => colors(false, sampled),
                Some(clip) => faded(sampled, area, Some(clip), look.fade, None),
                None => Draw::Texture(sampled),
            }
        }
    };
    Element::new(id, area, draw)
}

pub(super) fn shadows(
    ids: &[Id],
    passes: &Passes,
    drawn: &Drawn,
    look: &Look,
    area: Rectangle<i32, Physical>,
) -> Vec<OutputElement> {
    look.shadows
        .iter()
        .zip(&passes.shadows)
        .zip(ids)
        .map(|((shadow, blur), id)| {
            let (texture, history) = match (blur, &passes.cut) {
                (Some(blur), _) => (&blur.done, &passes.history),
                (None, Some(cut)) => (cut, &passes.history),
                (None, None) => (&drawn.texture, &drawn.history),
            };
            // Moved by whole pixels where it is drawn, and by what is
            // left of a pixel within the texture, which is clear at its
            // edges.
            let whole = (shadow.offset.0.floor(), shadow.offset.1.floor());
            let texel = f64::from(area.size.w) / f64::from(texture.size().0);
            let shift = (
                (shadow.offset.0 - whole.0) / texel,
                (shadow.offset.1 - whole.1) / texel,
            );
            let geometry = Rectangle::new(
                (area.loc.x + whole.0 as i32, area.loc.y + whole.1 as i32).into(),
                area.size,
            );
            Element::new(
                *id,
                geometry,
                Draw::effect(
                    &symbolic::SHADER,
                    &symbolic::Params {
                        color: shadow.color,
                    },
                    Input::Texture(sampled(texture, history, shift)),
                ),
            )
        })
        .collect()
}
