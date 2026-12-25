//! Table column specifications, sort/resize descriptors, tree row metadata,
//! and column width layout helpers.

use crate::{
    WidgetLayout,
    view::{Align, Insets, IntoView, Length, View},
};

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
    pub(super) header: Option<View<M>>,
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
    /// table handles [`Table::on_resize`](super::Table::on_resize).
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

/// Tree hierarchy metadata for a row in column 0 of a [`Table`](super::Table).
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
pub(super) struct CellSpec {
    pub(super) width: Option<f32>,
    pub(super) align: Align,
    pub(super) padding: Insets,
    pub(super) full_bleed: bool,
}

pub(super) fn giving_way<M>(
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

/// `view` with `padding` around it, in a cell as wide as `width`, or taking
/// what is left when none.
#[track_caller]
pub(super) fn sized<M>(view: View<M>, width: Option<f32>, padding: Insets) -> View<M> {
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
