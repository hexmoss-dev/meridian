//! Fit-driven toolbar overflow, submenu conversion, and floating bottom-bar
//! relocation.

use std::rc::Rc;

use meridian_motion::Spring;

use crate::{
    WidgetLayout, WidgetMotion,
    access::Role,
    menu::MenuItem,
    navigation,
    view::{Align, Axis, Boxed, Insets, Key, Kind, Sink, View, Widget},
};

use super::{Dispatch, Page, TOOLBAR_SPACING, chrome::Chrome, toolbar::STACKED_BOTTOM_SPACING};

/// Extra width past the drop threshold required before a relocated toolbar
/// control returns to the top bar, preventing resize wobble.
pub(crate) const RELOCATION_HYSTERESIS: f32 = 28.0;

/// Minimum top-toolbar title pill width before custom popovers or secondary
/// leading controls relocate to the floating bottom bar.
const MIN_TITLE_PILL: f32 = 76.0;

/// Upper bound on nested menu depth extracted when converting a menu-backed
/// toolbar popover (`Dropdown` or menu button) into a window-menu submenu.
const MAX_OVERFLOW_MENU_DEPTH: usize = 4;

/// Which bottom-relocated toolbar group reported its rendered width.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelocatedPart {
    Popovers,
    Leading,
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct ToolbarRelocation {
    pub(super) switcher_needed: Option<f32>,
    pub(super) popovers_dropped: bool,
    pub(super) popovers_width: f32,
    pub(super) leading_dropped: bool,
    pub(super) leading_width: f32,
    pub(super) capsule_height: f32,
    pub(super) last_fit: Option<(f32, f32)>,
}

impl ToolbarRelocation {
    pub(super) fn is_empty(self) -> bool {
        self.switcher_needed.is_none() && !self.popovers_dropped && !self.leading_dropped
    }

    pub(super) fn mask(self) -> (bool, bool, bool) {
        (
            self.switcher_needed.is_some(),
            self.popovers_dropped,
            self.leading_dropped,
        )
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct ToolbarCapabilities {
    pub(super) has_switcher: bool,
    pub(super) has_popovers: bool,
    pub(super) has_sec_leading: bool,
    pub(super) has_back: bool,
    pub(super) has_middle_content: bool,
}

pub(super) struct RelocatedControls<M> {
    pub(super) leading: Vec<View<M>>,
    pub(super) switcher: Option<View<M>>,
    pub(super) popovers: Vec<View<M>>,
}

impl<M> RelocatedControls<M> {
    pub(super) fn is_empty(&self) -> bool {
        self.leading.is_empty() && self.switcher.is_none() && self.popovers.is_empty()
    }
}

/// Converts a toolbar action view into a window-menu item when possible: plain
/// pressable buttons become [`MenuItem::new`], menu-backed controls such as
/// [`Dropdown`](crate::Dropdown) become [`MenuItem::submenu`], and arbitrary
/// custom popovers return `None` so they stay eligible for bottom-bar fallback.
pub(super) fn item_of<M: Clone + 'static>(button: &View<M>) -> Option<MenuItem<M>> {
    let handlers = button.handlers.get()?;
    let name = || {
        handlers
            .access
            .as_ref()
            .and_then(|access| access.name.clone())
            .or_else(|| first_label(button))
    };
    if handlers.opens_popover {
        if handlers.lazy_popover.is_some() {
            return None;
        }
        let popover = button.popover.as_ref()?;
        let sections = extract_menu_sections(&popover.root, 0)?;
        return Some(MenuItem::submenu(name()?, sections).enabled(!handlers.insensitive));
    }
    if let Some(pressed) = handlers.press.clone() {
        return Some(MenuItem::new(name()?, pressed).enabled(!handlers.insensitive));
    }
    let is_button = handlers.access.as_deref().and_then(|access| access.role) == Some(Role::Button);
    if is_button || handlers.insensitive {
        return Some(MenuItem::disabled(name()?));
    }
    None
}

struct MenuColumn<'a, M> {
    children: &'a [View<M>],
    pages: Option<&'a [View<M>]>,
}

fn extract_menu_sections<M: Clone + 'static>(
    view: &View<M>,
    depth: usize,
) -> Option<Vec<Vec<MenuItem<M>>>> {
    let column = find_menu_column(view)?;
    extract_menu_column(column.children, column.pages, None, depth)
}

