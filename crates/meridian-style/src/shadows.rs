use crate::{Color, black};

/// A shadow of a rounded rectangle, as CSS's `box-shadow` has it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shadow {
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: Color,
}

pub(crate) const fn shadow(y: f32, blur: f32, color: Color) -> Shadow {
    Shadow {
        x: 0.0,
        y,
        blur,
        spread: 0.0,
        color,
    }
}

/// What each tier casts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shadows {
    /// Under a bar, and under what floats as one does: a pill, a menu, a
    /// popover, a tooltip, a toast.
    pub bar: Shadow,
    pub card: Shadow,
    pub dialog: Shadow,
}

impl Shadows {
    /// What a bar casts in every style.
    pub const BAR: Shadow = shadow(2.0, 8.0, black(0.11));
}

/// A window's shadow: two blurred copies of its rounded shape, and a sharp
/// line one pixel wide round it that keeps its edge clear on a light
/// background. Meridian casts it round the windows it frames, and an app
/// that frames its own window casts the same.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowShadow {
    pub layers: [ShadowLayer; 2],
    /// The line's black, from 0 to 1.
    pub outline: f32,
}

/// One blurred copy of a window's shape: grown by `spread` on every side,
/// its radius with it, then blurred by a Gaussian of `deviation`, in black
/// at `alpha`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShadowLayer {
    pub spread: f32,
    pub deviation: f32,
    pub alpha: f32,
}

impl WindowShadow {
    /// The focused window's in the light scheme: the shadow clients drawing
    /// their own frames draw, measured and fitted, so that frames drawn by
    /// Meridian and by clients look alike side by side.
    pub const ACTIVE: Self = Self {
        layers: [
            ShadowLayer {
                spread: 2.0,
                deviation: 2.2,
                alpha: 0.094,
            },
            ShadowLayer {
                spread: 7.0,
                deviation: 5.6,
                alpha: 0.12,
            },
        ],
        outline: 0.22,
    };
    /// Every other window's in the light scheme, fitted alike.
    pub const INACTIVE: Self = Self {
        layers: [
            ShadowLayer {
                spread: 7.6,
                deviation: 3.2,
                alpha: 0.039,
            },
            ShadowLayer {
                spread: -4.7,
                deviation: 6.6,
                alpha: 0.129,
            },
        ],
        outline: 0.15,
    };
    /// The focused window's in the dark scheme.
    pub const ACTIVE_DARK: Self = Self {
        outline: 0.90,
        ..Self::ACTIVE
    };
    /// Every other window's in the dark scheme.
    pub const INACTIVE_DARK: Self = Self {
        outline: 0.65,
        ..Self::INACTIVE
    };

    pub const fn of(active: bool, dark: bool) -> Self {
        match (active, dark) {
            (true, true) => Self::ACTIVE_DARK,
            (false, true) => Self::INACTIVE_DARK,
            (true, false) => Self::ACTIVE,
            (false, false) => Self::INACTIVE,
        }
    }
}

/// A window's inner 1 px specular rim: translucent white drawn inside its
/// rounded clip on top of the surface, shading from `top` to `bottom`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowRim {
    /// White alpha at the top edge, from 0 to 1.
    pub top: f32,
    /// White alpha at the bottom edge, from 0 to 1.
    pub bottom: f32,
}

impl WindowRim {
    /// Focused window's inner specular rim in the light scheme.
    pub const ACTIVE: Self = Self {
        top: 0.65,
        bottom: 0.45,
    };
    /// Unfocused window's softer inner specular rim in the light scheme.
    pub const INACTIVE: Self = Self {
        top: 0.40,
        bottom: 0.28,
    };
    /// Focused window's inner specular rim in the dark scheme.
    pub const ACTIVE_DARK: Self = Self {
        top: 0.38,
        bottom: 0.28,
    };
    /// Unfocused window's softer inner specular rim in the dark scheme.
    pub const INACTIVE_DARK: Self = Self {
        top: 0.22,
        bottom: 0.17,
    };

    pub const fn of(active: bool, dark: bool) -> Self {
        match (active, dark) {
            (true, true) => Self::ACTIVE_DARK,
            (false, true) => Self::INACTIVE_DARK,
            (true, false) => Self::ACTIVE,
            (false, false) => Self::INACTIVE,
        }
    }
}

/// Double-hairline border around a floating surface: a 1 physical pixel dark
/// outer outline paired with a 1 logical pixel vertical-gradient white inner
/// specular rim.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SurfaceRim {
    /// Outer dark hairline alpha, from 0 to 1.
    pub outline: f32,
    /// Inner translucent white specular rim shading from top to bottom.
    pub inner: WindowRim,
}

impl SurfaceRim {
    pub const fn of(active: bool, dark: bool) -> Self {
        Self {
            outline: WindowShadow::of(active, dark).outline,
            inner: WindowRim::of(active, dark),
        }
    }

    pub const fn floating(dark: bool) -> Self {
        Self::of(true, dark)
    }

    pub const fn outer_color(self) -> Color {
        black(self.outline)
    }

    pub const fn inner_top(self) -> Color {
        crate::white(self.inner.top)
    }

    pub const fn inner_bottom(self) -> Color {
        crate::white(self.inner.bottom)
    }
}
