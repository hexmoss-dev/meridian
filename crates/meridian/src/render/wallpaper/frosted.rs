use std::{cell::RefCell, rc::Rc, time::Instant};

use meridian_vulkan::{Renderer, Texture, VulkanError};

use super::{Drawn, base_pyramid_levels, drawn_of, ensure_pyramid};
use crate::{
    outputs::Output,
    scene::{History, Id},
    user_data::ThreadBound,
};

/// Pre-encoded overview frosted wallpaper with scrim baked in, paired with
/// its linear FP16 blur texture for glass panes over the overview backdrop.
#[derive(Debug, Clone)]
pub struct FrostedWallpaper {
    pub id: Id,
    pub encoded: Texture,
    pub linear: Texture,
    pub history: Rc<History>,
}

#[derive(Debug)]
pub(super) struct CachedFrosted {
    pub(super) scrim: [u32; 4],
    pub(super) frosted: FrostedWallpaper,
}

pub(super) fn has_matching_frosted(drawn: &Drawn, renderer: &Renderer, scrim: [f32; 4]) -> bool {
    let key = scrim.map(f32::to_bits);
    let device = renderer.device();
    drawn.backing.as_ref().is_some_and(|(_, cached)| {
        cached.as_ref().is_some_and(|e| {
            e.scrim == key && e.frosted.encoded.on(device) && e.frosted.linear.on(device)
        })
    })
}

pub(super) fn has_live_pyramid(drawn: &Drawn, renderer: &Renderer) -> bool {
    drawn
        .pyramid
        .as_ref()
        .is_some_and(|py| py.chain.blurred().on(renderer.device()))
}

pub(super) fn bake_frosted(
    renderer: &mut Renderer,
    drawn: &mut Drawn,
    scrim: [f32; 4],
) -> Result<Option<CachedFrosted>, VulkanError> {
    let Some(py) = ensure_pyramid(renderer, drawn, base_pyramid_levels())? else {
        return Ok(None);
    };
    let (blurred, _) = py.get_or_upsample(
        renderer,
        super::super::glass::WALLPAPER_FROST,
        1.0,
        Instant::now(),
    )?;
    let (encoded, linear) = super::super::glass::frosted_from_texture(renderer, &blurred, scrim)?;
    Ok(Some(CachedFrosted {
        scrim: scrim.map(f32::to_bits),
        frosted: FrostedWallpaper {
            id: Id::new(),
            encoded,
            linear,
            history: Rc::new(History::default()),
        },
    }))
}

/// Whether `output` needs an idle frosted-wallpaper step under `frost`.
pub fn needs_frosted(renderer: &Renderer, output: &Output, frost: Option<[f32; 4]>) -> bool {
    let Some(drawn) = output.user_data().get::<ThreadBound<RefCell<Drawn>>>() else {
        return false;
    };
    let drawn = drawn.borrow();
    let Some(scrim) = frost else {
        return drawn.backing.as_ref().is_some_and(|(_, c)| c.is_some()) || drawn.pyramid.is_some();
    };
    let painted = drawn
        .now
        .as_ref()
        .is_some_and(|(_, _, t)| t.on(renderer.device()));
    painted
        && (!has_matching_frosted(&drawn, renderer, scrim) || !has_live_pyramid(&drawn, renderer))
}

/// Drops any cached blurred overview wallpaper and linear wallpaper blur
/// pyramid for `output`.
pub fn clear_frosted(output: &Output) {
    let mut drawn = drawn_of(output).borrow_mut();
    if let Some((_, blurred)) = &mut drawn.backing {
        *blurred = None;
    }
    drawn.pyramid = None;
}

/// Precomputes the blurred overview wallpaper (with `frost` scrim baked in)
/// and linear wallpaper blur pyramid for `output` when `frost` is `Some` and
/// its wallpaper is already painted on `renderer`'s device, or clears any
/// cached blur when `frost` is `None`. Returns whether GPU work was recorded.
///
/// # Errors
/// When the GPU refuses to blur the wallpaper.
pub fn warm_frosted(
    renderer: &mut Renderer,
    output: &Output,
    frost: Option<[f32; 4]>,
) -> Result<bool, VulkanError> {
    let Some(scrim) = frost else {
        clear_frosted(output);
        return Ok(false);
    };
    let mut drawn = drawn_of(output).borrow_mut();
    if !drawn
        .now
        .as_ref()
        .is_some_and(|(_, _, t)| t.on(renderer.device()))
    {
        return Ok(false);
    }
    let has_frosted = has_matching_frosted(&drawn, renderer, scrim);
    if has_frosted && has_live_pyramid(&drawn, renderer) {
        return Ok(false);
    }
    let cached = if has_frosted {
        ensure_pyramid(renderer, &mut drawn, base_pyramid_levels())?;
        None
    } else {
        bake_frosted(renderer, &mut drawn, scrim)?
    };
    if let Some(entry) = cached {
        drawn.backing.get_or_insert_with(|| (Vec::new(), None)).1 = Some(entry);
    }
    Ok(true)
}
