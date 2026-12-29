mod waves;

pub(super) use self::waves::glaze_waves;

use std::{
    borrow::Cow,
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    rc::Rc,
    time::Instant,
};

use foldhash::HashMap;
use meridian_kms::drm::buffer::DrmFourcc;
use meridian_renderer::glass::{
    gauge::{Gauge, Measure},
    grown,
    pane::Contrast,
};
use meridian_vulkan::{Renderer, Texture, VulkanError};
use wayland_server::{Resource, protocol::wl_surface::WlSurface};

use super::{
    cluster::Cluster,
    panes::{FitContext, Glazed, INTRA_WINDOW_JITTER_SLACK, Panes, blur_at_least},
};
use crate::{
    canvas::with_canvas,
    compositor::with_states,
    geometry::{Logical, Physical, Point, Rectangle, Transform},
    outputs::Output,
    render::{OutputElement, target::Target, wallpaper},
    renderer::programs::{glass, glass_inside, rounded_texture},
    scene::{Draw, Input, Sampled},
};

// Outward rounding tolerance (in physical pixels) when checking whether a
// scaled intra-window backdrop's mapped valid rect still covers sample_bounds.
const SCALED_VALID_SLACK: i32 = 2;
// Maximum uniform translucent layers composited over an opaque cover in the
// strict uniform-solid backdrop fast path.
const MAX_SOLID_LAYERS: usize = 8;
// Minimum effective alpha of an element spanning the gauge area to count as an
// intervening scrim or backdrop separating front glass panes from buried ones
// (clears faint crystal glass fills while catching modal scrims and opaque cards).
const BACKDROP_COVER_MIN_ALPHA: f32 = 0.25;

fn element_covers_gauge_backdrop(element: &OutputElement, area: Rectangle<i32, Physical>) -> bool {
    let Some(elem_area) = element.area() else {
        return false;
    };
    if !elem_area.contains_rect(area) || element.hole.is_some_and(|hole| hole.overlaps(area)) {
        return false;
    }
    if element.alpha > BACKDROP_COVER_MIN_ALPHA
        && element
            .opaque
            .iter()
            .any(|opaque| opaque.contains_rect(area))
    {
        return true;
    }
    uniform_element_fill(element, elem_area, area)
        .is_some_and(|fill| fill[3] > BACKDROP_COVER_MIN_ALPHA)
}

pub(super) fn gauge_behind_index(
    elements: &[OutputElement],
    floor: usize,
    area: Rectangle<i32, Physical>,
    glass_panes: impl Iterator<Item = (crate::scene::Id, Contrast, Rectangle<i32, Physical>)>,
) -> usize {
    let mut adaptive = Vec::new();
    let mut any = Vec::new();
    for (id, contrast, rect) in glass_panes {
        if !rect.overlaps(area) {
            continue;
        }
        let Some(index) = elements[..floor]
            .iter()
            .position(|element| element.id == id)
        else {
            continue;
        };
        any.push(index);
        if contrast.is_adaptive() {
            adaptive.push(index);
        }
    }
    let mut indices = if adaptive.is_empty() { any } else { adaptive };
    if indices.is_empty() {
        return floor + 1;
    }
    indices.sort_unstable();
    indices.dedup();
    let mut cut = indices[0];
    for &next in &indices[1..] {
        if elements[cut + 1..next]
            .iter()
            .any(|element| element_covers_gauge_backdrop(element, area))
        {
            break;
        }
        cut = next;
    }
    cut + 1
}

fn ensure_gauge<'a>(
    gauges: &'a mut HashMap<crate::scene::Id, Gauge>,
    renderer: &mut Renderer,
    key: crate::scene::Id,
    area: Rectangle<i32, Physical>,
    (measure, target, what): (Measure, &Target, &str),
) -> Option<&'a mut Gauge> {
    let needs_new = match gauges.get_mut(&key) {
        Some(existing) if existing.matches_target(target) => !existing.set_area(area),
        _ => true,
    };
    if needs_new {
        let mut gauge = match Gauge::for_target(renderer, area, measure, target) {
            Ok(gauge) => gauge,
            Err(error) => {
                if !error.is_device_lost() {
                    tracing::warn!("cannot {what}: {error}");
                }
                return None;
            }
        };
        if let Some(prior) = gauges.get(&key) {
            gauge.carry_state_from(prior);
        }
        gauges.insert(key, gauge);
    }
    gauges.get_mut(&key)
}

