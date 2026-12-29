//! Content-only snapshot held during a collapsing programmatic window resize
//! (`Kind::Resize`) to paint the receding strips outside the live client
//! surface without stretching or overlapping it.

use std::time::Instant;

use meridian_vulkan::{Renderer, Texture, VulkanError};

use super::draw;
use crate::{
    animation::Pose,
    color::Conversion,
    geometry::{Logical, Physical, Rectangle, Scale, Size, Transform},
    render::{
        Assets, OutputElement, Painter, Place,
        rounded::{Radii, rounded_surface},
        target::Target,
    },
    scene::{Draw, Element, Id, Sampled},
    settings::Look,
    typeset::Typesetter,
    window::Window,
};

/// Content-only, square-cornered snapshot of a window captured right before a
/// collapsing programmatic self-resize commits its smaller surface.
#[derive(Debug)]
pub struct Resized {
    ids: [Id; 2],
    texture: Texture,
    content_size: Size<i32, Logical>,
}

impl Resized {
    /// Draws `window`'s content (no titlebar, border, shadow, or rounded
    /// corner cuts) at `scale`, expanded to at least `min_content_size` when
    /// chained mid-collapse shrinks already hold a larger snapshot.
    ///
    /// # Errors
    /// When the renderer cannot allocate or draw into the snapshot texture.
    #[expect(
        clippy::too_many_arguments,
        reason = "renderer, assets, look, window, modal dim state, size floor, scale, and glass callback"
    )]
    pub fn take(
        renderer: &mut Renderer,
        assets: &Assets,
        look: (&Look, &Typesetter),
        window: &mut Window,
        blocked: bool,
        min_content_size: Size<i32, Logical>,
        scale: f64,
        glaze: impl FnOnce(&mut Renderer, Size<i32, Physical>, &mut Vec<OutputElement>),
    ) -> Result<Option<Self>, VulkanError> {
        let old_content = window.geometry().size;
        let content_size = Size::from((
            old_content.w.max(min_content_size.w),
            old_content.h.max(min_content_size.h),
        ));
        if content_size.w <= 0 || content_size.h <= 0 {
            return Ok(None);
        }
        let size: Size<i32, Physical> = content_size.to_f64().to_physical(scale).to_i32_ceil();
        if size.w <= 0 || size.h <= 0 {
            return Ok(None);
        }
        let content_origin = window.content_origin();
        let titlebar = window.titlebar_height();
        let pose = Pose {
            frame: Rectangle::new(
                window.location.to_f64(),
                (
                    f64::from(content_size.w),
                    f64::from(content_size.h + titlebar),
                )
                    .into(),
            ),
            alpha: 1.0,
            round: 0.0,
            rotation: 0.0,
        };
        let place = Place {
            origin: content_origin,
            scale: Scale::from(scale),
            area: Some(Rectangle::from_size(size)),
        };
        let mut painter = Painter::new(renderer, assets, look, &Target::SDR, place, Instant::now());
        painter.window_content_snapshot(window, pose, f32::from(u8::from(blocked)));
        let mut elements = painter.finished();
        glaze(renderer, size, &mut elements);
        Ok(Some(Self {
            ids: [Id::new(), Id::new()],
            texture: draw(renderer, size, elements)?,
            content_size,
        }))
    }

    /// Emits up to two disjoint strips (bottom and right) covering the region
    /// of `whole` that lies outside the live `live_size` client surface,
    /// rounded against `whole` with `radii`.
    #[expect(
        clippy::too_many_arguments,
        reason = "output placement, animated bounds, live content size, radii, opacity, corner mode, and HDR conversion"
    )]
    pub(in crate::render) fn elements(
        &self,
        place: Place,
        whole: Rectangle<i32, Physical>,
        live_size: Size<i32, Logical>,
        radii: Radii,
        alpha: f32,
        simple_corners: bool,
        sdr: Option<Conversion>,
    ) -> [Option<OutputElement>; 2] {
        let live_end =
            (whole.loc.to_f64() + live_size.to_f64().to_physical(place.scale)).to_i32_round();
        let whole_right = whole.loc.x + whole.size.w;
        let whole_bottom = whole.loc.y + whole.size.h;
        let live_right = live_end.x.clamp(whole.loc.x, whole_right);
        let live_bottom = live_end.y.clamp(whole.loc.y, whole_bottom);
        let bottom_strip = (whole_bottom > live_bottom).then(|| {
            Rectangle::new(
                (whole.loc.x, live_bottom).into(),
                (whole.size.w, whole_bottom - live_bottom).into(),
            )
        });
        let right_strip = (whole_right > live_right && live_bottom > whole.loc.y).then(|| {
            Rectangle::new(
                (live_right, whole.loc.y).into(),
                (whole_right - live_right, live_bottom - whole.loc.y).into(),
            )
        });
        let snap_end = (whole.loc.to_f64() + self.content_size.to_f64().to_physical(place.scale))
            .to_i32_round();
        let snap_rect = Rectangle::new(whole.loc, (snap_end - whole.loc).to_size());
        let (tex_w, tex_h) = self.texture.size();
        let tex_scale = (
            f64::from(tex_w) / f64::from(snap_rect.size.w.max(1)),
            f64::from(tex_h) / f64::from(snap_rect.size.h.max(1)),
        );
        [
            bottom_strip.and_then(|strip| {
                self.strip_element(
                    self.ids[0],
                    strip,
                    snap_rect,
                    tex_scale,
                    whole,
                    radii,
                    alpha,
                    simple_corners,
                    sdr,
                )
            }),
            right_strip.and_then(|strip| {
                self.strip_element(
                    self.ids[1],
                    strip,
                    snap_rect,
                    tex_scale,
                    whole,
                    radii,
                    alpha,
                    simple_corners,
                    sdr,
                )
            }),
        ]
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "element id, strip rect, snapshot mapping, clip shape, opacity, corner mode, and HDR conversion"
    )]
    fn strip_element(
        &self,
        id: Id,
        strip: Rectangle<i32, Physical>,
        snap_rect: Rectangle<i32, Physical>,
        (scale_x, scale_y): (f64, f64),
        whole: Rectangle<i32, Physical>,
        radii: Radii,
        alpha: f32,
        simple_corners: bool,
        sdr: Option<Conversion>,
    ) -> Option<OutputElement> {
        let dst = strip.intersection(snap_rect)?;
        if dst.is_empty() {
            return None;
        }
        let src = Rectangle::new(
            (
                f64::from(dst.loc.x - snap_rect.loc.x) * scale_x,
                f64::from(dst.loc.y - snap_rect.loc.y) * scale_y,
            )
                .into(),
            (
                f64::from(dst.size.w) * scale_x,
                f64::from(dst.size.h) * scale_y,
            )
                .into(),
        );
        let mut element = Element::new(
            id,
            dst,
            Draw::Texture(Sampled {
                image: self.texture.clone(),
                src,
                transform: Transform::Normal,
                content: None,
            }),
        );
        element.alpha = alpha;
        let element = rounded_surface(element, whole.to_f64(), radii, false, simple_corners, sdr);
        Some(element.clipped(whole))
    }
}
