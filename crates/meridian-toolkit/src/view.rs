//! What a component shows, described anew from its state each time it
//! changes: boxes of other views, labels, and how each is laid out and
//! painted.

mod build;
mod events;
mod handlers;
mod layout;
mod look;
mod making;
mod map;
mod pictured;
pub(crate) mod widget;

pub(crate) use build::{
    NARROW, WIDE, form, form_row, owned_stack, owned_tabs_stack, side_panel, view as view_of,
};
pub use build::{
    carousel, centered_row, column, columns, desktop_icon, empty, entry, first_fitting,
    fitted_image, fitted_picture, fitted_picture_bytes, frame_sink, frame_sink_contain,
    frame_sink_exact, frame_sink_with, grid, icon, image, image_part, label, lazy_grid, lazy_list,
    marquee, memo, overlay, password_entry, path, picture, picture_bytes, pixel_path, responsive,
    row, scroll, spinner, stack, themed_icon, thumbnail, tinted_image, with_style, wrap_box,
};
pub(crate) use events::Carry;
pub use events::{
    Band, Drag, DragData, DragPhase, DragPreview, DropAction, DropData, DropEvent, DropPhase,
    Fellow, Finger, ImeEvent, ImeHandle, Keystroke, Modifiers, Phase, Pinch, PointerButton,
    PointerEvent, ScrollDelta, ScrollSource, TextPurpose, Touch,
};
pub(crate) use handlers::{
    CarriedData, Carries, DirectIme, Edited, HandlerBox, Handlers, LazyPopover, MakesIcon,
    MenuSwitch, MenuTrigger, Popover, PopoverOptions, RunHandlers, ScrollPastTop, Sink,
};
pub use handlers::{Placed, Side};
pub use layout::{Align, Axis, FrameFit, Insets, Length, ScrollBounds};
pub(crate) use layout::{
    Alternate, Boxed, Cell, Columns, Corner, FormPart, Grid, Layout, LazyGrid, LazyList, Scroll,
    ScrollOffsetTarget, ScrollTo, Stack, When, Wrap,
};
pub(crate) use look::{
    Arrival, BarEnds, CornerClearance, CornerScaling, FadePose, FadeTransition, GlassScope, Leap,
    Look, LookBox, Slide, SurfaceAdapt, Wave,
};
pub use look::{BoxShadow, Fill, Glass, Paint};
use making::Kept;
pub(crate) use making::{MadeInStyle, Making};
pub(crate) use map::MapperMeta;
pub(crate) use pictured::{Entry, Icon, Label, Path, Pictured};
pub use pictured::{Segment, TextSpan, Trace};
pub(crate) use widget::with_alternate;
pub use widget::{
    __extend_views, __into_view, __views_vec, IntoView, Widget, WidgetAccess, WidgetInput,
    WidgetLayout, WidgetLook, WidgetMaterial, WidgetMotion,
};

use std::{
    fmt,
    hash::{BuildHasher, Hash},
    panic::Location,
    rc::Rc,
};

use meridian_motion::Spring;
use meridian_style::Style;
pub use xkbcommon::xkb::Keysym;

use crate::access::Access;
pub use crate::entry::Secret;

/// Names a view among its siblings, so that it keeps what it is shown
/// with while they come and go around it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key(u64);

impl Key {
    /// Hashes `value` with deterministic fixed keys into a stable [`Key`].
    pub fn of(value: impl Hash) -> Self {
        // A hasher with fixed keys: the same value names the same view
        // each time it is described.
        Self(std::hash::BuildHasherDefault::<std::hash::DefaultHasher>::default().hash_one(value))
    }

    pub(crate) const fn raw(self) -> u64 {
        self.0
    }
}

/// What a press asks of the window a view is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum WindowControl {
    /// As large as it goes, or back as it was.
    Maximize,
    /// Out of sight, until it is brought back.
    Minimize,
}

/// What the pointer looks like: the arrow, a hand over what opens, a
/// caret over text, a cross to choose a point, arrows to move or to resize
/// by an edge or a corner, and a hand to grab and holding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum Cursor {
    #[default]
    Default,
    Pointer,
    Text,
    Crosshair,
    Move,
    Grab,
    Grabbing,
    NotAllowed,
    NorthResize,
    NorthEastResize,
    EastResize,
    SouthEastResize,
    SouthResize,
    SouthWestResize,
    WestResize,
    NorthWestResize,
    /// Across, to widen or narrow a column.
    ColumnResize,
    /// Down, to heighten or shorten a row.
    RowResize,
    /// All-direction scroll cursor.
    AllScroll,
    /// None: the pointer hidden while it rests over what is watched.
    Hidden,
}

