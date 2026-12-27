//! The wallpaper, painted on the GPU once for each output's size and place
//! and drawn from there until any of it changes.

use std::{
    cell::RefCell,
    collections::VecDeque,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use meridian_kms::drm::buffer::DrmFourcc;
use meridian_renderer::glass::chain::Chain;
use meridian_vulkan::{Renderer, Texture, VulkanError};

use super::{OutputElement, whole};
use crate::{
    geometry::{Buffer, Logical, Physical, Rectangle, Size, Transform},
    outputs::Output,
    renderer::{
        self,
        programs::{wallpaper_colors, wallpaper_picture},
    },
    scene::{self, Draw, Element, History, Id, Input, Sampled},
    settings::{Placement, Shading, Wallpaper},
    user_data::ThreadBound,
    wallpaper::Picture,
};

/// The picture last put on the GPU, and where it is there: kept only while
/// outputs are painted from it, as large as it is, which for a picture of
/// 8K is more than a hundred MiB of graphics memory.
#[derive(Debug, Default)]
pub struct Uploaded(RefCell<Option<(Arc<Picture>, Texture)>>);

impl Uploaded {
    pub fn clear(&self) {
        self.0.borrow_mut().take();
    }

    #[cfg(test)]
    pub(crate) fn has_texture(&self) -> bool {
        self.0.borrow().is_some()
    }

    fn texture(
        &self,
        renderer: &mut Renderer,
        picture: &Arc<Picture>,
    ) -> Result<Option<Texture>, VulkanError> {
        if let Some((uploaded, texture)) = &*self.0.borrow()
            && Arc::ptr_eq(uploaded, picture)
            && texture.on(renderer.device())
        {
            return Ok(Some(texture.clone()));
        }
        let staged = picture
            .staged()
            .filter(|staged| staged.on(renderer.device()))
            .map(|staged| renderer.import_staged(staged, false))
            .and_then(|imported| {
                imported
                    .inspect_err(|error| {
                        if !error.is_device_lost() {
                            tracing::warn!("the wallpaper staged is not taken: {error}");
                        }
                    })
                    .ok()
            });
        let texture = if let Some(texture) = staged {
            texture
        } else {
            let imported = picture.with_pixels(|pixels| {
                if pixels.is_empty() {
                    return Ok(None);
                }
                renderer
                    .import_memory(
                        pixels,
                        DrmFourcc::Abgr8888 as u32,
                        picture.size(),
                        picture.size().0 as usize * 4,
                        false,
                    )
                    .map(Some)
            })?;
            let Some(texture) = imported else {
                return Ok(None);
            };
            texture
        };
        *self.0.borrow_mut() = Some((picture.clone(), texture.clone()));
        Ok(Some(texture))
    }
}

#[derive(Debug)]
struct Painted {
    wallpaper: Wallpaper,
    picture: Option<Arc<Picture>>,
    area: Rectangle<i32, Logical>,
    bounds: Rectangle<i32, Logical>,
    size: Size<i32, Physical>,
}

impl PartialEq for Painted {
    fn eq(&self, other: &Self) -> bool {
        let same_picture = match (&self.picture, &other.picture) {
            (Some(one), Some(other)) => Arc::ptr_eq(one, other),
            (one, other) => one.is_none() && other.is_none(),
        };
        same_picture
            && self.wallpaper.draws_as(&other.wallpaper)
            && self.area == other.area
            && self.bounds == other.bounds
            && self.size == other.size
    }
}

// Caps cached 1-tap pre-upsampled wallpaper textures per output across active
// frost/clarity tiers and quantized Overview zoom steps.
const MAX_UPSAMPLED_ENTRIES: usize = 2;
// Quantizes spread into 0.05 increments so continuous Overview zoom reuses
// cached upsampled textures instead of allocating a unique texture per frame.
const SPREAD_STEPS: f32 = 20.0;
// Idle TTL before pruning cached upsampled wallpaper textures and scratch levels.
const UPSAMPLED_TTL: Duration = Duration::from_secs(30);

type UpsampleKey = (u32, u32, u32);

#[derive(Debug)]
struct CachedUpsample {
    key: UpsampleKey,
    texture: Texture,
    history: Rc<History>,
    last_used: Instant,
}

#[derive(Debug)]
struct WallpaperPyramid {
    id: Id,
    chain: Chain,
    history: Rc<History>,
    upsampled: VecDeque<CachedUpsample>,
    scratch: Vec<Option<Texture>>,
    scratch_used: Option<Instant>,
}

fn quantize_spread_step(spread: f32) -> u32 {
    (spread.clamp(0.05, 1.0) * SPREAD_STEPS).round().max(1.0) as u32
}

fn upsample_stop_level(halvings: u32) -> u32 {
    if halvings >= 4 { 2 } else { 1 }
}

impl WallpaperPyramid {
    fn produce_blur(
        &mut self,
        renderer: &mut Renderer,
        (halvings, q_spread, stop_level): (u32, f32, u32),
        dst: &mut Option<Texture>,
    ) -> Result<Texture, VulkanError> {
        if halvings == 0 {
            self.chain
                .blur_half_gaussian_into(renderer, q_spread, dst, &mut self.scratch)
        } else {
            self.chain.upsample_into(
                renderer,
                halvings,
                q_spread,
                stop_level,
                dst,
                &mut self.scratch,
            )
        }
    }

    fn reuse_in_place(
        &mut self,
        renderer: &mut Renderer,
        pos: usize,
        (halvings, q_spread, key): (u32, f32, UpsampleKey),
        now: Instant,
    ) -> Result<(Texture, Rc<History>), VulkanError> {
        let Some(mut entry) = self.upsampled.remove(pos) else {
            return Err(VulkanError::Misuse("invalid upsample slot index"));
        };
        let mut dst = Some(entry.texture);
        let texture = self.produce_blur(renderer, (halvings, q_spread, key.2), &mut dst)?;
        self.scratch_used = Some(now);
        let (w, h) = texture.size();
        entry.history.changed(vec![Rectangle::from_size(
            (w.cast_signed(), h.cast_signed()).into(),
        )]);
        entry.key = key;
        entry.texture = texture.clone();
        entry.last_used = now;
        let history = Rc::clone(&entry.history);
        self.upsampled.push_back(entry);
        Ok((texture, history))
    }

    fn hit_upsampled(
        &mut self,
        renderer: &Renderer,
        key: UpsampleKey,
        now: Instant,
    ) -> Option<(Texture, Rc<History>)> {
        let pos = self
            .upsampled
            .iter()
            .position(|entry| entry.key == key && entry.texture.on(renderer.device()))?;
        let mut entry = self.upsampled.remove(pos)?;
        entry.last_used = now;
        let out = (entry.texture.clone(), Rc::clone(&entry.history));
        self.upsampled.push_back(entry);
        Some(out)
    }

    fn insert_upsampled(
        &mut self,
        renderer: &mut Renderer,
        (halvings, q_spread, key): (u32, f32, UpsampleKey),
        now: Instant,
    ) -> Result<(Texture, Rc<History>), VulkanError> {
        let stop_level = key.2;
        if self.upsampled.len() >= MAX_UPSAMPLED_ENTRIES {
            let Some(evict) = self
                .upsampled
                .iter()
                .position(|entry| entry.last_used < now)
            else {
                let texture =
                    self.produce_blur(renderer, (halvings, q_spread, stop_level), &mut None)?;
                self.scratch_used = Some(now);
                return Ok((texture, Rc::new(History::default())));
            };
            self.upsampled.remove(evict);
        }
        let mut dst = None;
        let texture = self.produce_blur(renderer, (halvings, q_spread, stop_level), &mut dst)?;
        self.scratch_used = Some(now);
        let history = Rc::new(History::default());
        self.upsampled.push_back(CachedUpsample {
            key,
            texture: texture.clone(),
            history: Rc::clone(&history),
            last_used: now,
        });
        Ok((texture, history))
    }

    fn get_or_upsample(
        &mut self,
        renderer: &mut Renderer,
        halvings: u32,
        spread: f32,
        now: Instant,
    ) -> Result<(Texture, Rc<History>), VulkanError> {
        let halvings = halvings.clamp(1, 16);
        let stop_level = upsample_stop_level(halvings);
        let spread_bin = quantize_spread_step(spread);
        let key = (halvings, spread_bin, stop_level);
        if let Some(hit) = self.hit_upsampled(renderer, key, now) {
            return Ok(hit);
        }
        if halvings > self.chain.levels() {
            self.chain.extend_levels(renderer, halvings, true)?;
        }
        let q_spread = spread_bin as f32 / SPREAD_STEPS;
        if halvings <= stop_level {
            let texture = self.chain.upsample_into(
                renderer,
                halvings,
                q_spread,
                stop_level,
                &mut None,
                &mut self.scratch,
            )?;
            return Ok((texture, Rc::clone(&self.history)));
        }
        let wanted = self.chain.upsample_size(stop_level);
        if let Some(pos) = self.upsampled.iter().position(|entry| {
            entry.last_used < now
                && Some(entry.texture.size()) == wanted
                && entry.texture.on(renderer.device())
        }) {
            return self.reuse_in_place(renderer, pos, (halvings, q_spread, key), now);
        }
        self.insert_upsampled(renderer, (halvings, q_spread, key), now)
    }

    fn get_or_half_gaussian(
        &mut self,
        renderer: &mut Renderer,
        spread: f32,
        now: Instant,
    ) -> Result<(Texture, Rc<History>), VulkanError> {
        let sigma_bin = (spread.clamp(4.0, 12.0) * SPREAD_STEPS).round() as u32;
        let key = (0, sigma_bin, 1);
        if let Some(hit) = self.hit_upsampled(renderer, key, now) {
            return Ok(hit);
        }
        let q_sigma = sigma_bin as f32 / SPREAD_STEPS;
        let wanted = self.chain.upsample_size(1);
        if let Some(pos) = self.upsampled.iter().position(|entry| {
            entry.last_used < now
                && Some(entry.texture.size()) == wanted
                && entry.texture.on(renderer.device())
        }) {
            return self.reuse_in_place(renderer, pos, (0, q_sigma, key), now);
        }
        self.insert_upsampled(renderer, (0, q_sigma, key), now)
    }
}

/// Metadata for an output's currently painted static wallpaper.
#[derive(Debug, Clone)]
pub struct PaintedInfo {
    pub desktop: Id,
    pub cards: Vec<Id>,
    pub texture: Texture,
    pub fading: bool,
}

/// Pre-upsampled 1-tap linear blur texture and sharp source from an output's
/// cached wallpaper pyramid.
#[derive(Debug, Clone)]
pub struct BlurredWallpaper {
    pub id: Id,
    pub sharp: Texture,
    pub blur: Texture,
    pub history: Rc<History>,
}

#[derive(Debug, Default)]
struct Drawn {
    now: Option<(Painted, Id, Texture)>,
    before: Option<(Id, Texture)>,
    backing: Option<Kept>,
    pyramid: Option<WallpaperPyramid>,
}

type Kept = (Vec<Id>, Option<(Id, Texture)>);

/// An output's wallpaper as the overview shows it.
pub struct Backing {
    /// For the wallpaper in each card, new whenever it is painted again.
    pub cards: Vec<Id>,
    pub texture: Texture,
    /// Blurred, for behind the cards, when asked for.
    pub frosted: Option<(Id, Texture)>,
}

fn refresh(
    renderer: &mut Renderer,
    uploaded: &Uploaded,
    drawn: &mut Drawn,
    painted: Painted,
) -> Result<(), VulkanError> {
    if drawn
        .now
        .as_ref()
        .is_none_or(|(now, _, texture)| *now != painted || !texture.on(renderer.device()))
    {
        let Some(texture) = paint(renderer, uploaded, &painted)? else {
            return Ok(());
        };
        // A new id, for the whole output to be drawn again.
        let before = drawn.now.replace((painted, Id::new(), texture));
        drawn.before = before
            .filter(|(_, _, texture)| texture.on(renderer.device()))
            .map(|(_, id, texture)| (id, texture));
        drawn.backing = None;
        drawn.pyramid = None;
    } else {
        uploaded.clear();
    }
    Ok(())
}

/// Whether `output` already holds a painted wallpaper matching `wallpaper`,
/// `picture`, and `bounds` on `device`.
pub fn is_painted(
    output: &Output,
    device: &Arc<meridian_vulkan::Device>,
    wallpaper: &Wallpaper,
    picture: &Arc<Picture>,
    bounds: Rectangle<i32, Logical>,
) -> bool {
    let Some(wanted) = painted(output, wallpaper, Some(picture), bounds) else {
        return true;
    };
    output
        .user_data()
        .get::<ThreadBound<RefCell<Drawn>>>()
        .is_some_and(|cell| {
            cell.borrow()
                .now
                .as_ref()
                .is_some_and(|(now, _, texture)| *now == wanted && texture.on(device))
        })
}

fn painted(
    output: &Output,
    wallpaper: &Wallpaper,
    picture: Option<&Arc<Picture>>,
    bounds: Rectangle<i32, Logical>,
) -> Option<Painted> {
    Some(Painted {
        wallpaper: wallpaper.clone(),
        picture: picture.cloned(),
        area: crate::shell::output_area(output),
        bounds,
        // The canvas is laid out as the output shows it, turned or not.
        size: output
            .current_transform()
            .transform_size(output.current_mode()?.size),
    })
}

fn drawn_of(output: &Output) -> &RefCell<Drawn> {
    output
        .user_data()
        .get_or_insert(|| ThreadBound::new(RefCell::<Drawn>::default()))
}

/// Drops all cached wallpaper textures painted for `output`.
pub fn forget(output: &Output) {
    if let Some(drawn) = output.user_data().get::<ThreadBound<RefCell<Drawn>>>() {
        *drawn.borrow_mut() = Drawn::default();
    }
}

fn base_pyramid_levels() -> u32 {
    super::glass::WALLPAPER_FROST
}

fn ensure_pyramid<'a>(
    renderer: &mut Renderer,
    drawn: &'a mut Drawn,
    min_levels: u32,
) -> Result<Option<&'a mut WallpaperPyramid>, VulkanError> {
    let Some((painted, _, texture)) = drawn
        .now
        .as_ref()
        .filter(|(_, _, texture)| texture.on(renderer.device()))
    else {
        return Ok(None);
    };
    let size = painted.size;
    let levels = min_levels.max(base_pyramid_levels()).clamp(1, 16);
    let reusable = drawn
        .pyramid
        .as_ref()
        .is_some_and(|py| py.chain.blurred().on(renderer.device()));
    if !reusable {
        let mut chain = Chain::pyramid(renderer, size, levels)?;
        chain.blur(renderer, texture, &[Rectangle::from_size(size)])?;
        drawn.pyramid = Some(WallpaperPyramid {
            id: Id::new(),
            chain,
            history: Rc::new(History::default()),
            upsampled: VecDeque::new(),
            scratch: Vec::new(),
            scratch_used: None,
        });
    } else if let Some(py) = drawn.pyramid.as_mut()
        && levels > py.chain.levels()
    {
        py.chain.extend_levels(renderer, levels, true)?;
    }
    Ok(drawn.pyramid.as_mut())
}

