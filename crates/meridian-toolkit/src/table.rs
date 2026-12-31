//! Rows of items in columns under a header, sorted by a column chosen
//! there, made only as they come into sight.

mod columns;
mod header;
mod rows;

use std::{hash::Hash, panic::Location, rc::Rc};

use columns::CellSpec;
pub use columns::{ColumnResize, Sorted, TableColumn, TreeRow};
pub(crate) use header::{
    HEADER_BAND_KEY, HeaderBackdropMode, has_table_header_band, sync_table_header_backdrop,
};
use header::{table_header, table_header_band};
#[cfg(test)]
use rows::TREE_CHEVRON;
use rows::{RowBuild, build_table_rows};

use crate::{
    Selection, WidgetAccess, WidgetInput, WidgetLayout,
    access::Role,
    view::{
        Axis, Band, Insets, IntoView, Kind, Length, Modifiers, ScrollBounds, View, Widget, scroll,
    },
    widgets::{LazyGrid, Scroll},
};

#[cfg(all(feature = "testing", feature = "own-drawing"))]
pub(crate) const ROW: f32 = meridian_style::Density::Default.metrics().table_row;
pub(crate) const CELL_SIDES: f32 = 8.0;

fn row_height() -> f32 {
    crate::density::density_metrics().table_row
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
    /// [`WidgetLook::washed_item`](crate::WidgetLook::washed_item) has them, for files and other items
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

    /// Jumps immediately to `offset` (clamped to `0.0..=max_offset`), canceling
    /// any active glide, each time `generation` changes. Pass `f32::INFINITY` to
    /// jump to the end.
    pub fn jump_to(self, offset: f32, generation: impl Hash + 'static) -> Self {
        self.scroll_body(move |s| s.jump_to(offset, generation))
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

#[cfg(test)]
mod tests;
