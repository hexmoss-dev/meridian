//! Declarative global menu bar compilation, App menu synthesis, mnemonic
//! matching, and fallback folding into the in-window `⋯` menu.

use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};

use meridian_protocols::app_menu::snapshot::{
    MAX_SNAPSHOT_DEPTH, MAX_SNAPSHOT_ITEMS, MenuItemKind, MenuItemSnapshot, MenuSnapshot,
    ToggleState, TopMenuSnapshot, encode,
};

use crate::{
    app::AppMenuSurface,
    i18n::tr,
    menu::{MenuItem, Toggle, TopMenu},
    view::{Keystroke, Keysym, Sink},
};

use super::{AppWindow, AppWindowMessage, Dispatch};

pub(super) struct CompiledMenuBar<M> {
    pub(super) surface: AppMenuSurface<M>,
    pub(super) mnemonics: Vec<(char, u32)>,
}

pub(super) struct AppMenuExtras<'a, M> {
    pub(super) app_name: &'a str,
    pub(super) preferences: Option<&'a MenuItem<M>>,
    pub(super) section: &'a [MenuItem<M>],
    pub(super) default_shortcuts: bool,
}

pub(super) struct PreparedMenuBar<M> {
    pub(super) surface: Option<AppMenuSurface<M>>,
    pub(super) mnemonics: Vec<(char, u32)>,
    pub(super) folded_menus: Vec<MenuItem<M>>,
    pub(super) folded_preferences: Option<MenuItem<M>>,
    pub(super) folded_app_section: Vec<MenuItem<M>>,
    pub(super) has_menu_bar: bool,
    pub(super) active: bool,
    pub(super) open_active: bool,
}

