//! Rows of items in columns under a header, sorted by a column chosen
//! there, made only as they come into sight.

use meridian_motion::Spring;
use meridian_text::Font;
use std::{hash::Hash, panic::Location, rc::Rc};

use crate::{
    Selection, WidgetAccess, WidgetInput, WidgetLayout, WidgetLook, WidgetMotion,
    access::Role,
    i18n::tr,
    view::{
        Align, Axis, Band, Cursor, DragPhase, Insets, IntoView, Key, Keysym, Kind, Length,
        Modifiers, Paint, ScrollBounds, View, Widget, empty, icon, label, lazy_grid, scroll,
    },
    widgets::{LazyGrid, Scroll},
};

#[cfg(all(feature = "testing", feature = "own-drawing"))]
pub(crate) const ROW: f32 = meridian_style::Density::Default.metrics().table_row;
pub(crate) const CELL_SIDES: f32 = 8.0;
const ARROW: f32 = 12.0;
const EDGE: f32 = 8.0;
const EDGE_TOUCH: f32 = 16.0;
const TREE_INDENT: f32 = 16.0;
const TREE_CHEVRON: f32 = 20.0;
const TREE_CHEVRON_TOUCH: f32 = 36.0;
pub(crate) const HEADER_BAND_KEY: &str = "table-header-band";
const HEADER_BACKDROP_KEY: &str = "table-header-backdrop";
const HEADER_HAIRLINE_KEY: &str = "table-header-hairline";

fn row_height() -> f32 {
    crate::density::density_metrics().table_row
}

/// A column of a table: its title, width (fixed or filling remaining room),
/// alignment for both header and cells, sort behavior, and optional custom
/// header or cell padding.
#[must_use]
#[non_exhaustive]
pub struct TableColumn<M = ()> {
    pub title: String,
    pub width: Option<f32>,
    pub align: Align,
    /// Whether a table told of its columns being resized has the edge at
    /// the end of this one's title dragged, one of a set width.
    pub resizable: bool,
    /// When first clicked to sort, sort descending instead of ascending.
    pub sort_desc_first: bool,
    /// Whether clicking this column's header triggers sorting when the table
    /// is sortable.
    pub sortable: bool,
    /// Cell insets around the cell view; defaults to horizontal `CELL_SIDES`.
    pub cell_padding: Option<Insets>,
    /// Stretches each cell to fill the entire column width and row height
    /// with no margin, for tinted cells or sparklines.
    pub full_bleed: bool,
    header: Option<View<M>>,
}

impl<M> TableColumn<M> {
    /// A column titled `title`, filling remaining width and aligned at the start.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            width: None,
            align: Align::Start,
            resizable: false,
            sort_desc_first: false,
            sortable: true,
            cell_padding: None,
            full_bleed: false,
            header: None,
        }
    }

    /// Fixes the column to `width` logical pixels.
    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.width = Some(width.into().0);
        self
    }

    /// Has the column take whatever width fixed columns leave.
    pub fn fill(mut self) -> Self {
        self.width = None;
        self
    }

    /// Aligns both the column's header and its cells across its width.
    pub fn align(mut self, align: Align) -> Self {
        self.align = align;
        self
    }

    /// Lets the user drag the column's edge when it has a fixed width and the
    /// table handles [`Table::on_resize`].
    pub fn resizable(mut self) -> Self {
        self.resizable = true;
        self
    }

    /// Sorts descending on the first click of this column's header, suited to
    /// numeric metrics such as CPU, memory, or size.
    pub fn sort_desc_first(mut self) -> Self {
        self.sort_desc_first = true;
        self
    }

    /// Sets whether this column's header can be clicked to sort.
    pub fn sortable(mut self, sortable: bool) -> Self {
        self.sortable = sortable;
        self
    }

    /// Replaces the default title label in the header with `view`, keeping the
    /// sort indicator and press handler when sortable.
    pub fn header(mut self, view: impl IntoView<M>) -> Self {
        self.header = Some(view.into());
        self
    }

    /// Sets the insets around each cell's view in this column.
    pub fn cell_padding(mut self, padding: impl Into<Insets>) -> Self {
        self.cell_padding = Some(padding.into());
        self
    }

    /// Fills the entire cell rectangle (`Align::Fill` on both axes with zero
    /// margin), suited to heat-tinted cells and inline bars.
    pub fn full_bleed(mut self) -> Self {
        self.full_bleed = true;
        self.cell_padding = Some(Insets::all(0.0));
        self
    }
}