fn extract_menu_column<M: Clone + 'static>(
    menu_children: &[View<M>],
    pages: Option<&[View<M>]>,
    back_key: Option<crate::view::Key>,
    depth: usize,
) -> Option<Vec<Vec<MenuItem<M>>>> {
    if depth >= MAX_OVERFLOW_MENU_DEPTH {
        return None;
    }
    let mut sections: Vec<Vec<MenuItem<M>>> = Vec::new();
    let mut current: Vec<MenuItem<M>> = Vec::new();
    for child in menu_children {
        if matches!(child.kind, Kind::Empty) && child.handlers.get().is_none() {
            if !current.is_empty() {
                sections.push(std::mem::take(&mut current));
            }
            continue;
        }
        if back_key.is_some() && child.handlers.get().and_then(|h| h.switch_page) == back_key {
            continue;
        }
        let item = extract_menu_row(child, pages, depth)?;
        current.push(item);
    }
    if !current.is_empty() {
        sections.push(current);
    }
    (!sections.is_empty()).then_some(sections)
}

fn find_menu_column<M>(view: &View<M>) -> Option<MenuColumn<'_, M>> {
    match &view.kind {
        Kind::Boxed(Boxed {
            axis: Axis::Down,
            children,
            ..
        }) if view
            .handlers
            .get()
            .and_then(|h| h.access.as_deref())
            .and_then(|a| a.role)
            == Some(Role::Menu) =>
        {
            Some(MenuColumn {
                children,
                pages: None,
            })
        }
        Kind::Overlay(children) if children.len() == 1 => find_menu_column(&children[0]),
        Kind::Scroll(scroll) => find_menu_column(&scroll.content),
        Kind::Stack(stack) => {
            let root = find_menu_column(stack.children.first()?)?;
            Some(MenuColumn {
                children: root.children,
                pages: Some(&stack.children),
            })
        }
        _ => None,
    }
}

fn extract_inline_submenu<M: Clone + 'static>(
    target_key: crate::view::Key,
    pages: &[View<M>],
    depth: usize,
) -> Option<Vec<Vec<MenuItem<M>>>> {
    let page = pages.iter().find(|p| p.key == Some(target_key))?;
    let sub_col = find_menu_column(page)?;
    let back_key = page
        .handlers
        .get()
        .and_then(|h| h.key_switch.first().map(|(_, key)| *key));
    extract_menu_column(sub_col.children, Some(pages), back_key, depth + 1)
}

fn extract_menu_row<M: Clone + 'static>(
    child: &View<M>,
    pages: Option<&[View<M>]>,
    depth: usize,
) -> Option<MenuItem<M>> {
    if let Kind::Label(text) = &child.kind
        && child.handlers.get().is_none()
    {
        return (!text.text.is_empty()).then(|| MenuItem::heading(text.text.clone()));
    }
    if let Kind::Boxed(Boxed {
        axis: Axis::Across,
        children,
        ..
    }) = &child.kind
        && child.handlers.get().is_none()
        && !children.is_empty()
    {
        let items: Option<Vec<_>> = children
            .iter()
            .map(|button| extract_menu_row(button, pages, depth))
            .collect();
        return Some(MenuItem::strip(items?));
    }
    let handlers = child.handlers.get()?;
    let access = handlers.access.as_deref()?;
    if !matches!(
        access.role?,
        Role::MenuItem | Role::MenuItemRadio | Role::MenuItemCheckBox
    ) {
        return None;
    }
    let label = access.name.clone().or_else(|| first_label(child))?;
    if let Some(popover) = child.popover.as_ref() {
        let sub = extract_menu_sections(&popover.root, depth + 1)?;
        return Some(MenuItem::submenu(label, sub).enabled(!handlers.insensitive));
    }
    if let (Some(target_key), Some(stack_pages)) = (handlers.switch_page, pages) {
        let sub = extract_inline_submenu(target_key, stack_pages, depth)?;
        return Some(MenuItem::submenu(label, sub).enabled(!handlers.insensitive));
    }
    let sink = if let Some(msg) = handlers.press.clone() {
        Sink::Tell(msg)
    } else if let Some(run) = handlers.run.as_deref().and_then(|r| r.press.as_ref()) {
        Sink::Run(Rc::clone(run))
    } else if handlers.insensitive {
        Sink::Run(Rc::new(|| {}))
    } else {
        return None;
    };
    let mut item = MenuItem::with_sink(label, sink).enabled(!handlers.insensitive);
    if let Some(toggled) = access.toggled {
        item = item.checked(toggled == accesskit::Toggled::True);
    }
    Some(item)
}