#[derive(Default)]
struct CursorHandleInner {
    cursor: std::cell::Cell<Cursor>,
    on_change: std::cell::RefCell<Option<Rc<dyn Fn()>>>,
}

/// Handle to update a hovered widget's pointer cursor without rebuilding views.
#[derive(Clone, Default)]
pub struct CursorHandle(Rc<CursorHandleInner>);

impl fmt::Debug for CursorHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CursorHandle")
            .field("cursor", &self.get())
            .finish()
    }
}

impl CursorHandle {
    /// Creates a dynamic cursor handle initialized to `cursor`.
    pub fn new(cursor: Cursor) -> Self {
        Self(Rc::new(CursorHandleInner {
            cursor: std::cell::Cell::new(cursor),
            on_change: std::cell::RefCell::new(None),
        }))
    }

    /// Returns the currently active [`Cursor`] shape.
    pub fn get(&self) -> Cursor {
        self.0.cursor.get()
    }

    /// Updates the active [`Cursor`] shape and notifies the compositor when changed.
    pub fn set(&self, cursor: Cursor) {
        if self.0.cursor.replace(cursor) != cursor
            && let Some(notify) = self.0.on_change.borrow().clone()
        {
            notify();
        }
    }

    pub(crate) fn bind(&self, notify: Rc<dyn Fn()>) {
        *self.0.on_change.borrow_mut() = Some(notify);
    }
}

pub(crate) enum Kind<M> {
    Boxed(Boxed<M>),
    Form(FormPart, Vec<View<M>>),
    Overlay(Vec<View<M>>),
    SidePanel(Box<(crate::tree::SidePanel, Vec<View<M>>)>),
    Centred(Vec<View<M>>),
    Grid(Box<Grid<M>>),
    Columns(Box<Columns<M>>),
    Wrap(Box<Wrap<M>>),
    Stack(Box<Stack<M>>),
    Scroll(Box<Scroll<M>>),
    LazyGrid(Box<LazyGrid<M>>),
    LazyList(Box<LazyList<M>>),
    Label(Box<Label>),
    Icon(Box<Icon>),
    Picture(Pictured),
    Spinner,
    Path(Box<Path>),
    Levels(Box<crate::levels::LevelsSpec>),
    CodeEditor(Box<crate::code_editor::CodeEditorSpec<M>>),
    RichText(Box<crate::rich_text::RichTextSpec<M>>),
    Marquee(Box<View<M>>, f32),
    Entry(Box<Entry>),
    Empty,
    Kept(Box<dyn Making<M>>),
    Styled(MadeInStyle<M>),
}

impl<M> Kind<M> {
    pub(crate) fn children(&self) -> Option<&[View<M>]> {
        match self {
            Self::Boxed(Boxed { children, .. })
            | Self::Overlay(children)
            | Self::Centred(children)
            | Self::Form(_, children) => Some(children),
            Self::SidePanel(panel) => Some(&panel.1),
            Self::Grid(grid) => Some(&grid.children),
            Self::Columns(columns) => Some(&columns.children),
            Self::Wrap(wrap) => Some(&wrap.children),
            Self::Stack(stack) => Some(&stack.children),
            _ => None,
        }
    }

    pub(crate) fn children_mut(&mut self) -> Option<&mut [View<M>]> {
        match self {
            Self::Boxed(Boxed { children, .. })
            | Self::Overlay(children)
            | Self::Centred(children)
            | Self::Form(_, children) => Some(children),
            Self::SidePanel(panel) => Some(&mut panel.1),
            Self::Grid(grid) => Some(&mut grid.children),
            Self::Columns(columns) => Some(&mut columns.children),
            Self::Wrap(wrap) => Some(&mut wrap.children),
            Self::Stack(stack) => Some(&mut stack.children),
            _ => None,
        }
    }
}

/// A view: what it shows, how it is laid out and painted. `M` is what
/// the component is told of when it is used.
#[must_use]
pub struct View<M> {
    pub(crate) key: Option<Key>,
    pub(crate) site: &'static Location<'static>,
    pub(crate) styling: Vec<Styling>,
    pub(crate) kind: Kind<M>,
    pub(crate) layout: Layout,
    pub(crate) look: LookBox,
    pub(crate) handlers: HandlerBox<M>,
    pub(crate) popover: Option<Popover<M>>,
    pub(crate) popover_options: Option<Box<PopoverOptions<M>>>,
    pub(crate) alternate: Option<Box<Alternate>>,
}