/// Measures what is behind each canvas with a gauge on `output`, among
/// its `elements` before any glass goes in: the canvases to tell, and the
/// lightness to tell each.
pub fn gauge(
    renderer: &mut Renderer,
    (output, target): (&Output, &Target),
    canvases: &[WlSurface],
    clear: [f32; 4],
    panes: &mut Panes,
    elements: &[OutputElement],
) -> Vec<(WlSurface, u8)> {
    if renderer.device_lost() {
        return Vec::new();
    }
    let Some(size) = output.current_mode().map(|mode| mode.size) else {
        return Vec::new();
    };
    let whole = Rectangle::from_size(output.current_transform().transform_size(size));
    let fading_wallpaper = wallpaper::fading_before_id(output);
    let now = Instant::now();
    let mut seen = Vec::new();
    let mut told = Vec::new();
    for surface in canvases.iter().filter(|surface| surface.is_alive()) {
        let found = with_states(surface, |states| {
            with_canvas(states, |canvas| {
                let placed = canvas.model.gauge.as_ref()?.placed?;
                let area = placed.to_i32_up().intersection(whole)?;
                let floor = elements
                    .iter()
                    .position(|element| element.id == canvas.model.floor)?;
                let behind = gauge_behind_index(
                    elements,
                    floor,
                    area,
                    canvas
                        .model
                        .glass
                        .iter()
                        .filter(|pane| !pane.behind_window)
                        .map(|pane| (pane.id, pane.contrast, pane.placed.rect.to_i32_up())),
                );
                Some((canvas.model.floor, behind, area))
            })
            .flatten()
        });
        let Some((key, behind, area)) = found else {
            continue;
        };
        seen.push(key);
        let Some(gauge) = ensure_gauge(
            &mut panes.gauges,
            renderer,
            key,
            area,
            (Measure::Light, target, "measure what is behind a canvas"),
        ) else {
            continue;
        };
        // Skip the fading-out previous wallpaper so gauges measure the target
        // wallpaper immediately on frame 0 of a wallpaper crossfade.
        let below: Cow<'_, [OutputElement]> = match fading_wallpaper {
            Some(before_id)
                if elements[behind..]
                    .iter()
                    .any(|element| element.id == before_id) =>
            {
                Cow::Owned(
                    elements[behind..]
                        .iter()
                        .filter(|element| element.id != before_id)
                        .cloned()
                        .collect(),
                )
            }
            _ => Cow::Borrowed(&elements[behind..]),
        };
        if let Some([light, ..]) = gauge.measure(renderer, &below, clear, now) {
            told.push((surface.clone(), light));
        }
    }
    panes.retain_gauges(&seen);
    told
}