/// Tree hierarchy metadata for a row in column 0 of a [`Table`].
#[must_use]
#[non_exhaustive]
pub struct TreeRow<M> {
    /// Nesting level (`0` for top-level rows).
    pub depth: usize,
    /// `None` for leaf rows (reserves chevron space so sibling text aligns);
    /// `Some(true)` expanded, `Some(false)` collapsed.
    pub expanded: Option<bool>,
    /// Message dispatched when the disclosure chevron is pressed or Left/Right
    /// collapses/expands the focused row.
    pub on_toggle: Option<M>,
}

impl<M> TreeRow<M> {
    /// A leaf row at `depth` with no disclosure chevron.
    pub const fn leaf(depth: usize) -> Self {
        Self {
            depth,
            expanded: None,
            on_toggle: None,
        }
    }

    /// A branch row at `depth` that can be expanded or collapsed.
    pub const fn branch(depth: usize, expanded: bool, on_toggle: M) -> Self {
        Self {
            depth,
            expanded: Some(expanded),
            on_toggle: Some(on_toggle),
        }
    }
}

/// A column of a table resized by the edge of its title: how much wider
/// than as the drag began it is to be, and whether it was let go of.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ColumnResize {
    pub column: usize,
    pub wider: f32,
    pub ended: bool,
}

impl ColumnResize {
    #[must_use]
    pub fn new(column: usize, wider: f32) -> Self {
        Self {
            column,
            wider,
            ended: false,
        }
    }

    #[must_use]
    pub fn column(mut self, column: usize) -> Self {
        self.column = column;
        self
    }

    #[must_use]
    pub fn wider(mut self, wider: f32) -> Self {
        self.wider = wider;
        self
    }

    #[must_use]
    pub fn ended(mut self, ended: bool) -> Self {
        self.ended = ended;
        self
    }
}

/// The column a table is sorted by, and which way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sorted {
    pub column: usize,
    pub ascending: bool,
}

#[derive(Clone, Copy)]
struct CellSpec {
    width: Option<f32>,
    align: Align,
    padding: Insets,
    full_bleed: bool,
}

/// Rows under the titles of columns, from [`table()`].
#[must_use]
pub struct Table<M> {
    shell: View<M>,
    columns: Vec<TableColumn<M>>,
    rows: usize,
    sorted: Option<(Option<Sorted>, SortHandler<M>)>,
    pressed: Option<RowPress<M>>,
    chosen: Option<RowChosen>,
    tree: Option<RowTree<M>>,
    cell: Rc<dyn Fn(usize, usize) -> View<M>>,
    each_row: Option<EachRow<M>>,
    body: Vec<BodyChange<M>>,
    scroller: Vec<ScrollChange<M>>,
    step_at: Option<usize>,
    row: f32,
    washed: bool,
    fill_min_width: Option<f32>,
    resized: Option<Resized<M>>,
    scroll_insets: (f32, f32),
    top_clearance: f32,
}

type SortHandler<M> = Box<dyn Fn(Sorted) -> M>;
type RowPress<M> = Rc<dyn Fn(usize, Modifiers) -> M>;
type RowChosen = Rc<dyn Fn(usize) -> bool>;
type RowTree<M> = Rc<dyn Fn(usize) -> TreeRow<M>>;
type Resized<M> = Rc<dyn Fn(ColumnResize) -> M>;
type EachRow<M> = Rc<dyn Fn(usize, View<M>) -> View<M>>;
type BodyChange<M> = Box<dyn FnOnce(LazyGrid<M>) -> LazyGrid<M>>;
type ScrollChange<M> = Box<dyn FnOnce(Scroll<M>) -> Scroll<M>>;

