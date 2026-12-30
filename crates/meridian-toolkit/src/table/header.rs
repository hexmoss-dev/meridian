//! Table column header row, sort buttons, column resize edges, and sticky
//! header band backdrop synchronization.

use std::rc::Rc;

use meridian_motion::Spring;
use meridian_text::Font;

use super::{
    CELL_SIDES, Resized, SortHandler,
    columns::{ColumnResize, Sorted, TableColumn, giving_way, sized},
    row_height,
};
use crate::{
    WidgetAccess, WidgetInput, WidgetLayout, WidgetLook, WidgetMotion,
    access::Role,
    i18n::tr,
    view::{Align, Cursor, DragPhase, Insets, Key, Kind, Paint, View, Widget, empty, icon, label},
};

const ARROW: f32 = 12.0;
const EDGE: f32 = 8.0;
const EDGE_TOUCH: f32 = 16.0;
pub(crate) const HEADER_BAND_KEY: &str = "table-header-band";
const HEADER_BACKDROP_KEY: &str = "table-header-backdrop";
const HEADER_HAIRLINE_KEY: &str = "table-header-hairline";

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

#[track_caller]
fn table_header_backdrop<M>(
    background: Option<meridian_style::Color>,
    across_remount: bool,
) -> View<M> {
    crate::app_window::header_band_backdrop(
        background,
        HEADER_BACKDROP_KEY,
        HEADER_HAIRLINE_KEY,
        across_remount,
    )
    .input_region()
}

#[track_caller]
pub(super) fn table_header_band<M>(
    header: View<M>,
    top_clearance: f32,
    band_height: f32,
) -> View<M> {
    let mut header = header.align(Align::Fill, Align::Start);
    header.layout.margin.top += top_clearance;
    crate::overlay![table_header_backdrop(None, false), header]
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
                children.insert(0, table_header_backdrop(background, true));
            }
            HeaderBackdropMode::BelowToolbar => {
                let top_offset = (view.layout.least[1] - row_height()).max(0.0);
                let mut backdrop = table_header_backdrop(background, true);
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

pub(super) fn table_header<M: 'static>(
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