/// Reads the color along the top of the window each canvas on `output`
/// asks about, among its `elements` before any glass goes in, `rows`
/// telling which rows of which window, if any, a canvas' rectangle in the
/// layout is over: the canvases to tell, and what to tell each.
pub fn tint(
    renderer: &mut Renderer,
    (output, target): (&Output, &Target),
    canvases: &[WlSurface],
    (clear, elements): ([f32; 4], &[OutputElement]),
    panes: &mut Panes,
    rows: impl Fn(&WlSurface, Rectangle<f64, Logical>) -> Option<Rectangle<f64, Logical>>,
) -> Vec<(WlSurface, Option<[u8; 3]>)> {
    if renderer.device_lost() {
        return Vec::new();
    }
    let Some(size) = output.current_mode().map(|mode| mode.size) else {
        return Vec::new();
    };
    let whole = Rectangle::from_size(output.current_transform().transform_size(size));
    let (scale, origin) = (output.current_scale(), output.current_location().to_f64());
    let now = Instant::now();
    let mut seen = Vec::new();
    let mut told = Vec::new();
    for surface in canvases.iter().filter(|surface| surface.is_alive()) {
        let found = with_states(surface, |states| {
            with_canvas(states, |canvas| {
                let placed = canvas.model.tint.as_ref()?.placed?;
                let floor = elements
                    .iter()
                    .position(|element| element.id == canvas.model.floor)?;
                Some((canvas.model.floor, floor, placed))
            })
            .flatten()
        });
        let Some((key, floor, placed)) = found else {
            continue;
        };
        let at = placed.to_logical(scale);
        let at = Rectangle::new(at.loc + origin, at.size);
        let area = rows(surface, at).and_then(|rows| {
            Rectangle::new(rows.loc - origin, rows.size)
                .to_physical_precise_round(scale)
                .intersection(whole)
        });
        let Some(area) = area else {
            told.push((surface.clone(), None));
            continue;
        };
        seen.push(key);
        let Some(gauge) = ensure_gauge(
            &mut panes.tints,
            renderer,
            key,
            area,
            (Measure::Tint, target, "read the color of a window"),
        ) else {
            continue;
        };
        if let Some(color) = gauge.measure(renderer, &elements[floor + 1..], clear, now) {
            told.push((surface.clone(), Some(color)));
        }
    }
    panes.retain_tints(&seen);
    told
}

fn uniform_element_fill(
    element: &OutputElement,
    area: Rectangle<i32, Physical>,
    needed: Rectangle<i32, Physical>,
) -> Option<[f32; 4]> {
    if element.rotation.is_some()
        || !area.contains_rect(needed)
        || element.hole.is_some_and(|hole| hole.overlaps(needed))
    {
        return None;
    }
    if let Draw::Solid(color) = &element.draw {
        return Some(color.map(|c| c * element.alpha));
    }
    let (color, is_square) = meridian_renderer::rounded::uniform_rounded_fill(&element.draw)?;
    let covers = is_square
        || element
            .opaque
            .iter()
            .any(|opaque| opaque.contains_rect(needed));
    covers.then_some(color.map(|c| c * element.alpha))
}

fn composite_over(top: [f32; 4], bottom: [f32; 4]) -> [f32; 4] {
    let inv = (1.0 - top[3]).max(0.0);
    [
        top[0] + bottom[0] * inv,
        top[1] + bottom[1] * inv,
        top[2] + bottom[2] * inv,
        top[3] + bottom[3] * inv,
    ]
}

pub(super) fn uniform_solid_below(
    below: &[OutputElement],
    needed: Rectangle<i32, Physical>,
    clear: [f32; 4],
) -> Option<[f32; 4]> {
    let mut layers = [[0.0_f32; 4]; MAX_SOLID_LAYERS];
    let mut layer_count = 0usize;
    let mut base = None;
    for element in below {
        let Some(area) = element.area() else {
            continue;
        };
        if !area.overlaps(needed) {
            continue;
        }
        let color = uniform_element_fill(element, area, needed)?;
        if color[3] >= 1.0 {
            base = Some(color);
            break;
        }
        if color[3] <= 0.0 {
            continue;
        }
        if layer_count >= MAX_SOLID_LAYERS {
            return None;
        }
        layers[layer_count] = color;
        layer_count += 1;
    }
    let mut combined = base.or_else(|| (clear[3] >= 1.0).then_some(clear))?;
    for layer in layers[..layer_count].iter().rev() {
        combined = composite_over(*layer, combined);
    }
    Some(combined)
}