/// `rows` rows under the titles of `columns`, the cell of each row and
/// column made by `cell` only as it comes into sight, in a view that
/// scrolls them. Configure sorting, selection, row presses, resizing, and
/// tree hierarchy with the builder methods on [`Table`].
#[track_caller]
pub fn table<M: 'static, W: IntoView<M>>(
    columns: impl IntoIterator<Item = TableColumn<M>>,
    rows: usize,
    cell: impl Fn(usize, usize) -> W + 'static,
) -> Table<M> {
    let mut shell: View<M> = crate::overlay![].role(Role::List).into();
    shell.site = Location::caller();
    Table {
        shell,
        columns: columns.into_iter().collect(),
        rows,
        sorted: None,
        pressed: None,
        chosen: None,
        tree: None,
        cell: Rc::new(move |r, c| cell(r, c).into()),
        each_row: None,
        body: Vec::new(),
        scroller: Vec::new(),
        step_at: None,
        row: row_height(),
        washed: false,
        fill_min_width: None,
        resized: None,
        scroll_insets: (0.0, 0.0),
        top_clearance: 0.0,
    }
}

impl<M: 'static> Table<M> {
    /// Makes sortable column headers clickable, showing the active sort arrow
    /// for `sorted` and telling what `on_sort` makes of the next sort state.
    pub fn sorted(self, sorted: Option<Sorted>, on_sort: impl Fn(Sorted) -> M + 'static) -> Self {
        Self {
            sorted: Some((sorted, Box::new(on_sort))),
            ..self
        }
    }

    /// Tells what `pressed` makes of a pressed row's index and the modifiers
    /// held.
    pub fn on_press(self, pressed: impl Fn(usize, Modifiers) -> M + 'static) -> Self {
        Self {
            pressed: Some(Rc::new(pressed)),
            ..self
        }
    }

    /// Highlights rows where `chosen` returns true.
    pub fn row_selected(self, chosen: impl Fn(usize) -> bool + 'static) -> Self {
        Self {
            chosen: Some(Rc::new(chosen)),
            ..self
        }
    }

    /// Highlights every row marked chosen in `selection`.
    pub fn selection(self, selection: &Selection) -> Self {
        let selection = selection.clone();
        self.row_selected(move |at| selection.is_chosen(at))
    }

    /// Renders column 0 as a tree hierarchy with depth indentation, disclosure
    /// chevrons, and Left/Right keyboard collapse/expand when [`Table::on_step`]
    /// is active.
    pub fn tree(self, row: impl Fn(usize) -> TreeRow<M> + 'static) -> Self {
        Self {
            tree: Some(Rc::new(row)),
            ..self
        }
    }

    /// Each row as `row` makes it of its index and the row the table made,
    /// for what a row is told beyond a press, or how it looks.
    pub fn each_row(self, row: impl Fn(usize, View<M>) -> View<M> + 'static) -> Self {
        Self {
            each_row: Some(Rc::new(row)),
            ..self
        }
    }

    /// Rows `height` tall, for cells holding a larger icon or more than a
    /// line; never shorter than a table's rows are.
    pub fn row_height(self, height: impl Into<Length>) -> Self {
        Self {
            row: height.into().0.max(row_height()),
            ..self
        }
    }

    /// `spacing` between its rows.
    pub fn row_spacing(self, spacing: impl Into<Length>) -> Self {
        let spacing = spacing.into().0;
        self.body(move |rows| rows.spacing(spacing))
    }

    /// Its rows chosen washed in the accent's soft tint, as
    /// [`WidgetLook::washed_item`] has them, for files and other items
    /// many are chosen of at once.
    pub fn washed(self) -> Self {
        Self {
            washed: true,
            ..self
        }
    }

    /// Its columns of a set width leave from its end, in its header and
    /// every row, while the column taking what they leave would be less
    /// than `least` wide, and come back as the table widens.
    pub fn fill_min_width(self, least: impl Into<Length>) -> Self {
        Self {
            fill_min_width: Some(least.into().0),
            ..self
        }
    }

    /// Has an edge of the title of each resizable column of a set width
    /// dragged, telling what `resized` makes of it: the edge toward the
    /// column taking what is left, which then gives way. How much wider
    /// runs from where the drag began, so the component keeps the width the
    /// column had then.
    pub fn on_resize(self, resized: impl Fn(ColumnResize) -> M + 'static) -> Self {
        Self {
            resized: Some(Rc::new(resized)),
            ..self
        }
    }

    /// Has the component told of the rows a band covers, as
    /// [`LazyGrid::on_band`] does of cells.
    pub fn on_band(self, banded: impl Fn(Band) -> M + 'static) -> Self {
        self.body(move |rows| rows.on_band(banded))
    }

    /// Has the keys move from row `at`, as [`LazyGrid::on_step`] has them
    /// move from cell to cell.
    pub fn on_step(
        mut self,
        at: Option<usize>,
        stepped: impl Fn(usize, Modifiers) -> M + 'static,
    ) -> Self {
        self.step_at = at;
        self.body(move |rows| rows.on_step(at, stepped))
    }

    /// Scrolls as little as shows its rows from `first` to `last`, each
    /// time `generation` is another.
    pub fn scroll_into_view(
        self,
        first: usize,
        last: usize,
        generation: impl Hash + 'static,
    ) -> Self {
        self.body(move |rows| rows.scroll_into_view(first, last, generation))
    }

    /// Tells what `scrolled` makes of the table scroll position and bounds
    /// whenever scrolling settles or moves.
    pub fn on_scrolled_bounds(self, scrolled: impl Fn(ScrollBounds) -> M + 'static) -> Self {
        self.scroll_body(move |s| s.on_scrolled_bounds(scrolled))
    }

    /// Tells `pulled` when the table is pulled past its top edge by at least `at`.
    pub fn on_pulled(self, at: f32, pulled: M) -> Self {
        self.scroll_body(move |s| s.on_pulled(at, pulled))
    }

    /// Scrolls smoothly to `offset` each time `generation` changes.
    pub fn scroll_to(self, offset: f32, generation: impl Hash + 'static) -> Self {
        self.scroll_body(move |s| s.scroll_to(offset, generation))
    }

    /// Takes the keyboard's focus as it is first shown.
    pub fn autofocus(self) -> Self {
        self.body(WidgetInput::autofocus)
    }

    /// Keeps table rows clear of `top` and `bottom` floating chrome, aligning
    /// the scrollbar ends and top fade to those insets.
    pub fn scroll_insets(mut self, top: impl Into<Length>, bottom: impl Into<Length>) -> Self {
        self.scroll_insets = (top.into().0, bottom.into().0);
        self
    }

    /// Overlays the sticky column header row `clearance` logical pixels down
    /// from the table's top edge (such as `toolbar_height(cx.style().corner_scale)`
    /// on a `Page::under_toolbar()` page), scrolling rows beneath a unified
    /// top backdrop covering `0 .. clearance + header_height` with a single
    /// bottom hairline under the column headers.
    pub fn top_clearance(mut self, clearance: impl Into<Length>) -> Self {
        let clearance = clearance.into().0;
        self.top_clearance = if clearance.is_finite() {
            clearance.max(0.0)
        } else {
            0.0
        };
        self
    }

    fn body(mut self, change: impl FnOnce(LazyGrid<M>) -> LazyGrid<M> + 'static) -> Self {
        self.body.push(Box::new(change));
        self
    }

    fn scroll_body(mut self, change: impl FnOnce(Scroll<M>) -> Scroll<M> + 'static) -> Self {
        self.scroller.push(Box::new(change));
        self
    }
}

