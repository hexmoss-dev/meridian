//! Per-variant `Shown` update diffs and `Kind` to `Shown` splitting.

use meridian_canvas::{NodeData, NodeId, Transform};

use crate::{
    entry::Field,
    image::FrameSink,
    tree::{CentredFit, Fitted, How, Lazy, LazyRows, Place, Scrolled, Shown, Text},
    view::{FormPart, FrameFit, Kind, Pictured, View},
};

pub(super) fn update_label(text: &mut Text, new: Text) -> (bool, bool) {
    let reset = text.label.text != new.label.text
        || text.label.font != new.label.font
        || text.label.ellipsize != new.label.ellipsize
        || text.label.in_middle != new.label.in_middle
        || text.label.wrap != new.label.wrap
        || text.label.centred != new.label.centred
        || text.label.lines != new.label.lines
        || text.label.fitting.map(f32::to_bits) != new.label.fitting.map(f32::to_bits)
        || text.label.widest.map(f32::to_bits) != new.label.widest.map(f32::to_bits)
        || text.label.spans != new.label.spans;
    if reset {
        *text = new;
        return (true, true);
    }
    let dirty = text.label.color != new.label.color
        || text.label.links != new.label.links
        || text.label.selectable != new.label.selectable;
    text.label.color = new.label.color;
    text.label.links = new.label.links;
    if !new.label.selectable {
        text.selection = None;
    }
    text.label.selectable = new.label.selectable;
    (false, dirty)
}

// Which of a stack by width or room shows is the layout's to say;
// an owned stack keeps its active child while that child still exists.
pub(super) fn update_stack<M>(
    old: &mut Shown<M>,
    new: &Shown<M>,
    children: &[View<M>],
) -> Option<(bool, bool)> {
    let (
        Shown::Stack {
            shown,
            narrow,
            fits,
            owned,
            crossfade,
            slide,
            ..
        },
        Shown::Stack {
            shown: new_shown,
            narrow: new_narrow,
            fits: new_fits,
            owned: new_owned,
            crossfade: new_crossfade,
            slide: new_slide,
            ..
        },
    ) = (old, new)
    else {
        return None;
    };
    let changed = match (
        &mut *narrow,
        *new_narrow,
        *fits && *new_fits,
        *owned && *new_owned,
    ) {
        (Some(below), Some(new_below), _, _) => {
            let changed = below.to_bits() != new_below.to_bits();
            *below = new_below;
            changed
        }
        (_, _, true, _) => false,
        (_, _, _, true) => {
            let changed = !children.iter().any(|child| child.key == Some(*shown));
            if changed {
                *shown = *new_shown;
            }
            changed
        }
        _ => return None,
    };
    let dirty = changed || *crossfade != *new_crossfade || *slide != *new_slide;
    *crossfade = *new_crossfade;
    *slide = *new_slide;
    Some((changed, dirty))
}

pub(super) fn update_picture(
    has_aspect_fit: bool,
    drawn_place: Option<Place>,
    sent_content: &[(NodeId, NodeData)],
    old: &mut Pictured,
    new: Pictured,
) -> (bool, bool) {
    match (old, new) {
        (
            Pictured::Live {
                sink: old_sink,
                fit: old_fit,
                transform: old_transform,
                measured,
            },
            Pictured::Live {
                sink: new_sink,
                fit: new_fit,
                transform: new_transform,
                ..
            },
        ) => update_live_picture(
            has_aspect_fit,
            drawn_place,
            sent_content,
            (old_sink, old_fit, old_transform, measured),
            (new_sink, new_fit, new_transform),
        ),
        (
            Pictured::File {
                path: old_path,
                fitted: old_fitted,
                measured,
            },
            Pictured::File {
                path: new_path,
                fitted: new_fitted,
                ..
            },
        ) => update_file_picture((old_path, old_fitted, measured), (new_path, new_fitted)),
        (old, new) => {
            let changed = old.intrinsic_size() != new.intrinsic_size();
            let dirty = *old != new;
            *old = new;
            (changed, dirty)
        }
    }
}