fn map_rect(
    rect: Rectangle<i32, Physical>,
    from: Rectangle<i32, Physical>,
    to: Rectangle<i32, Physical>,
) -> Rectangle<i32, Physical> {
    if from.size == to.size {
        return Rectangle::new(rect.loc + (to.loc - from.loc), rect.size);
    }
    let sx = f64::from(to.size.w) / f64::from(from.size.w.max(1));
    let sy = f64::from(to.size.h) / f64::from(from.size.h.max(1));
    let x0 = f64::from(to.loc.x) + f64::from(rect.loc.x - from.loc.x) * sx;
    let y0 = f64::from(to.loc.y) + f64::from(rect.loc.y - from.loc.y) * sy;
    let x1 = f64::from(to.loc.x) + f64::from(rect.loc.x + rect.size.w - from.loc.x) * sx;
    let y1 = f64::from(to.loc.y) + f64::from(rect.loc.y + rect.size.h - from.loc.y) * sy;
    let loc = Point::from((x0.round() as i32, y0.round() as i32));
    let width = (x1.round() as i32 - loc.x).max(1);
    let height = (y1.round() as i32 - loc.y).max(1);
    Rectangle::new(loc, (width, height).into())
}

fn is_glass_shader(name: &str) -> bool {
    name == glass::SHADER.name || name == glass_inside::SHADER.name
}

fn hash_sampled_under_glass(sampled: &Sampled<Texture>, hasher: &mut impl Hasher) {
    sampled.image.size().hash(hasher);
    [
        sampled.src.loc.x,
        sampled.src.loc.y,
        sampled.src.size.w,
        sampled.src.size.h,
    ]
    .map(f64::to_bits)
    .hash(hasher);
    if let Some(content) = &sampled.content {
        (Rc::as_ptr(&content.history) as usize).hash(hasher);
        content.count.hash(hasher);
    }
}

fn under_glass_stamp(below: &[OutputElement], area: Rectangle<i32, Physical>) -> Option<u64> {
    let mut hasher = DefaultHasher::new();
    let mut found = false;
    for element in below {
        let Draw::Effect {
            shader,
            params,
            input,
        } = &element.draw
        else {
            continue;
        };
        if !is_glass_shader(shader.name)
            || !element.area().is_some_and(|bounds| bounds.overlaps(area))
        {
            continue;
        }
        found = true;
        element.id.hash(&mut hasher);
        (
            element.geometry.loc.x,
            element.geometry.loc.y,
            element.geometry.size.w,
            element.geometry.size.h,
            element.alpha.to_bits(),
        )
            .hash(&mut hasher);
        params.hash(&mut hasher);
        match input {
            Input::Texture(sampled) => hash_sampled_under_glass(sampled, &mut hasher),
            Input::DualTexture { primary, secondary } => {
                hash_sampled_under_glass(primary, &mut hasher);
                hash_sampled_under_glass(secondary, &mut hasher);
            }
            Input::Space { .. } => {}
        }
    }
    found.then(|| hasher.finish())
}

fn reuse_scaled_intra_window_backdrop(
    glazed: &mut Glazed,
    cluster: &Cluster,
    (cluster_needed, base_within, new_within): (
        Rectangle<i32, Physical>,
        Rectangle<i32, Physical>,
        Rectangle<i32, Physical>,
    ),
    below: &[OutputElement],
) -> bool {
    if !cluster.stretched
        || cluster.content_stamp.is_none()
        || glazed.last_stamp != cluster.content_stamp
        || !glazed.backdrop.is_drawn()
    {
        return false;
    }
    let Some(sample_bounds) = cluster.sample_bounds else {
        return false;
    };
    if under_glass_stamp(below, sample_bounds) != glazed.last_under_glass {
        return false;
    }
    if glazed.backdrop.is_solid() {
        glazed.display_area = Some(cluster_needed);
        return true;
    }
    let mapped_valid = map_rect(glazed.backdrop.valid_area(), base_within, new_within);
    let slack_valid = grown(mapped_valid, SCALED_VALID_SLACK)
        .intersection(new_within)
        .unwrap_or(mapped_valid);
    if !slack_valid.contains_rect(sample_bounds) {
        return false;
    }
    glazed.display_area = Some(map_rect(glazed.backdrop.area, base_within, new_within));
    true
}

