//! Glass: parts of surfaces that what is behind them shows through,
//! blurred, as through a pane of frosted glass. Meridian's own
//! components set theirs on their canvases; apps asking for what is behind
//! them blurred, over ext-background-effect, get plain panes of it. The
//! renderer draws both.

use std::cell::Cell;

use meridian_style::{Choices, Scheme, Style, Tier};
use wayland_server::{Resource, protocol::wl_surface::WlSurface};

use crate::{
    background_effect::blur_region_of,
    compositor::{RegionAttributes, with_states},
    geometry::{Logical, Rectangle, Size},
    scene,
    state::State,
};

pub use crate::render::glass::{Contrast, Shape};

/// How many times what is behind is halved at most: the blur reaches about
/// twice as many pixels as it ends up smaller.
pub const MAX_FROST: u32 = 6;
const DEFAULT_FROST: u32 = 4;
// Caps client blur panes per surface to bound per-frame glass elements and draws.
pub(crate) const MAX_BLUR_SHAPES: usize = 32;

/// The look of a card the shell draws, with glass and without, in
/// Meridian's style, for what Meridian draws itself.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CardGlass {
    /// Premultiplied card-tier matte fill.
    pub tint: [f32; 4],
    /// Premultiplied bar-tier matte fill for pills, chips, and compact controls.
    pub bar_tint: [f32; 4],
    /// Premultiplied: the tint of a part on it selected, its text's color
    /// at 0.1, and the rim of a part set into it, as that one.
    pub selected: [f32; 4],
    pub inset_rim: [f32; 4],
    /// What is drawn on it: its text and icons.
    pub ink: [f32; 4],
    pub contrast: Contrast,
    /// Without glass: the card, and its rim.
    pub plain: [f32; 4],
    pub plain_rim: [f32; 4],
    /// Premultiplied: the tint of glass across all of an output.
    pub backdrop: [f32; 4],
    /// Premultiplied: destructive hover and pressed washes on lifted glass buttons.
    pub destructive: [f32; 4],
    pub destructive_pressed: [f32; 4],
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct CardGlassKey {
    dark: bool,
    accent: u32,
    glass_tint: u32,
    glass_clarity: u32,
    surface_tint: u32,
}

thread_local! {
    static CARD_GLASS_CACHE: Cell<[Option<(CardGlassKey, CardGlass)>; 2]> = const { Cell::new([None, None]) };
}

impl CardGlass {
    #[cfg(test)]
    pub fn of(dark: bool) -> Self {
        let defaults = Choices::default();
        Self::cached(
            dark,
            defaults.accent,
            defaults.glass_tint,
            defaults.glass_clarity,
            defaults.surface_tint,
        )
    }

    /// The card look for `look`'s style, clarity, and accent tints.
    pub fn for_look(look: &crate::settings::Look) -> Self {
        Self::cached(
            look.shell_is_dark(),
            look.accent,
            look.glass_tint,
            look.glass_clarity,
            look.surface_tint,
        )
    }

    fn cached(
        dark: bool,
        accent: u32,
        glass_tint: f32,
        glass_clarity: f32,
        surface_tint: f32,
    ) -> Self {
        let key = CardGlassKey {
            dark,
            accent,
            glass_tint: glass_tint.to_bits(),
            glass_clarity: glass_clarity.to_bits(),
            surface_tint: surface_tint.to_bits(),
        };
        let slot = usize::from(dark);
        CARD_GLASS_CACHE.with(|cache| {
            let mut entries = cache.get();
            if let Some((cached_key, card)) = entries[slot]
                && cached_key == key
            {
                return card;
            }
            let card = Self::in_style(&Style::new(Choices {
                scheme: if dark { Scheme::Dark } else { Scheme::Light },
                accent,
                glass_tint,
                glass_clarity,
                surface_tint,
                ..Choices::default()
            }));
            entries[slot] = Some((key, card));
            cache.set(entries);
            card
        })
    }

