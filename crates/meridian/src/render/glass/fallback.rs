use foldhash::HashMap;
use meridian_renderer::{
    canvas::GlassPane,
    geometry::Scale,
    glass::pane::{Contrast, Placed, fuse_glass_fallback},
    rounded::{Radii, RoundedRect},
};
use meridian_style::{Choices, Scheme, Style};
use wayland_server::{Resource, protocol::wl_surface::WlSurface};

use super::fill_element_index_map;
use crate::{
    canvas::with_canvas, compositor::with_states, render::OutputElement, scene::Id, settings::Look,
};

struct FallbackPalette<'a> {
    look: &'a Look,
    dark: Option<[f32; 4]>,
    light: Option<[f32; 4]>,
}

impl<'a> FallbackPalette<'a> {
    const fn new(look: &'a Look) -> Self {
        Self {
            look,
            dark: None,
            light: None,
        }
    }

    fn color_for(&mut self, contrast: Contrast) -> [f32; 4] {
        let dark = match contrast {
            Contrast::Dark | Contrast::AdaptiveDark => true,
            Contrast::Light | Contrast::Adaptive => false,
            Contrast::None | Contrast::Clear => self.look.dark,
        };
        let slot = if dark {
            &mut self.dark
        } else {
            &mut self.light
        };
        *slot.get_or_insert_with(|| {
            let color = Style::new(Choices {
                scheme: if dark { Scheme::Dark } else { Scheme::Light },
                accent: self.look.accent,
                surface_tint: self.look.surface_tint,
                ..Choices::default()
            })
            .sidebar
            .background;
            [color[0], color[1], color[2], 1.0]
        })
    }
}

/// Replaces unfrosted canvas glass markers in `elements` with opaque rounded
/// fallback surfaces (fusing any matching preceding translucent tint) when
/// glass rendering is disabled or suppressed for `canvases`.
pub fn fallback_canvas_panes(canvases: &[WlSurface], look: &Look, elements: &mut [OutputElement]) {
    let any_frosted = canvases.iter().filter(|s| s.is_alive()).any(|surface| {
        with_states(surface, |states| {
            with_canvas(states, |canvas| {
                canvas.model.glass.iter().any(|pane| pane.frost > 0)
            })
            .unwrap_or(false)
        })
    });
    if !any_frosted {
        return;
    }
    let mut index_by_id = HashMap::default();
    fill_element_index_map(elements, &mut index_by_id);
    let mut palette = FallbackPalette::new(look);
    for surface in canvases.iter().filter(|s| s.is_alive()) {
        with_states(surface, |states| {
            with_canvas(states, |canvas| {
                apply_fallback_panes(&canvas.model.glass, &mut palette, &index_by_id, elements);
            });
        });
    }
}

#[cfg(test)]
pub(super) fn apply_fallback_panes_with_look(
    panes: &[GlassPane],
    look: &Look,
    elements: &mut [OutputElement],
) {
    let mut index_by_id = HashMap::default();
    fill_element_index_map(elements, &mut index_by_id);
    let mut palette = FallbackPalette::new(look);
    apply_fallback_panes(panes, &mut palette, &index_by_id, elements);
}

fn apply_fallback_panes(
    panes: &[GlassPane],
    palette: &mut FallbackPalette<'_>,
    index_by_id: &HashMap<Id, usize>,
    elements: &mut [OutputElement],
) {
    for pane in panes {
        if pane.frost == 0 {
            continue;
        }
        let Some(&index) = index_by_id.get(&pane.id) else {
            continue;
        };
        let alpha = elements[index].alpha;
        let opacity = pane.placed.opacity * alpha;
        if opacity <= 0.0 {
            continue;
        }
        let clip = elements[index].clip;
        if let Some(cut) = clip
            && pane.placed.extent().to_i32_up().intersection(cut).is_none()
        {
            continue;
        }
        let placed = Placed {
            opacity,
            ..pane.placed
        };
        let fallback = palette.color_for(pane.contrast);
        let color = fuse_glass_fallback(elements, Some(index), &placed, clip, fallback);
        let [top_left, top_right, bottom_right, bottom_left] = pane.placed.radii;
        let mut replacement = RoundedRect::new(
            pane.id,
            pane.placed.rect.to_logical(Scale::from(1.0)),
            color,
            Radii {
                top_left,
                top_right,
                bottom_right,
                bottom_left,
            },
            opacity,
        )
        .element(Scale::from(1.0));
        if let Some(cut) = clip {
            replacement.clip_to(cut);
        }
        elements[index] = replacement;
    }
}