#[derive(Clone, Copy)]
struct ClusterArea {
    needed: Rectangle<i32, Physical>,
    whole: Rectangle<i32, Physical>,
    tracked_within: Option<Rectangle<i32, Physical>>,
}

fn shift_intra_window_backdrop(
    panes: &mut Panes,
    cluster: &Cluster,
    area: ClusterArea,
    (fourcc, now): (DrmFourcc, Instant),
    below: &[OutputElement],
) -> bool {
    let Some(new_within) = area.tracked_within else {
        return false;
    };
    let Some(glazed) = panes.surfaces.get_mut(&cluster.anchor) else {
        return false;
    };
    if glazed.backdrop.behind().0.format().fourcc != fourcc as u32 {
        return false;
    }
    let Some(base_within) = glazed.base_within else {
        return false;
    };
    if new_within.size != base_within.size {
        return blur_at_least(
            (glazed.backdrop.halvings, glazed.backdrop.spread),
            cluster.blur,
        ) && reuse_scaled_intra_window_backdrop(
            glazed,
            cluster,
            (area.needed, base_within, new_within),
            below,
        );
    }
    if (glazed.backdrop.halvings, glazed.backdrop.spread) != cluster.blur
        || glazed.backdrop.is_solid()
    {
        return false;
    }
    let delta = new_within.loc - base_within.loc;
    if delta != Point::default() {
        glazed.backdrop.shift_by(delta);
        glazed.base_within = Some(new_within);
    }
    glazed.display_area = None;
    if glazed.should_shrink(
        area.needed,
        area.whole,
        cluster.min_backdrop,
        (cluster.blur, cluster.resizing || cluster.stretched, now),
    ) {
        return false;
    }
    let under_bounds = cluster.sample_bounds.unwrap_or(area.needed);
    cluster.content_stamp.is_some()
        && glazed.last_stamp == cluster.content_stamp
        && glazed.backdrop.is_drawn()
        && glazed.last_below_len == below.len()
        && under_glass_stamp(below, under_bounds) == glazed.last_under_glass
        && glazed.backdrop.valid_area().contains_rect(area.needed)
}

fn cluster_update_within(
    cluster_needed: Rectangle<i32, Physical>,
    whole: Rectangle<i32, Physical>,
    backdrop_area: Rectangle<i32, Physical>,
    intra_window: bool,
) -> Rectangle<i32, Physical> {
    if !intra_window {
        return cluster_needed;
    }
    let slack = INTRA_WINDOW_JITTER_SLACK;
    Rectangle::new(
        (cluster_needed.loc.x - slack, cluster_needed.loc.y - slack).into(),
        (
            cluster_needed.size.w + 2 * slack,
            cluster_needed.size.h + 2 * slack,
        )
            .into(),
    )
    .intersection(whole)
    .and_then(|rect| rect.intersection(backdrop_area))
    .unwrap_or(cluster_needed)
}

pub(super) fn prepare_intra_below(
    below: &[OutputElement],
    intra_window: bool,
    surface_alpha: f32,
) -> Cow<'_, [OutputElement]> {
    if !intra_window {
        return Cow::Borrowed(below);
    }
    let unfade = surface_alpha > 1e-4 && surface_alpha < 1.0 - 1e-4;
    let unrotate = below.iter().any(|element| element.rotation.is_some());
    if !unfade && !unrotate {
        return Cow::Borrowed(below);
    }
    Cow::Owned(
        below
            .iter()
            .cloned()
            .map(|mut element| {
                element.rotation = None;
                if unfade {
                    element.alpha = (element.alpha / surface_alpha).clamp(0.0, 1.0);
                }
                element
            })
            .collect(),
    )
}