pub(crate) type Styling = Box<dyn FnOnce(&mut Layout, &mut Look, &Style)>;

impl<M> View<M> {
    pub(crate) fn look_mut(&mut self) -> &mut Look {
        self.look.get_or_insert()
    }

    pub(crate) fn has_modal(&self) -> bool {
        if self.handlers.modal() {
            return true;
        }
        if let Some(children) = self.kind.children() {
            return children.iter().any(Self::has_modal);
        }
        match &self.kind {
            Kind::Scroll(scroll) => scroll.content.has_modal(),
            Kind::Marquee(inner, _) => inner.has_modal(),
            _ => false,
        }
    }

    pub(crate) fn handlers_mut(&mut self) -> &mut Handlers<M> {
        self.handlers.get_or_insert()
    }

    pub(crate) fn run_mut(&mut self) -> &mut RunHandlers {
        self.handlers_mut().run.get_or_insert_with(Box::default)
    }

    pub(crate) fn popover_options_mut(&mut self) -> &mut PopoverOptions<M> {
        self.popover_options.get_or_insert_with(Box::default)
    }

    /// Its look set as `set` sets it: at once, or after the styling it
    /// waits on, so that what is said of it later still wins.
    fn looks(mut self, set: impl FnOnce(&mut Look) + 'static) -> Self {
        if self.styling.is_empty() {
            set(self.look_mut());
        } else {
            self.styling.push(Box::new(move |_, look, _| set(look)));
        }
        self
    }

    pub(crate) fn styled(mut self, styling: impl FnOnce(&mut Look, &Style) + 'static) -> Self {
        self.styling
            .push(Box::new(move |_, look, style| styling(look, style)));
        self
    }

    pub(crate) fn styled_layout(
        mut self,
        styling: impl FnOnce(&mut Layout, &mut Look, &Style) + 'static,
    ) -> Self {
        self.styling.push(Box::new(styling));
        self
    }

    pub(crate) fn spacing(mut self, spacing: f32) -> Self {
        match &mut self.kind {
            Kind::Boxed(boxed) => boxed.spacing = spacing,
            Kind::Grid(grid) => grid.spacing = [spacing; 2],
            Kind::Columns(columns) => columns.spacing = [spacing; 2],
            Kind::Wrap(wrap) => wrap.spacing = [spacing; 2],
            Kind::LazyGrid(grid) => grid.spacing = [spacing; 2],
            Kind::LazyList(list) => list.spacing = spacing,
            _ => {}
        }
        self
    }

    pub(crate) fn grid_spacing(mut self, columns: f32, rows: f32) -> Self {
        match &mut self.kind {
            Kind::Grid(grid) => grid.spacing = [columns, rows],
            Kind::Columns(shown) => shown.spacing = [columns, rows],
            Kind::Wrap(wrap) => wrap.spacing = [columns, rows],
            Kind::LazyGrid(grid) => grid.spacing = [columns, rows],
            _ => {}
        }
        self
    }

    pub(crate) fn item_width(mut self, min: f32, max: f32) -> Self {
        if let Kind::Wrap(wrap) = &mut self.kind {
            wrap.item_width = Some((min.max(1.0), max.max(min.max(1.0))));
        }
        self
    }

    pub(crate) fn fit_columns(mut self, least: usize, most: usize) -> Self {
        if let Kind::LazyGrid(grid) = &mut self.kind {
            grid.fit = Some((least.max(1), most.max(least).max(1)));
        }
        self
    }

    pub(crate) fn keep_cell_width(mut self) -> Self {
        if let Kind::LazyGrid(grid) = &mut self.kind {
            grid.kept_width = true;
        }
        self
    }

    pub(crate) fn raised(mut self, at: Option<usize>) -> Self {
        if let Kind::LazyGrid(grid) = &mut self.kind {
            grid.raised = at;
        }
        self
    }

    pub(crate) fn scrolled_to(mut self, index: usize, generation: impl Hash) -> Self {
        match &mut self.kind {
            Kind::LazyGrid(grid) => {
                grid.scroll_to = Some((Key::of(generation), ScrollTo::Start(index)));
            }
            Kind::LazyList(list) => {
                list.scroll_to = Some((Key::of(generation), ScrollTo::Start(index)));
            }
            _ => {}
        }
        self
    }