fn first_label<M>(view: &View<M>) -> Option<String> {
    match &view.kind {
        Kind::Label(text) if !text.text.is_empty() => Some(text.text.clone()),
        Kind::Boxed(Boxed { children, .. })
        | Kind::Overlay(children)
        | Kind::Centred(children)
        | Kind::Form(_, children) => children.iter().find_map(first_label),
        Kind::Stack(stack) => stack.children.iter().find_map(first_label),
        Kind::Grid(grid) => grid.children.iter().find_map(first_label),
        Kind::Columns(columns) => columns.children.iter().find_map(first_label),
        _ => None,
    }
}

enum TierStep {
    Continue(bool),
    Return(bool, bool),
}

fn evaluate_switcher_tier(
    reloc: &mut ToolbarRelocation,
    has_switcher: bool,
    available: f32,
    natural: f32,
) -> TierStep {
    if !has_switcher {
        if reloc.switcher_needed.is_some() {
            reloc.switcher_needed = None;
            return TierStep::Continue(true);
        }
        return TierStep::Continue(false);
    }
    let Some(needed) = reloc.switcher_needed else {
        return if natural > available + 0.5 {
            reloc.switcher_needed = Some(natural);
            TierStep::Return(true, false)
        } else {
            TierStep::Return(false, false)
        };
    };
    let extra_cost = if reloc.popovers_dropped {
        reloc.popovers_width
    } else {
        0.0
    } + if reloc.leading_dropped {
        reloc.leading_width
    } else {
        0.0
    };
    let waiting = (reloc.popovers_dropped && reloc.popovers_width == 0.0)
        || (reloc.leading_dropped && reloc.leading_width == 0.0);
    if !waiting && (available - extra_cost) >= needed + RELOCATION_HYSTERESIS {
        reloc.switcher_needed = None;
        let popovers_toggled = reloc.popovers_dropped;
        reloc.popovers_dropped = false;
        reloc.popovers_width = 0.0;
        reloc.leading_dropped = false;
        reloc.leading_width = 0.0;
        return TierStep::Return(true, popovers_toggled);
    }
    TierStep::Continue(false)
}

fn evaluate_popovers_tier(
    reloc: &mut ToolbarRelocation,
    has_popovers: bool,
    available: f32,
    min_title_room: f32,
) -> TierStep {
    if !has_popovers {
        if reloc.popovers_dropped {
            reloc.popovers_dropped = false;
            reloc.popovers_width = 0.0;
            return TierStep::Continue(true);
        }
        return TierStep::Continue(false);
    }
    if !reloc.popovers_dropped {
        if available + 0.5 < min_title_room {
            reloc.popovers_dropped = true;
            reloc.popovers_width = 0.0;
            return TierStep::Return(true, true);
        }
        return TierStep::Continue(false);
    }
    let leading_cost = if reloc.leading_dropped {
        reloc.leading_width
    } else {
        0.0
    };
    let waiting_leading = reloc.leading_dropped && reloc.leading_width == 0.0;
    if reloc.popovers_width > 0.0
        && !waiting_leading
        && (available - reloc.popovers_width - leading_cost)
            >= min_title_room + RELOCATION_HYSTERESIS
    {
        reloc.popovers_dropped = false;
        reloc.popovers_width = 0.0;
        return TierStep::Return(true, true);
    }
    TierStep::Continue(false)
}

fn evaluate_leading_tier(
    reloc: &mut ToolbarRelocation,
    has_sec_leading: bool,
    available: f32,
    min_title_room: f32,
) -> bool {
    if !has_sec_leading {
        if reloc.leading_dropped {
            reloc.leading_dropped = false;
            reloc.leading_width = 0.0;
            return true;
        }
        return false;
    }
    if !reloc.leading_dropped {
        if available + 0.5 < min_title_room {
            reloc.leading_dropped = true;
            reloc.leading_width = 0.0;
            return true;
        }
        return false;
    }
    if reloc.leading_width > 0.0
        && (available - reloc.leading_width) >= min_title_room + RELOCATION_HYSTERESIS
    {
        reloc.leading_dropped = false;
        reloc.leading_width = 0.0;
        return true;
    }
    false
}