fn header_cell<M: 'static>(
    at: usize,
    column: TableColumn<M>,
    sorted: Option<&(Option<Sorted>, SortHandler<M>)>,
) -> View<M> {
    let by_it = sorted
        .and_then(|(current, _)| *current)
        .filter(|current| current.column == at);
    let arrow = by_it.map(|current| {
        icon("pan-down-symbolic", ARROW)
            .align(Align::Center, Align::Center)
            .turn(if current.ascending { 180.0 } else { 0.0 })
            .animate(Spring::QUICK)
            .key("sort-arrow")
    });
    let face = column.header.unwrap_or_else(|| {
        label(column.title.clone())
            .font(Font::HEADING)
            .ellipsize()
            .align(column.align, Align::Center)
            .into()
    });
    let content = if column.align == Align::End {
        crate::row![..arrow, face]
    } else {
        crate::row![face, ..arrow]
    }
    .spacing(4.0)
    .min_size(0.0, row_height())
    .align(column.align, Align::Center);
    let cell = sized(content.into(), column.width, Insets::x(CELL_SIDES))
        .accessible_name(column.title)
        .key(at);
    if column.sortable
        && let Some((_, on_sort)) = sorted
    {
        let next = Sorted {
            column: at,
            ascending: by_it.map_or(!column.sort_desc_first, |current| !current.ascending),
        };
        cell.radius(crate::preferences::sidebar_item_radius())
            .hover_background(Paint::Foreground(0.06))
            .pressed_background(Paint::Foreground(0.12))
            .color_transition(Spring::QUICK)
            .on_press(on_sort(next))
            .accessible_description(tr!("sort"))
    } else {
        cell
    }
}

