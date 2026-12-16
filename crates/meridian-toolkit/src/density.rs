//! Static UI density and submenu mode for the app being described.
//! Each app updates these from its active [`Style`] before building views,
//! keeping widget sizing and submenu style consistent across pointer, stylus,
//! and touch input.

use std::cell::Cell;

use meridian_style::{Density, DensityMetrics, Style};

thread_local! {
    static DENSITY: Cell<Density> = const { Cell::new(Density::Default) };
    static INLINE_SUBMENUS: Cell<bool> = const { Cell::new(false) };
}

/// Static density tier of the app currently being described.
#[must_use]
pub fn density() -> Density {
    DENSITY.get()
}

/// Control, toolbar, row, and menu dimensions for the active density tier.
#[must_use]
pub fn density_metrics() -> DensityMetrics {
    DENSITY.get().metrics()
}

/// Whether submenus open as slide-in pages inside the same menu card.
#[must_use]
pub fn inline_submenus() -> bool {
    INLINE_SUBMENUS.get()
}

pub(crate) fn describing(style: &Style) {
    DENSITY.set(style.density);
    INLINE_SUBMENUS.set(style.inline_submenus);
}

pub(crate) fn with_style<R>(style: &Style, f: impl FnOnce() -> R) -> R {
    struct Reset(Density, bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            DENSITY.set(self.0);
            INLINE_SUBMENUS.set(self.1);
        }
    }
    let _reset = Reset(
        DENSITY.replace(style.density),
        INLINE_SUBMENUS.replace(style.inline_submenus),
    );
    f()
}

#[cfg(test)]
pub(crate) fn with_density<R>(density: Density, f: impl FnOnce() -> R) -> R {
    struct Reset(Density);
    impl Drop for Reset {
        fn drop(&mut self) {
            DENSITY.set(self.0);
        }
    }
    let _reset = Reset(DENSITY.replace(density));
    f()
}

#[cfg(test)]
pub(crate) fn with_inline_submenus<R>(inline: bool, f: impl FnOnce() -> R) -> R {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            INLINE_SUBMENUS.set(self.0);
        }
    }
    let _reset = Reset(INLINE_SUBMENUS.replace(inline));
    f()
}
