//! Lazy table row construction, tree disclosure cells, and Left/Right
//! tree expansion keyboard handling.

use std::rc::Rc;

use meridian_motion::Spring;

use super::{
    BodyChange, EachRow, RowChosen, RowPress, RowTree,
    columns::{CellSpec, TreeRow, giving_way, sized},
};
use crate::{
    WidgetAccess, WidgetInput, WidgetLayout, WidgetLook, WidgetMotion,
    access::Role,
    i18n::tr,
    view::{Align, Insets, Keysym, Paint, View, Widget, empty, icon, lazy_grid},
    widgets::LazyGrid,
};

const TREE_INDENT: f32 = 16.0;
pub(super) const TREE_CHEVRON: f32 = 20.0;
const TREE_CHEVRON_TOUCH: f32 = 36.0;

pub(super) struct RowBuild<'a, M> {
    pub(super) row_count: usize,
    pub(super) height: f32,
    pub(super) cells: &'a Rc<[CellSpec]>,
    pub(super) widths: &'a Rc<[Option<f32>]>,
    pub(super) fill_min_width: Option<f32>,
    pub(super) cell: Rc<dyn Fn(usize, usize) -> View<M>>,
    pub(super) tree: Option<RowTree<M>>,
    pub(super) chosen: Option<RowChosen>,
    pub(super) pressed: Option<RowPress<M>>,
    pub(super) each_row: Option<EachRow<M>>,
    pub(super) washed: bool,
    pub(super) step_at: Option<usize>,
}

pub(super) fn build_table_rows<M: 'static>(
    spec: RowBuild<'_, M>,
    body: Vec<BodyChange<M>>,
) -> View<M> {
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