/// Whether `output` needs an idle frosted-wallpaper step under `frost`.
pub fn needs_frosted(renderer: &Renderer, output: &Output, frost: bool) -> bool {
    let Some(drawn) = output.user_data().get::<ThreadBound<RefCell<Drawn>>>() else {
        return false;
    };
    let drawn = drawn.borrow();
    let has_frosted = drawn
        .backing
        .as_ref()
        .is_some_and(|(_, blurred)| blurred.is_some());
    let has_pyramid = drawn
        .pyramid
        .as_ref()
        .is_some_and(|py| py.chain.blurred().on(renderer.device()));
    if !frost {
        return has_frosted || drawn.pyramid.is_some();
    }
    let painted = drawn
        .now
        .as_ref()
        .is_some_and(|(_, _, texture)| texture.on(renderer.device()));
    painted && (!has_frosted || !has_pyramid)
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

/// Precomputes the blurred overview wallpaper and linear wallpaper blur
/// pyramid for `output` when `frost` is on and its wallpaper is already
/// painted on `renderer`'s device, or clears any cached blur when `frost` is
/// off. Returns whether a blur pass was recorded.
///
/// # Errors
/// When the GPU refuses to blur the wallpaper.
pub fn warm_frosted(
    renderer: &mut Renderer,
    output: &Output,
    frost: bool,
) -> Result<bool, VulkanError> {
    if !frost {
        clear_frosted(output);
        return Ok(false);
    }
    let mut drawn = drawn_of(output).borrow_mut();
    if !drawn
        .now
        .as_ref()
        .is_some_and(|(_, _, texture)| texture.on(renderer.device()))
    {
        return Ok(false);
    }
    let has_frosted = drawn
        .backing
        .as_ref()
        .is_some_and(|(_, blurred)| blurred.is_some());
    let has_pyramid = drawn
        .pyramid
        .as_ref()
        .is_some_and(|py| py.chain.blurred().on(renderer.device()));
    if has_frosted && has_pyramid {
        return Ok(false);
    }
    let Some(py) = ensure_pyramid(renderer, &mut drawn, base_pyramid_levels())? else {
        return Ok(false);
    };
    let encoded = if has_frosted {
        None
    } else {
        let (blurred, _) =
            py.get_or_upsample(renderer, super::glass::WALLPAPER_FROST, 1.0, Instant::now())?;
        Some(super::glass::frosted_from_texture(renderer, &blurred)?)
    };
    if let Some(encoded) = encoded {
        let (_, blurred) = drawn.backing.get_or_insert_with(|| (Vec::new(), None));
        *blurred = Some((Id::new(), encoded));
    }
    Ok(true)
}

/// Metadata for `output`'s currently painted wallpaper on `renderer`'s device.
pub fn painted_info(renderer: &Renderer, output: &Output) -> Option<PaintedInfo> {
    let drawn = output.user_data().get::<ThreadBound<RefCell<Drawn>>>()?;
    let drawn = drawn.borrow();
    let (_, desktop, texture) = drawn
        .now
        .as_ref()
        .filter(|(_, _, texture)| texture.on(renderer.device()))?;
    let cards = drawn
        .backing
        .as_ref()
        .map(|(ids, _)| ids.clone())
        .unwrap_or_default();
    Some(PaintedInfo {
        desktop: *desktop,
        cards,
        texture: texture.clone(),
        fading: drawn.before.is_some(),
    })
}

/// When the next idle cached wallpaper upsample or scratch texture expires for
/// `output`.
pub fn kept_until(output: &Output) -> Option<Instant> {
    let drawn = output.user_data().get::<ThreadBound<RefCell<Drawn>>>()?;
    let drawn = drawn.borrow();
    let py = drawn.pyramid.as_ref()?;
    py.upsampled
        .iter()
        .map(|entry| entry.last_used + UPSAMPLED_TTL)
        .chain(py.scratch_used.map(|used| used + UPSAMPLED_TTL))
        .min()
}

/// Drops cached wallpaper upsample and scratch textures unused for at least
/// `UPSAMPLED_TTL` while keeping the base downsample pyramid.
pub fn let_go_of_kept(output: &Output, now: Instant) {
    let Some(cell) = output.user_data().get::<ThreadBound<RefCell<Drawn>>>() else {
        return;
    };
    let mut drawn = cell.borrow_mut();
    let Some(py) = drawn.pyramid.as_mut() else {
        return;
    };
    py.upsampled
        .retain(|entry| now.saturating_duration_since(entry.last_used) < UPSAMPLED_TTL);
    if py
        .scratch_used
        .is_some_and(|used| now.saturating_duration_since(used) >= UPSAMPLED_TTL)
    {
        py.scratch.clear();
        py.scratch_used = None;
    }
}

/// Drops all cached wallpaper upsample and scratch textures at once.
pub fn let_go_of_all_kept(output: &Output) {
    let Some(cell) = output.user_data().get::<ThreadBound<RefCell<Drawn>>>() else {
        return;
    };
    let mut drawn = cell.borrow_mut();
    if let Some(py) = drawn.pyramid.as_mut() {
        py.upsampled.clear();
        py.scratch.clear();
        py.scratch_used = None;
    }
}

/// Lazily builds or extends `output`'s cached linear FP16 wallpaper pyramid
/// and returns a 1-tap pre-upsampled texture for `(halvings, spread)` from its
/// bounded LRU cache. Returns `Ok(None)` while a wallpaper crossfade is active
/// or when no wallpaper is painted on `renderer`'s device.
///
/// # Errors
/// When the GPU refuses to allocate or blur the pyramid.
pub fn sample_blur(
    renderer: &mut Renderer,
    output: &Output,
    (halvings, spread): (u32, f32),
    now: Instant,
) -> Result<Option<BlurredWallpaper>, VulkanError> {
    let half_gaussian = meridian_renderer::glass::is_half_gaussian(halvings, spread);
    if halvings == 0 && !half_gaussian {
        return Ok(None);
    }
    let Some(cell) = output.user_data().get::<ThreadBound<RefCell<Drawn>>>() else {
        return Ok(None);
    };
    let mut drawn = cell.borrow_mut();
    if drawn.before.is_some() {
        return Ok(None);
    }
    let Some(sharp) = drawn
        .now
        .as_ref()
        .filter(|(_, _, texture)| texture.on(renderer.device()))
        .map(|(_, _, texture)| texture.clone())
    else {
        return Ok(None);
    };
    let Some(py) = ensure_pyramid(renderer, &mut drawn, halvings.max(1))? else {
        return Ok(None);
    };
    let (blur, history) = if half_gaussian {
        py.get_or_half_gaussian(renderer, spread, now)?
    } else {
        py.get_or_upsample(renderer, halvings, spread, now)?
    };
    Ok(Some(BlurredWallpaper {
        id: py.id,
        sharp,
        blur,
        history,
    }))
}

#[cfg(test)]
pub(crate) fn has_pyramid(output: &Output) -> bool {
    output
        .user_data()
        .get::<ThreadBound<RefCell<Drawn>>>()
        .is_some_and(|drawn| drawn.borrow().pyramid.is_some())
}

#[cfg(test)]
pub(crate) fn upsampled_cache_len(output: &Output) -> usize {
    output
        .user_data()
        .get::<ThreadBound<RefCell<Drawn>>>()
        .map_or(0, |drawn| {
            drawn
                .borrow()
                .pyramid
                .as_ref()
                .map_or(0, |py| py.upsampled.len())
        })
}

/// An output's wallpaper as painted for its size and place in a layout
/// spanning `bounds`, and over it, while `fading` is some, the wallpaper as it
/// was that much.
pub fn elements(
    renderer: &mut Renderer,
    uploaded: &Uploaded,
    output: &Output,
    wallpaper: &Wallpaper,
    picture: Option<&Arc<Picture>>,
    bounds: Rectangle<i32, Logical>,
    fading: Option<f32>,
) -> Result<Vec<OutputElement>, VulkanError> {
    let Some(painted) = painted(output, wallpaper, picture, bounds) else {
        return Ok(Vec::new());
    };
    let geometry = Rectangle::from_size(painted.size);
    let mut drawn = drawn_of(output).borrow_mut();
    refresh(renderer, uploaded, &mut drawn, painted)?;
    if fading.is_none() {
        drawn.before = None;
    }
    let element = |id: Id, texture: &Texture, alpha: Option<f32>| {
        let mut element = Element::new(id, geometry, Draw::Texture(whole(texture)));
        match alpha {
            Some(alpha) => element.alpha = alpha,
            None => element.opaque = vec![geometry],
        }
        element
    };
    let before = drawn
        .before
        .as_ref()
        .zip(fading)
        .map(|((id, texture), alpha)| element(*id, texture, Some(alpha)));
    let now = drawn
        .now
        .as_ref()
        .map(|(_, id, texture)| element(*id, texture, None));
    Ok(before.into_iter().chain(now).collect())
}

/// An output's wallpaper for the overview, for `cards` cards, blurred as
/// well when `frost`; kept until the wallpaper is painted again.
///
/// # Errors
/// When the GPU refuses to paint or blur it.
#[expect(
    clippy::too_many_arguments,
    reason = "the renderer, the output and the picture with its fit"
)]
pub fn backing(
    renderer: &mut Renderer,
    uploaded: &Uploaded,
    frost: bool,
    output: &Output,
    wallpaper: &Wallpaper,
    picture: Option<&Arc<Picture>>,
    bounds: Rectangle<i32, Logical>,
    cards: usize,
) -> Result<Option<Backing>, VulkanError> {
    let Some(painted) = painted(output, wallpaper, picture, bounds) else {
        return Ok(None);
    };
    let mut drawn = drawn_of(output).borrow_mut();
    refresh(renderer, uploaded, &mut drawn, painted)?;
    let Some(texture) = drawn.now.as_ref().map(|(_, _, texture)| texture.clone()) else {
        return Ok(None);
    };
    if !frost {
        drawn.pyramid = None;
    }
    let need_blur = frost
        && drawn
            .backing
            .as_ref()
            .is_none_or(|(_, blurred)| blurred.is_none());
    let encoded = if need_blur {
        if let Some(py) = ensure_pyramid(renderer, &mut drawn, base_pyramid_levels())? {
            let (blurred, _) =
                py.get_or_upsample(renderer, super::glass::WALLPAPER_FROST, 1.0, Instant::now())?;
            Some(super::glass::frosted_from_texture(renderer, &blurred)?)
        } else {
            None
        }
    } else {
        None
    };
    let (ids, blurred) = drawn.backing.get_or_insert_with(|| (Vec::new(), None));
    ids.resize_with(cards.max(ids.len()), Id::new);
    if let Some(encoded) = encoded {
        *blurred = Some((Id::new(), encoded));
    }
    if !frost {
        *blurred = None;
    }
    Ok(Some(Backing {
        cards: ids.clone(),
        texture,
        frosted: blurred.clone(),
    }))
}