fn tree_cell<M: 'static>(content: View<M>, info: TreeRow<M>) -> View<M> {
    let indent = (info.depth > 0).then(|| empty().min_size(info.depth as f32 * TREE_INDENT, 0.0));
    let chevron_slop = (TREE_CHEVRON_TOUCH - TREE_CHEVRON) / 2.0;
    let chevron: View<M> = match info.expanded {
        Some(open) => {
            let button = crate::overlay![
                icon("go-next-symbolic", 12.0)
                    .align(Align::Center, Align::Center)
                    .turn(if open { 90.0 } else { 0.0 })
                    .animate(Spring::QUICK)
                    .key("chevron")
            ]
            .min_size(TREE_CHEVRON, TREE_CHEVRON)
            .touch_hit_slop(Insets::all(chevron_slop))
            .radius(6.0)
            .hover_background(Paint::Foreground(0.08))
            .pressed_background(Paint::Foreground(0.16))
            .color_transition(Spring::QUICK)
            .press_scale()
            .align(Align::Center, Align::Center)
            .role(Role::Button)
            .accessible_name(if open { tr!("collapse") } else { tr!("expand") })
            .expanded(open);
            match info.on_toggle {
                Some(message) => button.on_press(message).into(),
                None => button.into(),
            }
        }
        None => empty().min_size(TREE_CHEVRON, TREE_CHEVRON),
    };
    crate::row![..indent, chevron, content.expand_width()]
        .spacing(4.0)
        .align(Align::Fill, Align::Center)
        .input_overflow()
        .into()
}

