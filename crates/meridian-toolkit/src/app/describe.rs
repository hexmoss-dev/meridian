//! Surfaces described by a component, matched with those shown, and their sizes and places.

use meridian_style::{BackdropPolarity, Style};
use meridian_text::Typesetter;

use super::{
    Drawn, RequestedWindowSize, Shell, Shown, Surface,
    glass::{PopupStyles, clear_shown_glass_gauge},
};
use crate::{
    access,
    access::Request,
    display::Display,
    surface::{Anchor, Bounds, KeyboardInteractivity, LayerOptions, Placement, WindowOptions},
    tree::{Node, Popover},
    view::{Axis, Key, Side},
};

pub(super) fn describe<M: 'static>(
    display: &Display,
    asked: &async_channel::Sender<(Key, Request)>,
    shown: &mut Vec<Shown<M>>,
    surfaces: Vec<Surface<M>>,
    base_style: &Style,
    typesetter: &mut Typesetter,
    told: &mut Vec<M>,
) -> bool {
    for shown in shown.iter_mut() {
        shown.access_stale = true;
    }
    let (mut leaving, staying): (Vec<_>, Vec<_>) = std::mem::take(shown)
        .into_iter()
        .partition(|shown| shown.leaving.is_some() && !shown.hidden);
    let mut kept: Vec<Option<Shown<M>>> = staying.into_iter().map(Some).collect();
    let mut made = false;
    for described in surfaces {
        // One the compositor closed, as its output went, is made again.
        let found = kept.iter_mut().find(|kept| {
            kept.as_ref().is_some_and(|kept| {
                kept.key == described.key && kept.surface.keeps(&described.role)
            })
        });
        if let Some(mut kept) = found.and_then(Option::take) {
            let hidden = described.hidden;
            let effective_base = described.style_override.as_deref().unwrap_or(base_style);
            let popup_styles = PopupStyles::from_drawn(effective_base, &kept.drawn);
            kept.update(described, &popup_styles);
            kept.hide(hidden, told);
            shown.push(kept);
            continue;
        }
        // One fading out under its key comes back as it fades in, or gives
        // way at once to one there at once.
        if let Some(at) = leaving
            .iter()
            .position(|going| going.key == described.key && going.surface.keeps(&described.role))
        {
            let mut going = leaving.swap_remove(at);
            if described.fading.is_some_and(|fading| fading.coming) {
                going.come_back();
                let effective_base = described.style_override.as_deref().unwrap_or(base_style);
                let popup_styles = PopupStyles::from_drawn(effective_base, &going.drawn);
                going.update(described, &popup_styles);
                shown.push(going);
                continue;
            }
            told.extend(going.told_gone.take());
        }
        if let Some(built) = make_shown(
            display, asked, described, base_style, shown, &kept, typesetter, told,
        ) {
            made = true;
            shown.push(built);
        }
    }
    retire_removed(kept, shown, told);
    shown.extend(leaving);
    // Configured before this draw, as a layer shell client does, a surface
    // shows with its first frame, not a turn of the main loop after the
    // compositor arranged it.
    if made {
        display.roundtrip();
    }
    made
}