/// Evaluates fit-driven toolbar relocation transitions against `available`
/// (`middle_available_after_overflow`) and `natural` (current top middle
/// natural width including horizontal margins).
///
/// Returns `(changed, popovers_toggled)` so the caller can clear stale
/// `left_out` indices when non-overflowable popovers enter or leave the top
/// actions pill.
pub(super) fn evaluate_relocation(
    reloc: &mut ToolbarRelocation,
    caps: ToolbarCapabilities,
    available: f32,
    natural: f32,
    capsule_height: f32,
) -> (bool, bool) {
    if reloc.capsule_height != 0.0 && (reloc.capsule_height - capsule_height).abs() > 0.5 {
        let was_popovers = reloc.popovers_dropped;
        let had_state = !reloc.is_empty();
        *reloc = ToolbarRelocation {
            capsule_height,
            last_fit: Some((available, natural)),
            ..ToolbarRelocation::default()
        };
        return (had_state, was_popovers);
    }
    reloc.capsule_height = capsule_height;
    reloc.last_fit = Some((available, natural));

    let mut changed = match evaluate_switcher_tier(reloc, caps.has_switcher, available, natural) {
        TierStep::Return(changed, toggled) => return (changed, toggled),
        TierStep::Continue(changed) => changed,
    };

    let min_title_room = if caps.has_middle_content {
        let cap_floor = (2.0 * capsule_height).max(MIN_TITLE_PILL) + 2.0 * TOOLBAR_SPACING;
        natural.min(cap_floor)
    } else {
        TOOLBAR_SPACING
    };

    let popovers_toggled =
        match evaluate_popovers_tier(reloc, caps.has_popovers, available, min_title_room) {
            TierStep::Return(changed, toggled) => return (changed, toggled),
            TierStep::Continue(cleared) => {
                changed |= cleared;
                cleared
            }
        };

    changed |= evaluate_leading_tier(reloc, caps.has_sec_leading, available, min_title_room);
    (changed, popovers_toggled)
}

/// Top-toolbar width that a relocated bottom capsule will consume when restored.
pub(super) fn top_toolbar_cost(
    part: RelocatedPart,
    measured_width: f32,
    caps: ToolbarCapabilities,
) -> f32 {
    let width = measured_width.ceil().max(navigation::capsule_height());
    match part {
        RelocatedPart::Popovers => width + TOOLBAR_SPACING,
        RelocatedPart::Leading => {
            if caps.has_back {
                (width - navigation::CAPSULE_ROOM).max(navigation::CAPSULE_ROOM)
            } else {
                width + TOOLBAR_SPACING
            }
        }
    }
}

/// Merges relocated toolbar controls (view switcher, custom popovers, and
/// secondary leading actions) with any caller-supplied `page.bottom_bar`.
#[track_caller]
pub(super) fn merge_relocated_bottom<M: 'static>(
    page: &mut Page<M>,
    relocated: RelocatedControls<M>,
    told: &Dispatch<M>,
    toolbar_key: &str,
) -> bool {
    if relocated.is_empty() {
        return false;
    }
    let has_switcher = relocated.switcher.is_some();
    let mut capsules: Vec<View<M>> = Vec::new();
    if !relocated.leading.is_empty() {
        let cap = told.attach_relocated_size(
            navigation::capsule(relocated.leading).key("bottom-leading"),
            toolbar_key.to_owned(),
            RelocatedPart::Leading,
        );
        capsules.push(cap);
    }
    if let Some(switcher) = relocated.switcher {
        capsules.push(switcher.align(Align::Center, Align::End));
    }
    if !relocated.popovers.is_empty() {
        let cap = told.attach_relocated_size(
            navigation::pill(
                crate::row(relocated.popovers).spacing(navigation::CAPSULE_ROOM),
                Insets::all(navigation::CAPSULE_ROOM),
            )
            .key("bottom-popovers"),
            toolbar_key.to_owned(),
            RelocatedPart::Popovers,
        );
        capsules.push(cap);
    }
    let relocated_row: View<M> = if capsules.len() == 1 {
        let single = capsules.pop().expect("len checked");
        if has_switcher {
            single.key("bottom-switcher")
        } else {
            single
        }
    } else {
        crate::view::wrap_box(capsules)
            .grid_spacing(TOOLBAR_SPACING, STACKED_BOTTOM_SPACING)
            .align(Align::Center, Align::End)
            .key("bottom-relocated")
            .into()
    };
    let mut stacked_bottom = false;
    page.bottom_bar = Some(match page.bottom_bar.take() {
        Some(existing) => {
            stacked_bottom = true;
            let fills = expands_across(&existing);
            let (existing, align_across) = if fills {
                (existing, Align::Fill)
            } else {
                (existing.align(Align::Center, Align::End), Align::Center)
            };
            let column = crate::column![relocated_row, existing]
                .spacing(STACKED_BOTTOM_SPACING)
                .align(align_across, Align::End)
                .key("bottom-switcher");
            if fills {
                column.expand_width().into()
            } else {
                column.into()
            }
        }
        None => relocated_row,
    });
    stacked_bottom
}

