use std::{path::Path, rc::Rc};

use crate::{
    about::about_dialog_sink,
    i18n::tr,
    navigation,
    preferences::WindowButton,
    shortcuts::{ShortcutSection, shortcuts_dialog_sink},
    view::{Sink, View, Widget},
};

use super::{
    ActiveToast, AppWindow, AppWindowMessage, Dispatch, INFO_KEY, LIST_LEAST, LIST_MOST,
    LIST_SHARE, PAGE_LEAST, RelocatedPart, Rooms, SIDEBAR_KEY, SIDEBAR_LEAST, SIDEBAR_MOST,
    SIDEBAR_SHARE, Shown, TOAST_FOR,
    relocation::{ToolbarCapabilities, ToolbarRelocation, evaluate_relocation, top_toolbar_cost},
};

pub(super) const MIN_SCRIM_GAP: f32 = 48.0;

fn floating_panel_width(panel: f32, width: f32, docked: bool) -> f32 {
    if docked {
        panel
    } else {
        panel.min((width - MIN_SCRIM_GAP).max(0.0)).round()
    }
}

impl AppWindow {
    pub(super) fn sidebar_bounds_resolved(&self) -> (f32, f32) {
        self.sidebar_bounds
            .get()
            .unwrap_or((SIDEBAR_LEAST, SIDEBAR_MOST))
    }

    pub(super) fn list_bounds_resolved(&self) -> (f32, f32) {
        self.sidebar_bounds.get().unwrap_or((LIST_LEAST, LIST_MOST))
    }

    pub(super) fn info_bounds_resolved(&self) -> (f32, f32) {
        self.info_bounds
            .get()
            .unwrap_or((SIDEBAR_LEAST, SIDEBAR_MOST))
    }

    fn sidebar_width_for(&self, width: f32) -> f32 {
        let (sb_min, sb_max) = self.sidebar_bounds_resolved();
        (width * SIDEBAR_SHARE).clamp(sb_min, sb_max).round()
    }

    fn list_width_for(&self, width: f32) -> f32 {
        let (list_min, list_max) = self.list_bounds_resolved();
        (width * LIST_SHARE).clamp(list_min, list_max).round()
    }

    fn info_width_for(&self, width: f32) -> f32 {
        let (info_min, info_max) = self.info_bounds_resolved();
        (width * SIDEBAR_SHARE).clamp(info_min, info_max).round()
    }

    pub(super) fn docked_sidebar_hidden(&self) -> bool {
        match self.sidebar_controlled.get() {
            Some(open) => !open,
            None => {
                (!self.sidebar_toggled && self.sidebar_hidden_default.get()) || self.sidebar_hidden
            }
        }
    }

    pub(super) fn docked_info_hidden(&self) -> bool {
        match self.info_controlled.get() {
            Some(open) => !open,
            None => (!self.info_toggled && self.info_hidden_default.get()) || self.info_hidden,
        }
    }

    fn left_room_for(&self, width: f32) -> f32 {
        if self.narrow() || self.docked_sidebar_hidden() {
            return 0.0;
        }
        if self.has_sidebar.get() {
            self.sidebar_width_for(width)
        } else if self.has_list.get() {
            self.list_width_for(width)
        } else {
            0.0
        }
    }

    /// Applies `message` to the window's state.
    #[cfg(test)]
    pub fn update(&mut self, message: AppWindowMessage) {
        let _ = self.update_changed(message);
    }

