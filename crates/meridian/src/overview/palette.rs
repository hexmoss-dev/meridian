//! Visual constants and dark/light colors for overview chrome and backdrop.

/// How far the highlight reaches out around the selected window.
pub const HIGHLIGHT: f64 = 5.0;
/// Width of the crisp specular catchlight rim around the glass highlight halo.
pub const HIGHLIGHT_RIM: f64 = 1.5;
/// Premultiplied: white, faint.
pub const HIGHLIGHT_COLOR: [f32; 4] = [0.3, 0.3, 0.3, 0.3];
/// Premultiplied: subtle dark halo for light mode.
pub const LIGHT_HIGHLIGHT_COLOR: [f32; 4] = [0.0, 0.0, 0.0, 0.22];
const DARK_GLASS_HIGHLIGHT: [f32; 4] = [0.22, 0.23, 0.26, 0.28];
const LIGHT_GLASS_HIGHLIGHT: [f32; 4] = [0.10, 0.12, 0.16, 0.14];
const DARK_GLASS_HIGHLIGHT_RIM: [f32; 4] = [0.76, 0.78, 0.82, 0.82];
const LIGHT_GLASS_HIGHLIGHT_RIM: [f32; 4] = [0.10, 0.12, 0.16, 0.42];
/// Premultiplied black over the wallpaper blurred behind the overview.
pub const DIM_COLOR: [f32; 4] = [0.0, 0.0, 0.0, 0.4];
/// Premultiplied cool light frost over the blurred wallpaper in light mode.
pub const LIGHT_DIM_COLOR: [f32; 4] = [0.33, 0.335, 0.345, 0.36];
/// How far the ring reaches out around the workspace shown, and the one a
/// window would be dropped on.
pub const WORKSPACE_RING: f64 = 3.0;
/// Across the dot on a workspace with a window wanting attention, and how
/// far in from the corner of its picture.
pub const ATTENTION_MARK: f64 = 10.0;
pub const ATTENTION_INSET: f64 = 6.0;

pub const fn backdrop_color(dark: bool) -> [f32; 4] {
    if dark { DIM_COLOR } else { LIGHT_DIM_COLOR }
}

pub const fn highlight_color(dark: bool) -> [f32; 4] {
    if dark {
        HIGHLIGHT_COLOR
    } else {
        LIGHT_HIGHLIGHT_COLOR
    }
}

pub const fn glass_highlight_fill(dark: bool) -> [f32; 4] {
    if dark {
        DARK_GLASS_HIGHLIGHT
    } else {
        LIGHT_GLASS_HIGHLIGHT
    }
}

pub const fn glass_highlight_rim(dark: bool) -> [f32; 4] {
    if dark {
        DARK_GLASS_HIGHLIGHT_RIM
    } else {
        LIGHT_GLASS_HIGHLIGHT_RIM
    }
}
