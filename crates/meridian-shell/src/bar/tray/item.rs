use std::path::{Path, PathBuf};

use meridian_loop::bus::{Properties, get};
use meridian_toolkit::Task;
use serde_json::{Value, json};
use zbus::{
    Connection,
    zvariant::{self, OwnedObjectPath, OwnedValue},
};

use crate::{apps::Face, notifications::cut};

pub(super) const DBUSMENU: &str = "com.canonical.dbusmenu";
/// How large icons are looked for: large enough for a display at twice the
/// scale.
const LOOKED_UP: u32 = 32;
pub(super) const LARGEST_PIXMAP: i32 = 512;
pub(super) const MAX_MENU_ITEMS: usize = 500;
/// How many levels of submenus an app's menu may nest before deeper items
/// are left out.
pub(super) const MAX_MENU_DEPTH: usize = 8;
/// The largest dbusmenu `GetLayout` reply body deserialized; a real menu is a
/// few kilobytes, whereas deeply nested variants expand far past wire size.
const MAX_MENU_BYTES: usize = 1024 * 1024;
/// The most of a tooltip or a label shown, past which it is cut: a label
/// is shaped whole before it is laid out.
pub(super) const MAX_TEXT_BYTES: usize = 1024;

type Pixmap = (i32, i32, Vec<u8>);