impl AppWindow {
    pub(super) fn prepare_menu_bar<M: Clone + 'static>(
        &self,
        body: &mut super::Body<M>,
        fallback_title: &str,
        told: &Dispatch<M>,
        close: &Sink<M>,
        modal_open: bool,
    ) -> PreparedMenuBar<M> {
        let menu_bar = body.menu_bar.take();
        let app_menu_preferences = body.app_menu_preferences.take();
        let app_menu_section = std::mem::take(&mut body.app_menu_section);
        let has_menu_bar = menu_bar.is_some();
        let app_name = if self.about.name.is_empty() {
            fallback_title
        } else {
            self.about.name.as_str()
        };
        let compiled = menu_bar.as_deref().and_then(|menus| {
            self.compile_menu_bar(
                menus,
                &AppMenuExtras {
                    app_name,
                    preferences: app_menu_preferences.as_ref(),
                    section: &app_menu_section,
                    default_shortcuts: body.default_shortcuts,
                },
                told,
                close,
                modal_open,
            )
        });
        let (folded_menus, folded_preferences, folded_app_section) = if self.global_menu_active {
            (Vec::new(), None, Vec::new())
        } else {
            (
                menu_bar.map(fold_menu_bar_into_items).unwrap_or_default(),
                app_menu_preferences,
                app_menu_section,
            )
        };
        let (surface, mnemonics) = match compiled {
            Some(built) => (Some(built.surface), built.mnemonics),
            None => (None, Vec::new()),
        };
        let active = has_menu_bar && self.global_menu_active;
        PreparedMenuBar {
            surface,
            mnemonics,
            folded_menus,
            folded_preferences,
            folded_app_section,
            has_menu_bar,
            active,
            open_active: active && !modal_open,
        }
    }

    fn compile_menu_bar<M: Clone + 'static>(
        &self,
        menus: &[TopMenu<M>],
        extras: &AppMenuExtras<'_, M>,
        told: &Dispatch<M>,
        close: &Sink<M>,
        modal_open: bool,
    ) -> Option<CompiledMenuBar<M>> {
        let mut compiler = Compiler {
            used_ids: HashSet::new(),
            actions: HashMap::new(),
            count: 0,
        };
        let app_menu = self.synthesize_app_menu(&mut compiler, extras, told, close)?;
        let mut compiled_menus = Vec::with_capacity(menus.len() + 1);
        let mut mnemonics = Vec::new();
        if let Some(ch) = app_menu.mnemonic {
            mnemonics.push((lower_char(ch), app_menu.id));
        }
        compiled_menus.push(app_menu);
        for (index, top) in menus.iter().enumerate() {
            let path = format!("top/{index}/{}", top.title);
            let Some(top_menu) = compiler.compile_top_menu(&path, top) else {
                break;
            };
            if let Some(ch) = top_menu.mnemonic {
                mnemonics.push((lower_char(ch), top_menu.id));
            }
            compiled_menus.push(top_menu);
        }
        let snapshot = MenuSnapshot {
            menus: compiled_menus,
        };
        let bytes = match encode(&snapshot) {
            Ok(bytes) => bytes,
            Err(error) => {
                tracing::warn!("could not encode global menu snapshot: {error}");
                return None;
            }
        };
        Some(CompiledMenuBar {
            surface: AppMenuSurface {
                snapshot: bytes,
                actions: compiler.actions,
                modal_open,
            },
            mnemonics,
        })
    }

    fn synthesize_app_menu<M: Clone + 'static>(
        &self,
        compiler: &mut Compiler<M>,
        extras: &AppMenuExtras<'_, M>,
        told: &Dispatch<M>,
        close: &Sink<M>,
    ) -> Option<TopMenuSnapshot> {
        let app_id = compiler.alloc_id("app-menu/root")?;
        let mut items = Vec::new();
        let about_label = tr!("about-name", name = extras.app_name);
        if let Some(item) = compiler.action_item(
            "app-menu/about",
            about_label,
            None,
            told.sink(AppWindowMessage::About),
        ) {
            items.push(item);
        }
        let prefs_section = self.app_menu_preferences_section(compiler, extras, told);
        push_section(compiler, &mut items, prefs_section);
        let custom_section = app_menu_custom_section(compiler, extras.section);
        push_section(compiler, &mut items, custom_section);
        if let Some(quit_item) = self.app_menu_quit_item(compiler, extras.default_shortcuts, close)
        {
            push_section(compiler, &mut items, vec![quit_item]);
        }
        Some(TopMenuSnapshot {
            id: app_id,
            label: extras.app_name.to_owned(),
            mnemonic: None,
            items,
        })
    }

    fn app_menu_preferences_section<M: Clone + 'static>(
        &self,
        compiler: &mut Compiler<M>,
        extras: &AppMenuExtras<'_, M>,
        told: &Dispatch<M>,
    ) -> Vec<MenuItemSnapshot> {
        let mut section = Vec::new();
        if let Some(prefs) = extras.preferences
            && let Some(item) = compiler.compile_item("app-menu/preferences", prefs, 1)
        {
            section.push(item);
        }
        let shortcuts_accel = (extras.default_shortcuts
            && !self.app_overrides_shortcut("<Control>question"))
        .then(|| format_accelerator("<Control>question"));
        if let Some(item) = compiler.action_item(
            "app-menu/shortcuts",
            tr!("keyboard-shortcuts"),
            shortcuts_accel,
            told.sink(AppWindowMessage::Shortcuts),
        ) {
            section.push(item);
        }
        section
    }

    fn app_menu_quit_item<M: Clone + 'static>(
        &self,
        compiler: &mut Compiler<M>,
        default_shortcuts: bool,
        close: &Sink<M>,
    ) -> Option<MenuItemSnapshot> {
        let quit_sink = self
            .quit
            .as_ref()
            .map_or_else(|| close.clone(), |quit| Sink::Run(Rc::clone(quit)));
        let quit_accel = (default_shortcuts && !self.app_overrides_shortcut("<Control>q"))
            .then(|| format_accelerator("<Control>q"));
        compiler.action_item("app-menu/quit", tr!("quit"), quit_accel, quit_sink)
    }
}