    /// Applies `message` to the window's state and reports whether its views
    /// need to be described again.
    pub fn update_changed(&mut self, message: AppWindowMessage) -> bool {
        match message {
            AppWindowMessage::Layout(layout) => {
                let changed = self.layout != layout;
                self.layout = layout;
                changed
            }
            AppWindowMessage::State(state) => {
                let changed = self.state != state;
                self.state = state;
                changed
            }
            AppWindowMessage::Sized(width, height) => self.apply_size(width, height),
            AppWindowMessage::Sidebar => self.toggle_sidebar(),
            AppWindowMessage::SidebarAway => {
                let changed = self.sidebar_out;
                self.sidebar_out = false;
                changed
            }
            AppWindowMessage::Info => self.toggle_info(),
            AppWindowMessage::InfoAway => {
                let changed = self.info_out;
                self.info_out = false;
                changed
            }
            AppWindowMessage::About => {
                self.show(Shown::About);
                true
            }
            AppWindowMessage::Shortcuts => {
                self.show(Shown::Shortcuts);
                true
            }
            AppWindowMessage::Dismissed => self.shown.take().is_some(),
            AppWindowMessage::Scale(scale) => {
                let changed = self.scale.to_bits() != scale.to_bits();
                self.scale = scale;
                changed
            }
            AppWindowMessage::Output(output) => {
                let changed = self.output != output;
                self.output = output;
                changed
            }
            AppWindowMessage::ActionsLeftOut(title, actions) => {
                if !self.toolbar_key_active(&title) {
                    return false;
                }
                let mut left_out = self.left_out.borrow_mut();
                if actions.is_empty() {
                    left_out.remove(&title).is_some()
                } else {
                    let changed = left_out.get(&title) != Some(&actions);
                    left_out.insert(title, actions);
                    changed
                }
            }
            AppWindowMessage::ToolbarSized(title, height) => self.apply_toolbar_size(title, height),
            AppWindowMessage::BottomBarSized(title, height) => {
                self.apply_bottom_bar_size(title, height)
            }
            AppWindowMessage::RelocatedSized(title, part, width) => {
                self.apply_relocated_size(&title, part, width)
            }
            AppWindowMessage::BottomClearanceChanged => true,
            AppWindowMessage::ToolbarMiddleFit(title, available, natural) => {
                self.apply_middle_fit(&title, available, natural)
            }
            AppWindowMessage::PageScrolled(title, past_top) => {
                self.apply_page_scrolled(title, past_top)
            }
            AppWindowMessage::Open(uri) => {
                if let Some(display) = &self.display {
                    let not_opened = Rc::clone(&self.tell_not_opened);
                    crate::sender::Command::open(display, &uri, Some(not_opened));
                }
                false
            }
            AppWindowMessage::NotOpened(uri) => {
                self.toast_gen = self.toast_gen.wrapping_add(1);
                self.toast = Some(ActiveToast {
                    generation: self.toast_gen,
                    text: tr!("could-not-open", what = &named(&uri)),
                    action: None,
                    timeout: TOAST_FOR,
                });
                true
            }
            AppWindowMessage::ToastAway => self.toast.take().is_some(),
        }
    }

    fn apply_size(&mut self, width: f32, height: f32) -> bool {
        let was_width = self.width;
        let was_narrow = self.narrow();
        let was_info_docks = self.info_docks();
        self.width = Some(width);
        self.height = Some(height);
        let now_narrow = self.narrow();
        let now_info_docks = self.info_docks();
        let mut changed = was_width.is_none()
            || self.size_read.get()
            || was_narrow != now_narrow
            || was_info_docks != now_info_docks;
        if !now_narrow && self.sidebar_out {
            self.sidebar_out = false;
            changed = true;
        }
        if now_info_docks && self.info_out {
            self.info_out = false;
            changed = true;
        }
        changed
    }

    fn toggle_sidebar(&mut self) -> bool {
        let was_hidden_default = !self.sidebar_toggled && self.sidebar_hidden_default.get();
        self.sidebar_toggled = true;
        if self.narrow() {
            self.sidebar_out = !self.sidebar_out;
            self.info_out = false;
        } else {
            self.sidebar_hidden = if was_hidden_default {
                false
            } else {
                !self.sidebar_hidden
            };
            self.sidebar_out = false;
        }
        true
    }

    fn toggle_info(&mut self) -> bool {
        let was_hidden_default = !self.info_toggled && self.info_hidden_default.get();
        self.info_toggled = true;
        if self.info_docks() {
            self.info_hidden = if was_hidden_default {
                false
            } else {
                !self.info_hidden
            };
            self.info_out = false;
        } else {
            self.info_out = !self.info_out;
            self.sidebar_out = false;
        }
        true
    }