#[expect(
    clippy::too_many_arguments,
    reason = "initial surface creation needs display, access channel, base style, sibling surfaces, typesetter, and output queue"
)]
fn make_shown<M: 'static>(
    display: &Display,
    asked: &async_channel::Sender<(Key, Request)>,
    described: Surface<M>,
    base_style: &Style,
    shown: &[Shown<M>],
    kept: &[Option<Shown<M>>],
    typesetter: &mut Typesetter,
    told: &mut Vec<M>,
) -> Option<Shown<M>> {
    let parent_toplevel = match &described.role {
        crate::app::Role::Window(options) => options.parent_window.and_then(|parent_key| {
            shown
                .iter()
                .chain(kept.iter().flatten())
                .find(|candidate| candidate.key == parent_key)
                .and_then(|candidate| match &candidate.surface {
                    Shell::Window { surface, .. } => Some(surface.toplevel()),
                    _ => None,
                })
        }),
        _ => None,
    };
    let popup_styles = PopupStyles::base(described.style_override.as_deref().unwrap_or(base_style));
    let style_popover = |anchor, root: &mut crate::view::View<M>| {
        root.in_style_defer_popovers(&popup_styles.style_for(anchor));
    };
    let mut root = Node::new_with_popover_styler(described.root, Some(&style_popover));
    let surface = Shell::make(
        display,
        described.role,
        described.copied,
        &mut root,
        typesetter,
        described.hidden,
        parent_toplevel,
    )?;
    if let Shell::Window { surface, .. } = &surface {
        surface.sync_app_menu_snapshot(described.app_menu.as_ref().map(|m| m.snapshot.as_slice()));
    }
    if let Some(made) = &described.made {
        told.push(made(surface.showing().wl_surface().clone()));
    }
    if let Some(made) = &described.runs.made {
        made(surface.showing().wl_surface().clone());
    }
    let access =
        (!matches!(surface, Shell::Copy { .. })).then(|| access::Window::new(described.key, asked));
    Some(Shown {
        key: described.key,
        surface,
        root,
        gone: Vec::new(),
        fading: described.fading,
        told_shown: described.shown,
        drawn_once: false,
        frame_ready: false,
        told_gone: described.gone,
        told_output: described.output,
        output: None,
        told_output_info: described.output_info,
        active_output: None,
        told_scale: described.scale,
        scale: None,
        told_covered: described.covered,
        covered: false,
        told_behind: described.behind,
        behind: None,
        told_tint: described.tint,
        tint: None,
        tinting: None,
        gauged: None,
        glass_polarity: BackdropPolarity::new(),
        glass_gauged: None,
        glass_snap: false,
        glass_probe: super::glass::GlassProbe::Idle,
        style_override: described.style_override,
        told_close: described.close,
        told_state: described.state,
        state: None,
        told_bounds: described.bounds,
        bounds: None,
        told_shortcuts: described.shortcuts,
        app_menu: described.app_menu,
        told_app_menu_active: described.app_menu_active,
        app_menu_active: None,
        app_menu_open: described.app_menu_open,
        runs: described.runs,
        access,
        access_keyboard: None,
        access_stale: true,
        access_pushed: std::rc::Rc::new(std::cell::Cell::new(false)),
        handle_pushed: std::rc::Rc::new(std::cell::Cell::new(false)),
        access_told: None,
        leaving: None,
        fading_out: false,
        faded_in: false,
        left: false,
        hidden: described.hidden,
        drawn: Drawn::default(),
    })
}

fn retire_removed<M: 'static>(
    kept: Vec<Option<Shown<M>>>,
    shown: &mut Vec<Shown<M>>,
    told: &mut Vec<M>,
) {
    for mut going in kept.into_iter().flatten() {
        clear_shown_glass_gauge(&mut going);
        let drawn = going.drawn.root.is_some() && !going.surface.closed();
        // Hidden, it was told gone as it hid, or never showed.
        let hidden = std::mem::take(&mut going.hidden);
        if going.fading.is_some()
            && drawn
            && let Shell::Layer {
                options, surface, ..
            } = &mut going.surface
        {
            options.keyboard = KeyboardInteractivity::None;
            surface.let_go();
            going.leaving = Some(going.drawn.ids.cookie());
            shown.push(going);
        } else if !hidden {
            told.extend(going.told_gone);
        }
    }
}

pub(super) fn leave<M: 'static>(shown: &mut Vec<Shown<M>>, told: &mut Vec<M>) -> bool {
    if !shown.iter().any(|shown| shown.left) {
        return false;
    }
    let mut hid = false;
    for hiding in shown.iter_mut().filter(|shown| shown.left && shown.hidden) {
        hiding.leaving = None;
        hiding.fading_out = false;
        hiding.left = false;
        told.extend(hiding.told_gone.take());
        hid = true;
    }
    let (left, staying) = std::mem::take(shown)
        .into_iter()
        .partition(|shown| shown.left);
    *shown = staying;
    told.extend(
        left.into_iter()
            .filter_map(|shown: Shown<M>| shown.told_gone),
    );
    hid
}