fn app_menu_custom_section<M: Clone>(
    compiler: &mut Compiler<M>,
    section: &[MenuItem<M>],
) -> Vec<MenuItemSnapshot> {
    let mut compiled_section = Vec::new();
    for (idx, item) in section.iter().enumerate() {
        let path = format!("app-menu/custom/{idx}/{}", item.label);
        if let Some(compiled) = compiler.compile_item(&path, item, 1) {
            compiled_section.push(compiled);
        }
    }
    compiled_section
}

pub(super) fn fold_menu_bar_into_items<M>(menus: Vec<TopMenu<M>>) -> Vec<MenuItem<M>> {
    menus
        .into_iter()
        .map(|top| {
            let mut item = MenuItem::submenu(top.title, top.sections);
            if let Some(ch) = top.mnemonic {
                item = item.mnemonic(ch);
            }
            item
        })
        .collect()
}

pub(super) fn match_global_menu_key(
    keystroke: &Keystroke,
    allow_f10: bool,
    mnemonics: &[(char, u32)],
) -> Option<u32> {
    if !keystroke.pressed || keystroke.repeat {
        return None;
    }
    let mods = keystroke.modifiers;
    if allow_f10
        && keystroke.keysym == Keysym::F10
        && !mods.control
        && !mods.alt
        && !mods.logo
        && !mods.shift
    {
        return Some(0);
    }
    if mods.alt && !mods.control && !mods.logo {
        let ch = keystroke
            .plain
            .key_char()
            .or_else(|| keystroke.latin_keysym.and_then(Keysym::key_char))
            .or_else(|| keystroke.keysym.key_char())?;
        let needle = lower_char(ch);
        return mnemonics
            .iter()
            .find_map(|&(mnemonic, id)| (mnemonic == needle).then_some(id));
    }
    None
}

struct Compiler<M> {
    used_ids: HashSet<u32>,
    actions: HashMap<u32, Sink<M>>,
    count: usize,
}

impl<M: Clone> Compiler<M> {
    fn take_slot(&mut self) -> bool {
        if self.count >= MAX_SNAPSHOT_ITEMS {
            return false;
        }
        self.count += 1;
        true
    }

    fn alloc_id(&mut self, path: &str) -> Option<u32> {
        if !self.take_slot() {
            return None;
        }
        Some(self.unique_id(path))
    }

    fn unique_id(&mut self, path: &str) -> u32 {
        let mut id = fnv1a_32(path.as_bytes());
        if id == 0 {
            id = 1;
        }
        while !self.used_ids.insert(id) {
            id = id.wrapping_add(1);
            if id == 0 {
                id = 1;
            }
        }
        id
    }

    fn action_item(
        &mut self,
        path: &str,
        label: String,
        accelerator: Option<String>,
        sink: Sink<M>,
    ) -> Option<MenuItemSnapshot> {
        let id = self.alloc_id(path)?;
        self.actions.insert(id, sink);
        Some(MenuItemSnapshot {
            id,
            label,
            mnemonic: None,
            kind: MenuItemKind::Action,
            enabled: true,
            destructive: false,
            toggle: ToggleState::None,
            icon: None,
            accelerator,
        })
    }

    fn compile_top_menu(&mut self, path: &str, top: &TopMenu<M>) -> Option<TopMenuSnapshot> {
        let id = self.alloc_id(path)?;
        let items = self.compile_sections(path, &top.sections, 1);
        Some(TopMenuSnapshot {
            id,
            label: top.title.clone(),
            mnemonic: top.mnemonic,
            items,
        })
    }

    fn compile_sections(
        &mut self,
        parent_path: &str,
        sections: &[Vec<MenuItem<M>>],
        depth: usize,
    ) -> Vec<MenuItemSnapshot> {
        let mut out = Vec::new();
        for (sec_idx, section) in sections.iter().enumerate() {
            if section.is_empty() {
                continue;
            }
            let mut compiled_section = Vec::new();
            for (item_idx, item) in section.iter().enumerate() {
                let item_path = format!("{parent_path}/{sec_idx}/{item_idx}/{}", item.label);
                if let Some(compiled) = self.compile_item(&item_path, item, depth) {
                    compiled_section.push(compiled);
                }
            }
            push_section(self, &mut out, compiled_section);
        }
        out
    }