    fn apply_toolbar_size(&mut self, title: String, height: f32) -> bool {
        if !height.is_finite() || height <= 0.0 || !self.toolbar_key_active(&title) {
            return false;
        }
        let base = self.toolbar_height();
        let effective = height.ceil().max(base);
        let mut heights = self.toolbar_heights.borrow_mut();
        let previous = heights.get(&title).copied().unwrap_or(base);
        if (effective - previous).abs() < 0.5 {
            return false;
        }
        if (effective - base).abs() < 0.5 {
            heights.remove(&title);
        } else {
            heights.insert(title, effective);
        }
        true
    }

    fn apply_bottom_bar_size(&mut self, title: String, height: f32) -> bool {
        if !height.is_finite() || height <= 0.0 || !self.toolbar_key_active(&title) {
            return false;
        }
        let effective = height.ceil();
        let mut heights = self.bottom_bar_heights.borrow_mut();
        let previous = heights
            .get(&title)
            .copied()
            .or_else(|| self.bottom_bar_estimates.borrow().get(&title).copied());
        heights.insert(title, effective);
        previous.is_some_and(|prev| (effective - prev).abs() >= 0.5)
    }

    fn apply_relocated_size(&mut self, title: &str, part: RelocatedPart, width: f32) -> bool {
        if !width.is_finite() || width <= 0.0 || !self.toolbar_key_active(title) {
            return false;
        }
        let caps = self
            .toolbar_caps
            .borrow()
            .get(title)
            .copied()
            .unwrap_or_default();
        let cost = top_toolbar_cost(part, width, caps);
        let cap_h = navigation::capsule_height();
        let (changed, popovers_toggled) = {
            let mut relocations = self.relocations.borrow_mut();
            let Some(reloc) = relocations.get_mut(title) else {
                return false;
            };
            let slot = match part {
                RelocatedPart::Popovers => &mut reloc.popovers_width,
                RelocatedPart::Leading => &mut reloc.leading_width,
            };
            let was_zero = *slot == 0.0;
            if (*slot - cost).abs() >= 0.5 {
                *slot = cost;
            }
            if was_zero
                && *slot > 0.0
                && let Some((available, natural)) = reloc.last_fit
            {
                let outcome = evaluate_relocation(reloc, caps, available, natural, cap_h);
                if reloc.is_empty() {
                    relocations.remove(title);
                }
                outcome
            } else {
                (false, false)
            }
        };
        if popovers_toggled {
            self.left_out.borrow_mut().remove(title);
        }
        changed
    }

    fn apply_middle_fit(&mut self, title: &str, available: f32, natural: f32) -> bool {
        if !available.is_finite() || !natural.is_finite() || !self.toolbar_key_active(title) {
            return false;
        }
        let caps = self
            .toolbar_caps
            .borrow()
            .get(title)
            .copied()
            .unwrap_or_default();
        let cap_h = navigation::capsule_height();
        let (changed, popovers_toggled) = {
            let mut relocations = self.relocations.borrow_mut();
            let entry = relocations.entry(title.to_owned()).or_default();
            let result = evaluate_relocation(entry, caps, available, natural, cap_h);
            if entry.is_empty() {
                relocations.remove(title);
            }
            result
        };
        if popovers_toggled {
            self.left_out.borrow_mut().remove(title);
        }
        changed
    }

    pub(super) fn record_toolbar_caps(&self, key: &str, caps: ToolbarCapabilities) {
        self.toolbar_caps.borrow_mut().insert(key.to_owned(), caps);
    }

    pub(super) fn relocation_for(&self, key: &str) -> ToolbarRelocation {
        self.relocations
            .borrow()
            .get(key)
            .copied()
            .unwrap_or_default()
    }