    pub(crate) fn brought_into_sight(
        mut self,
        first: usize,
        last: usize,
        generation: impl Hash,
    ) -> Self {
        match &mut self.kind {
            Kind::LazyGrid(grid) => {
                grid.scroll_to = Some((Key::of(generation), ScrollTo::Sight(first, last)));
            }
            Kind::LazyList(rows) => {
                rows.scroll_to = Some((Key::of(generation), ScrollTo::Sight(first, last)));
            }
            _ => {}
        }
        self
    }

    pub(crate) fn grows_to(mut self, most: f32) -> Self {
        if let Kind::Scroll(scroll) = &mut self.kind {
            scroll.grows = Some(most);
        }
        self
    }

    pub(crate) fn scroll_offset(
        mut self,
        offset: f32,
        generation: impl Hash,
        animate: bool,
    ) -> Self {
        if let Kind::Scroll(scroll) = &mut self.kind {
            scroll.scroll_to = Some(ScrollOffsetTarget {
                generation: Key::of(generation),
                offset,
                animate,
            });
        }
        self
    }

    pub(crate) fn preserve_anchor(mut self) -> Self {
        if let Kind::Scroll(scroll) = &mut self.kind {
            scroll.preserve_anchor = true;
        }
        self
    }

    pub(crate) fn hide_scrollbar(mut self) -> Self {
        if let Kind::Scroll(scroll) = &mut self.kind {
            scroll.hide_scrollbar = true;
        }
        self
    }

    pub(crate) fn scroll_cross_bleed(mut self, start: f32, end: f32) -> Self {
        if let Kind::Scroll(scroll) = &mut self.kind {
            scroll.cross_bleed = (start.max(0.0), end.max(0.0));
        }
        self
    }

    pub(crate) fn scroll_edge_fade(mut self, fade: f32) -> Self {
        if let Kind::Scroll(scroll) = &mut self.kind {
            scroll.edge_fade = if fade.is_finite() { fade.max(0.0) } else { 0.0 };
        }
        self
    }

    pub(crate) fn hover_scope(mut self) -> Self {
        self.look_mut().hover_scope = true;
        self
    }

    pub(crate) fn reveal_on_hover(mut self) -> Self {
        self.look_mut().reveal_on_hover = true;
        self
    }

    pub(crate) fn min_touch_target(mut self) -> Self {
        self.handlers_mut().touch_min_target = true;
        self
    }

    /// Pins `header` below the scroll view's top clearance (`covered`),
    /// offsetting scrolled content below it so nothing is overlapped.
    pub(crate) fn pinned_header(mut self, header: View<M>) -> Self {
        if let Kind::Scroll(scroll) = &mut self.kind {
            scroll.pinned = Some(Box::new(header));
        }
        self
    }

    #[cfg(test)]
    pub(crate) fn bar_ends(mut self, start: f32, end: f32) -> Self {
        if let Kind::Scroll(scroll) = &mut self.kind {
            scroll.bar_ends = BarEnds::fixed(start, end);
        }
        self
    }

    pub(crate) fn bar_ends_with_corners(
        mut self,
        start: (f32, CornerClearance),
        end: (f32, CornerClearance),
    ) -> Self {
        if let Kind::Scroll(scroll) = &mut self.kind {
            scroll.bar_ends = BarEnds {
                start: start.0,
                end: end.0,
                start_corner: start.1,
                end_corner: end.1,
            };
        }
        self
    }

    pub(crate) fn covered(mut self, covered: f32) -> Self {
        if let Kind::Scroll(scroll) = &mut self.kind {
            scroll.covered = covered;
        }
        self
    }

    pub(crate) fn covered_bottom(mut self, covered: f32) -> Self {
        if let Kind::Scroll(scroll) = &mut self.kind {
            scroll.covered_bottom = covered;
        }
        self
    }

    pub(crate) fn under_glass_header(mut self) -> Self {
        if let Kind::Scroll(scroll) = &mut self.kind {
            scroll.glass_header = true;
        }
        self
    }

    pub(crate) fn showing(mut self, index: usize) -> Self {
        if let Kind::Scroll(scroll) = &mut self.kind
            && let Some(showing) = &mut scroll.paged
        {
            *showing = index;
        }
        self
    }

    pub(crate) fn on_turned(mut self, turned: impl Fn(usize) -> M + 'static) -> Self {
        let handlers = self.handlers_mut();
        handlers.turned = Some(Rc::new(turned));
        handlers.turned_on_settle = false;
        self
    }