pub(super) fn sized<M>(
    options: &LayerOptions,
    root: &mut Node<M>,
    typesetter: &mut Typesetter,
) -> LayerOptions {
    let stretched = |edges: Anchor| options.anchor.contains(edges);
    let mut sized = options.clone();
    if sized.size.0 == 0 && !stretched(Anchor::Left | Anchor::Right) {
        sized.size.0 = whole(root.measure(Axis::Across, None, typesetter).1);
    }
    if sized.size.1 == 0 && !stretched(Anchor::Top | Anchor::Bottom) {
        let width = (sized.size.0 > 0).then_some(sized.size.0 as f32);
        sized.size.1 = whole(root.measure(Axis::Down, width, typesetter).1);
    }
    sized
}

pub(super) fn least<M>(
    options: &WindowOptions,
    root: &mut Node<M>,
    typesetter: &mut Typesetter,
) -> (u32, u32) {
    let (mut width, mut height) = options.min_size;
    if width == 0 {
        width = whole(root.measure(Axis::Across, None, typesetter).0);
    }
    if height == 0 {
        height = whole(root.measure(Axis::Down, Some(width as f32), typesetter).0);
    }
    (width, height)
}

pub(super) fn limits<M>(
    options: &WindowOptions,
    root: &mut Node<M>,
    typesetter: &mut Typesetter,
) -> ((u32, u32), (u32, u32)) {
    limits_with_request(options, None, root, typesetter)
}

pub(crate) fn limits_with_request<M>(
    options: &WindowOptions,
    requested: Option<(u32, u32)>,
    root: &mut Node<M>,
    typesetter: &mut Typesetter,
) -> ((u32, u32), (u32, u32)) {
    let clamp = |value: u32, max: u32| if max > 0 { value.min(max) } else { value };
    let measured = least(options, root, typesetter);
    if !options.resizable {
        let picked = match requested {
            Some(req) => chosen_for_size(req, options.max_size, measured, root, typesetter),
            None => chosen(options, measured, root, typesetter),
        };
        let fixed = (
            clamp(picked.0, options.max_size.0),
            clamp(picked.1, options.max_size.1),
        );
        return (fixed, fixed);
    }
    let most = options.max_size;
    let min = (clamp(measured.0, most.0), clamp(measured.1, most.1));
    (min, most)
}

pub(super) fn chosen<M>(
    options: &WindowOptions,
    least: (u32, u32),
    root: &mut Node<M>,
    typesetter: &mut Typesetter,
) -> (u32, u32) {
    chosen_for_size(options.size, options.max_size, least, root, typesetter)
}

pub(crate) fn chosen_for_size<M>(
    size: (u32, u32),
    max_size: (u32, u32),
    least: (u32, u32),
    root: &mut Node<M>,
    typesetter: &mut Typesetter,
) -> (u32, u32) {
    let clamp = |value: u32, min: u32, max: u32| {
        let value = value.max(min);
        if max > 0 { value.min(max) } else { value }
    };
    let (mut width, mut height) = size;
    if width == 0 {
        width = whole(root.measure(Axis::Across, None, typesetter).1);
    }
    width = clamp(width, least.0, max_size.0).max(1);
    if height == 0 {
        height = whole(root.measure(Axis::Down, Some(width as f32), typesetter).1);
    }
    (width, clamp(height, least.1, max_size.1).max(1))
}

pub(super) fn reconcile_window_resize(
    requested: &mut Option<RequestedWindowSize>,
    configured: Option<(u32, u32)>,
    configure_serial: Option<u32>,
    constrained: bool,
) -> Option<(u32, u32)> {
    let req = requested.as_mut()?;
    if constrained {
        *requested = None;
        return None;
    }
    if let Some(cfg) = configured
        && cfg != (0, 0)
        && req.over_serial != configure_serial
    {
        if req.resolved == Some(cfg) {
            req.over_serial = configure_serial;
        } else {
            *requested = None;
            return None;
        }
    }
    Some(req.size)
}

pub(super) fn resolve_window_size(
    configured: (u32, u32),
    picked: (u32, u32),
    least: (u32, u32),
    most: (u32, u32),
    layout_constrained: bool,
) -> (u32, u32) {
    let axis = |configured: u32, picked: u32, min: u32, max: u32| {
        if layout_constrained && configured > 0 {
            return configured;
        }
        let mut size = if configured == 0 { picked } else { configured };
        if min > 0 {
            size = size.max(min);
        }
        if max > 0 {
            size = size.min(max);
        }
        size
    };
    (
        axis(configured.0, picked.0, least.0, most.0),
        axis(configured.1, picked.1, least.1, most.1),
    )
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::app) struct PopupAnchorKey {
    rect: Bounds,
    side: Side,
    align: crate::view::Align,
    offset: (i32, i32),
    gap: i32,
    pointer: bool,
    touch: bool,
}