    pub(super) fn bottom_bar_height_for(&self, key: &str, fallback: f32) -> f32 {
        self.bottom_bar_estimates
            .borrow_mut()
            .insert(key.to_owned(), fallback);
        self.bottom_bar_heights
            .borrow()
            .get(key)
            .copied()
            .unwrap_or(fallback)
    }

    pub(super) fn clear_bottom_bar_height(&self, key: &str) {
        self.bottom_bar_heights.borrow_mut().remove(key);
        self.bottom_bar_estimates.borrow_mut().remove(key);
    }

    #[cfg(test)]
    pub(super) fn is_switcher_dropped(&self, key: &str) -> bool {
        self.relocations
            .borrow()
            .get(key)
            .is_some_and(|reloc| reloc.switcher_needed.is_some())
    }

    fn apply_page_scrolled(&mut self, title: String, past_top: bool) -> bool {
        if !self.toolbar_key_active(&title) {
            return false;
        }
        let mut scrolled = self.scrolled_pages.borrow_mut();
        if past_top {
            scrolled.insert(title)
        } else {
            scrolled.remove(&title)
        }
    }

    pub(super) fn page_scrolled(&self, key: &str) -> bool {
        self.scrolled_pages.borrow().contains(key)
    }

    pub(super) fn note_toolbar_key(&self, key: &str) {
        self.active_toolbar_keys.borrow_mut().insert(key.to_owned());
    }

    pub(super) fn prune_toolbar_maps(&self) {
        let active = self.active_toolbar_keys.borrow();
        self.left_out
            .borrow_mut()
            .retain(|key, _| active.contains(key));
        self.toolbar_heights
            .borrow_mut()
            .retain(|key, _| active.contains(key));
        self.bottom_bar_heights
            .borrow_mut()
            .retain(|key, _| active.contains(key));
        self.bottom_bar_estimates
            .borrow_mut()
            .retain(|key, _| active.contains(key));
        self.relocations
            .borrow_mut()
            .retain(|key, _| active.contains(key));
        self.toolbar_caps
            .borrow_mut()
            .retain(|key, _| active.contains(key));
        self.scrolled_pages
            .borrow_mut()
            .retain(|key| active.contains(key));
    }

    fn toolbar_key_active(&self, key: &str) -> bool {
        let active = self.active_toolbar_keys.borrow();
        active.is_empty() || active.contains(key)
    }

    fn show(&mut self, shown: Shown) {
        self.sidebar_out = false;
        self.info_out = false;
        self.shown = Some(shown);
    }

    pub(super) fn rooms(
        &self,
        width: f32,
        sidebar_hidden_default: bool,
        controlled_sidebar: Option<bool>,
        info_hidden_default: bool,
        controlled_info: Option<bool>,
    ) -> Rooms {
        let narrow = self.narrow();
        let sidebar = floating_panel_width(self.sidebar_width_for(width), width, !narrow);
        let list = self.list_width_for(width);
        let (sidebar_shown, sidebar_out) = if let Some(open) = controlled_sidebar {
            (open, narrow && open)
        } else {
            let hidden = if !self.sidebar_toggled && sidebar_hidden_default {
                true
            } else {
                self.sidebar_hidden
            };
            let out = narrow && self.sidebar_out;
            let shown = if narrow { out } else { !hidden };
            (shown, out)
        };
        let left = self.left_room_for(width);
        let info_base = self.info_width_for(width);
        let info_docked = info_docks(width, left, info_base);
        let info = floating_panel_width(info_base, width, info_docked);
        let (info_shown, info_out) = if let Some(open) = controlled_info {
            (open, !info_docked && open)
        } else {
            let hidden = if !self.info_toggled && info_hidden_default {
                true
            } else {
                self.info_hidden
            };
            let out = !info_docked && self.info_out;
            let shown = if info_docked { !hidden } else { out };
            (shown, out)
        };
        let right = if self.has_info.get() && info_docked && info_shown {
            info
        } else {
            0.0
        };
        Rooms {
            sidebar,
            list,
            info,
            left,
            right,
            sidebar_shown,
            sidebar_out,
            info_docked,
            info_shown,
            info_out,
        }
    }

