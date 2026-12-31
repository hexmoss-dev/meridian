use std::{cell::RefCell, os::fd::BorrowedFd, rc::Rc, time::Instant};

use meridian_vulkan::{self as vulkan, Encoding, Region, Renderer, Texture, VulkanError};
use tracing::warn;
use wayland_server::{
    Resource,
    protocol::{wl_buffer::WlBuffer, wl_surface::WlSurface},
};

use super::{Attached, Kept, Kind, State};
use crate::{
    alpha_modifier::multiplier_of,
    compositor::{SurfaceData, TraversalAction, with_states, with_surface_tree_downward},
    dmabuf::Dmabuf,
    geometry::{Buffer, Physical, Point, Rectangle, Scale, Size, Transform},
    render::canvas::{Painting, Spot},
    scene::{Content, Draw, Element, Held, Sampled},
    shm,
    syncobj::Release,
};

/// Buffers on the GPU a surface keeps taken in, for a client cycling through
/// a few: a video decoder goes through as many as it holds references, and
/// taking one in again each time it comes round would be work for the GPU on
/// every frame.
const KEPT_IMPORTS: usize = 12;

impl State {
    fn texture(&mut self, renderer: &mut Renderer) -> Result<Option<Texture>, VulkanError> {
        self.drawn = Some(Instant::now());
        match &self.kind {
            Some(Kind::Memory) => {
                if let Some((texture, _)) = &self.memory
                    && !texture.on(renderer.device())
                {
                    self.memory = None;
                }
                let count = self.history.count();
                if let Some((texture, uploaded)) = &self.memory
                    && *uploaded == count
                    && self.attached.is_none()
                {
                    return Ok(Some(texture.clone()));
                }
                let Some(attached) = self.attached.take() else {
                    return Ok(self.memory.as_ref().map(|(texture, _)| texture.clone()));
                };
                let changed = self
                    .memory
                    .as_ref()
                    .and_then(|(_, uploaded)| self.history.since(*uploaded));
                let reused = self.memory.take().map(|(texture, _)| texture);
                let read = self
                    .ahead
                    .take()
                    .and_then(|ahead| ahead.take(&attached.buffer))
                    .filter(|read| {
                        read.staged.on(renderer.device())
                            && read.makes(reused.as_ref(), changed.as_deref())
                    });
                let texture = match read {
                    Some(read) => copy_read(renderer, read, reused)?,
                    None => copy_memory(renderer, &attached.buffer, reused, changed.as_deref())?,
                };
                // Copied: the client may draw into it again.
                drop(attached);
                self.memory = texture.clone().map(|texture| (texture, count));
                Ok(texture)
            }
            Some(Kind::Gpu(dmabuf)) => {
                self.imported
                    .retain(|(_, _, texture)| texture.on(renderer.device()));
                let weak = dmabuf.weak();
                if let Some((_, _, texture)) = self
                    .imported
                    .iter()
                    .find(|(kept, encoding, _)| *kept == weak && *encoding == self.encoding)
                {
                    return Ok(Some(texture.clone()));
                }
                let preimported = self
                    .attached
                    .as_ref()
                    .and_then(|attached| crate::dmabuf::take_imported(&attached.buffer))
                    .filter(|texture| {
                        self.encoding == vulkan::Encoding::default()
                            && texture.on(renderer.device())
                    });
                let texture = match preimported {
                    Some(texture) => texture,
                    None => {
                        crate::renderer::import_encoded(renderer, dmabuf, false, self.encoding)?
                    }
                };
                self.imported.retain(|(kept, _, _)| !kept.is_gone());
                if self.imported.len() >= KEPT_IMPORTS {
                    self.imported.pop_front();
                }
                self.imported
                    .push_back((weak, self.encoding, texture.clone()));
                Ok(Some(texture))
            }
            Some(Kind::Pixel(_) | Kind::Canvas) | None => Ok(None),
        }
    }
}