impl<M: 'static> From<Table<M>> for View<M> {
    fn from(table: Table<M>) -> Self {
        let Table {
            mut shell,
            columns,
            rows: row_count,
            sorted,
            pressed,
            chosen,
            tree,
            cell,
            each_row,
            body,
            scroller: scroll_changes,
            step_at,
            row: height,
            washed,
            fill_min_width,
            resized,
            scroll_insets,
            top_clearance,
        } = table;
        let cells: Rc<[CellSpec]> = columns
            .iter()
            .map(|column| CellSpec {
                width: column.width,
                align: column.align,
                padding: column.cell_padding.unwrap_or(Insets::x(CELL_SIDES)),
                full_bleed: column.full_bleed,
            })
            .collect();
        let widths: Rc<[Option<f32>]> = cells.iter().map(|spec| spec.width).collect();
        let header = table_header(
            columns,
            sorted.as_ref(),
            resized.as_ref(),
            &widths,
            fill_min_width,
        );
        let rows = build_table_rows(
            RowBuild {
                row_count,
                height,
                cells: &cells,
                widths: &widths,
                fill_min_width,
                cell,
                tree,
                chosen,
                pressed,
                each_row,
                washed,
                step_at,
            },
            body,
        );
        let has_band = top_clearance > 0.0;
        let band_height = top_clearance + row_height();
        let (top_inset, bottom_inset) = if has_band {
            (band_height + scroll_insets.0, scroll_insets.1)
        } else {
            scroll_insets
        };
        let mut scroller = scroll(Axis::Down, rows);
        if top_inset != 0.0 || bottom_inset != 0.0 {
            scroller = scroller.scroll_insets(top_inset, bottom_inset);
        }
        if has_band {
            scroller = scroller.with_view(View::under_glass_header);
        }
        let scroller = scroll_changes
            .into_iter()
            .fold(scroller, |scroller, change| change(scroller));
        let (inline_header, header_band) = if has_band {
            (
                None,
                Some(table_header_band(header, top_clearance, band_height)),
            )
        } else {
            (Some(header), None)
        };
        let body_column: View<M> = crate::column![..inline_header, scroller.expand()]
            .spacing(2.0)
            .expand()
            .into();
        let mut layers = vec![body_column];
        if let Some(band) = header_band {
            layers.push(band);
        }
        shell.kind = Kind::Overlay(layers);
        shell
    }
}

struct RowBuild<'a, M> {
    row_count: usize,
    height: f32,
    cells: &'a Rc<[CellSpec]>,
    widths: &'a Rc<[Option<f32>]>,
    fill_min_width: Option<f32>,
    cell: Rc<dyn Fn(usize, usize) -> View<M>>,
    tree: Option<RowTree<M>>,
    chosen: Option<RowChosen>,
    pressed: Option<RowPress<M>>,
    each_row: Option<EachRow<M>>,
    washed: bool,
    step_at: Option<usize>,
}

fn build_table_rows<M: 'static>(spec: RowBuild<'_, M>, body: Vec<BodyChange<M>>) -> View<M> {
    let RowBuild {
        row_count,
        height,
        cells,
        widths,
        fill_min_width,
        cell,
        tree,
        chosen,
        pressed,
        each_row,
        washed,
        step_at,
    } = spec;
    let tree_for_keys = tree.clone();
    let cells = Rc::clone(cells);
    let widths = Rc::clone(widths);
    let rows = lazy_grid(1, row_count, (0.0, height), move |at| {
        let row_cells = table_row_cells(
            at,
            &cells,
            &widths,
            fill_min_width,
            cell.as_ref(),
            tree.as_deref(),
        );
        let is_chosen = chosen.as_ref().is_some_and(|chosen| chosen(at));
        let mut row = crate::overlay![row_cells]
            .radius(crate::preferences::sidebar_item_radius())
            .color_transition(Spring::QUICK)
            .role(Role::ListItem)
            .selected(is_chosen);
        if let Some(pressed) = &pressed {
            let pressed = Rc::clone(pressed);
            row = row
                .hover_background(Paint::Foreground(0.06))
                .pressed_background(Paint::Foreground(0.12))
                .on_press_with(move |keys| pressed(at, keys));
        }
        let row: View<M> = row.into();
        let row = if washed {
            row.washed_item(is_chosen)
        } else {
            row.list_item(is_chosen)
        };
        match &each_row {
            Some(each_row) => each_row(at, row),
            None => row,
        }
    })
    .fit_columns(1, 1);
    let mut rows = body.into_iter().fold(rows, |rows, change| change(rows));
    if let (Some(at), Some(tree)) = (step_at.filter(|&at| at < row_count), tree_for_keys) {
        rows = attach_tree_step_keys(rows, at, tree);
    }
    rows.margin(Insets::x(crate::preferences::SIDEBAR_SIDES))
        .into()
}