pub(super) fn prepare_cluster_backdrop(
    renderer: &mut Renderer,
    panes: &mut Panes,
    cluster: &Cluster,
    (cluster_needed, whole, output_whole): (
        Rectangle<i32, Physical>,
        Rectangle<i32, Physical>,
        Rectangle<i32, Physical>,
    ),
    below: &[OutputElement],
    (clear, fourcc, intra_window, now): ([f32; 4], DrmFourcc, bool, Instant),
) -> bool {
    let tracked_within = intra_window.then_some(cluster.within).flatten();
    let solid_clear = if intra_window { [0.0; 4] } else { clear };
    let captured_below = prepare_intra_below(below, intra_window, cluster.surface_alpha);
    if fourcc == DrmFourcc::Abgr8888
        && let Some(solid_color) = uniform_solid_below(&captured_below, cluster_needed, solid_clear)
    {
        let stamp = intra_window.then_some(cluster.content_stamp).flatten();
        return log_glass_err(
            panes.fit_solid(
                renderer,
                cluster.anchor,
                (cluster_needed, tracked_within),
                (cluster.blur, fourcc),
                (solid_color, stamp),
            ),
            "cannot draw solid glass",
        );
    }
    if shift_intra_window_backdrop(
        panes,
        cluster,
        ClusterArea {
            needed: cluster_needed,
            whole,
            tracked_within,
        },
        (fourcc, now),
        &captured_below,
    ) {
        return true;
    }
    let fit = FitContext {
        needed: cluster_needed,
        whole,
        move_bounds: output_whole,
        blur: cluster.blur,
        fourcc,
        allow_oversize: cluster.app,
        intra_window,
        stretched: cluster.stretched,
        resizing: cluster.resizing,
        last_within: tracked_within,
        min_backdrop: cluster.min_backdrop,
        now,
    };
    if !log_glass_err(
        panes.fit_in(renderer, cluster.anchor, fit),
        "cannot draw glass",
    ) {
        return false;
    }
    let Some(glazed) = panes.surfaces.get_mut(&cluster.anchor) else {
        return false;
    };
    let oversized = !whole.contains_rect(glazed.backdrop.area);
    let update_clear = if intra_window || oversized {
        [0.0; 4]
    } else {
        clear
    };
    let update_within = if !glazed.backdrop.is_drawn()
        && !intra_window
        && !oversized
        && (cluster.stretched || cluster.has_room)
    {
        glazed.backdrop.area
    } else {
        cluster_update_within(cluster_needed, whole, glazed.backdrop.area, intra_window)
    };
    let ok = log_glass_err(
        glazed
            .backdrop
            .update(renderer, &captured_below, update_within, update_clear)
            .map(|_| ()),
        "cannot blur what is behind glass",
    );
    if ok {
        let under_bounds = cluster.sample_bounds.unwrap_or(cluster_needed);
        glazed.last_stamp = intra_window.then_some(cluster.content_stamp).flatten();
        glazed.last_below_len = captured_below.len();
        glazed.last_under_glass = intra_window
            .then(|| under_glass_stamp(&captured_below, under_bounds))
            .flatten();
    }
    ok
}

