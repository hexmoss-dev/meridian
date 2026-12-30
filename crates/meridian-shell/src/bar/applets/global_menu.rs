//! The `global-menu` panel applet: renders the focused app's emphasized name
//! button followed by regular-weight top-level menus exported over
//! `meridian-app-menu-v1`, with overflow handling and fallback app actions for
//! non-exporting apps.

use std::collections::{HashMap, HashSet};

use meridian_applets::Placement;
use meridian_locale::tr;
use meridian_protocols::app_menu::snapshot::{
    MenuItemKind, MenuItemSnapshot, MenuSnapshot, ToggleState, TopMenuSnapshot,
};
use meridian_toolkit::{
    Align, Font, Keysym, MenuItem, Side, Spring, View, Widget, WidgetAccess, WidgetInput,
    WidgetLayout, icon, label, menu, row, style::Style,
};

use super::{BarSurface, FONT, ICON, ICON_SIDES, SIDES, bar_button};
use crate::bar::{Bars, Message, Spot};

const REGULAR_FONT: Font = Font::BODY.tabular();
const APP_NAME_WIDEST: f32 = 220.0;
const TOP_MENU_WIDEST: f32 = 160.0;
const TOP_MENU_SIDES: f32 = 8.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::bar) enum GlobalMenuTarget {
    Top(u32),
    Overflow,
}

#[derive(Debug, Clone)]
pub(in crate::bar) enum GlobalMenuEvent {
    Open {
        output: String,
        instance: String,
        window_id: u32,
        target: GlobalMenuTarget,
    },
    Step(isize),
    Activate {
        window_id: u32,
        item_id: u32,
    },
    LeftOut(String, String, Vec<u32>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::bar) struct OpenGlobalMenu {
    pub(in crate::bar) output: String,
    pub(in crate::bar) instance: String,
    pub(in crate::bar) window_id: u32,
    pub(in crate::bar) target: GlobalMenuTarget,
    pub(in crate::bar) serial: u32,
    pub(in crate::bar) stepped: bool,
}

#[derive(Debug, Default)]
pub(in crate::bar) struct GlobalMenuState {
    pub(in crate::bar) open: Option<OpenGlobalMenu>,
    pub(in crate::bar) left_out: HashMap<(String, String), Vec<u32>>,
    pub(in crate::bar) in_overview: bool,
    next_serial: u32,
}

impl GlobalMenuState {
    fn alloc_serial(&mut self) -> u32 {
        self.next_serial = self.next_serial.wrapping_add(1).max(1);
        self.next_serial
    }

    pub(in crate::bar) const fn visible(&self) -> bool {
        !self.in_overview
    }

    pub(in crate::bar) fn set_overview(&mut self, open: bool) -> Option<OpenGlobalMenu> {
        self.in_overview = open;
        open.then(|| self.open.take()).flatten()
    }

    pub(in crate::bar) fn prepare_open(
        &mut self,
        output: String,
        instance: String,
        window_id: u32,
        target: GlobalMenuTarget,
        explicit_serial: Option<u32>,
    ) -> Option<(u32, bool)> {
        if self.in_overview {
            return None;
        }
        let same_session = self
            .open
            .as_ref()
            .filter(|open| open.window_id == window_id)
            .map(|open| open.serial);
        let (serial, started_session) = match same_session {
            Some(serial) => (serial, false),
            None => (explicit_serial.unwrap_or_else(|| self.alloc_serial()), true),
        };
        self.open = Some(OpenGlobalMenu {
            output,
            instance,
            window_id,
            target,
            serial,
            stepped: !started_session,
        });
        Some((serial, started_session))
    }

    pub(in crate::bar) fn prepare_step(
        &self,
        menus: &[TopMenuSnapshot],
        delta: isize,
    ) -> Option<(OpenGlobalMenu, u32)> {
        if self.in_overview {
            return None;
        }
        let open = self.open.clone()?;
        let GlobalMenuTarget::Top(current_id) = open.target else {
            return None;
        };
        let overflowed = self
            .left_out
            .get(&(open.output.clone(), open.instance.clone()))
            .map_or(&[][..], Vec::as_slice);
        let next_id = step_top_menu_id(menus, overflowed, current_id, delta)?;
        (next_id != current_id).then_some((open, next_id))
    }

