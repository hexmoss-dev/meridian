use meridian_kms::{Commit, Device, Format, Plane, Request};

use super::{
    super::{
        overlay::{OnPlane, Overlay},
        yuv,
    },
    OPAQUE_FOURCCS, Screen, on_panel_area,
};
use crate::{
    geometry::{Physical, Rectangle, Size, Transform},
    render::{OutputElement, target::Target},
    scene::{self, ClientBuffer, Draw, Id, Sampled},
};

impl Screen {
    pub(in crate::backend::tty) fn overlays_changed(&self) -> bool {
        self.overlays.iter().any(Overlay::changed)
    }

    pub(in crate::backend::tty) fn has_active_overlays(&self) -> bool {
        self.overlays.iter().any(|overlay| !overlay.is_off())
    }

    /// Takes the windows of `elements` that go on overlay planes out of
    /// them, for the frame drawn to show what is under them, where
    /// `allowed`: those whose own buffer shows them as they are, opaque, with
    /// nothing over them, that stayed so for long enough, in layouts the card
    /// takes.
    pub fn assign_overlays(
        &mut self,
        device: &Device,
        elements: &mut Vec<OutputElement>,
        allowed: bool,
    ) {
        let on: Vec<Id> = self
            .overlays
            .iter()
            .filter_map(Overlay::committed_id)
            .collect();
        self.clear_overlay_planes();
        if self.overlays.is_empty() {
            return;
        }
        let fit: Vec<(Id, Rectangle<i32, Physical>)> = if allowed
            && self.target == Target::SDR
            && !self.modeset()
            && let Some(mode) = self.wanted.mode
        {
            let (width, height) = mode.size();
            let panel = Size::<i32, Physical>::from((i32::from(width), i32::from(height)));
            let whole = Rectangle::from_size(self.output.current_transform().transform_size(panel));
            elements
                .iter()
                .enumerate()
                .filter(|(index, element)| {
                    self.fits_overlay(device, element, whole)
                        && !elements[..*index]
                            .iter()
                            .any(|above| element_overlaps_overlay(above, element.geometry))
                })
                .map(|(_, element)| (element.id, element.geometry))
                .collect()
        } else {
            Vec::new()
        };
        let promoted = self.promotions.frame(&fit, &on);
        // A window on a plane stays on it; the rest take the planes left.
        let mut order: Vec<Id> = promoted
            .iter()
            .copied()
            .filter(|id| on.contains(id))
            .collect();
        order.extend(promoted.iter().copied().filter(|id| !on.contains(id)));
        for id in order {
            let Some(element) = elements.iter().find(|element| element.id == id) else {
                continue;
            };
            let Some(on_plane) = self.on_plane(device, element) else {
                continue;
            };
            let index = choose_overlay(
                &self.overlays,
                id,
                &promoted,
                on_plane.format,
                device.caps().fixed_bt601,
                &on_plane.held,
            );
            if let Some(index) = index {
                self.overlays[index].wanted = Some(on_plane);
            }
        }
        if self.overlays.iter().any(Overlay::untried) {
            let mut request = Request::new();
            let taken = self
                .overlays
                .iter()
                .try_for_each(|overlay| overlay.build(&mut request, self.crtc.handle, false))
                .is_ok_and(|()| device.test(&request, Commit::default()));
            if !taken {
                tracing::debug!("{} keeps its windows drawn", self.output.name());
                for overlay in &mut self.overlays {
                    if overlay.untried()
                        && let Some(on) = overlay.wanted.take()
                    {
                        self.promotions.refused(on.id);
                    }
                }
            }
        }
        let shown: Vec<Id> = self
            .overlays
            .iter()
            .filter_map(|overlay| overlay.wanted.as_ref().map(|on| on.id))
            .collect();
        elements.retain(|element| !shown.contains(&element.id));
    }