fn log_glass_err(result: Result<(), VulkanError>, context: &str) -> bool {
    match result {
        Ok(()) => true,
        Err(error) => {
            if !error.is_device_lost() {
                tracing::warn!("{context}: {error}");
            }
            false
        }
    }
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

fn is_transparent_noop(element: &OutputElement) -> bool {
    element.alpha <= 0.0
        || matches!(element.draw, Draw::Solid([_, _, _, a]) if a * element.alpha <= 0.0)
}

fn wallpaper_scale_blur(
    geometry: Rectangle<i32, Physical>,
    tex_size: (u32, u32),
    (halvings, spread): (u32, f32),
) -> Option<(u32, f32)> {
    let half_gaussian = meridian_renderer::glass::is_half_gaussian(halvings, spread);
    if (halvings == 0 && !half_gaussian)
        || spread <= 0.0
        || geometry.size.w <= 0
        || geometry.size.h <= 0
        || tex_size.0 == 0
        || tex_size.1 == 0
    {
        return None;
    }
    let sx = f64::from(geometry.size.w) / f64::from(tex_size.0);
    let sy = f64::from(geometry.size.h) / f64::from(tex_size.1);
    if (sx - sy).abs() > sx.max(sy) * 0.05 {
        return None;
    }
    let scale = (sx * sy).sqrt();
    if half_gaussian {
        return meridian_renderer::glass::scale_half_gaussian_blur(spread, scale);
    }
    let eff = f64::from(halvings) + f64::from(spread).log2();
    let mut wp_eff = eff - scale.log2();
    if !wp_eff.is_finite() {
        return None;
    }
    if (wp_eff - wp_eff.round()).abs() < 1e-4 {
        wp_eff = wp_eff.round();
    }
    if wp_eff <= 1.0 || wp_eff > 16.0 {
        return None;
    }
    let whole = wp_eff.ceil();
    Some((whole as u32, 2f64.powf(wp_eff - whole) as f32))
}

fn wallpaper_covers_members(element: &OutputElement, cluster: &Cluster) -> bool {
    if element.alpha < 1.0 || element.opaque.is_empty() {
        return false;
    }
    cluster.members.iter().all(|member| {
        let Some(needed) = member.needed else {
            return true;
        };
        !element.hole.is_some_and(|hole| hole.overlaps(needed))
            && Rectangle::subtract_rects_many([needed], element.opaque.iter().copied()).is_empty()
    })
}

fn wallpaper_only_below(
    below: &[OutputElement],
    cluster: &Cluster,
    info: &wallpaper::PaintedInfo,
) -> Option<(Rectangle<i32, Physical>, (u32, f32))> {
    let half_gaussian = meridian_renderer::glass::is_half_gaussian(cluster.blur.0, cluster.blur.1);
    if info.fading || (cluster.blur.0 == 0 && !half_gaussian) {
        return None;
    }
    let tex_size = info.texture.size();
    for element in below {
        if is_transparent_noop(element) {
            continue;
        }
        let Some(area) = element.area() else {
            continue;
        };
        let overlaps = cluster
            .members
            .iter()
            .filter_map(|member| member.needed)
            .any(|needed| area.overlaps(needed));
        if !overlaps {
            continue;
        }
        let is_wp = (element.id == info.desktop || info.cards.contains(&element.id))
            && is_whole_wallpaper_draw(&element.draw, &info.texture);
        if !is_wp || !wallpaper_covers_members(element, cluster) {
            return None;
        }
        let blur = wallpaper_scale_blur(element.geometry, tex_size, cluster.blur)?;
        return Some((element.geometry, blur));
    }
    None
}

#[derive(Clone, Copy)]
pub(super) struct WallpaperCtx<'a> {
    pub(super) output: &'a Output,
    pub(super) info: &'a wallpaper::PaintedInfo,
}

pub(super) struct WallpaperBackdrop {
    pub(super) sampled: wallpaper::BlurredWallpaper,
    pub(super) area: Rectangle<i32, Physical>,
    pub(super) blur: (u32, f32),
}

pub(super) fn try_wallpaper_backdrop(
    renderer: &mut Renderer,
    wallpaper_ctx: Option<WallpaperCtx<'_>>,
    panes: &mut Panes,
    cluster: &Cluster,
    below: &[OutputElement],
    (target, intra_window, now): (&Target, bool, Instant),
) -> Option<WallpaperBackdrop> {
    if intra_window || *target != Target::SDR {
        return None;
    }
    let WallpaperCtx { output, info } = wallpaper_ctx?;
    let (area, blur) = wallpaper_only_below(below, cluster, info)?;
    let sampled = match wallpaper::sample_blur(renderer, output, blur, now) {
        Ok(Some(sampled)) => sampled,
        Ok(None) => return None,
        Err(error) => {
            if !error.is_device_lost() {
                tracing::warn!("cannot blur wallpaper pyramid: {error}");
            }
            return None;
        }
    };
    if let Some(stale) = panes.surfaces.remove(&cluster.anchor) {
        panes.keep(stale.backdrop, now);
    }
    panes.atlas_surfaces.remove(&cluster.anchor);
    Some(WallpaperBackdrop {
        sampled,
        area,
        blur,
    })
}