    pub(in crate::bar) fn prepare_activate(&mut self, window_id: u32) -> Option<u32> {
        if self.in_overview {
            return None;
        }
        let existing = self
            .open
            .as_ref()
            .filter(|open| open.window_id == window_id)
            .map(|open| open.serial);
        Some(existing.unwrap_or_else(|| self.alloc_serial()))
    }

    pub(in crate::bar) fn retain_outputs(&mut self, live: &[&str]) {
        self.left_out
            .retain(|(output, _), _| live.iter().any(|name| name == output));
        if self
            .open
            .as_ref()
            .is_some_and(|open| !live.iter().any(|name| *name == open.output))
        {
            self.open = None;
        }
    }
}

pub(in crate::bar) fn outputs_with_global_menu(
    placed: &HashMap<String, Vec<Placement>>,
) -> HashSet<String> {
    placed
        .iter()
        .filter(|(_, placements)| {
            placements
                .iter()
                .any(|placement| placement.kind() == "global-menu")
        })
        .map(|(output, _)| output.clone())
        .collect()
}

pub(in crate::bar) fn open_target_is_valid(
    target: GlobalMenuTarget,
    menus: &[TopMenuSnapshot],
    overflowed: &[u32],
) -> bool {
    match target {
        GlobalMenuTarget::Top(top_id) => menus.iter().any(|top| top.id == top_id),
        GlobalMenuTarget::Overflow => {
            !overflowed.is_empty() && menus.iter().any(|top| overflowed.contains(&top.id))
        }
    }
}

pub(in crate::bar) fn resolve_open_target(
    menus: &[TopMenuSnapshot],
    overflowed: &[u32],
    requested_id: u32,
) -> Option<GlobalMenuTarget> {
    let target_id = if requested_id == 0 {
        menus.first()?.id
    } else if menus.iter().any(|top| top.id == requested_id) {
        requested_id
    } else {
        return None;
    };
    if overflowed.contains(&target_id) {
        Some(GlobalMenuTarget::Overflow)
    } else {
        Some(GlobalMenuTarget::Top(target_id))
    }
}

pub(in crate::bar) fn step_top_menu_id(
    menus: &[TopMenuSnapshot],
    overflowed: &[u32],
    current: u32,
    delta: isize,
) -> Option<u32> {
    let visible: Vec<u32> = menus
        .iter()
        .map(|top| top.id)
        .filter(|id| !overflowed.contains(id))
        .collect();
    if visible.is_empty() {
        return None;
    }
    let pos = visible.iter().position(|&id| id == current).unwrap_or(0);
    let len = visible.len();
    let step = delta.rem_euclid(isize::try_from(len).ok()?) as usize;
    Some(visible[(pos + step) % len])
}

pub(in crate::bar) fn snapshot_sections(
    window_id: u32,
    items: &[MenuItemSnapshot],
) -> Vec<Vec<MenuItem<Message>>> {
    let mut sections: Vec<Vec<MenuItem<Message>>> = Vec::new();
    let mut current: Vec<MenuItem<Message>> = Vec::new();
    for item in items {
        if matches!(item.kind, MenuItemKind::Separator) {
            if !current.is_empty() {
                sections.push(std::mem::take(&mut current));
            }
            continue;
        }
        current.push(build_menu_item(window_id, item));
    }
    if !current.is_empty() {
        sections.push(current);
    }
    sections
}

fn build_menu_item(window_id: u32, item: &MenuItemSnapshot) -> MenuItem<Message> {
    let mut built = match &item.kind {
        MenuItemKind::Heading => return MenuItem::heading(item.label.clone()),
        MenuItemKind::Separator => return MenuItem::disabled(String::new()),
        MenuItemKind::Submenu(children) => {
            MenuItem::submenu(item.label.clone(), snapshot_sections(window_id, children))
        }
        MenuItemKind::Action => MenuItem::new(
            item.label.clone(),
            Message::GlobalMenu(GlobalMenuEvent::Activate {
                window_id,
                item_id: item.id,
            }),
        ),
    };
    built = built.enabled(item.enabled);
    if item.destructive {
        built = built.destructive();
    }
    match item.toggle {
        ToggleState::None => {}
        ToggleState::Checkbox(on) => built = built.checked(on),
        ToggleState::Radio(selected) => built = built.radio(selected),
    }
    if let Some(ch) = item.mnemonic {
        built = built.mnemonic(ch);
    }
    if let Some(name) = &item.icon {
        built = built.icon(name.clone());
    }
    if let Some(accel) = &item.accelerator {
        built = built.shortcut(accel.clone());
    }
    built
}

impl Bars {
    pub(super) fn global_menu_view(
        &self,
        style: &Style,
        surface: BarSurface,
        spot: &Spot,
    ) -> Option<View<Message>> {
        if !self.global_menu.visible() {
            return None;
        }
        let window = self.focused()?;
        let snapshot = self
            .shell
            .wayland
            .window_menu(window.id)
            .filter(|snap| !snap.menus.is_empty());
        if let Some(snapshot) = snapshot {
            Some(self.exported_global_menu_view(style, surface, spot, window.id, &snapshot))
        } else {
            Some(self.fallback_global_menu_view(style, surface, spot, &window))
        }
    }