    fn in_style(style: &Style) -> Self {
        let bar = style.glass(Tier::Bar);
        let fill = premultiplied(bar.fill);
        Self {
            tint: fill,
            bar_tint: fill,
            selected: premultiplied(meridian_style::alpha(bar.foreground, 0.1)),
            inset_rim: premultiplied(style.inset().rim),
            ink: bar.foreground,
            contrast: if bar.dark_content {
                Contrast::Light
            } else {
                Contrast::Dark
            },
            plain: style.overlay.background,
            plain_rim: style.overlay.rim,
            backdrop: premultiplied(style.glass(Tier::Backdrop).fill),
            destructive: premultiplied(bar.destructive),
            destructive_pressed: premultiplied(meridian_style::alpha(
                style.destructive.background,
                0.9,
            )),
        }
    }

    /// The glass across all of an output of `size`, blurred the most.
    pub fn across(&self, size: Size<i32, Logical>) -> Glass {
        Glass {
            frost: MAX_FROST,
            ..self.under(size, 0)
        }
    }

    /// The glass under a lifted bar or pill of `size` rounded by `radius`.
    pub fn bar(&self, size: Size<i32, Logical>, radius: i32) -> Glass {
        Glass {
            frost: 2,
            ..self.under(size, radius)
        }
    }

    /// The glass under a card of `size` rounded by `radius`.
    pub fn under(&self, size: Size<i32, Logical>, radius: i32) -> Glass {
        Glass {
            shapes: vec![Shape {
                rect: Rectangle::from_size(size),
                radii: [radius; 4],
                opacity: 1.0,
            }],
            contrast: self.contrast,
            ..Glass::default()
        }
    }
}

pub(crate) fn premultiplied([red, green, blue, alpha]: meridian_style::Color) -> [f32; 4] {
    [red * alpha, green * alpha, blue * alpha, alpha]
}

/// The glass of a surface.
#[derive(Debug, Clone, PartialEq)]
pub struct Glass {
    pub shapes: Vec<Shape>,
    pub contrast: Contrast,
    /// From 1 to [`MAX_FROST`].
    pub frost: u32,
    /// Whether its edges bend what is behind: not those of a region an app
    /// asked to have blurred, which is cut into rectangles that are not
    /// shapes of its own, and whose app asked for a blur alone.
    pub bends: bool,
}

impl Default for Glass {
    fn default() -> Self {
        Self {
            shapes: Vec::new(),
            contrast: Contrast::None,
            frost: DEFAULT_FROST,
            bends: true,
        }
    }
}

/// The glass a surface shows, if any of it is: the region it asked to have
/// blurred behind it.
pub fn glass_of(surface: &WlSurface) -> Option<Glass> {
    with_states(surface, |states| {
        let size = scene::view_of(states)?.dst;
        let shapes = blurred(&blur_region_of(states)?, size);
        (!shapes.is_empty()).then(|| Glass {
            shapes,
            bends: false,
            ..Glass::default()
        })
    })
}

/// The glass a picture of a surface keeps as it shows last: the surface's
/// own, or its canvas' panes, whose look the first of them gives.
pub fn pictured_glass(surface: &WlSurface) -> Option<Glass> {
    glass_of(surface).or_else(|| {
        with_states(surface, |states| {
            crate::canvas::with_canvas(states, |canvas| {
                let first = canvas.model.glass.first()?;
                Some(Glass {
                    shapes: canvas.model.glass.iter().map(|pane| pane.shape).collect(),
                    contrast: first.contrast,
                    frost: first.frost,
                    bends: first.placed.at_edge != [true; 4],
                })
            })
            .flatten()
        })
    })
}

fn blurred(region: &RegionAttributes, size: Size<i32, Logical>) -> Vec<Shape> {
    let surface = Rectangle::from_size(size);
    region
        .rects()
        .filter_map(|rect| rect.intersection(surface))
        .filter(|rect| !rect.is_empty())
        .take(MAX_BLUR_SHAPES)
        .map(|rect| Shape {
            rect,
            radii: [0; 4],
            opacity: 1.0,
        })
        .collect()
}

impl State {
    pub(crate) fn glaze(&mut self, surface: &WlSurface) {
        self.shell.glazed.retain(Resource::is_alive);
        if !self.shell.glazed.contains(surface) {
            self.shell.glazed.push(surface.clone());
        }
    }
}

#[cfg(test)]
mod tests;