pub(super) fn expands_across<M>(view: &View<M>) -> bool {
    if view.layout.fixed_width || view.layout.most[0].is_some() || view.layout.clamp.is_some() {
        return false;
    }
    match view.layout.expand[0] {
        Some(expands) => expands,
        None => match &view.kind {
            Kind::Scroll(scroll) => expands_across(&scroll.content),
            kind => kind
                .children()
                .is_some_and(|children| children.iter().any(expands_across)),
        },
    }
}

#[track_caller]
fn floating_bottom_bar<M: 'static>(
    mut view: View<M>,
    bottom_inset: f32,
    told: &Dispatch<M>,
    toolbar_key: String,
) -> View<M> {
    let key = view.key.take().unwrap_or_else(|| Key::of("bottom-bar"));
    let horizontal = if expands_across(&view) {
        Align::Fill
    } else {
        Align::Center
    };
    view.layout.align = [horizontal, Align::End];
    if let Some(alt) = &mut view.alternate {
        alt.layout.align = [horizontal, Align::End];
    }
    // Wrap in a keyed outer slot so attach_bottom_bar_size never overwrites a
    // RelocatedSized or caller on_sized callback on `view`, while keeping the
    // bar's key and slide-fade transition directly under the bottom overlay.
    let mut slot: View<M> = crate::overlay![view].into();
    slot.key = Some(key);
    slot.layout.align = [horizontal, Align::End];
    told.attach_bottom_bar_size(
        slot.margin(Insets {
            top: 0.0,
            right: TOOLBAR_SPACING,
            bottom: bottom_inset,
            left: TOOLBAR_SPACING,
        })
        .slide_fade_transition(Spring::SWIFT, 0.0, 16.0)
        .styled(|look, style| {
            if let Some(fade) = &mut look.fade
                && !fade.children_only
            {
                let (scale, dy, lift) = match style.motion_style {
                    meridian_motion::MotionStyle::DepthPeel => (None, 16.0, 0.0),
                    meridian_motion::MotionStyle::MagneticFan => (Some(0.96), 20.0, 0.0),
                    meridian_motion::MotionStyle::StackLift => (None, 14.0, 4.0),
                };
                fade.scale = scale;
                fade.offset = meridian_canvas::Point { x: 0.0, y: dy };
                fade.lift = lift;
            }
        }),
        toolbar_key,
    )
}

impl<M: Clone + 'static> Chrome<'_, M> {
    #[track_caller]
    pub(super) fn resolve_bottom_overlay(
        &self,
        page: &mut Page<M>,
        toolbar_key: &str,
        stacked_bottom: bool,
        active: bool,
    ) -> (Option<View<M>>, f32, bool) {
        let bottom_inset = self.window.bottom_bar_inset();
        if let Some(pill) = page.pill.take() {
            let below = navigation::PILL + navigation::PILL_BOTTOM;
            if active {
                let toast_clearance = below + bottom_inset;
                self.window
                    .bottom_clearance
                    .set(self.window.bottom_clearance.get().max(toast_clearance));
            }
            return (Some(pill), below, false);
        }
        let Some(bottom_bar) = page.bottom_bar.take() else {
            self.window.clear_bottom_bar_height(toolbar_key);
            return (None, 0.0, false);
        };
        let fallback = if stacked_bottom {
            2.0 * navigation::capsule_height() + STACKED_BOTTOM_SPACING
        } else {
            navigation::capsule_height()
        };
        let bar_height = self.window.bottom_bar_height_for(toolbar_key, fallback);
        let clearance = bar_height + 2.0 * bottom_inset;
        if active {
            self.window
                .bottom_clearance
                .set(self.window.bottom_clearance.get().max(clearance));
        }
        (
            Some(floating_bottom_bar(
                bottom_bar,
                bottom_inset,
                &self.told,
                toolbar_key.to_owned(),
            )),
            clearance,
            true,
        )
    }
}
