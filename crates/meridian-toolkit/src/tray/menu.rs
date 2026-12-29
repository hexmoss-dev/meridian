use std::collections::HashMap;

use zbus::{OwnedVariant, Variant};

/// Maximum menu items encoded into a single `GetLayout` response (matches the
/// shell's tray menu bound).
const MAX_MENU_ITEMS: usize = 500;

/// Maximum submenu nesting depth encoded into `GetLayout`.
const MAX_MENU_DEPTH: usize = 8;

/// Cap on retained action-key to numeric-id entries so dynamically generated
/// menu keys cannot grow the ID table without bound.
const MAX_KNOWN_IDS: usize = MAX_MENU_ITEMS * 4;

pub(super) type WireMenuNode = (i32, HashMap<String, OwnedVariant>, Vec<OwnedVariant>);

/// Check or radio state on a [`TrayMenuItem`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayToggle {
    Checkmark(bool),
    Radio(bool),
}

/// Declarative item in a system tray's `com.canonical.dbusmenu`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct TrayMenuItem {
    kind: MenuItemKind,
    enabled: bool,
    visible: bool,
    icon_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum MenuItemKind {
    Action {
        id: String,
        label: String,
        toggle: Option<TrayToggle>,
    },
    Submenu {
        label: String,
        children: Vec<TrayMenuItem>,
    },
    Separator,
}

impl TrayMenuItem {
    /// A clickable menu item delivering [`TrayEvent::MenuItem`](super::TrayEvent::MenuItem) with `id`.
    pub fn item(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            kind: MenuItemKind::Action {
                id: id.into(),
                label: label.into(),
                toggle: None,
            },
            enabled: true,
            visible: true,
            icon_name: None,
        }
    }

    /// A checkable menu item delivering [`TrayEvent::MenuItem`](super::TrayEvent::MenuItem) with `id`.
    pub fn check(id: impl Into<String>, label: impl Into<String>, checked: bool) -> Self {
        Self {
            kind: MenuItemKind::Action {
                id: id.into(),
                label: label.into(),
                toggle: Some(TrayToggle::Checkmark(checked)),
            },
            enabled: true,
            visible: true,
            icon_name: None,
        }
    }

    /// A radio menu item delivering [`TrayEvent::MenuItem`](super::TrayEvent::MenuItem) with `id`.
    pub fn radio(id: impl Into<String>, label: impl Into<String>, selected: bool) -> Self {
        Self {
            kind: MenuItemKind::Action {
                id: id.into(),
                label: label.into(),
                toggle: Some(TrayToggle::Radio(selected)),
            },
            enabled: true,
            visible: true,
            icon_name: None,
        }
    }

    /// A submenu holding nested items.
    pub fn submenu(
        label: impl Into<String>,
        children: impl IntoIterator<Item = TrayMenuItem>,
    ) -> Self {
        Self {
            kind: MenuItemKind::Submenu {
                label: label.into(),
                children: children.into_iter().collect(),
            },
            enabled: true,
            visible: true,
            icon_name: None,
        }
    }

    /// A horizontal separator line between menu sections.
    pub fn separator() -> Self {
        Self {
            kind: MenuItemKind::Separator,
            enabled: true,
            visible: true,
            icon_name: None,
        }
    }

    /// Enables or disables interaction on this menu item.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Shows or hides this menu item without removing it from the layout.
    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }

    /// Sets the themed icon name displayed beside this menu item.
    pub fn icon_name(mut self, name: impl Into<String>) -> Self {
        self.icon_name = Some(name.into());
        self
    }
}

pub(super) struct CompiledNode {
    id: i32,
    props: HashMap<String, OwnedVariant>,
    children: Vec<CompiledNode>,
}

pub(super) struct IdPool {
    next_id: i32,
    pub(super) action_ids: HashMap<String, i32>,
}

impl IdPool {
    pub(super) fn new() -> Self {
        Self {
            next_id: 1,
            action_ids: HashMap::new(),
        }
    }

    fn alloc(&mut self) -> i32 {
        let id = self.next_id;
        self.next_id = self.next_id.checked_add(1).unwrap_or(1);
        id
    }

    fn id_for_action(&mut self, key: &str) -> i32 {
        if let Some(&id) = self.action_ids.get(key) {
            return id;
        }
        let id = self.alloc();
        self.action_ids.insert(key.to_owned(), id);
        id
    }

    fn prune(&mut self, active: &HashMap<i32, String>) {
        if self.action_ids.len() > MAX_KNOWN_IDS {
            self.action_ids.retain(|_, id| active.contains_key(id));
        }
    }
}

pub(super) struct CompiledMenu {
    pub(super) revision: u32,
    root: CompiledNode,
    pub(super) actions: HashMap<i32, String>,
}