fn update_file_picture(
    (old_path, old_fitted, measured): (&mut std::path::PathBuf, &mut bool, &mut Option<(u32, u32)>),
    (new_path, new_fitted): (std::path::PathBuf, bool),
) -> (bool, bool) {
    let path_changed = *old_path != new_path;
    let fitted_changed = *old_fitted != new_fitted;
    let layout_changed = if path_changed {
        *old_path = new_path;
        measured.take().is_some()
    } else {
        false
    };
    *old_fitted = new_fitted;
    (layout_changed, path_changed || fitted_changed)
}

pub(super) fn live_image_drifted(
    sink: &FrameSink,
    effective: Transform,
    drawn_place: Option<Place>,
    content: &[(NodeId, NodeData)],
) -> bool {
    let Some(place) = drawn_place else {
        return false;
    };
    let expected = (place.width > 0.0 && place.height > 0.0)
        .then(|| {
            sink.current()
                .filter(|&(_, (w, h))| w > 0 && h > 0)
                .map(|(id, _)| (id, effective))
        })
        .flatten();
    let sent = content.first().and_then(|(_, data)| match data {
        NodeData::Image(image) => Some((image.image, image.transform)),
        _ => None,
    });
    sent != expected
}

fn update_live_picture(
    has_aspect_fit: bool,
    drawn_place: Option<Place>,
    sent_content: &[(NodeId, NodeData)],
    (old_sink, old_fit, old_transform, measured): (
        &mut FrameSink,
        &mut FrameFit,
        &mut Transform,
        &mut Option<(u32, u32)>,
    ),
    (new_sink, new_fit, new_transform): (FrameSink, FrameFit, Transform),
) -> (bool, bool) {
    let effective = Pictured::compose_transform(new_sink.transform(), new_transform);
    let current = Pictured::oriented_size(new_sink.size(), effective);
    let size_changed = *measured != current;
    let layout_changed = has_aspect_fit && size_changed;
    let drawn_changed = *old_sink != new_sink
        || *old_fit != new_fit
        || *old_transform != new_transform
        || size_changed
        || live_image_drifted(&new_sink, effective, drawn_place, sent_content);
    *old_sink = new_sink;
    *old_fit = new_fit;
    *old_transform = new_transform;
    if size_changed {
        *measured = current;
    }
    (layout_changed, layout_changed || drawn_changed)
}

pub(super) fn update_scroll(scrolled: &mut Scrolled, new: &Scrolled) -> (bool, bool) {
    if new.scroll_to.is_none() {
        scrolled.applied_target = None;
    }
    let target_changed = new
        .scroll_to
        .is_some_and(|target| scrolled.applied_target != Some(target.generation));
    let anchor_changed = scrolled.preserve_anchor != new.preserve_anchor;
    let axis_changed = scrolled.axis != new.axis;
    let scroll_changed = axis_changed
        || scrolled.grows != new.grows
        || scrolled.base_bar_start.to_bits() != new.base_bar_start.to_bits()
        || scrolled.bar_ends.1.to_bits() != new.bar_ends.1.to_bits()
        || target_changed
        || anchor_changed;
    let covered_changed = scrolled.base_covered.to_bits() != new.base_covered.to_bits()
        || scrolled.covered_bottom.to_bits() != new.covered_bottom.to_bits()
        || scrolled.clip_top != new.clip_top
        || scrolled.hide_scrollbar != new.hide_scrollbar
        || scrolled.cross_bleed.0.to_bits() != new.cross_bleed.0.to_bits()
        || scrolled.cross_bleed.1.to_bits() != new.cross_bleed.1.to_bits()
        || scrolled.edge_fade.to_bits() != new.edge_fade.to_bits();
    let mut changed = scroll_changed || covered_changed;
    let mut dirty = changed;
    scrolled.axis = new.axis;
    scrolled.grows = new.grows;
    scrolled.base_bar_start = new.base_bar_start;
    scrolled.bar_ends = (new.base_bar_start + scrolled.pinned_height, new.bar_ends.1);
    scrolled.base_covered = new.base_covered;
    scrolled.covered = new.base_covered + scrolled.pinned_height;
    scrolled.covered_bottom = new.covered_bottom;
    scrolled.clip_top = new.clip_top;
    scrolled.scroll_to = new.scroll_to;
    scrolled.preserve_anchor = new.preserve_anchor;
    scrolled.hide_scrollbar = new.hide_scrollbar;
    scrolled.cross_bleed = new.cross_bleed;
    scrolled.edge_fade = new.edge_fade;
    if !scrolled.preserve_anchor || axis_changed {
        scrolled.anchors.clear();
    }
    match (&mut scrolled.paged, new.paged) {
        (Some(paged), Some(new)) if paged.asked != new.asked => {
            paged.asked = new.asked;
            paged.turning = true;
            changed = true;
            dirty = true;
        }
        (Some(_), Some(_)) => {}
        (paged, new) => {
            let flipped = paged.is_some() != new.is_some();
            changed |= flipped;
            dirty |= flipped;
            *paged = new;
        }
    }
    (changed, dirty)
}