fn paint(
    renderer: &mut Renderer,
    uploaded: &Uploaded,
    painted: &Painted,
) -> Result<Option<Texture>, VulkanError> {
    let Painted {
        wallpaper,
        picture,
        area,
        bounds,
        size,
    } = painted;
    let size: Size<i32, Physical> = (size.w.max(1), size.h.max(1)).into();
    let picture = match picture {
        Some(picture) => match uploaded.texture(renderer, picture)? {
            Some(texture) => Some(texture),
            None => return Ok(None),
        },
        None => None,
    };
    let canvas = renderer::texture(renderer, "wallpaper", (size.w, size.h))?;
    let whole = Rectangle::from_size(size);
    let opaque = |[r, g, b, _]: [f32; 4]| [r, g, b, 1.0];
    // Topmost first.
    let mut elements = Vec::new();
    if let Some(texture) = picture {
        elements.push(picture_element(wallpaper, texture, size, *area, *bounds));
    }
    if wallpaper.shading != Shading::Solid {
        let params = wallpaper_colors::Params {
            primary: opaque(wallpaper.primary),
            secondary: opaque(wallpaper.secondary),
            vertical: if wallpaper.shading == Shading::Vertical {
                1.0
            } else {
                0.0
            },
        };
        let space = Input::Space {
            src: Rectangle::from_size((f64::from(size.w), f64::from(size.h)).into()),
            size: Size::from((size.w, size.h)),
        };
        let mut colors = Element::new(
            Id::new(),
            whole,
            Draw::effect(&wallpaper_colors::SHADER, &params, space),
        );
        colors.opaque = vec![whole];
        elements.push(colors);
    }
    scene::draw_into(
        renderer,
        &canvas,
        elements,
        size,
        Transform::Normal,
        opaque(wallpaper.primary),
    )?;
    Ok(Some(canvas))
}