#[track_caller]
fn table_header_backdrop<M>(background: Option<meridian_style::Color>) -> View<M> {
    crate::app_window::header_band_backdrop(background, HEADER_BACKDROP_KEY, HEADER_HAIRLINE_KEY)
        .input_region()
}

#[track_caller]
fn table_header_band<M>(header: View<M>, top_clearance: f32, band_height: f32) -> View<M> {
    let mut header = header.align(Align::Fill, Align::Start);
    header.layout.margin.top += top_clearance;
    crate::overlay![table_header_backdrop(None), header]
        .min_size(0.0, band_height)
        .align(Align::Fill, Align::Start)
        .key(HEADER_BAND_KEY)
        .into()
}

pub(crate) fn has_table_header_band<M>(view: &View<M>) -> bool {
    if view.key == Some(Key::of(HEADER_BAND_KEY)) {
        return true;
    }
    view.kind
        .children()
        .is_some_and(|children| children.iter().any(has_table_header_band))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HeaderBackdropMode {
    Hidden,
    Full,
    BelowToolbar,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct HeaderBackdropSpec {
    mode: HeaderBackdropMode,
    background: Option<[u32; 4]>,
}

pub(crate) fn sync_table_header_backdrop<M: 'static>(
    view: &mut View<M>,
    mode: HeaderBackdropMode,
    background: Option<meridian_style::Color>,
) {
    let spec = HeaderBackdropSpec {
        mode,
        background: background.map(|color| color.map(f32::to_bits)),
    };
    if view.wrap_kept(spec, |mut made, spec| {
        sync_table_header_backdrop(
            &mut made,
            spec.mode,
            spec.background.map(|bits| bits.map(f32::from_bits)),
        );
        made
    }) || view.wrap_styled(spec, |mut made, spec| {
        sync_table_header_backdrop(
            &mut made,
            spec.mode,
            spec.background.map(|bits| bits.map(f32::from_bits)),
        );
        made
    }) {
        return;
    }
    if view.key == Some(Key::of(HEADER_BAND_KEY))
        && let Kind::Overlay(children) = &mut view.kind
    {
        children.retain(|child| child.key != Some(Key::of(HEADER_BACKDROP_KEY)));
        match mode {
            HeaderBackdropMode::Hidden => {}
            HeaderBackdropMode::Full => {
                children.insert(0, table_header_backdrop(background));
            }
            HeaderBackdropMode::BelowToolbar => {
                let top_offset = (view.layout.least[1] - row_height()).max(0.0);
                let mut backdrop = table_header_backdrop(background);
                backdrop.layout.margin.top += top_offset;
                children.insert(0, backdrop);
            }
        }
        return;
    }
    if let Some(children) = view.kind.children_mut() {
        for child in children {
            sync_table_header_backdrop(child, mode, background);
        }
    }
}

fn table_header<M: 'static>(
    columns: Vec<TableColumn<M>>,
    sorted: Option<&(Option<Sorted>, SortHandler<M>)>,
    resized: Option<&Resized<M>>,
    widths: &[Option<f32>],
    fill_min_width: Option<f32>,
) -> View<M> {
    let resizable: Vec<bool> = columns
        .iter()
        .map(|column| column.resizable && column.width.is_some())
        .collect();
    let fill = widths.iter().position(Option::is_none);
    let header = crate::row(columns.into_iter().enumerate().map(|(at, column)| {
        let title = header_cell(at, column, sorted);
        let title = match resized {
            Some(resized) if resizable[at] => {
                let after_fill = fill.is_some_and(|fill| at > fill);
                edged(title, at, after_fill, Rc::clone(resized))
            }
            _ => title,
        };
        giving_way(title, at, widths, fill_min_width)
    }))
    .role(Role::Group);
    let header = if fill_min_width.is_some() {
        header.leave_out_overflow()
    } else {
        header
    };
    header
        .margin(Insets::x(crate::preferences::SIDEBAR_SIDES))
        .into()
}