pub(super) fn update_lazy_grid<M>(lazy: &mut Lazy<M>, new: Lazy<M>) -> bool {
    let changed = !lazy.lays_out_as(&new) || new.scroll_to.map(|(key, _)| key) != lazy.scrolled;
    let built = std::mem::take(&mut lazy.built);
    *lazy = Lazy {
        built,
        rebuild: true,
        laid_columns: lazy.laid_columns,
        scrolled: lazy.scrolled,
        band: lazy.band,
        laid_window: None,
        laid_raised: None,
        #[cfg(debug_assertions)]
        warned_unbounded: lazy.warned_unbounded,
        ..new
    };
    changed
}

pub(super) fn update_lazy_list<M>(lazy: &mut LazyRows<M>, new: LazyRows<M>) -> bool {
    let changed = !lazy.lays_out_as(&new) || new.scroll_to.map(|(key, _)| key) != lazy.scrolled;
    let built = std::mem::take(&mut lazy.built);
    let mut heights = std::mem::take(&mut lazy.heights);
    let dropped_known =
        new.count < heights.len() && heights[new.count..].iter().any(Option::is_some);
    heights.resize(new.count, None);
    *lazy = LazyRows {
        built,
        rebuild: true,
        scrolled: lazy.scrolled,
        heights,
        known_sum: lazy.known_sum,
        known_count: lazy.known_count,
        laid_width: lazy.laid_width,
        laid_window: None,
        heights_changed: false,
        #[cfg(debug_assertions)]
        warned_unbounded: lazy.warned_unbounded,
        #[cfg(test)]
        recompute_calls: lazy.recompute_calls,
        ..new
    };
    if dropped_known {
        lazy.recompute_known();
    }
    changed
}

pub(super) fn split<M>(kind: Kind<M>) -> (Shown<M>, Vec<View<M>>) {
    match kind {
        Kind::Boxed(boxed) => (
            Shown::Boxed {
                axis: boxed.axis,
                spacing: boxed.spacing,
                homogeneous: boxed.homogeneous,
            },
            boxed.children,
        ),
        Kind::Overlay(children) => (Shown::Overlay, children),
        Kind::SidePanel(panel) => (Shown::SidePanel(panel.0), panel.1),
        Kind::Centred(children) => (Shown::Centred(CentredFit::default()), children),
        Kind::Form(part, children) => (
            Shown::Form(match part {
                FormPart::Form { most } => Fitted::Form { most, rows_key: 0 },
                FormPart::Row => Fitted::Row { how: How::Trailing },
            }),
            children,
        ),
        Kind::Grid(grid) => (
            Shown::Grid {
                spacing: grid.spacing,
                homogeneous: grid.homogeneous,
            },
            grid.children,
        ),
        Kind::Columns(columns) => (
            Shown::Columns {
                count: columns.count,
                spacing: columns.spacing,
            },
            columns.children,
        ),
        Kind::Wrap(wrap) => (
            Shown::Wrap {
                spacing: wrap.spacing,
                item_width: wrap.item_width,
            },
            wrap.children,
        ),
        Kind::Stack(stack) => (
            Shown::Stack {
                shown: stack.shown,
                narrow: stack.narrow,
                fits: stack.fits,
                owned: stack.owned,
                size_to_active: stack.size_to_active,
                crossfade: stack.crossfade,
                slide: stack.slide,
            },
            stack.children,
        ),
        Kind::Icon(icon) => (Shown::Icon(*icon), Vec::new()),
        Kind::Picture(path) => (Shown::Picture(path), Vec::new()),
        Kind::Spinner => (Shown::Spinner, Vec::new()),
        Kind::Path(path) => (Shown::Path(*path), Vec::new()),
        Kind::Levels(spec) => (Shown::Levels(spec), Vec::new()),
        Kind::CodeEditor(spec) => (
            Shown::CodeEditor(Box::new(crate::code_editor::CodeEditorNode::new(*spec))),
            Vec::new(),
        ),
        Kind::RichText(spec) => (
            Shown::RichText(Box::new(crate::rich_text::RichTextNode::new(*spec))),
            Vec::new(),
        ),
        Kind::Marquee(content, widest) => (Shown::Marquee(widest), vec![*content]),
        Kind::Scroll(scroll) => split_scroll(*scroll),
        Kind::LazyGrid(grid) => (split_lazy_grid(*grid), Vec::new()),
        Kind::LazyList(list) => (split_lazy_list(*list), Vec::new()),
        Kind::Label(label) => (
            Shown::Label(Box::new(Text {
                font: label.font.clone(),
                label: *label,
                whole: None,
                fitted: None,
                selection: None,
            })),
            Vec::new(),
        ),
        Kind::Entry(entry) => (split_entry(*entry), Vec::new()),
        Kind::Empty => (Shown::Empty, Vec::new()),
        Kind::Kept(making) => (Shown::Overlay, vec![making.make().0]),
        Kind::Styled(_) => unreachable!("a view made in the style is made before it is shown"),
    }
}