fn picture_element(
    wallpaper: &Wallpaper,
    texture: Texture,
    size: Size<i32, Physical>,
    area: Rectangle<i32, Logical>,
    bounds: Rectangle<i32, Logical>,
) -> OutputElement {
    let whole = Rectangle::from_size(size);
    let (width, height) = texture.size();
    let texture_size = Size::<i32, Buffer>::from((width.cast_signed(), height.cast_signed()));
    let scale = (
        f64::from(size.w) / f64::from(area.size.w.max(1)),
        f64::from(size.h) / f64::from(area.size.h.max(1)),
    );
    // For a spanned picture, the whole layout as this output sees it.
    let target = if wallpaper.placement == Placement::Spanned {
        Rectangle::new(
            (
                f64::from(bounds.loc.x - area.loc.x) * scale.0,
                f64::from(bounds.loc.y - area.loc.y) * scale.1,
            )
                .into(),
            (
                f64::from(bounds.size.w) * scale.0,
                f64::from(bounds.size.h) * scale.1,
            )
                .into(),
        )
    } else {
        whole.to_f64()
    };
    let (src, dest) = placed(wallpaper.placement, texture_size, target);
    let dest: Rectangle<i32, Physical> = dest.to_i32_round();
    let texel = [1.0 / width as f32, 1.0 / height as f32];
    let footprint = [
        (src.size.w / f64::from(dest.size.w.max(1))) as f32,
        (src.size.h / f64::from(dest.size.h.max(1))) as f32,
    ];
    let tiled = if wallpaper.placement == Placement::Tiled {
        1.0
    } else {
        0.0
    };
    let input = Input::Texture(Sampled {
        image: texture,
        src,
        transform: Transform::Normal,
        content: None,
    });
    Element::new(
        Id::new(),
        dest,
        Draw::effect(
            &wallpaper_picture::SHADER,
            &wallpaper_picture::Params {
                texel,
                footprint,
                tiled,
            },
            input,
        ),
    )
}