struct ValidatedShm<'a> {
    shm: &'a shm::ShmBuffer,
    size: Size<i32, Buffer>,
    fits: Option<Texture>,
}

fn validate_shm<'a>(
    renderer: &Renderer,
    buffer: &'a WlBuffer,
    reused: Option<Texture>,
) -> Option<ValidatedShm<'a>> {
    let shm = shm::buffer_of(buffer)?;
    let size = shm.size();
    if size.w <= 0 || size.h <= 0 {
        return None;
    }
    let (width, height) = (size.w.cast_unsigned(), size.h.cast_unsigned());
    let fits = reused.filter(|texture| {
        !texture.is_shared()
            && texture.on(renderer.device())
            && texture.size() == (width, height)
            && texture.format().fourcc == shm.fourcc()
    });
    Some(ValidatedShm { shm, size, fits })
}

fn copy_validated_shm(
    renderer: &mut Renderer,
    buffer: &WlBuffer,
    validated: ValidatedShm<'_>,
    changed: Option<&[Rectangle<i32, Buffer>]>,
) -> Result<Option<Texture>, VulkanError> {
    let ValidatedShm { shm, size, fits } = validated;
    let (width, height) = (size.w.cast_unsigned(), size.h.cast_unsigned());
    let copied = match (fits, changed) {
        (Some(texture), Some(changed)) => {
            let whole = Rectangle::from_size(size);
            let regions: Vec<Region> = changed
                .iter()
                .filter_map(|rect| rect.intersection(whole))
                .map(|rect| Region {
                    x: rect.loc.x.cast_unsigned(),
                    y: rect.loc.y.cast_unsigned(),
                    width: rect.size.w.cast_unsigned(),
                    height: rect.size.h.cast_unsigned(),
                })
                .collect();
            if regions.is_empty() {
                Ok(texture)
            } else {
                renderer
                    .upload_pixels(&texture, &mut shm.pixels(), shm.stride(), &regions)
                    .map(|()| texture)
            }
        }
        _ => renderer.import_pixels(
            &mut shm.pixels(),
            shm.fourcc(),
            (width, height),
            shm.stride(),
            false,
        ),
    };
    match copied {
        Ok(texture) => Ok(Some(texture)),
        Err(error @ VulkanError::Unreadable(_)) => {
            shm::refuse(buffer, &error);
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

fn copy_memory(
    renderer: &mut Renderer,
    buffer: &WlBuffer,
    reused: Option<Texture>,
    changed: Option<&[Rectangle<i32, Buffer>]>,
) -> Result<Option<Texture>, VulkanError> {
    let Some(validated) = validate_shm(renderer, buffer, reused) else {
        return Ok(None);
    };
    copy_validated_shm(renderer, buffer, validated, changed)
}

pub type UploadedSlot = (Texture, Vec<Rectangle<i32, Buffer>>);

/// Copies a shared-memory `buffer` into `reused` in place when its size,
/// format, device, and compositor-owned storage match, falling back to
/// allocating a fresh texture otherwise. Returns the resulting texture and the
/// damage rectangles applied in buffer coordinates (empty when `damage` fell
/// completely outside the texture while reusing `reused`).
///
/// # Errors
/// When the GPU refuses the texture or staging upload.
pub fn upload_into(
    renderer: &mut Renderer,
    buffer: &WlBuffer,
    reused: Option<Texture>,
    damage: Vec<Rectangle<i32, Buffer>>,
) -> Result<Option<UploadedSlot>, VulkanError> {
    let Some(validated) = validate_shm(renderer, buffer, reused) else {
        return Ok(None);
    };
    let whole = Rectangle::from_size(validated.size);
    let applied = if validated.fits.is_some() {
        if damage.is_empty() {
            vec![whole]
        } else {
            damage
                .into_iter()
                .filter_map(|rect| rect.intersection(whole))
                .collect()
        }
    } else {
        vec![whole]
    };
    let Some(texture) = copy_validated_shm(renderer, buffer, validated, Some(&applied))? else {
        return Ok(None);
    };
    Ok(Some((texture, applied)))
}

fn copy_read(
    renderer: &mut Renderer,
    read: shm::Read,
    reused: Option<Texture>,
) -> Result<Option<Texture>, VulkanError> {
    match reused.filter(|texture| read.staged.fits(texture)) {
        Some(texture) => renderer
            .upload_staged(&texture, read.staged)
            .map(|()| Some(texture)),
        None => renderer.import_staged(read.staged, false).map(Some),
    }
}

/// Keeps a client's buffer from it until the frame drawing the element
/// that holds it is fenced.
#[derive(Clone)]
pub struct ClientBuffer {
    keep: Rc<Attached>,
    slot_release: Option<Rc<RefCell<Option<Release>>>>,
    /// The client's dmabuf backing the element, eligible for direct plane
    /// scanout without GPU compositing.
    pub dmabuf: Dmabuf,
    /// How it holds its colors, if it is YUV.
    pub encoding: Encoding,
}

impl ClientBuffer {
    /// Keeps `buffer`, of `dmabuf` with color `encoding`, from its client
    /// until every holder is gone, the frames drawing it fenced.
    pub fn of(buffer: WlBuffer, dmabuf: Dmabuf, encoding: Encoding) -> Self {
        Self {
            keep: Rc::new(Attached {
                buffer,
                release: RefCell::new(None),
                explicit_sync: false,
            }),
            slot_release: None,
            dmabuf,
            encoding,
        }
    }

    /// Returns a handle referencing the same client dmabuf and buffer lifetime
    /// while attaching a per-presentation explicit-sync `release` point.
    #[must_use]
    pub fn with_release(&self, release: Release) -> Self {
        Self {
            keep: Rc::clone(&self.keep),
            slot_release: Some(Rc::new(RefCell::new(Some(release)))),
            dmabuf: self.dmabuf.clone(),
            encoding: self.encoding,
        }
    }
}

/// The client's buffer `element` shows, which a plane may show as it is.
pub fn client_buffer<T>(element: &Element<T>) -> Option<&ClientBuffer> {
    element.held.as_ref()?.downcast_ref()
}

/// A buffer in shared memory copied onto the GPU anew; none when it is not
/// one, or its file cannot be read, which ends its client.
///
/// # Errors
/// When the GPU refuses the texture.
pub fn upload(renderer: &mut Renderer, buffer: &WlBuffer) -> Result<Option<Texture>, VulkanError> {
    copy_memory(renderer, buffer, None, None)
}

impl vulkan::Fenced for ClientBuffer {
    fn fenced(&self, sync_file: BorrowedFd<'_>) -> bool {
        let mut ok = true;
        if let Some(release) = self.keep.release.borrow_mut().as_mut() {
            match sync_file.try_clone_to_owned() {
                Ok(fence) => release.after(fence),
                Err(error) => {
                    warn!("a buffer waits for the GPU to end without its fence: {error}");
                    ok = false;
                }
            }
        }
        if let Some(slot_release) = &self.slot_release
            && let Some(release) = slot_release.borrow_mut().as_mut()
        {
            match sync_file.try_clone_to_owned() {
                Ok(fence) => release.after(fence),
                Err(error) => {
                    warn!("a canvas slot waits for the GPU without its fence: {error}");
                    ok = false;
                }
            }
        }
        ok
    }
}

impl std::fmt::Debug for ClientBuffer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ClientBuffer")
    }
}

/// The elements of a surface and its subsurfaces at `location`, topmost
/// first, at `scale`, faded to `alpha`. Once the surface is destroyed, as
/// its client quits, its subsurfaces are forgotten, and only what it shows
/// itself is left to draw its way out with.
pub fn elements(
    renderer: &mut Renderer,
    surface: &WlSurface,
    location: Point<f64, Physical>,
    scale: Scale<f64>,
    alpha: f32,
    painting: Painting<'_>,
) -> Vec<Element<Texture>> {
    let mut elements = Vec::new();
    if !surface.is_alive() {
        with_states(surface, |states| {
            if let Some(state) = states.data_map.get::<Kept>() {
                let drawn = (location, scale, alpha, painting);
                elements_of(
                    &mut state.borrow_mut(),
                    states,
                    renderer,
                    drawn,
                    &mut elements,
                );
            }
        });
        return elements;
    }
    with_surface_tree_downward(
        surface,
        &location,
        |_, states, location| match states
            .data_map
            .get::<Kept>()
            .and_then(|state| state.borrow().view)
        {
            Some(view) => {
                TraversalAction::DoChildren(*location + view.offset.to_f64().to_physical(scale))
            }
            None => TraversalAction::SkipChildren,
        },
        |_, states, location| {
            let Some(state) = states.data_map.get::<Kept>() else {
                return;
            };
            let multiplier = multiplier_of(states);
            let drawn = (*location, scale, alpha * multiplier, painting);
            elements_of(
                &mut state.borrow_mut(),
                states,
                renderer,
                drawn,
                &mut elements,
            );
        },
        |_, _, _| true,
    );
    elements
}

fn elements_of(
    state: &mut State,
    states: &SurfaceData,
    renderer: &mut Renderer,
    (location, scale, alpha, painting): (Point<f64, Physical>, Scale<f64>, f32, Painting<'_>),
    elements: &mut Vec<Element<Texture>>,
) {
    if matches!(state.kind, Some(Kind::Canvas)) {
        let Some(view) = state.view else {
            return;
        };
        let spot = Spot {
            origin: location + view.offset.to_f64().to_physical(scale),
            scale,
            alpha,
        };
        if let Some(drawn) =
            crate::canvas::with_canvas(states, |canvas| canvas.elements(renderer, spot, painting))
        {
            state.drawn = Some(Instant::now());
            elements.extend(drawn);
        }
        return;
    }
    match element_of(state, renderer, location, scale, alpha, painting.area) {
        Ok(Some(element)) => elements.push(element),
        Err(error) if !error.is_device_lost() => warn!("a surface cannot be drawn: {error}"),
        Ok(None) | Err(_) => {}
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Snapped {
    pub(super) geometry: Rectangle<i32, Physical>,
    pub(super) shown: Size<f64, Physical>,
    pub(super) src: Option<Rectangle<f64, Buffer>>,
}

fn fits_output_edge(shown: f64, geom: i32, area: i32, scale: f64) -> bool {
    if !(area.saturating_sub(1)..=area.saturating_add(1)).contains(&geom) {
        return false;
    }
    let half = 0.5 * scale.max(1.0);
    let target = f64::from(area);
    if shown >= target {
        shown - target <= half + 1e-6
    } else {
        target - shown < half - 1e-6
    }
}

pub(super) fn snap_output_overshoot(
    location: Point<f64, Physical>,
    geometry: Rectangle<i32, Physical>,
    shown: Size<f64, Physical>,
    scale: Scale<f64>,
    area: Option<Rectangle<i32, Physical>>,
    src: Option<(Rectangle<f64, Buffer>, Transform)>,
) -> Snapped {
    let unchanged = Snapped {
        geometry,
        shown,
        src: src.map(|(rect, _)| rect),
    };
    let Some(area) = area else {
        return unchanged;
    };
    let at_origin = (location.x - f64::from(area.loc.x)).abs() <= f64::EPSILON
        && (location.y - f64::from(area.loc.y)).abs() <= f64::EPSILON;
    let within_one = at_origin
        && geometry.loc == area.loc
        && fits_output_edge(shown.w, geometry.size.w, area.size.w, scale.x)
        && fits_output_edge(shown.h, geometry.size.h, area.size.h, scale.y);
    if !within_one {
        return unchanged;
    }
    let cropped = src.map(|(rect, transform)| {
        let turned = transform.transform_size(rect.size);
        let matches_overshoot = geometry.size != area.size
            && geometry.size.w >= area.size.w
            && geometry.size.h >= area.size.h
            && (turned.w - f64::from(geometry.size.w)).abs() <= f64::EPSILON
            && (turned.h - f64::from(geometry.size.h)).abs() <= f64::EPSILON;
        if !matches_overshoot {
            return rect;
        }
        let visible = transform
            .invert()
            .transform_rect_in(Rectangle::from_size(area.size), &geometry.size);
        Rectangle::new(
            rect.loc
                + Point::<f64, Buffer>::from((f64::from(visible.loc.x), f64::from(visible.loc.y))),
            Size::<f64, Buffer>::from((f64::from(visible.size.w), f64::from(visible.size.h))),
        )
    });
    Snapped {
        geometry: area,
        shown: area.size.to_f64(),
        src: cropped,
    }
}

fn element_of(
    state: &mut State,
    renderer: &mut Renderer,
    location: Point<f64, Physical>,
    scale: Scale<f64>,
    alpha: f32,
    area: Option<Rectangle<i32, Physical>>,
) -> Result<Option<Element<Texture>>, VulkanError> {
    let Some(view) = state.view else {
        return Ok(None);
    };
    let location = location + view.offset.to_f64().to_physical(scale);
    let shown = view.dst.to_f64().to_physical(scale);
    let origin = location.to_i32_round();
    let size = ((shown.to_point() + location).to_i32_round() - origin).to_size();
    let raw_geometry = Rectangle::new(origin, size);
    let raw_src = (!matches!(state.kind, Some(Kind::Pixel(_)))).then(|| {
        view.src.to_buffer(
            f64::from(state.scale),
            state.transform,
            &state.buffer_extent(),
        )
    });
    let Snapped {
        geometry,
        shown,
        src: snapped_src,
    } = snap_output_overshoot(
        location,
        raw_geometry,
        shown,
        scale,
        area,
        raw_src.map(|rect| (rect, state.transform)),
    );
    let draw = if let Some(Kind::Pixel(color)) = state.kind {
        Draw::Solid(color)
    } else {
        let Some(image) = state.texture(renderer)? else {
            return Ok(None);
        };
        let src = snapped_src.expect("texture surface carries a source rectangle");
        Draw::Texture(Sampled {
            image,
            src,
            transform: state.transform,
            content: Some(Content::of_surface(&state.history)),
        })
    };
    let mut element = Element::new(state.id, geometry, draw);
    element.alpha = alpha;
    if alpha >= 1.0 {
        let margin = match &element.draw {
            Draw::Texture(sampled) => {
                let texels = state.transform.transform_size(sampled.src.size);
                super::super::texel_margin((shown.w / texels.w, shown.h / texels.h))
            }
            _ => (0.0, 0.0),
        };
        let opaque_scale = if view.dst.w > 0 && view.dst.h > 0 {
            Scale::from((
                shown.w / f64::from(view.dst.w),
                shown.h / f64::from(view.dst.h),
            ))
        } else {
            scale
        };
        element.opaque = state
            .opaque
            .iter()
            .filter_map(|rect| {
                let rect = rect.to_f64();
                let loc = rect.loc.to_physical(opaque_scale) + location;
                super::super::opaque_within(
                    Rectangle::new(loc, rect.size.to_physical(opaque_scale)),
                    margin,
                )
            })
            .filter_map(|rect| rect.intersection(geometry))
            .collect();
    }
    if let Some(Kind::Gpu(dmabuf)) = &state.kind
        && let Some(attached) = &state.attached
    {
        element.held = Some(Held::new(ClientBuffer {
            keep: Rc::clone(attached),
            slot_release: None,
            dmabuf: dmabuf.clone(),
            encoding: state.encoding,
        }));
    }
    Ok(Some(element))
}