    fn fallback_global_menu_view(
        &self,
        style: &Style,
        surface: BarSurface,
        spot: &Spot,
        window: &crate::wayland::Window,
    ) -> View<Message> {
        let (app, name) = self.app_of(window);
        let content = label(name.clone())
            .font(FONT)
            .ellipsize()
            .max_text_width(APP_NAME_WIDEST)
            .align(Align::Start, Align::Center)
            .into();
        let button = self.button(surface, spot, content, SIDES);
        self.opening(style, spot, button, || {
            let (app, name) = self
                .window_menu
                .as_ref()
                .map_or((app, name), |opened_for| self.app_of(opened_for));
            Self::fallback_window_menu(app.is_some(), &name)
        })
    }

    fn exported_global_menu_view(
        &self,
        style: &Style,
        surface: BarSurface,
        spot: &Spot,
        window_id: u32,
        snapshot: &MenuSnapshot,
    ) -> View<Message> {
        let overflowed = self
            .global_menu
            .left_out
            .get(&(spot.output.clone(), spot.instance.clone()))
            .map_or(&[][..], Vec::as_slice);
        let mut children: Vec<View<Message>> = Vec::with_capacity(snapshot.menus.len() + 1);
        let mut slot_ids: Vec<Option<u32>> = Vec::with_capacity(snapshot.menus.len() + 1);
        let trailing_count = snapshot.menus.len().saturating_sub(1);

        for (index, top) in snapshot.menus.iter().enumerate() {
            children.push(self.global_menu_top_button(
                style,
                surface,
                spot,
                window_id,
                top,
                index,
                trailing_count,
            ));
            slot_ids.push((index > 0).then_some(top.id));
        }

        if trailing_count > 0 {
            children.push(self.global_menu_overflow_button(
                style, surface, spot, window_id, snapshot, overflowed,
            ));
            slot_ids.push(None);
        }

        let output_name = spot.output.clone();
        let instance_name = spot.instance.clone();
        row(children)
            .on_overflow(move |left| {
                let ids: Vec<u32> = left
                    .iter()
                    .filter_map(|&at| slot_ids.get(at).copied().flatten())
                    .collect();
                Message::GlobalMenu(GlobalMenuEvent::LeftOut(
                    output_name.clone(),
                    instance_name.clone(),
                    ids,
                ))
            })
            .align(Align::Start, Align::Center)
            .into()
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "top-level global menu button passes style, bar surface, spot, window, snapshot, and overflow index"
    )]
    fn global_menu_top_button(
        &self,
        style: &Style,
        surface: BarSurface,
        spot: &Spot,
        window_id: u32,
        top: &TopMenuSnapshot,
        index: usize,
        trailing_count: usize,
    ) -> View<Message> {
        let emphasized = index == 0;
        let open = self.global_menu.open.as_ref().is_some_and(|open| {
            open.output == spot.output
                && open.instance == spot.instance
                && open.window_id == window_id
                && open.target == GlobalMenuTarget::Top(top.id)
        });
        let text = label(top.label.clone())
            .font(if emphasized { FONT } else { REGULAR_FONT })
            .ellipsize()
            .max_text_width(if emphasized {
                APP_NAME_WIDEST
            } else {
                TOP_MENU_WIDEST
            })
            .align(Align::Start, Align::Center)
            .into();
        let sides = if emphasized { SIDES } else { TOP_MENU_SIDES };
        let mut btn = bar_button(surface, text, sides, open, Self::button_height())
            .on_press(Message::GlobalMenu(GlobalMenuEvent::Open {
                output: spot.output.clone(),
                instance: spot.instance.clone(),
                window_id,
                target: GlobalMenuTarget::Top(top.id),
            }))
            .opens_menu()
            .key(("gm-top", top.id));
        if open {
            let stepped = self
                .global_menu
                .open
                .as_ref()
                .is_some_and(|active| active.stepped);
            let card = menu(snapshot_sections(window_id, &top.items)).on_key(|keystroke| {
                if !keystroke.pressed {
                    return None;
                }
                match keystroke.keysym {
                    Keysym::Left => Some(Message::GlobalMenu(GlobalMenuEvent::Step(-1))),
                    Keysym::Right => Some(Message::GlobalMenu(GlobalMenuEvent::Step(1))),
                    _ => None,
                }
            });
            let card = if stepped {
                crate::motion::apply_fade_pose(
                    card,
                    crate::motion::sibling_menu_pose(style.motion_style),
                    Spring::QUICK,
                )
            } else {
                crate::motion::apply_card_pose(
                    card,
                    style.motion_style,
                    crate::motion::SurfaceAnchor::Top,
                    Spring::SWIFT,
                )
            };
            btn = btn
                .popover(Side::Bottom, card)
                .popover_align(Align::Start)
                .popover_offset(0.0, self.menu_gap(spot))
                .on_popover_dismissed(Message::MenuClosed);
        }
        if !emphasized {
            let trailing_idx = index - 1;
            btn = btn.overflow_priority(
                u32::try_from(trailing_count.saturating_sub(1 + trailing_idx)).unwrap_or(u32::MAX),
            );
        }
        btn
    }