fn table_row_cells<M: 'static>(
    at: usize,
    cells: &[CellSpec],
    widths: &[Option<f32>],
    fill_min_width: Option<f32>,
    cell: &dyn Fn(usize, usize) -> View<M>,
    tree: Option<&dyn Fn(usize) -> TreeRow<M>>,
) -> View<M> {
    let row_cells = cells.iter().enumerate().map(|(column, spec)| {
        let (align_x, align_y) = if spec.full_bleed {
            (Align::Fill, Align::Fill)
        } else {
            (spec.align, Align::Center)
        };
        let mut content = cell(at, column).align(align_x, align_y);
        if column == 0
            && let Some(tree) = tree
        {
            content = tree_cell(content, tree(at));
        }
        let cell = sized(content, spec.width, spec.padding);
        giving_way(cell, column, widths, fill_min_width)
    });
    let row_cells = crate::row(row_cells);
    if fill_min_width.is_some() {
        row_cells.leave_out_overflow().into()
    } else {
        row_cells.into()
    }
}

fn attach_tree_step_keys<M: 'static>(
    rows: LazyGrid<M>,
    at: usize,
    tree: RowTree<M>,
) -> LazyGrid<M> {
    rows.on_key(move |keystroke| {
        if !keystroke.pressed
            || keystroke.modifiers.control
            || keystroke.modifiers.alt
            || keystroke.modifiers.logo
        {
            return None;
        }
        let want_open = match keystroke.keysym {
            Keysym::Right | Keysym::KP_Right => Some(true),
            Keysym::Left | Keysym::KP_Left => Some(false),
            _ => None,
        }?;
        let info = tree(at);
        if info.expanded == Some(!want_open) {
            info.on_toggle
        } else {
            None
        }
    })
}

impl<M: 'static> IntoView<M> for Table<M> {}

impl<M: 'static> Widget for Table<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            shell: change(self.shell),
            ..self
        }
    }
}

fn giving_way<M>(
    view: View<M>,
    at: usize,
    widths: &[Option<f32>],
    fill_min_width: Option<f32>,
) -> View<M> {
    match (fill_min_width, widths[at]) {
        (None, _) => view,
        (Some(least), None) => view.min_width(least),
        (Some(_), Some(_)) => {
            view.overflow_priority(u32::try_from(widths.len() - at).unwrap_or(u32::MAX))
        }
    }
}

/// The title of the column at `column` with an edge telling what
/// `resized` makes of it being dragged: at its start when it comes after
/// the column taking what is left, so that the edge stays under the
/// pointer as that one gives way, and at its end otherwise.
fn edged<M: 'static>(
    title: View<M>,
    column: usize,
    at_start: bool,
    resized: Resized<M>,
) -> View<M> {
    let (side, wider) = if at_start {
        (Align::Start, -1.0)
    } else {
        (Align::End, 1.0)
    };
    let slop = EDGE_TOUCH - EDGE;
    let touch_slop = if at_start {
        Insets {
            right: slop,
            ..Insets::default()
        }
    } else {
        Insets {
            left: slop,
            ..Insets::default()
        }
    };
    let edge = empty()
        .min_size(EDGE, 0.0)
        .touch_hit_slop(touch_slop)
        .align(side, Align::Fill)
        .cursor(Cursor::ColumnResize)
        .on_drag(move |drag| {
            resized(ColumnResize {
                column,
                wider: wider * drag.dx,
                ended: matches!(drag.phase, DragPhase::Ended | DragPhase::Refused),
            })
        });
    crate::overlay![title, edge].into()
}

/// `view` with `padding` around it, in a cell as wide as `width`, or taking
/// what is left when none.
#[track_caller]
fn sized<M>(view: View<M>, width: Option<f32>, padding: Insets) -> View<M> {
    let inner = if padding == Insets::default() {
        view
    } else {
        view.margin(padding)
    };
    let cell = crate::overlay![inner];
    match width {
        Some(width) => cell.min_size(width, 0.0).max_width(width).into(),
        None => cell.expand_width().into(),
    }
}

#[cfg(test)]
mod tests;