fn placed(
    placement: Placement,
    size: Size<i32, Buffer>,
    target: Rectangle<f64, Physical>,
) -> (Rectangle<f64, Buffer>, Rectangle<f64, Physical>) {
    let (width, height) = (f64::from(size.w), f64::from(size.h));
    let fit = (target.size.w / width, target.size.h / height);
    let zoomed = (fit.0.max(fit.1), fit.0.max(fit.1));
    // A display turned the other way from the picture, as a tablet held
    // upright shows a landscape picture, would squeeze it to half its shape
    // or worse: stretched there, it is zoomed.
    let turned = (width - height) * (target.size.w - target.size.h) < 0.0;
    let (scale_x, scale_y) = match placement {
        Placement::Scaled => (fit.0.min(fit.1), fit.0.min(fit.1)),
        Placement::Zoomed | Placement::Spanned => zoomed,
        Placement::Stretched if turned => zoomed,
        Placement::Stretched => fit,
        Placement::None | Placement::Tiled | Placement::Centered => (1.0, 1.0),
    };
    if placement == Placement::Tiled {
        // Tiles start at the output's corner, as many as cover the target.
        let src = Rectangle::new(
            (target.loc.x, target.loc.y).into(),
            (target.size.w, target.size.h).into(),
        );
        return (src, target);
    }
    let drawn: Size<f64, Physical> = (width * scale_x, height * scale_y).into();
    let dest = Rectangle::new(
        (
            target.loc.x + (target.size.w - drawn.w) / 2.0,
            target.loc.y + (target.size.h - drawn.h) / 2.0,
        )
            .into(),
        drawn,
    );
    (Rectangle::from_size(size.to_f64()), dest)
}

#[cfg(test)]
mod tests;