    fn global_menu_overflow_button(
        &self,
        style: &Style,
        surface: BarSurface,
        spot: &Spot,
        window_id: u32,
        snapshot: &MenuSnapshot,
        overflowed: &[u32],
    ) -> View<Message> {
        let overflow_open = self.global_menu.open.as_ref().is_some_and(|open| {
            open.output == spot.output
                && open.instance == spot.instance
                && open.window_id == window_id
                && open.target == GlobalMenuTarget::Overflow
        });
        let mut overflow_btn = bar_button(
            surface,
            icon("view-more-horizontal-symbolic", ICON)
                .align(Align::Center, Align::Center)
                .into(),
            ICON_SIDES,
            overflow_open,
            Self::button_height(),
        )
        .on_press(Message::GlobalMenu(GlobalMenuEvent::Open {
            output: spot.output.clone(),
            instance: spot.instance.clone(),
            window_id,
            target: GlobalMenuTarget::Overflow,
        }))
        .opens_menu()
        .tooltip(tr!("more-menus"))
        .overflow_indicator()
        .key("gm-overflow");
        if overflow_open && !overflowed.is_empty() {
            let overflow_items: Vec<MenuItem<Message>> = snapshot
                .menus
                .iter()
                .filter(|top| overflowed.contains(&top.id))
                .map(|top| {
                    MenuItem::submenu(top.label.clone(), snapshot_sections(window_id, &top.items))
                })
                .collect();
            if !overflow_items.is_empty() {
                let card = crate::motion::apply_card_pose(
                    menu([overflow_items]),
                    style.motion_style,
                    crate::motion::SurfaceAnchor::Top,
                    Spring::SWIFT,
                );
                overflow_btn = overflow_btn
                    .popover(Side::Bottom, card)
                    .popover_align(Align::Start)
                    .popover_offset(0.0, self.menu_gap(spot))
                    .on_popover_dismissed(Message::MenuClosed);
            }
        }
        overflow_btn
    }

    pub(in crate::bar) fn global_menu_heard(&mut self, event: GlobalMenuEvent) {
        match event {
            GlobalMenuEvent::Open {
                output,
                instance,
                window_id,
                target,
            } => self.open_global_menu(output, instance, window_id, target, None),
            GlobalMenuEvent::Step(delta) => self.step_global_menu(delta),
            GlobalMenuEvent::Activate { window_id, item_id } => {
                self.activate_global_menu_item(window_id, item_id);
            }
            GlobalMenuEvent::LeftOut(output, instance, ids) => {
                self.global_menu_left_out(&output, &instance, ids);
            }
        }
    }

    pub(in crate::bar) fn overview_changed(&mut self, open: bool) {
        if let Some(closed) = self.global_menu.set_overview(open) {
            self.shell
                .wayland
                .app_menu_closed(closed.window_id, closed.serial);
        }
        if open
            && self
                .open
                .as_ref()
                .is_some_and(|spot| meridian_applets::kind(&spot.instance) == "global-menu")
        {
            self.menu_closed();
        }
    }