#[derive(Debug, Clone, Default)]
pub(in crate::bar) struct Described {
    pub(super) id: String,
    pub(super) passive: bool,
    pub(super) menu: Option<String>,
    pub(super) is_menu: bool,
    pub(super) icon: Icon,
    pub(super) tooltip: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) enum Icon {
    #[default]
    None,
    Named(String),
    File(PathBuf),
    Pixels(u32, u32, Vec<u8>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::bar) struct Caller {
    pub(super) pid: Option<u32>,
    pub(super) app: Option<String>,
    pub(super) scope: Option<String>,
    pub(super) allow_host_paths: bool,
}

#[derive(Clone)]
pub(super) enum Owner {
    Unasked,
    Asked(Caller),
}

pub(super) struct Item {
    pub(super) sender: String,
    pub(super) service: String,
    pub(super) path: String,
    pub(super) owner: Option<String>,
    pub(super) owner_generation: u64,
    pub(super) read_generation: u64,
    pub(super) reading: bool,
    pub(super) reread: bool,
    pub(super) app: Owner,
    pub(super) described: Described,
    pub(super) face: Option<Face>,
    pub(super) _following: Task,
}

impl Item {
    pub(super) fn key(&self) -> String {
        key(&self.service, &self.path)
    }

    pub(super) fn kept_as(&self) -> String {
        match &self.app {
            Owner::Asked(Caller { app: Some(app), .. }) => app.clone(),
            Owner::Unasked | Owner::Asked(Caller { app: None, .. }) => self.described.id.clone(),
        }
    }

    pub(super) fn set_owner(&mut self, owner: String) -> bool {
        if self.owner.as_deref() == Some(owner.as_str()) {
            return false;
        }
        self.owner = Some(owner);
        self.owner_generation = self.owner_generation.wrapping_add(1);
        self.app = Owner::Unasked;
        true
    }

    pub(super) fn begin_read(&mut self) -> Option<(u64, u64)> {
        if self.reading {
            self.reread = true;
            return None;
        }
        self.reading = true;
        self.reread = false;
        self.read_generation = self.read_generation.wrapping_add(1);
        Some((self.owner_generation, self.read_generation))
    }

    pub(super) fn finish_read(&mut self, read_generation: u64) -> bool {
        if read_generation != self.read_generation {
            return false;
        }
        self.reading = false;
        std::mem::take(&mut self.reread)
    }

    pub(super) fn accepts_read(&self, owner_generation: u64, read_generation: u64) -> bool {
        owner_generation == self.owner_generation && read_generation == self.read_generation
    }

    pub(super) fn apply_read(
        &mut self,
        owner_generation: u64,
        read_generation: u64,
        caller: Caller,
        described: Described,
        face: Option<Face>,
    ) -> bool {
        if !self.accepts_read(owner_generation, read_generation) {
            return false;
        }
        self.app = Owner::Asked(caller);
        self.described = described;
        self.face = face;
        true
    }
}

pub(super) fn key(service: &str, path: &str) -> String {
    format!("{service}{path}")
}

pub(super) fn tooltip_of(properties: &Properties) -> String {
    let tooltip = get::<(String, Vec<Pixmap>, String, String)>(properties, "ToolTip")
        .map(|(_, _, title, _)| title)
        .filter(|title| !title.is_empty())
        .or_else(|| get::<String>(properties, "Title"))
        .unwrap_or_default();
    cut(tooltip, MAX_TEXT_BYTES)
}

pub(super) async fn describe(
    properties: &Properties,
    theme: String,
    allow_host_paths: bool,
) -> Described {
    let text = |name: &str| get::<String>(properties, name).unwrap_or_default();
    let status = text("Status");
    let attention = status == "NeedsAttention";
    let name = Some(text("AttentionIconName"))
        .filter(|name| attention && !name.is_empty())
        .unwrap_or_else(|| text("IconName"));
    let pixmaps = |name: &str| get::<Vec<Pixmap>>(properties, name).unwrap_or_default();
    let pixmaps = Some(pixmaps("AttentionIconPixmap"))
        .filter(|pixmaps| attention && !pixmaps.is_empty())
        .unwrap_or_else(|| pixmaps("IconPixmap"));
    let folder = text("IconThemePath");
    let icon = meridian_loop::off_thread(move || {
        icon_of(&name, &folder, &theme, &pixmaps, allow_host_paths)
    })
    .await
    .unwrap_or_default();
    let tooltip = tooltip_of(properties);
    Described {
        id: text("Id"),
        passive: status == "Passive",
        menu: get::<OwnedObjectPath>(properties, "Menu")
            .map(|path| path.to_string())
            .filter(|path| path != "/"),
        is_menu: get::<bool>(properties, "ItemIsMenu").unwrap_or(false),
        icon,
        tooltip,
    }
}

pub(super) fn icon_of(
    name: &str,
    folder: &str,
    theme: &str,
    pixmaps: &[Pixmap],
    allow_host_paths: bool,
) -> Icon {
    let size = LOOKED_UP;
    if name.starts_with('/') {
        if allow_host_paths {
            return Icon::File(PathBuf::from(name));
        }
        tracing::debug!("dropped tray icon path from sandboxed sender: {name}");
        return pixels_of(pixmaps, size).unwrap_or(Icon::None);
    }
    let themed_name = if allow_host_paths || crate::sounds::is_valid_name(name) {
        name
    } else {
        if !name.is_empty() {
            tracing::debug!("dropped invalid tray icon name from sandboxed sender: {name}");
        }
        ""
    };
    if !themed_name.is_empty() {
        if meridian_icons::IconTheme::cached(theme)
            .find(themed_name, size, 1)
            .is_some()
        {
            return Icon::Named(themed_name.to_owned());
        }
        if allow_host_paths
            && !folder.is_empty()
            && let Some(file) = meridian_icons::in_folder(Path::new(folder), themed_name, size, 1)
        {
            return Icon::File(file);
        }
    }
    pixels_of(pixmaps, size).unwrap_or_else(|| {
        if themed_name.is_empty() {
            Icon::None
        } else {
            Icon::Named(themed_name.to_owned())
        }
    })
}

pub(super) fn pixels_of(pixmaps: &[Pixmap], size: u32) -> Option<Icon> {
    let size = i32::try_from(size).ok()?;
    let (width, height, pixels) = pixmaps
        .iter()
        .filter(|(width, height, pixels)| {
            (1..=LARGEST_PIXMAP).contains(width)
                && (1..=LARGEST_PIXMAP).contains(height)
                && usize::try_from(width * height * 4).is_ok_and(|needed| pixels.len() >= needed)
        })
        .min_by_key(|(width, _, _)| {
            if *width >= size {
                *width - size
            } else {
                // Scaling up blurs more than scaling down.
                (size - *width) * 4
            }
        })?;
    let count = usize::try_from(width * height).ok()?;
    let premultiplied = pixels
        .as_chunks::<4>()
        .0
        .iter()
        .take(count)
        .flat_map(|argb| {
            let [alpha, red, green, blue] = [argb[0], argb[1], argb[2], argb[3]];
            let times = |channel: u8| {
                u8::try_from(u16::from(channel) * u16::from(alpha) / 255).unwrap_or(u8::MAX)
            };
            [times(blue), times(green), times(red), alpha]
        })
        .collect();
    Some(Icon::Pixels(
        width.unsigned_abs(),
        height.unsigned_abs(),
        premultiplied,
    ))
}

pub(super) async fn menu_items(connection: &Connection, service: &str, path: &str) -> Vec<Value> {
    let _ = connection
        .call_method(Some(service), path, Some(DBUSMENU), "AboutToShow", &(0i32,))
        .await;
    let layout = (0i32, -1i32, Vec::<&str>::new());
    let Ok(reply) = connection
        .call_method(Some(service), path, Some(DBUSMENU), "GetLayout", &layout)
        .await
    else {
        return Vec::new();
    };
    let body = reply.body();
    if body.len() > MAX_MENU_BYTES {
        tracing::debug!(
            "tray menu from {service} is {} bytes, past the {MAX_MENU_BYTES}-byte limit",
            body.len()
        );
        return Vec::new();
    }
    body.deserialize::<(u32, (i32, Properties, Vec<OwnedValue>))>()
        .map(|(_, (_, _, children))| described_items(&children))
        .unwrap_or_default()
}

fn menu_item(child: &OwnedValue) -> Option<(i32, Properties, Vec<OwnedValue>)> {
    let child = child.try_clone().ok()?;
    let child = match zvariant::Value::from(child) {
        zvariant::Value::Value(inner) => OwnedValue::try_from(*inner).ok()?,
        value => OwnedValue::try_from(value).ok()?,
    };
    child.try_into().ok()
}

pub(super) fn described_items(children: &[OwnedValue]) -> Vec<Value> {
    let mut remaining = MAX_MENU_ITEMS;
    described_items_within(children, &mut remaining, 0)
}

fn described_items_within(
    children: &[OwnedValue],
    remaining: &mut usize,
    depth: usize,
) -> Vec<Value> {
    if depth >= MAX_MENU_DEPTH || *remaining == 0 {
        return Vec::new();
    }
    let mut items = Vec::new();
    for child in children {
        if *remaining == 0 {
            break;
        }
        let Some((id, properties, grandchildren)) = menu_item(child) else {
            continue;
        };
        let flag = |name: &str, fallback: bool| get::<bool>(&properties, name).unwrap_or(fallback);
        let text = |name: &str| get::<String>(&properties, name).unwrap_or_default();
        if !flag("visible", true) {
            continue;
        }
        *remaining -= 1;
        if text("type") == "separator" {
            items.push(json!({"separator": true}));
            continue;
        }
        let label = without_mnemonics(&cut(text("label"), MAX_TEXT_BYTES));
        let mut item = if text("children-display") == "submenu" || !grandchildren.is_empty() {
            let submenu = described_items_within(&grandchildren, remaining, depth + 1);
            json!({"label": label, "submenu": submenu})
        } else {
            json!({"id": id.to_string(), "label": label})
        };
        if !text("toggle-type").is_empty() {
            item["checked"] = json!(get::<i32>(&properties, "toggle-state") == Some(1));
        }
        if !flag("enabled", true) {
            item["enabled"] = json!(false);
        }
        items.push(item);
    }
    items
}

pub(super) fn without_mnemonics(label: &str) -> String {
    let mut plain = String::with_capacity(label.len());
    let mut characters = label.chars().peekable();
    while let Some(character) = characters.next() {
        if character == '_' {
            if characters.peek() == Some(&'_') {
                characters.next();
                plain.push('_');
            }
            continue;
        }
        plain.push(character);
    }
    plain
}