    pub(super) fn info_docks(&self) -> bool {
        self.width.is_none_or(|width| {
            info_docks(width, self.left_room_for(width), self.info_width_for(width))
        })
    }

    pub(super) fn inset(&self) -> f32 {
        self.inset.get()
    }

    pub(super) fn bottom_bar_inset(&self) -> f32 {
        self.inset().max(super::BOTTOM_BAR_INSET)
    }

    pub(super) fn toolbar_height(&self) -> f32 {
        navigation::capsule_height() + 2.0 * self.inset()
    }

    pub(super) fn toolbar_height_for(&self, title: &str) -> f32 {
        let base = self.toolbar_height();
        self.toolbar_heights
            .borrow()
            .get(title)
            .copied()
            .map_or(base, |measured| measured.max(base))
    }

    pub(super) fn effective_state(&self) -> crate::surface::WindowState {
        crate::surface::WindowState {
            no_maximize: self.state.no_maximize || self.fixed_size.get(),
            ..self.state
        }
    }

    pub(super) fn shown_of<'a>(
        &self,
        buttons: &'a [WindowButton],
    ) -> impl Iterator<Item = WindowButton> + 'a {
        let state = self.effective_state();
        buttons.iter().copied().filter(move |&button| {
            button != WindowButton::Maximize || !state.no_maximize || state.maximized
        })
    }

    pub(super) fn record_body_shortcuts<M>(
        &self,
        default_shortcuts: bool,
        shortcut_sections: Option<Vec<ShortcutSection>>,
        shortcuts: &[(String, M)],
        documented_shortcuts: Vec<(String, String, String)>,
    ) {
        self.default_shortcuts.set(default_shortcuts);
        self.body_shortcut_sections.replace(shortcut_sections);
        self.body_bound_shortcuts.replace(
            shortcuts
                .iter()
                .filter_map(|(accel, _)| crate::accelerator::canonical(accel))
                .collect(),
        );
        let mut sections: Vec<ShortcutSection> = Vec::new();
        for (section, label, accel) in documented_shortcuts {
            merge_shortcut_section(
                &mut sections,
                &ShortcutSection {
                    title: section,
                    shortcuts: vec![(label, vec![accel])],
                },
            );
        }
        self.body_shortcuts.replace(sections);
    }

    #[track_caller]
    pub(super) fn dialog<M: Clone + 'static>(&self, told: &Dispatch<M>) -> Option<View<M>> {
        self.shown.map(|shown| {
            let dismissed = told.sink(AppWindowMessage::Dismissed);
            let opening = told.clone();
            match shown {
                Shown::About => about_dialog_sink(&self.about, dismissed, move |uri| {
                    opening.sink(AppWindowMessage::Open(uri))
                }),
                Shown::Shortcuts => shortcuts_dialog_sink(&self.all_shortcuts(), dismissed),
            }
        })
    }

    pub(super) fn active_toast<M: Clone + 'static>(
        &self,
        told: &Dispatch<M>,
        toast_bottom: Option<f32>,
    ) -> Option<View<M>> {
        let active = self.toast.as_ref()?;
        let dismiss = told.sink(AppWindowMessage::ToastAway);
        let bottom = toast_bottom
            .unwrap_or_else(|| crate::dialog::TOAST_BOTTOM.max(self.bottom_clearance.get()));
        let mut toast = crate::dialog::toast_sink_at(active.text.clone(), dismiss.clone(), bottom);
        if let Some((label, action)) = &active.action {
            let act = Rc::clone(action);
            let dismiss_after = told.clone();
            let run = Sink::Run(Rc::new(move || {
                act();
                if let Dispatch::Run(run) = &dismiss_after {
                    run(AppWindowMessage::ToastAway);
                }
            }));
            toast = toast.action_sink(label.clone(), run);
        }
        if !self.state.suspended {
            toast = toast.timeout(active.timeout);
        }
        Some(toast.key(("app-toast", active.generation)).into())
    }

    pub(super) fn app_overrides_shortcut(&self, accel: &str) -> bool {
        let Some(target) = crate::accelerator::canonical(accel) else {
            return false;
        };
        let matches = |candidate: &str| {
            crate::accelerator::canonical(candidate).as_deref() == Some(target.as_str())
        };
        let overridden = self.body_shortcut_sections.borrow();
        let app_sections: &[ShortcutSection] = overridden.as_deref().unwrap_or(&self.shortcuts);
        self.body_bound_shortcuts
            .borrow()
            .iter()
            .any(|bound| bound == &target)
            || app_sections
                .iter()
                .flat_map(|section| &section.shortcuts)
                .flat_map(|(_, accels)| accels)
                .any(|candidate| matches(candidate))
            || self
                .body_shortcuts
                .borrow()
                .iter()
                .flat_map(|section| &section.shortcuts)
                .flat_map(|(_, accels)| accels)
                .any(|candidate| matches(candidate))
    }

    pub(super) fn all_shortcuts(&self) -> Vec<ShortcutSection> {
        let mut shortcuts = Vec::new();
        let mut has_help = false;
        if self.default_shortcuts.get() {
            if !self.app_overrides_shortcut("<Control>question") {
                shortcuts.push((
                    tr!("keyboard-shortcuts"),
                    vec!["<Control>question".to_owned()],
                ));
                has_help = true;
            }
            if !self.app_overrides_shortcut("<Control>w") {
                shortcuts.push((tr!("close-window"), vec!["<Control>w".to_owned()]));
            }
            if !self.app_overrides_shortcut("<Control>q") {
                shortcuts.push((tr!("quit"), vec!["<Control>q".to_owned()]));
            }
        }
        let insert_at = usize::from(has_help);
        if self.has_info.get() {
            shortcuts.insert(
                insert_at,
                (
                    tr!("show-or-hide-the-info-sidebar"),
                    vec![INFO_KEY.to_owned()],
                ),
            );
        }
        if self.has_sidebar.get() || (self.has_list.get() && !self.narrow()) {
            shortcuts.insert(
                insert_at,
                (
                    tr!("show-or-hide-the-sidebar"),
                    vec![SIDEBAR_KEY.to_owned()],
                ),
            );
        }
        let general = tr!("general");
        let mut merged = Vec::new();
        if !shortcuts.is_empty() {
            merged.push(ShortcutSection {
                title: general.clone(),
                shortcuts,
            });
        }
        let overridden = self.body_shortcut_sections.borrow();
        let app_sections: &[ShortcutSection] = overridden.as_deref().unwrap_or(&self.shortcuts);
        for section in app_sections {
            merge_shortcut_section_for(&mut merged, section, &general);
        }
        for section in self.body_shortcuts.borrow().iter() {
            merge_shortcut_section_for(&mut merged, section, &general);
        }
        merged
    }
}

