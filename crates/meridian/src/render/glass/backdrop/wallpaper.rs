use std::time::Instant;

use meridian_vulkan::{Renderer, Texture};

use crate::{
    geometry::{Buffer, Physical, Rectangle, Transform},
    outputs::Output,
    render::{
        OutputElement,
        glass::{WALLPAPER_FROST, cluster::Cluster, panes::Panes},
        target::Target,
        wallpaper,
    },
    renderer::programs::rounded_texture,
    scene::{Draw, Input, Sampled},
};

#[derive(Clone, Copy)]
pub(in crate::render::glass) struct WallpaperCtx<'a> {
    pub(in crate::render::glass) output: &'a Output,
    pub(in crate::render::glass) info: &'a wallpaper::PaintedInfo,
}

pub(in crate::render::glass) struct WallpaperBackdrop {
    pub(in crate::render::glass) sampled: wallpaper::BlurredWallpaper,
    pub(in crate::render::glass) area: Rectangle<i32, Physical>,
    pub(in crate::render::glass) blur: (u32, f32),
}

fn sampled_wallpaper_texture<'a>(
    draw: &'a Draw<Texture>,
    texture: &Texture,
) -> Option<&'a Sampled<Texture>> {
    let sampled = match draw {
        Draw::Texture(sampled) => sampled,
        Draw::Effect {
            shader,
            input: Input::Texture(sampled),
            ..
        } if shader.name == rounded_texture::SHADER.name => sampled,
        _ => return None,
    };
    (sampled.image.same(texture) && sampled.transform == Transform::Normal).then_some(sampled)
}

fn src_within_bounds(src: Rectangle<f64, Buffer>, whole: Rectangle<f64, Buffer>) -> bool {
    src.size.w > 1.0
        && src.size.h > 1.0
        && src.loc.x >= -1e-4
        && src.loc.y >= -1e-4
        && src.loc.x + src.size.w <= whole.size.w + 1e-4
        && src.loc.y + src.size.h <= whole.size.h + 1e-4
}

fn wallpaper_virtual_geometry(
    draw: &Draw<Texture>,
    texture: &Texture,
    geometry: Rectangle<i32, Physical>,
) -> Option<Rectangle<i32, Physical>> {
    let sampled = sampled_wallpaper_texture(draw, texture)?;
    let (w, h) = texture.size();
    let whole = Rectangle::from_size((f64::from(w), f64::from(h)).into());
    if sampled.src == whole {
        return Some(geometry);
    }
    if !src_within_bounds(sampled.src, whole) {
        return None;
    }
    let virt_w = (f64::from(geometry.size.w) * whole.size.w / sampled.src.size.w).round() as i32;
    let virt_h = (f64::from(geometry.size.h) * whole.size.h / sampled.src.size.h).round() as i32;
    let virt_x = (f64::from(geometry.loc.x)
        - (sampled.src.loc.x / sampled.src.size.w) * f64::from(geometry.size.w))
    .round() as i32;
    let virt_y = (f64::from(geometry.loc.y)
        - (sampled.src.loc.y / sampled.src.size.h) * f64::from(geometry.size.h))
    .round() as i32;
    (virt_w > 0 && virt_h > 0)
        .then(|| Rectangle::new((virt_x, virt_y).into(), (virt_w, virt_h).into()))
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

fn element_overlaps_cluster(element: &OutputElement, cluster: &Cluster) -> bool {
    if is_transparent_noop(element) {
        return false;
    }
    let Some(area) = element.area() else {
        return false;
    };
    cluster
        .members
        .iter()
        .filter_map(|member| member.needed)
        .any(|needed| area.overlaps(needed))
}

enum WallpaperMatch {
    Pyramid(Rectangle<i32, Physical>, (u32, f32)),
    Frosted(Rectangle<i32, Physical>),
}

fn wallpaper_only_below(
    below: &[OutputElement],
    cluster: &Cluster,
    info: &wallpaper::PaintedInfo,
) -> Option<WallpaperMatch> {
    let half_gaussian = meridian_renderer::glass::is_half_gaussian(cluster.blur.0, cluster.blur.1);
    if info.fading || (cluster.blur.0 == 0 && !half_gaussian) {
        return None;
    }
    let element = below
        .iter()
        .find(|element| element_overlaps_cluster(element, cluster))?;
    if !wallpaper_covers_members(element, cluster) {
        return None;
    }
    if let Some(frosted) = &info.frosted
        && let Some(virtual_area) =
            wallpaper_virtual_geometry(&element.draw, &frosted.encoded, element.geometry)
    {
        return Some(WallpaperMatch::Frosted(virtual_area));
    }
    let is_wp = element.id == info.desktop || info.cards.contains(&element.id);
    let virtual_area = is_wp
        .then(|| wallpaper_virtual_geometry(&element.draw, &info.texture, element.geometry))
        .flatten()?;
    let blur = wallpaper_scale_blur(virtual_area, info.texture.size(), cluster.blur)?;
    Some(WallpaperMatch::Pyramid(virtual_area, blur))
}

pub(in crate::render::glass) fn try_wallpaper_backdrop(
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
    let (sampled, area, blur) = match wallpaper_only_below(below, cluster, info)? {
        WallpaperMatch::Frosted(area) => {
            let frosted = info.frosted.as_ref()?;
            let sampled = wallpaper::BlurredWallpaper {
                id: frosted.id,
                sharp: frosted.encoded.clone(),
                blur: frosted.linear.clone(),
                history: frosted.history.clone(),
            };
            (sampled, area, (WALLPAPER_FROST, 1.0))
        }
        WallpaperMatch::Pyramid(area, blur) => {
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
            (sampled, area, blur)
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