    fn compile_item(
        &mut self,
        path: &str,
        item: &MenuItem<M>,
        depth: usize,
    ) -> Option<MenuItemSnapshot> {
        if depth > MAX_SNAPSHOT_DEPTH || item.strip.is_some() {
            return None;
        }
        if item.heading {
            return self.compile_heading(item);
        }
        if let Some(sub_sections) = &item.submenu {
            return self.compile_submenu(path, item, sub_sections, depth);
        }
        self.compile_action(path, item)
    }

    fn compile_heading(&mut self, item: &MenuItem<M>) -> Option<MenuItemSnapshot> {
        if !self.take_slot() {
            return None;
        }
        Some(MenuItemSnapshot {
            id: 0,
            label: item.label.clone(),
            mnemonic: None,
            kind: MenuItemKind::Heading,
            enabled: false,
            destructive: false,
            toggle: ToggleState::None,
            icon: None,
            accelerator: None,
        })
    }

    fn compile_submenu(
        &mut self,
        path: &str,
        item: &MenuItem<M>,
        sub_sections: &[Vec<MenuItem<M>>],
        depth: usize,
    ) -> Option<MenuItemSnapshot> {
        if depth >= MAX_SNAPSHOT_DEPTH {
            return None;
        }
        let id = self.alloc_id(path)?;
        let children = self.compile_sections(path, sub_sections, depth + 1);
        Some(MenuItemSnapshot {
            id,
            label: item.label.clone(),
            mnemonic: item.mnemonic,
            kind: MenuItemKind::Submenu(children),
            enabled: item.enabled,
            destructive: item.destructive,
            toggle: convert_toggle(item.toggle),
            icon: item.icon_name.clone(),
            accelerator: None,
        })
    }

    fn compile_action(&mut self, path: &str, item: &MenuItem<M>) -> Option<MenuItemSnapshot> {
        let id = self.alloc_id(path)?;
        if item.enabled {
            self.actions.insert(id, item.pressed.clone());
        }
        Some(MenuItemSnapshot {
            id,
            label: item.label.clone(),
            mnemonic: item.mnemonic,
            kind: MenuItemKind::Action,
            enabled: item.enabled,
            destructive: item.destructive,
            toggle: convert_toggle(item.toggle),
            icon: item.icon_name.clone(),
            accelerator: item
                .shortcut
                .as_deref()
                .map(format_accelerator)
                .filter(|text| !text.is_empty()),
        })
    }
}

fn push_section<M: Clone>(
    compiler: &mut Compiler<M>,
    out: &mut Vec<MenuItemSnapshot>,
    section: Vec<MenuItemSnapshot>,
) {
    if section.is_empty() {
        return;
    }
    if !out.is_empty() && compiler.take_slot() {
        out.push(MenuItemSnapshot {
            id: 0,
            label: String::new(),
            mnemonic: None,
            kind: MenuItemKind::Separator,
            enabled: false,
            destructive: false,
            toggle: ToggleState::None,
            icon: None,
            accelerator: None,
        });
    }
    out.extend(section);
}

fn convert_toggle(toggle: Option<Toggle>) -> ToggleState {
    match toggle {
        None => ToggleState::None,
        Some(Toggle::Checkbox(on)) => ToggleState::Checkbox(on),
        Some(Toggle::Radio(selected)) => ToggleState::Radio(selected),
    }
}

fn format_accelerator(raw: &str) -> String {
    let formatted = crate::accelerator::label(raw);
    if formatted.is_empty() {
        raw.to_owned()
    } else {
        formatted
    }
}

fn lower_char(ch: char) -> char {
    ch.to_lowercase().next().unwrap_or(ch)
}

fn fnv1a_32(bytes: &[u8]) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for &byte in bytes {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}