fn canonical_section_title<'a>(title: &'a str, general: &'a str) -> &'a str {
    if title == "General" || title == general {
        general
    } else {
        title
    }
}

fn merge_shortcut_section(target: &mut Vec<ShortcutSection>, incoming: &ShortcutSection) {
    merge_shortcut_section_for(target, incoming, &tr!("general"));
}

fn merge_shortcut_section_for(
    target: &mut Vec<ShortcutSection>,
    incoming: &ShortcutSection,
    general: &str,
) {
    let title = canonical_section_title(&incoming.title, general);
    if let Some(existing) = target
        .iter_mut()
        .find(|section| canonical_section_title(&section.title, general) == title)
    {
        for (label, accels) in &incoming.shortcuts {
            if let Some((_, existing_accels)) =
                existing.shortcuts.iter_mut().find(|(l, _)| l == label)
            {
                for accel in accels {
                    if !existing_accels.contains(accel) {
                        existing_accels.push(accel.clone());
                    }
                }
            } else {
                existing.shortcuts.push((label.clone(), accels.clone()));
            }
        }
    } else {
        target.push(ShortcutSection {
            title: title.to_owned(),
            shortcuts: incoming.shortcuts.clone(),
        });
    }
}

fn info_docks(width: f32, left_room: f32, info: f32) -> bool {
    width - left_room - info >= PAGE_LEAST
}