impl PopupAnchorKey {
    pub(in crate::app) fn of<M>(popover: &Popover<M>, rect: Bounds, touch: bool) -> Self {
        let (dx, dy) = popover.options.offset;
        Self {
            rect,
            side: popover.side,
            align: popover.options.align,
            offset: (dx.round() as i32, dy.round() as i32),
            gap: popover.options.gap.round() as i32,
            pointer: popover.options.pointer,
            touch,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::app) struct PopupPin {
    anchor: Bounds,
    side: Side,
    align: crate::view::Align,
    x: i32,
    y: i32,
    pointer: bool,
}

pub(super) fn measure_popover_size<M>(
    popover: &mut Popover<M>,
    typesetter: &mut Typesetter,
) -> (u32, u32) {
    let width = whole(popover.root.measure(Axis::Across, None, typesetter).1);
    let height = whole(
        popover
            .root
            .measure(Axis::Down, Some(width as f32), typesetter)
            .1,
    );
    (width, height)
}

fn resolved_side(
    (p0, p_len): (i32, i32),
    (a0, a_len): (i32, i32),
    (before, after, initial): (Side, Side, Side),
) -> Side {
    if p0.saturating_add(p_len) <= a0 {
        before
    } else if p0 >= a0.saturating_add(a_len) {
        after
    } else {
        initial
    }
}

pub(super) fn capture_pin(initial: Placement, placed: Bounds, parent_size: (i32, i32)) -> PopupPin {
    if initial.pointer {
        return capture_pointer_pin(initial, placed);
    }
    let (px, py, pw, ph) = placed;
    let (ax, ay, aw, ah) = initial.anchor;
    let (side, align, x, y) = match initial.side {
        Side::Top | Side::Bottom => {
            let side = resolved_side((py, ph), (ay, ah), (Side::Top, Side::Bottom, initial.side));
            let y = if matches!(side, Side::Top) {
                py.saturating_add(ph)
            } else {
                py
            };
            let (align, x) = pin_edge_for_span(
                (px, pw),
                (ax, aw),
                initial.align,
                initial.offset.0,
                parent_size.0,
            );
            (side, align, x, y)
        }
        Side::Left | Side::Right => {
            let side = resolved_side((px, pw), (ax, aw), (Side::Left, Side::Right, initial.side));
            let x = if matches!(side, Side::Left) {
                px.saturating_add(pw)
            } else {
                px
            };
            let (align, y) = pin_edge_for_span(
                (py, ph),
                (ay, ah),
                initial.align,
                initial.offset.1,
                parent_size.1,
            );
            (side, align, x, y)
        }
    };
    PopupPin {
        anchor: initial.anchor,
        side,
        align,
        x,
        y,
        pointer: false,
    }
}

fn capture_pointer_pin(initial: Placement, placed: Bounds) -> PopupPin {
    let (px, py, pw, ph) = placed;
    let (ax, ay, aw, ah) = initial.anchor;
    let fallback_side = if matches!(initial.side, Side::Top) {
        Side::Top
    } else {
        Side::Bottom
    };
    let side = resolved_side((py, ph), (ay, ah), (Side::Top, Side::Bottom, fallback_side));
    let align = if px.saturating_add(pw) <= ax {
        crate::view::Align::End
    } else if px >= ax.saturating_add(aw) {
        crate::view::Align::Start
    } else if matches!(initial.align, crate::view::Align::Start)
        && px < ax.saturating_add(aw).saturating_sub(1)
    {
        crate::view::Align::End
    } else if matches!(initial.align, crate::view::Align::End)
        && px.saturating_add(pw) > ax.saturating_add(1)
    {
        crate::view::Align::Start
    } else {
        initial.align
    };
    let x = match align {
        crate::view::Align::End => px.saturating_add(pw),
        _ => px,
    };
    let y = match side {
        Side::Top => py.saturating_add(ph),
        _ => py,
    };
    PopupPin {
        anchor: initial.anchor,
        side,
        align,
        x,
        y,
        pointer: true,
    }
}

fn pin_edge_for_span(
    (p0, p_len): (i32, i32),
    (a0, a_len): (i32, i32),
    align: crate::view::Align,
    offset: i32,
    parent_len: i32,
) -> (crate::view::Align, i32) {
    let picked = match align {
        crate::view::Align::Start => {
            if p0 < a0.saturating_add(offset).saturating_sub(1) {
                crate::view::Align::End
            } else {
                crate::view::Align::Start
            }
        }
        crate::view::Align::End => {
            if p0.saturating_add(p_len)
                > a0.saturating_add(a_len)
                    .saturating_add(offset)
                    .saturating_add(1)
            {
                crate::view::Align::Start
            } else {
                crate::view::Align::End
            }
        }
        _ => {
            let centered = a0
                .saturating_add(a_len / 2)
                .saturating_sub(p_len / 2)
                .saturating_add(offset);
            if p0 < centered.saturating_sub(1) {
                crate::view::Align::End
            } else if p0 > centered.saturating_add(1) {
                crate::view::Align::Start
            } else if parent_len > 0 && a0.saturating_add(a_len / 2) > parent_len / 2 {
                crate::view::Align::End
            } else {
                crate::view::Align::Start
            }
        }
    };
    let edge = match picked {
        crate::view::Align::End => p0.saturating_add(p_len),
        _ => p0,
    };
    (picked, edge)
}

pub(super) fn pinned_placement(
    pin: PopupPin,
    size: (u32, u32),
    parent_size: (i32, i32),
    clamp_to_parent: bool,
) -> Placement {
    let (ax, ay, aw, ah) = pin.anchor;
    let (aw, ah) = (aw.max(1), ah.max(1));
    let mut x = pin.x;
    if clamp_to_parent
        && !pin.pointer
        && matches!(pin.side, Side::Top | Side::Bottom)
        && parent_size.0 > 0
    {
        let width_i = i32::try_from(size.0).unwrap_or(i32::MAX);
        if width_i <= parent_size.0 {
            let (left, right) = match pin.align {
                crate::view::Align::End => (x.saturating_sub(width_i), x),
                _ => (x, x.saturating_add(width_i)),
            };
            let shift = if right > parent_size.0 {
                parent_size.0.saturating_sub(right)
            } else if left < 0 {
                -left
            } else {
                0
            };
            x = x.saturating_add(shift);
        }
    }
    let anchor_x = match (pin.side, pin.align) {
        (Side::Top | Side::Bottom, crate::view::Align::End) | (Side::Right, _) => {
            ax.saturating_add(aw)
        }
        _ => ax,
    };
    let anchor_y = match (pin.side, pin.align) {
        (Side::Bottom, _) | (Side::Left | Side::Right, crate::view::Align::End) => {
            ay.saturating_add(ah)
        }
        _ => ay,
    };
    Placement {
        anchor: pin.anchor,
        size,
        side: pin.side,
        align: pin.align,
        offset: (x.saturating_sub(anchor_x), pin.y.saturating_sub(anchor_y)),
        pointer: false,
    }
}

pub(super) fn placement<M>(
    popover: &mut Popover<M>,
    anchor: Bounds,
    parent_size: (i32, i32),
    typesetter: &mut Typesetter,
    touch: bool,
    clamp_to_parent: bool,
) -> Placement {
    let (width, height) = measure_popover_size(popover, typesetter);
    let (dx, dy) = popover.options.offset;
    let (offset, gap) = (
        (dx.round() as i32, dy.round() as i32),
        popover.options.gap.round() as i32,
    );
    let (x, y, w, h) = anchor;
    if popover.options.pointer {
        // Expand the anchor symmetrically by the cursor clearance so flipping
        // across either axis keeps the same gap away from the pointer.
        let (mut dx, mut dy) = (offset.0.abs(), offset.1.abs());
        if touch {
            let (tdx, tdy) = crate::menu::FROM_POINT_TOUCH;
            dx = dx.max(tdx.round() as i32);
            dy = dy.max(tdy.round() as i32);
        }
        let (align, side) = flip_pointer_placement(
            anchor,
            (dx, dy),
            (width, height),
            parent_size,
            popover.options.align,
            popover.side,
        );
        return Placement {
            anchor: (x - dx, y - dy, (w + 2 * dx).max(1), (h + 2 * dy).max(1)),
            size: (width, height),
            side,
            align,
            offset: (0, 0),
            pointer: true,
        };
    }
    // Kept off on both sides, as the compositor flips it to the other
    // where it would not fit, but not its offset.
    let anchor = match popover.side {
        Side::Top | Side::Bottom => (x, y - gap, w, h + 2 * gap),
        Side::Left | Side::Right => (x - gap, y, w + 2 * gap, h),
    };
    let (align, offset) = if clamp_to_parent {
        clamp_anchored_placement(
            (x, w),
            width,
            parent_size.0,
            popover.side,
            popover.options.align,
            offset,
        )
    } else {
        (popover.options.align, offset)
    };
    Placement {
        anchor,
        size: (width, height),
        side: popover.side,
        align,
        offset,
        pointer: false,
    }
}

fn clamp_anchored_placement(
    (x, w): (i32, i32),
    width: u32,
    parent_w: i32,
    side: Side,
    align: crate::view::Align,
    offset: (i32, i32),
) -> (crate::view::Align, (i32, i32)) {
    if !matches!(side, Side::Top | Side::Bottom) || parent_w <= 0 {
        return (align, offset);
    }
    let width_i = i32::try_from(width).unwrap_or(i32::MAX);
    if width_i > parent_w {
        return (align, offset);
    }
    let span = |candidate: crate::view::Align| -> (i32, i32) {
        let left = match candidate {
            crate::view::Align::Start => x.saturating_add(offset.0),
            crate::view::Align::End => x
                .saturating_add(w)
                .saturating_sub(width_i)
                .saturating_add(offset.0),
            _ => x
                .saturating_add(w / 2)
                .saturating_sub(width_i / 2)
                .saturating_add(offset.0),
        };
        (left, left.saturating_add(width_i))
    };
    let (left, right) = span(align);
    if left >= 0 && right <= parent_w {
        return (align, offset);
    }
    let picked = if right > parent_w {
        crate::view::Align::End
    } else {
        crate::view::Align::Start
    };
    let (picked_left, picked_right) = span(picked);
    let shift = if picked_right > parent_w {
        parent_w.saturating_sub(picked_right)
    } else if picked_left < 0 {
        -picked_left
    } else {
        0
    };
    (picked, (offset.0.saturating_add(shift), offset.1))
}

fn flip_pointer_placement(
    (x, y, w, h): Bounds,
    (dx, dy): (i32, i32),
    (width, height): (u32, u32),
    (parent_w, parent_h): (i32, i32),
    mut align: crate::view::Align,
    mut side: Side,
) -> (crate::view::Align, Side) {
    let width_i = i32::try_from(width).unwrap_or(i32::MAX);
    let height_i = i32::try_from(height).unwrap_or(i32::MAX);
    if parent_w > 0 {
        let right_edge = x
            .saturating_add(w)
            .saturating_add(dx)
            .saturating_add(width_i);
        let left_room = x.saturating_sub(dx);
        match align {
            crate::view::Align::Start if right_edge > parent_w && left_room >= width_i => {
                align = crate::view::Align::End;
            }
            crate::view::Align::End if left_room < width_i && right_edge <= parent_w => {
                align = crate::view::Align::Start;
            }
            _ => {}
        }
    }
    if parent_h > 0 {
        let bottom_edge = y
            .saturating_add(h)
            .saturating_add(dy)
            .saturating_add(height_i);
        let top_room = y.saturating_sub(dy);
        match side {
            Side::Bottom if bottom_edge > parent_h && top_room >= height_i => {
                side = Side::Top;
            }
            Side::Top if top_room < height_i && bottom_edge <= parent_h => {
                side = Side::Bottom;
            }
            _ => {}
        }
    }
    (align, side)
}
pub(super) fn whole(size: f32) -> u32 {
    // Never 0, which asks to be stretched between edges it is not
    // anchored to.
    (size.ceil() as u32).max(1)
}

#[cfg(test)]
mod tests;