    fn fits_overlay(
        &self,
        device: &Device,
        element: &OutputElement,
        whole: Rectangle<i32, Physical>,
    ) -> bool {
        let Some((_, held)) =
            overlay_element_eligible(element, whole, self.output.current_transform())
        else {
            return false;
        };
        let format = held.dmabuf.format();
        any_overlay_fits(&self.overlays, format, device.caps().fixed_bt601, held)
            && !self
                .unscannable
                .iter()
                .any(|weak| *weak == held.dmabuf.weak())
    }

    fn on_plane(&mut self, device: &Device, element: &OutputElement) -> Option<OnPlane> {
        let Draw::Texture(sampled) = &element.draw else {
            return None;
        };
        let held = scene::client_buffer(element)?.clone();
        let (width, height) = self.wanted.mode?.size();
        let panel = Size::<i32, Physical>::from((i32::from(width), i32::from(height)));
        let dst = on_panel_area(element.geometry, self.output.current_transform(), panel);
        let framebuffer = self.framebuffer_of(device, &held.dmabuf)?;
        let format = held.dmabuf.format();
        let fixed = |value: f64| (value * 65536.0).round() as u64;
        let src = sampled.src;
        Some(OnPlane {
            id: element.id,
            framebuffer,
            format,
            src: [
                fixed(src.loc.x),
                fixed(src.loc.y),
                fixed(src.size.w),
                fixed(src.size.h),
            ],
            dst,
            held,
        })
    }
}

fn element_overlaps_overlay(above: &OutputElement, target: Rectangle<i32, Physical>) -> bool {
    let Some(area) = above.area() else {
        return false;
    };
    if !area.overlaps(target) {
        return false;
    }
    !above.hole.is_some_and(|hole| hole.contains_rect(target))
}

fn overlay_element_eligible(
    element: &OutputElement,
    whole: Rectangle<i32, Physical>,
    turn: Transform,
) -> Option<(&Sampled<meridian_vulkan::Texture>, &ClientBuffer)> {
    if element.rotation.is_some() {
        return None;
    }
    let Draw::Texture(sampled) = &element.draw else {
        return None;
    };
    let held = scene::client_buffer(element)?;
    let format = held.dmabuf.format();
    let opaque = OPAQUE_FOURCCS.contains(&format.fourcc)
        || element
            .opaque
            .iter()
            .any(|region| region.contains_rect(element.geometry));
    let ok = !element.geometry.is_empty()
        && whole.contains_rect(element.geometry)
        && element.alpha.to_bits() == 1.0f32.to_bits()
        && element
            .clip
            .is_none_or(|clip| clip.contains_rect(element.geometry))
        && sampled.transform == turn
        && !held.dmabuf.y_inverted()
        && !sampled.src.is_empty()
        && opaque;
    ok.then_some((sampled, held))
}

fn overlay_takes(plane: &Plane, format: Format, fixed_bt601: bool, held: &ClientBuffer) -> bool {
    plane.takes(format) && yuv::reads_rightly(plane, fixed_bt601, held)
}

fn any_overlay_fits(
    overlays: &[Overlay],
    format: Format,
    fixed_bt601: bool,
    held: &ClientBuffer,
) -> bool {
    overlays
        .iter()
        .any(|overlay| overlay_takes(&overlay.plane, format, fixed_bt601, held))
}

fn choose_overlay(
    overlays: &[Overlay],
    id: Id,
    promoted: &[Id],
    format: Format,
    fixed_bt601: bool,
    held: &ClientBuffer,
) -> Option<usize> {
    let free = |overlay: &Overlay| {
        overlay.wanted.is_none()
            && overlay_takes(&overlay.plane, format, fixed_bt601, held)
            && overlay
                .committed_id()
                .is_none_or(|shown| shown == id || !promoted.contains(&shown))
    };
    overlays
        .iter()
        .position(|overlay| overlay.committed_id() == Some(id) && free(overlay))
        .or_else(|| overlays.iter().position(free))
}

#[cfg(test)]
mod tests;