fn named(uri: &str) -> String {
    meridian_desktop::exec::path_of_uri(uri)
        .as_deref()
        .and_then(Path::file_name)
        .map_or_else(
            || uri.to_owned(),
            |name| name.to_string_lossy().into_owned(),
        )
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use crate::{
        WidgetLayout,
        about::About,
        app_window::{AppWindow, AppWindowMessage, Body, Page},
        dialog::TOAST_BOTTOM,
        draw::drawn,
        sender::ToastAsk,
        surface::WindowOptions,
        tree::Node,
        view::{Key, empty},
    };

    fn noop_run() -> Rc<dyn Fn(AppWindowMessage)> {
        Rc::new(|_| {})
    }

    fn find_key<M>(node: &Node<M>, target: Key) -> Option<(&Node<M>, f32)> {
        if node.key == Some(target) {
            return Some((node, node.place.y));
        }
        for child in &node.children {
            if let Some((found, y)) = find_key(child, target) {
                return Some((found, node.place.y + y));
            }
        }
        None
    }

    fn rendered_toast_bottom(body: Body<()>) -> (f32, f32) {
        let mut win = AppWindow::on_run(None, About::default(), &noop_run());
        win.show_toast(ToastAsk {
            target: None,
            text: "Saved".to_owned(),
            action: None,
        });
        let surface = win.managed_window(
            Key::of("main"),
            WindowOptions::default(),
            body,
            noop_run(),
            Rc::new(|| {}),
            1.0,
        );
        let root = drawn(surface.into_root(), 800.0, 600.0);
        let (toast, toast_y) = find_key(&root, Key::of(("app-toast", 1_u64))).expect("toast node");
        (
            toast.layout.margin.bottom,
            600.0 - (toast_y + toast.place.height),
        )
    }

    #[test]
    fn body_toast_bottom_offsets_active_toast_and_sanitizes_invalid_values() {
        let _loop = meridian_loop::Loop::new().expect("loop");

        let (default_margin, default_gap) =
            rendered_toast_bottom(Body::page(Page::new(empty().expand())));
        assert!((default_margin - TOAST_BOTTOM).abs() < f32::EPSILON);
        assert!((default_gap - TOAST_BOTTOM).abs() < 0.5);

        let (raised_margin, raised_gap) =
            rendered_toast_bottom(Body::page(Page::new(empty().expand())).toast_bottom(96.0));
        assert!((raised_margin - 96.0).abs() < f32::EPSILON);
        assert!((raised_gap - 96.0).abs() < 0.5);

        let (clamped_margin, clamped_gap) =
            rendered_toast_bottom(Body::page(Page::new(empty().expand())).toast_bottom(-12.0));
        assert!(clamped_margin.abs() < f32::EPSILON);
        assert!(clamped_gap.abs() < 0.5);

        for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let (fallback_margin, fallback_gap) = rendered_toast_bottom(
                Body::page(Page::new(empty().expand())).toast_bottom(invalid),
            );
            assert!((fallback_margin - TOAST_BOTTOM).abs() < f32::EPSILON);
            assert!((fallback_gap - TOAST_BOTTOM).abs() < 0.5);
        }
    }

    #[test]
    fn general_shortcut_section_merges_with_localized_built_in_title() {
        use crate::shortcuts::ShortcutSection;

        let localized = "Общие";
        let mut merged = vec![ShortcutSection {
            title: localized.to_owned(),
            shortcuts: vec![("Выход".to_owned(), vec!["<Control>q".to_owned()])],
        }];
        let incoming = ShortcutSection {
            title: "General".to_owned(),
            shortcuts: vec![("Save".to_owned(), vec!["<Control>s".to_owned()])],
        };
        super::merge_shortcut_section_for(&mut merged, &incoming, localized);
        assert_eq!(
            merged.len(),
            1,
            "English 'General' must merge into localized General section: {merged:?}"
        );
        assert_eq!(merged[0].title, localized);
        assert_eq!(merged[0].shortcuts.len(), 2);
    }

    #[test]
    fn floating_sidebar_and_info_widths_clamp_to_leave_visible_scrim_strip() {
        fn find_side_panel<M>(
            node: &crate::tree::Node<M>,
            target: Key,
        ) -> Option<&crate::tree::Node<M>> {
            if matches!(node.shown, crate::tree::Shown::SidePanel(_))
                && let Some(panel) = node.children.last()
                && panel.key == Some(target)
            {
                return Some(panel);
            }
            node.children
                .iter()
                .find_map(|child| find_side_panel(child, target))
        }

        let _loop = meridian_loop::Loop::new().expect("loop");
        let mut win = AppWindow::on_run(None, About::default(), &noop_run());
        win.update(AppWindowMessage::Sized(240.0, 600.0));
        win.update(AppWindowMessage::Sidebar);

        let body = Body::<()>::sidebar(empty().expand(), Page::new(empty().expand()).title("Home"))
            .info(empty().expand())
            .sidebar_width(280.0, 320.0)
            .info_width(280.0, 320.0);
        let surface = win.managed_window(
            Key::of("narrow-clamp"),
            WindowOptions::default(),
            body,
            noop_run(),
            Rc::new(|| {}),
            1.0,
        );
        let root = drawn(surface.into_root(), 240.0, 600.0);
        let expected_max = (240.0 - super::MIN_SCRIM_GAP).max(0.0);

        let sidebar = find_side_panel(&root, Key::of("sidebar")).expect("sidebar panel");
        let info = find_side_panel(&root, Key::of("info")).expect("info panel");
        assert!(
            (sidebar.place.width - expected_max).abs() < 0.5,
            "floating sidebar width {} must clamp to {expected_max} to keep scrim strip visible",
            sidebar.place.width
        );
        assert!(
            (info.place.width - expected_max).abs() < 0.5,
            "floating info width {} must clamp to {expected_max} to keep scrim strip visible",
            info.place.width
        );

        // Floating panel width clamps directly in layout without forcing a view rebuild.
        assert!(
            !win.update_changed(AppWindowMessage::Sized(260.0, 600.0)),
            "same-breakpoint narrow resize updates floating panel width in layout without rebuild"
        );
        let mut root = root;
        let mut typesetter = meridian_text::Typesetter::default();
        root.allocate(
            crate::tree::Place {
                x: 0.0,
                y: 0.0,
                width: 260.0,
                height: 600.0,
            },
            &mut typesetter,
        );
        let wider_max = (260.0 - super::MIN_SCRIM_GAP).max(0.0);
        let sidebar = find_side_panel(&root, Key::of("sidebar")).expect("resized sidebar");
        let info = find_side_panel(&root, Key::of("info")).expect("resized info");
        assert!(
            (sidebar.place.width - wider_max).abs() < 0.5,
            "expected sidebar width {wider_max} at 260, got {:?}",
            sidebar.place
        );
        assert!(
            (info.place.width - wider_max).abs() < 0.5,
            "expected info width {wider_max} at 260, got {:?}",
            info.place
        );

        // Docked wide sidebar is not clamped by the floating scrim strip rule.
        win.update(AppWindowMessage::Sized(1100.0, 600.0));
        let wide_surface = win.managed_window(
            Key::of("wide-docked"),
            WindowOptions::default(),
            Body::<()>::sidebar(empty().expand(), Page::new(empty().expand()).title("Home"))
                .sidebar_width(280.0, 320.0),
            noop_run(),
            Rc::new(|| {}),
            1.0,
        );
        let wide_root = drawn(wide_surface.into_root(), 1100.0, 600.0);
        let wide_sidebar = find_side_panel(&wide_root, Key::of("sidebar")).expect("wide sidebar");
        assert!((wide_sidebar.place.width - 280.0).abs() < 0.5);
    }
}
