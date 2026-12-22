use std::{cell::Cell, fmt, rc::Rc};

use meridian_style::Style;

use crate::{outputs::Output, surface::WindowState};

/// What a component's views are described in.
pub struct Context {
    pub(crate) style: Style,
    pub(crate) unfocused_style: Option<Rc<Style>>,
    pub(crate) clock_24h: bool,
    pub(crate) window: Option<WindowFacts>,
    pub(crate) size_read: Cell<bool>,
}

impl fmt::Debug for Context {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Context")
            .field("clock_24h", &self.clock_24h())
            .field("narrow", &self.narrow())
            .field("scale", &self.scale())
            .field("window_state", &self.window_state())
            .finish()
    }
}

#[derive(Clone, Default)]
pub(crate) struct WindowFacts {
    pub(crate) narrow: bool,
    pub(crate) scale: f32,
    pub(crate) size: Option<(f32, f32)>,
    pub(crate) state: WindowState,
    pub(crate) output: Option<Output>,
    pub(crate) sidebar_open: bool,
    pub(crate) sidebar_floating: bool,
    pub(crate) info_open: bool,
    pub(crate) info_floating: bool,
    pub(crate) bottom_clearance: f32,
    pub(crate) bottom_clearance_read: Option<Rc<Cell<bool>>>,
}

impl Context {
    pub(crate) const fn of(style: &Style) -> Self {
        Self {
            style: *style,
            unfocused_style: None,
            clock_24h: true,
            window: None,
            size_read: Cell::new(false),
        }
    }

    pub(crate) fn with_unfocused_style(mut self, unfocused_style: Option<Rc<Style>>) -> Self {
        self.unfocused_style = unfocused_style;
        self
    }

    pub(crate) const fn with_clock_24h(mut self, clock_24h: bool) -> Self {
        self.clock_24h = clock_24h;
        self
    }

    /// The style its surfaces are drawn in.
    pub fn style(&self) -> &Style {
        &self.style
    }

    /// Whether the session uses a 24-hour clock format.
    #[must_use]
    pub fn clock_24h(&self) -> bool {
        self.clock_24h
    }

    /// Whether an app's window is too narrow for a panel beside its
    /// page, which then shows one of them at a time; false for a
    /// component.
    pub fn narrow(&self) -> bool {
        self.window.as_ref().is_some_and(|window| window.narrow)
    }

    /// How many of its buffers' pixels a logical pixel of an app's window
    /// is, as the compositor last said; 1 before it says.
    pub fn scale(&self) -> f32 {
        self.window.as_ref().map_or(1.0, |window| window.scale)
    }

    /// How wide and tall an app's window was last laid out, once it
    /// has been.
    pub fn size(&self) -> Option<(f32, f32)> {
        self.size_read.set(true);
        self.window.as_ref().and_then(|window| window.size)
    }

    /// The compositor-reported state of an app's window.
    pub fn window_state(&self) -> WindowState {
        self.window
            .as_ref()
            .map(|window| window.state)
            .unwrap_or_default()
    }

    /// The display output the app's window is currently on, if known.
    pub fn output(&self) -> Option<&Output> {
        self.window
            .as_ref()
            .and_then(|window| window.output.as_ref())
    }

    /// Whether the compositor reports the window as suspended (hidden,
    /// minimized, or on another workspace).
    pub fn suspended(&self) -> bool {
        self.window_state().suspended
    }

    /// Whether the window is currently active.
    pub fn active(&self) -> bool {
        self.window_state().active
    }

    /// Whether the window is currently maximized.
    pub fn maximized(&self) -> bool {
        self.window_state().maximized
    }

    /// Whether the window is currently fullscreen.
    pub fn fullscreen(&self) -> bool {
        self.window_state().fullscreen
    }

    /// Whether the leading sidebar is currently visible.
    pub fn sidebar_open(&self) -> bool {
        self.window
            .as_ref()
            .is_some_and(|window| window.sidebar_open)
    }

    /// Whether the leading sidebar overlays the page (false when docked beside it).
    pub fn sidebar_floating(&self) -> bool {
        self.window
            .as_ref()
            .is_some_and(|window| window.sidebar_floating)
    }

    /// Whether the trailing info sidebar is currently visible.
    pub fn info_open(&self) -> bool {
        self.window.as_ref().is_some_and(|window| window.info_open)
    }

    /// Whether the trailing info sidebar overlays the page (false when docked beside it).
    pub fn info_floating(&self) -> bool {
        self.window
            .as_ref()
            .is_some_and(|window| window.info_floating)
    }

    /// Logical bottom clearance reserved on the active page for floating
    /// bottom bars, relocated toolbar controls, or selection action pills;
    /// `0.0` when nothing floats at the bottom.
    #[must_use]
    pub fn bottom_clearance(&self) -> f32 {
        let Some(window) = self.window.as_ref() else {
            return 0.0;
        };
        if let Some(read) = &window.bottom_clearance_read {
            read.set(true);
        }
        window.bottom_clearance
    }
}
