/// What a window is and how it opens.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
#[non_exhaustive]
pub struct WindowOptions {
    pub title: String,
    /// The name of its desktop entry, without `.desktop`.
    pub app_id: String,
    /// Distinguishes a secondary window from the app's other windows for
    /// compositor-side size and placement persistence (`xdg-toplevel-tag-v1`).
    /// Empty tags are ignored.
    pub tag: Option<String>,
    /// In logical pixels, until the compositor or the person sizes it; 0
    /// along an axis for the room its view takes.
    pub size: (u32, u32),
    /// The least it can be made, in logical pixels; 0 along an axis for
    /// the least its view takes.
    pub min_size: (u32, u32),
    /// The most it can be made, in logical pixels; 0 along an axis leaves
    /// that axis unbounded.
    pub max_size: (u32, u32),
    /// Whether the window can be resized interactively. When `false`, both
    /// `min_size` and `max_size` lock to the window's resolved size and
    /// maximizing is disabled.
    pub resizable: bool,
    /// Opens maximized when true.
    pub maximized: bool,
    /// The window of another program it is a dialog of, by the handle that
    /// program exported it with.
    pub parent: Option<String>,
    /// Another window of this same component it is transient for, by its
    /// surface [`crate::Key`]: sets `xdg_toplevel::set_parent` so the window
    /// keeps its own size without colliding with the app's remembered size.
    pub parent_window: Option<crate::view::Key>,
    /// Its parent cannot be used while it is open.
    pub modal: bool,
    /// How round its corners are, and its shadow, in logical pixels, for
    /// a window whose view is a card rounded so; 0 for as Meridian rounds
    /// windows.
    pub corners: u32,
}

impl Default for WindowOptions {
    fn default() -> Self {
        Self {
            title: String::new(),
            app_id: String::new(),
            tag: None,
            size: (0, 0),
            min_size: (0, 0),
            max_size: (0, 0),
            resizable: true,
            maximized: false,
            parent: None,
            parent_window: None,
            modal: false,
            corners: 0,
        }
    }
}

impl WindowOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    pub fn app_id(mut self, app_id: impl Into<String>) -> Self {
        self.app_id = app_id.into();
        self
    }

    /// Sets the window's `xdg-toplevel-tag-v1` tag so the compositor tracks
    /// its saved size and maximized state separately from other windows of the
    /// same app.
    pub fn tag(mut self, tag: impl Into<String>) -> Self {
        self.tag = Some(tag.into());
        self
    }

    pub fn size(mut self, width: u32, height: u32) -> Self {
        self.size = (width, height);
        self
    }

    pub fn min_size(mut self, width: u32, height: u32) -> Self {
        self.min_size = (width, height);
        self
    }

    pub fn max_size(mut self, width: u32, height: u32) -> Self {
        self.max_size = (width, height);
        self
    }

    pub fn resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }

    pub(crate) fn is_fixed_size(&self) -> bool {
        !self.resizable
            || (self.max_size.0 > 0 && self.max_size.1 > 0 && self.min_size == self.max_size)
    }

    pub fn maximized(mut self, maximized: bool) -> Self {
        self.maximized = maximized;
        self
    }

    pub fn parent(mut self, parent: impl Into<String>) -> Self {
        self.parent = Some(parent.into());
        self
    }

    pub fn parent_window(mut self, parent_window: crate::view::Key) -> Self {
        self.parent_window = Some(parent_window);
        self
    }

    pub fn modal(mut self, modal: bool) -> Self {
        self.modal = modal;
        self
    }

    pub fn corners(mut self, corners: u32) -> Self {
        self.corners = corners;
        self
    }
}