impl CompiledMenu {
    pub(super) fn compile(revision: u32, items: &[TrayMenuItem], ids: &mut IdPool) -> Self {
        let mut actions = HashMap::new();
        let mut remaining = MAX_MENU_ITEMS;
        let children = compile_items(items, ids, &mut actions, &mut remaining, 0, true);
        ids.prune(&actions);
        let mut root_props = HashMap::new();
        if let Ok(val) = OwnedVariant::try_from(Variant::from("submenu")) {
            root_props.insert("children-display".to_owned(), val);
        }
        Self {
            revision,
            root: CompiledNode {
                id: 0,
                props: root_props,
                children,
            },
            actions,
        }
    }

    fn find(&self, id: i32) -> Option<&CompiledNode> {
        find_node(&self.root, id)
    }

    pub(super) fn layout_of(
        &self,
        parent_id: i32,
        depth: i32,
        filter: &[String],
    ) -> (u32, WireMenuNode) {
        let node = self.find(parent_id).unwrap_or(&self.root);
        let max_depth = if depth < 0 {
            MAX_MENU_DEPTH
        } else {
            usize::try_from(depth).unwrap_or(0).min(MAX_MENU_DEPTH)
        };
        (self.revision, encode_node(node, max_depth, filter))
    }

    pub(super) fn group_properties(
        &self,
        ids: &[i32],
        filter: &[String],
    ) -> Vec<(i32, HashMap<String, OwnedVariant>)> {
        let mut out = Vec::new();
        for &id in ids.iter().take(MAX_MENU_ITEMS) {
            if let Some(node) = self.find(id) {
                out.push((id, filter_props(&node.props, filter)));
            }
        }
        out
    }

    pub(super) fn property(&self, id: i32, name: &str) -> Option<OwnedVariant> {
        self.find(id)?.props.get(name)?.try_clone().ok()
    }
}

fn find_node(node: &CompiledNode, id: i32) -> Option<&CompiledNode> {
    if node.id == id {
        return Some(node);
    }
    node.children.iter().find_map(|child| find_node(child, id))
}

fn compile_items(
    items: &[TrayMenuItem],
    ids: &mut IdPool,
    actions: &mut HashMap<i32, String>,
    remaining: &mut usize,
    depth: usize,
    parent_interactive: bool,
) -> Vec<CompiledNode> {
    if depth >= MAX_MENU_DEPTH || *remaining == 0 {
        return Vec::new();
    }
    let mut nodes = Vec::new();
    for item in items {
        if *remaining == 0 {
            break;
        }
        *remaining -= 1;
        let interactive = parent_interactive && item.enabled && item.visible;
        let mut props = HashMap::new();
        insert_prop(&mut props, "visible", item.visible);
        insert_prop(&mut props, "enabled", item.enabled);
        if let Some(icon) = &item.icon_name {
            insert_prop(&mut props, "icon-name", icon.as_str());
        }
        let (id, children) = match &item.kind {
            MenuItemKind::Separator => {
                insert_prop(&mut props, "type", "separator");
                (ids.alloc(), Vec::new())
            }
            MenuItemKind::Action {
                id: key,
                label,
                toggle,
            } => {
                let id = ids.id_for_action(key);
                insert_prop(&mut props, "label", escape_mnemonic(label));
                if let Some(toggle) = toggle {
                    let (kind, state) = match *toggle {
                        TrayToggle::Checkmark(on) => ("checkmark", i32::from(on)),
                        TrayToggle::Radio(on) => ("radio", i32::from(on)),
                    };
                    insert_prop(&mut props, "toggle-type", kind);
                    insert_prop(&mut props, "toggle-state", state);
                }
                if interactive {
                    actions.insert(id, key.clone());
                }
                (id, Vec::new())
            }
            MenuItemKind::Submenu { label, children } => {
                let id = ids.alloc();
                insert_prop(&mut props, "label", escape_mnemonic(label));
                insert_prop(&mut props, "children-display", "submenu");
                let built =
                    compile_items(children, ids, actions, remaining, depth + 1, interactive);
                (id, built)
            }
        };
        nodes.push(CompiledNode {
            id,
            props,
            children,
        });
    }
    nodes
}

fn insert_prop<'a>(
    props: &mut HashMap<String, OwnedVariant>,
    key: &str,
    value: impl Into<Variant<'a>>,
) {
    if let Ok(owned) = OwnedVariant::try_from(value.into()) {
        props.insert(key.to_owned(), owned);
    }
}

fn escape_mnemonic(label: &str) -> String {
    label.replace('_', "__")
}

fn filter_props(
    props: &HashMap<String, OwnedVariant>,
    filter: &[String],
) -> HashMap<String, OwnedVariant> {
    props
        .iter()
        .filter(|(k, _)| filter.is_empty() || filter.iter().any(|wanted| wanted == *k))
        .filter_map(|(k, v)| Some((k.clone(), v.try_clone().ok()?)))
        .collect()
}

fn encode_node(node: &CompiledNode, depth_left: usize, filter: &[String]) -> WireMenuNode {
    let props = filter_props(&node.props, filter);
    let children = if depth_left == 0 {
        Vec::new()
    } else {
        node.children
            .iter()
            .filter_map(|child| {
                let encoded = encode_node(child, depth_left - 1, filter);
                OwnedVariant::try_from(Variant::from(encoded)).ok()
            })
            .collect()
    };
    (node.id, props, children)
}