    pub(crate) fn on_turned_settled(mut self, turned: impl Fn(usize) -> M + 'static) -> Self {
        let handlers = self.handlers_mut();
        handlers.turned = Some(Rc::new(turned));
        handlers.turned_on_settle = true;
        self
    }

    pub(crate) fn homogeneous(mut self) -> Self {
        match &mut self.kind {
            Kind::Boxed(boxed) => boxed.homogeneous = true,
            Kind::Grid(grid) => grid.homogeneous = [true; 2],
            _ => {}
        }
        self
    }

    pub(crate) fn grid_homogeneous(mut self, columns: bool, rows: bool) -> Self {
        if let Kind::Grid(grid) = &mut self.kind {
            grid.homogeneous = [columns, rows];
        }
        self
    }

    pub(crate) fn on_input(mut self, edited: impl Fn(String) -> M + 'static) -> Self {
        self.handlers_mut().input = Some(Rc::new(move |text: &str| edited(text.to_owned())));
        self
    }

    pub(crate) fn on_secret_input(mut self, edited: impl Fn(Secret) -> M + 'static) -> Self {
        self.handlers_mut().input = Some(Rc::new(move |text: &str| edited(Secret::from(text))));
        self
    }

    pub(crate) fn on_placed_run(mut self, placed: impl Fn(Placed) + 'static) -> Self {
        self.run_mut().placed = Some(Rc::new(placed));
        self
    }

    pub(crate) fn owned_popover(self, side: Side, content: Self, closed: Option<M>) -> Self {
        let mut view = self.popover(side, content);
        let options = view.popover_options_mut();
        options.owned = true;
        options.dismissed = closed;
        view
    }

    pub(crate) fn held_scale(mut self, scale: f32) -> Self {
        self.look_mut().held_scale = Some(scale);
        self
    }

    pub(crate) fn segmented_scrub(mut self) -> Self {
        self.handlers_mut().segmented_scrub = true;
        self
    }

    pub(crate) fn tear_off_threshold(mut self, y: f32) -> Self {
        if let Some(carries) = self.handlers.get_mut().and_then(|h| h.carries.as_mut()) {
            carries.tear_off_y = Some(y);
        }
        self
    }

    pub(crate) fn on_read(mut self, read: impl Fn(&str) -> Option<M> + 'static) -> Self {
        if let Kind::Entry(entry) = &mut self.kind {
            entry.kept = true;
        }
        self.handlers_mut().read = Some(Rc::new(read));
        self
    }

    pub(crate) fn on_submit(mut self, message: M) -> Self {
        self.handlers_mut().submit = Some(message);
        self
    }

    pub(crate) fn on_paste(mut self, pasted: impl Fn() -> Option<M> + 'static) -> Self {
        self.handlers_mut().paste = Some(Rc::new(pasted));
        self
    }

    fn access(&mut self) -> &mut Access<M> {
        self.handlers.access_mut()
    }

    pub(crate) fn on_scrolled(mut self, scrolled: impl Fn(f32) -> M + 'static) -> Self {
        self.handlers_mut().scrolled = Some(Rc::new(scrolled));
        self
    }

    pub(crate) fn on_scrolled_bounds(
        mut self,
        scrolled: impl Fn(ScrollBounds) -> M + 'static,
    ) -> Self {
        self.handlers_mut().scrolled_bounds = Some(Rc::new(scrolled));
        self
    }

    pub(crate) fn on_band(mut self, banded: impl Fn(Band) -> M + 'static) -> Self {
        self.handlers_mut().band = Some(Rc::new(banded));
        self
    }

    pub(crate) fn on_step(
        mut self,
        at: Option<usize>,
        stepped: impl Fn(usize, Modifiers) -> M + 'static,
    ) -> Self {
        let handlers = self.handlers_mut();
        handlers.step = Some((at, Rc::new(stepped)));
        handlers.focusable = Some(true);
        self.styled(|look, _| look.ringless = true)
    }

    pub(crate) fn on_pulled(mut self, at: f32, pulled: M) -> Self {
        self.handlers_mut().pulled = Some(Box::new((at, pulled)));
        self
    }

    pub(crate) fn crossfade(mut self, spring: Spring) -> Self {
        if let Kind::Stack(stack) = &mut self.kind {
            stack.crossfade = Some(spring);
        }
        self
    }

    pub(crate) fn slide(mut self, spring: Spring, axis: Axis) -> Self {
        if let Kind::Stack(stack) = &mut self.kind {
            stack.slide = Some((spring, axis));
        }
        self
    }
}

#[cfg(test)]
mod tests;