    pub(in crate::bar) fn close_global_menu(&mut self) {
        if let Some(open) = self.global_menu.open.take() {
            self.shell
                .wayland
                .app_menu_closed(open.window_id, open.serial);
        }
        self.shell
            .open_card
            .set_bar_menu_open(self.open.is_some() || self.global_menu.open.is_some());
    }

    pub(in crate::bar) fn open_global_menu(
        &mut self,
        output: String,
        instance: String,
        window_id: u32,
        target: GlobalMenuTarget,
        explicit_serial: Option<u32>,
    ) {
        // Switching between sibling top-level menus of the same window keeps the
        // existing session open without emitting a spurious closed/opened pair.
        let same_session = self
            .global_menu
            .open
            .as_ref()
            .is_some_and(|open| open.window_id == window_id);
        if !self.global_menu.visible() {
            return;
        }
        if !same_session {
            self.menu_closed();
        }
        let Some((serial, started_session)) =
            self.global_menu
                .prepare_open(output, instance, window_id, target, explicit_serial)
        else {
            return;
        };
        if started_session {
            self.shell.wayland.app_menu_opened(window_id, serial);
        }
        if let GlobalMenuTarget::Top(top_id) = target {
            self.shell
                .wayland
                .app_menu_about_to_show(window_id, top_id, serial);
        }
        self.shell.open_card.set_bar_menu_open(true);
    }

    pub(in crate::bar) fn step_global_menu(&mut self, delta: isize) {
        let Some(window_id) = self.global_menu.open.as_ref().map(|open| open.window_id) else {
            return;
        };
        let Some(snapshot) = self.shell.wayland.window_menu(window_id) else {
            return;
        };
        let Some((open, next_id)) = self.global_menu.prepare_step(&snapshot.menus, delta) else {
            return;
        };
        self.open_global_menu(
            open.output,
            open.instance,
            open.window_id,
            GlobalMenuTarget::Top(next_id),
            Some(open.serial),
        );
    }

    pub(in crate::bar) fn activate_global_menu_item(&mut self, window_id: u32, item_id: u32) {
        let Some(serial) = self.global_menu.prepare_activate(window_id) else {
            return;
        };
        self.shell
            .wayland
            .app_menu_activate(window_id, item_id, serial);
        self.menu_closed();
    }

    fn global_menu_left_out(&mut self, output: &str, instance: &str, ids: Vec<u32>) {
        let key = (output.to_owned(), instance.to_owned());
        if ids.is_empty() {
            self.global_menu.left_out.remove(&key);
            if self.global_menu.open.as_ref().is_some_and(|open| {
                open.output == output
                    && open.instance == instance
                    && open.target == GlobalMenuTarget::Overflow
            }) {
                self.close_global_menu();
            }
        } else {
            self.global_menu.left_out.insert(key, ids);
        }
    }

    pub(in crate::bar) fn sync_global_menu_state(&mut self) {
        if !self.global_menu.visible() {
            self.close_global_menu();
            let _ = self.shell.wayland.take_open_menu();
            return;
        }
        if let Some(open) = &self.global_menu.open {
            let focused_id = self.focused().map(|win| win.id);
            let overflowed = self
                .global_menu
                .left_out
                .get(&(open.output.clone(), open.instance.clone()))
                .map_or(&[][..], Vec::as_slice);
            let still_valid = focused_id == Some(open.window_id)
                && self
                    .shell
                    .wayland
                    .window_menu(open.window_id)
                    .is_some_and(|snap| open_target_is_valid(open.target, &snap.menus, overflowed));
            if !still_valid {
                self.close_global_menu();
            }
        }
        let Some(request) = self.shell.wayland.take_open_menu() else {
            return;
        };
        let Some(snapshot) = self.shell.wayland.window_menu(request.window_id) else {
            return;
        };
        if snapshot.menus.is_empty() {
            return;
        }
        let Some(instance) = self.placed.get(&request.output).and_then(|placements| {
            placements
                .iter()
                .find(|p| p.kind() == "global-menu")
                .map(|p| p.instance.clone())
        }) else {
            return;
        };
        let overflowed = self
            .global_menu
            .left_out
            .get(&(request.output.clone(), instance.clone()))
            .map_or(&[][..], Vec::as_slice);
        let Some(target) = resolve_open_target(&snapshot.menus, overflowed, request.top_item_id)
        else {
            return;
        };
        self.open_global_menu(
            request.output,
            instance,
            request.window_id,
            target,
            Some(request.serial),
        );
    }
}

#[cfg(test)]
mod tests;