fn split_scroll<M>(scroll: crate::view::Scroll<M>) -> (Shown<M>, Vec<View<M>>) {
    let mut children = vec![*scroll.content];
    if let Some(pinned) = scroll.pinned {
        children.push(*pinned);
    }
    let scrolled = Scrolled::new(
        scroll.axis,
        scroll.grows,
        scroll.paged,
        (
            scroll.bar_ends.effective(),
            scroll.covered,
            scroll.covered_bottom,
            scroll.clip_top,
        ),
        scroll.scroll_to,
        (
            scroll.preserve_anchor,
            scroll.hide_scrollbar,
            scroll.cross_bleed,
            scroll.edge_fade,
        ),
    );
    (Shown::Scroll(Box::new(scrolled)), children)
}

fn split_lazy_grid<M>(grid: crate::view::LazyGrid<M>) -> Shown<M> {
    Shown::LazyGrid(Box::new(Lazy {
        columns: grid.columns,
        fit: grid.fit,
        kept_width: grid.kept_width,
        laid_columns: grid.columns,
        scroll_to: grid.scroll_to,
        scrolled: None,
        count: grid.count,
        cell: grid.cell,
        spacing: grid.spacing,
        build: grid.build,
        built: Vec::new(),
        rebuild: false,
        band: None,
        raised: grid.raised,
        laid_window: None,
        laid_raised: None,
        #[cfg(debug_assertions)]
        warned_unbounded: false,
    }))
}

fn split_lazy_list<M>(list: crate::view::LazyList<M>) -> Shown<M> {
    Shown::LazyList(Box::new(LazyRows {
        count: list.count,
        estimated: list.estimated,
        spacing: list.spacing,
        scroll_to: list.scroll_to,
        scrolled: None,
        build: list.build,
        built: Vec::new(),
        rebuild: false,
        heights: vec![None; list.count],
        known_sum: 0.0,
        known_count: 0,
        laid_width: None,
        laid_window: None,
        heights_changed: false,
        #[cfg(debug_assertions)]
        warned_unbounded: false,
        #[cfg(test)]
        recompute_calls: 0,
    }))
}

fn split_entry<M>(entry: crate::view::Entry) -> Shown<M> {
    let mut field = Field::new(entry.text, entry.secret, entry.placeholder, entry.font);
    field.color = entry.color;
    field.revealed = entry.revealed;
    field.owned_reveal = entry.owned_reveal;
    field.read_only = entry.read_only;
    field.natural_width = entry.natural_width;
    field.digits = entry.digits;
    field.centred = entry.centred;
    field.lines = entry.lines;
    field.submit_on_enter = entry.submit_on_enter;
    field.kept = entry.kept;
    field.completion = entry.completion;
    field.focus_selects = entry.focus_selects;
    field.line_numbers = entry.line_numbers;
    field.highlights = entry.highlights;
    field.active_highlight = entry.active_highlight;
    field.spans = entry.spans;
    field.complete();
    Shown::Entry(Box::new(field))
}
