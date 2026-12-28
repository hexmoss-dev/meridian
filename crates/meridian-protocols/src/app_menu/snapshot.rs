//! Bounded binary snapshot codec for `meridian-app-menu-v1`.
//!
//! All limits are checked before allocating or recursing so untrusted client
//! payloads fail closed with a typed error.

use std::{collections::HashSet, fmt};

const MAGIC: [u8; 4] = *b"MMNU";
/// Wire format version for encoded menu snapshots.
pub const SNAPSHOT_FORMAT_VERSION: u16 = 1;
/// Maximum wire payload size in bytes (256 KiB).
pub const MAX_SNAPSHOT_BYTES: usize = 256 * 1024;
/// Maximum total menus and items across the entire snapshot tree.
pub const MAX_SNAPSHOT_ITEMS: usize = 500;
/// Maximum submenu nesting depth below a top-level menu.
pub const MAX_SNAPSHOT_DEPTH: usize = 8;
/// Maximum single `wl_array` payload chunk fitting safely in libwayland's 4 KiB buffer.
pub const MAX_WIRE_CHUNK_BYTES: usize = 3000;

const KIND_ACTION: u8 = 0;
const KIND_SUBMENU: u8 = 1;
const KIND_SEPARATOR: u8 = 2;
const KIND_HEADING: u8 = 3;

const FLAG_ENABLED: u8 = 1 << 0;
const FLAG_DESTRUCTIVE: u8 = 1 << 1;
const KNOWN_FLAGS: u8 = FLAG_ENABLED | FLAG_DESTRUCTIVE;

const TOGGLE_NONE: u8 = 0;
const TOGGLE_CHECK_OFF: u8 = 1;
const TOGGLE_CHECK_ON: u8 = 2;
const TOGGLE_RADIO_OFF: u8 = 3;
const TOGGLE_RADIO_ON: u8 = 4;

/// Toggle presentation and state of an interactive menu item.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ToggleState {
    #[default]
    None,
    Checkbox(bool),
    Radio(bool),
}

/// Structural kind of a menu item inside a top-level menu or submenu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuItemKind {
    Action,
    Submenu(Vec<MenuItemSnapshot>),
    Separator,
    Heading,
}

/// One entry inside a top-level menu or submenu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuItemSnapshot {
    pub id: u32,
    pub label: String,
    pub mnemonic: Option<char>,
    pub kind: MenuItemKind,
    pub enabled: bool,
    pub destructive: bool,
    pub toggle: ToggleState,
    pub icon: Option<String>,
    pub accelerator: Option<String>,
}

/// One top-level menu in the application's menu bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopMenuSnapshot {
    pub id: u32,
    pub label: String,
    pub mnemonic: Option<char>,
    pub items: Vec<MenuItemSnapshot>,
}

/// Complete declarative menu bar snapshot for one toplevel window.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MenuSnapshot {
    pub menus: Vec<TopMenuSnapshot>,
}

/// Validated item ID sets extracted from a decoded [`MenuSnapshot`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SnapshotIds {
    pub top_menus: HashSet<u32>,
    pub submenus: HashSet<u32>,
    pub actions: HashSet<u32>,
}

impl MenuSnapshot {
    /// Collects the sets of valid top-level menu, submenu, and action IDs for
    /// compositor-side request validation.
    pub fn collect_ids(&self) -> SnapshotIds {
        let mut ids = SnapshotIds::default();
        for menu in &self.menus {
            ids.top_menus.insert(menu.id);
            ids.submenus.insert(menu.id);
            collect_item_ids(&menu.items, &mut ids);
        }
        ids
    }
}

fn collect_item_ids(items: &[MenuItemSnapshot], ids: &mut SnapshotIds) {
    for item in items {
        match &item.kind {
            MenuItemKind::Action => {
                ids.actions.insert(item.id);
            }
            MenuItemKind::Submenu(children) => {
                ids.submenus.insert(item.id);
                collect_item_ids(children, ids);
            }
            MenuItemKind::Separator | MenuItemKind::Heading => {}
        }
    }
}

/// Validation or framing error returned by [`encode`] and [`decode`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnapshotError {
    PayloadTooLarge { size: usize, limit: usize },
    TooManyItems { limit: usize },
    MaxDepthExceeded { limit: usize },
    InvalidMagic,
    UnsupportedVersion(u16),
    UnexpectedEof,
    TrailingBytes(usize),
    InvalidUtf8,
    InvalidMnemonic(u32),
    InvalidTag { field: &'static str, value: u8 },
    ReservedBitsSet { field: &'static str },
    InvalidItemId(u32),
    DuplicateItemId(u32),
}

impl fmt::Display for SnapshotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PayloadTooLarge { size, limit } => {
                write!(f, "menu snapshot size {size} exceeds limit {limit}")
            }
            Self::TooManyItems { limit } => {
                write!(f, "menu snapshot exceeds item limit of {limit}")
            }
            Self::MaxDepthExceeded { limit } => {
                write!(f, "menu snapshot exceeds submenu depth limit of {limit}")
            }
            Self::InvalidMagic => f.write_str("menu snapshot has invalid header magic"),
            Self::UnsupportedVersion(version) => {
                write!(f, "unsupported menu snapshot version {version}")
            }
            Self::UnexpectedEof => f.write_str("truncated menu snapshot payload"),
            Self::TrailingBytes(count) => {
                write!(f, "menu snapshot has {count} trailing bytes")
            }
            Self::InvalidUtf8 => f.write_str("menu snapshot contains invalid UTF-8"),
            Self::InvalidMnemonic(code) => {
                write!(
                    f,
                    "menu snapshot contains invalid mnemonic scalar {code:#x}"
                )
            }
            Self::InvalidTag { field, value } => {
                write!(f, "menu snapshot has invalid {field} tag {value}")
            }
            Self::ReservedBitsSet { field } => {
                write!(f, "menu snapshot has non-zero reserved bits in {field}")
            }
            Self::InvalidItemId(id) => write!(f, "menu snapshot item has invalid id {id}"),
            Self::DuplicateItemId(id) => write!(f, "menu snapshot contains duplicate id {id}"),
        }
    }
}

impl std::error::Error for SnapshotError {}

/// Splits `bytes` into zero or more preceding `snapshot_chunk` slices and one
/// final `set_snapshot`/`snapshot` slice, each at most [`MAX_WIRE_CHUNK_BYTES`].
pub fn wire_chunks(bytes: &[u8]) -> (std::slice::Chunks<'_, u8>, &[u8]) {
    if bytes.len() <= MAX_WIRE_CHUNK_BYTES {
        return ([].chunks(MAX_WIRE_CHUNK_BYTES), bytes);
    }
    let rem = bytes.len() % MAX_WIRE_CHUNK_BYTES;
    let split = if rem == 0 {
        bytes.len() - MAX_WIRE_CHUNK_BYTES
    } else {
        bytes.len() - rem
    };
    (bytes[..split].chunks(MAX_WIRE_CHUNK_BYTES), &bytes[split..])
}

/// Encodes `snapshot` into the versioned wire format, rejecting snapshots that
/// exceed payload, item-count, depth, or ID invariants.
///
/// # Errors
/// Returns [`SnapshotError`] if any bound or invariant is violated.
pub fn encode(snapshot: &MenuSnapshot) -> Result<Vec<u8>, SnapshotError> {
    let mut writer = Writer {
        buf: Vec::new(),
        items: 0,
        ids: HashSet::new(),
    };
    writer.push_bytes(&MAGIC)?;
    writer.push_u16(SNAPSHOT_FORMAT_VERSION)?;
    writer.push_u16(0)?;
    let count = u16::try_from(snapshot.menus.len()).map_err(|_| SnapshotError::TooManyItems {
        limit: MAX_SNAPSHOT_ITEMS,
    })?;
    writer.push_u16(count)?;
    for menu in &snapshot.menus {
        writer.write_top_menu(menu)?;
    }
    Ok(writer.buf)
}

/// Decodes and validates a wire snapshot, enforcing all size, item-count, and
/// nesting limits before allocating or recursing.
///
/// # Errors
/// Returns [`SnapshotError`] if the bytes are malformed or violate any bound.
pub fn decode(bytes: &[u8]) -> Result<MenuSnapshot, SnapshotError> {
    if bytes.len() > MAX_SNAPSHOT_BYTES {
        return Err(SnapshotError::PayloadTooLarge {
            size: bytes.len(),
            limit: MAX_SNAPSHOT_BYTES,
        });
    }
    let mut reader = Reader {
        bytes,
        pos: 0,
        items: 0,
        ids: HashSet::new(),
    };
    if reader.take_bytes(4)? != MAGIC {
        return Err(SnapshotError::InvalidMagic);
    }
    let version = reader.take_u16()?;
    if version != SNAPSHOT_FORMAT_VERSION {
        return Err(SnapshotError::UnsupportedVersion(version));
    }
    let flags = reader.take_u16()?;
    if flags != 0 {
        return Err(SnapshotError::ReservedBitsSet { field: "header" });
    }
    let menu_count = usize::from(reader.take_u16()?);
    reader.reserve_items(menu_count)?;
    let mut menus = Vec::with_capacity(menu_count);
    for _ in 0..menu_count {
        menus.push(reader.read_top_menu()?);
    }
    if reader.pos != bytes.len() {
        return Err(SnapshotError::TrailingBytes(bytes.len() - reader.pos));
    }
    Ok(MenuSnapshot { menus })
}

struct Writer {
    buf: Vec<u8>,
    items: usize,
    ids: HashSet<u32>,
}

impl Writer {
    fn count_item(&mut self) -> Result<(), SnapshotError> {
        self.items = self.items.saturating_add(1);
        if self.items > MAX_SNAPSHOT_ITEMS {
            return Err(SnapshotError::TooManyItems {
                limit: MAX_SNAPSHOT_ITEMS,
            });
        }
        Ok(())
    }

    fn record_id(&mut self, id: u32, required: bool) -> Result<(), SnapshotError> {
        if id == 0 {
            if required {
                return Err(SnapshotError::InvalidItemId(id));
            }
            return Ok(());
        }
        if !self.ids.insert(id) {
            return Err(SnapshotError::DuplicateItemId(id));
        }
        Ok(())
    }

    fn push_bytes(&mut self, bytes: &[u8]) -> Result<(), SnapshotError> {
        let next =
            self.buf
                .len()
                .checked_add(bytes.len())
                .ok_or(SnapshotError::PayloadTooLarge {
                    size: usize::MAX,
                    limit: MAX_SNAPSHOT_BYTES,
                })?;
        if next > MAX_SNAPSHOT_BYTES {
            return Err(SnapshotError::PayloadTooLarge {
                size: next,
                limit: MAX_SNAPSHOT_BYTES,
            });
        }
        self.buf.extend_from_slice(bytes);
        Ok(())
    }

    fn push_u8(&mut self, value: u8) -> Result<(), SnapshotError> {
        self.push_bytes(&[value])
    }

    fn push_u16(&mut self, value: u16) -> Result<(), SnapshotError> {
        self.push_bytes(&value.to_le_bytes())
    }

    fn push_u32(&mut self, value: u32) -> Result<(), SnapshotError> {
        self.push_bytes(&value.to_le_bytes())
    }

    fn push_str(&mut self, value: &str) -> Result<(), SnapshotError> {
        let len = u32::try_from(value.len()).map_err(|_| SnapshotError::PayloadTooLarge {
            size: value.len(),
            limit: MAX_SNAPSHOT_BYTES,
        })?;
        self.push_u32(len)?;
        self.push_bytes(value.as_bytes())
    }

    fn push_opt_str(&mut self, value: Option<&str>) -> Result<(), SnapshotError> {
        match value {
            Some(text) => {
                self.push_u8(1)?;
                self.push_str(text)
            }
            None => self.push_u8(0),
        }
    }

    fn write_top_menu(&mut self, menu: &TopMenuSnapshot) -> Result<(), SnapshotError> {
        self.count_item()?;
        self.record_id(menu.id, true)?;
        self.push_u32(menu.id)?;
        self.push_str(&menu.label)?;
        self.push_u32(menu.mnemonic.map_or(0, u32::from))?;
        let count = u16::try_from(menu.items.len()).map_err(|_| SnapshotError::TooManyItems {
            limit: MAX_SNAPSHOT_ITEMS,
        })?;
        self.push_u16(count)?;
        for item in &menu.items {
            self.write_item(item, 1)?;
        }
        Ok(())
    }

    fn write_item(&mut self, item: &MenuItemSnapshot, depth: usize) -> Result<(), SnapshotError> {
        if depth > MAX_SNAPSHOT_DEPTH {
            return Err(SnapshotError::MaxDepthExceeded {
                limit: MAX_SNAPSHOT_DEPTH,
            });
        }
        self.count_item()?;
        let id_required = matches!(item.kind, MenuItemKind::Action | MenuItemKind::Submenu(_));
        self.record_id(item.id, id_required)?;
        self.push_u32(item.id)?;
        let kind_tag = match &item.kind {
            MenuItemKind::Action => KIND_ACTION,
            MenuItemKind::Submenu(_) => KIND_SUBMENU,
            MenuItemKind::Separator => KIND_SEPARATOR,
            MenuItemKind::Heading => KIND_HEADING,
        };
        let mut flags = 0_u8;
        if item.enabled {
            flags |= FLAG_ENABLED;
        }
        if item.destructive {
            flags |= FLAG_DESTRUCTIVE;
        }
        let toggle_tag = match item.toggle {
            ToggleState::None => TOGGLE_NONE,
            ToggleState::Checkbox(false) => TOGGLE_CHECK_OFF,
            ToggleState::Checkbox(true) => TOGGLE_CHECK_ON,
            ToggleState::Radio(false) => TOGGLE_RADIO_OFF,
            ToggleState::Radio(true) => TOGGLE_RADIO_ON,
        };
        self.push_bytes(&[kind_tag, flags, toggle_tag, 0])?;
        self.push_u32(item.mnemonic.map_or(0, u32::from))?;
        self.push_str(&item.label)?;
        self.push_opt_str(item.icon.as_deref())?;
        self.push_opt_str(item.accelerator.as_deref())?;
        if let MenuItemKind::Submenu(children) = &item.kind {
            if depth >= MAX_SNAPSHOT_DEPTH {
                return Err(SnapshotError::MaxDepthExceeded {
                    limit: MAX_SNAPSHOT_DEPTH,
                });
            }
            let count = u16::try_from(children.len()).map_err(|_| SnapshotError::TooManyItems {
                limit: MAX_SNAPSHOT_ITEMS,
            })?;
            self.push_u16(count)?;
            for child in children {
                self.write_item(child, depth + 1)?;
            }
        }
        Ok(())
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
    items: usize,
    ids: HashSet<u32>,
}

impl<'a> Reader<'a> {
    fn reserve_items(&mut self, count: usize) -> Result<(), SnapshotError> {
        let next = self
            .items
            .checked_add(count)
            .ok_or(SnapshotError::TooManyItems {
                limit: MAX_SNAPSHOT_ITEMS,
            })?;
        if next > MAX_SNAPSHOT_ITEMS {
            return Err(SnapshotError::TooManyItems {
                limit: MAX_SNAPSHOT_ITEMS,
            });
        }
        self.items = next;
        Ok(())
    }

    fn record_id(&mut self, id: u32, required: bool) -> Result<(), SnapshotError> {
        if id == 0 {
            if required {
                return Err(SnapshotError::InvalidItemId(id));
            }
            return Ok(());
        }
        if !self.ids.insert(id) {
            return Err(SnapshotError::DuplicateItemId(id));
        }
        Ok(())
    }

    fn take_bytes(&mut self, len: usize) -> Result<&'a [u8], SnapshotError> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or(SnapshotError::UnexpectedEof)?;
        if end > self.bytes.len() {
            return Err(SnapshotError::UnexpectedEof);
        }
        let slice = &self.bytes[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn take_u8(&mut self) -> Result<u8, SnapshotError> {
        Ok(self.take_bytes(1)?[0])
    }

    fn take_u16(&mut self) -> Result<u16, SnapshotError> {
        let raw = self.take_bytes(2)?;
        Ok(u16::from_le_bytes([raw[0], raw[1]]))
    }

    fn take_u32(&mut self) -> Result<u32, SnapshotError> {
        let raw = self.take_bytes(4)?;
        Ok(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
    }

    fn take_str(&mut self) -> Result<String, SnapshotError> {
        let len = usize::try_from(self.take_u32()?).map_err(|_| SnapshotError::UnexpectedEof)?;
        let slice = self.take_bytes(len)?;
        std::str::from_utf8(slice)
            .map(str::to_owned)
            .map_err(|_| SnapshotError::InvalidUtf8)
    }

    fn take_opt_str(&mut self) -> Result<Option<String>, SnapshotError> {
        match self.take_u8()? {
            0 => Ok(None),
            1 => self.take_str().map(Some),
            other => Err(SnapshotError::InvalidTag {
                field: "option",
                value: other,
            }),
        }
    }

    fn take_mnemonic(&mut self) -> Result<Option<char>, SnapshotError> {
        let raw = self.take_u32()?;
        if raw == 0 {
            return Ok(None);
        }
        char::from_u32(raw)
            .map(Some)
            .ok_or(SnapshotError::InvalidMnemonic(raw))
    }

    fn read_top_menu(&mut self) -> Result<TopMenuSnapshot, SnapshotError> {
        let id = self.take_u32()?;
        self.record_id(id, true)?;
        let label = self.take_str()?;
        let mnemonic = self.take_mnemonic()?;
        let item_count = usize::from(self.take_u16()?);
        self.reserve_items(item_count)?;
        let mut items = Vec::with_capacity(item_count);
        for _ in 0..item_count {
            items.push(self.read_item(1)?);
        }
        Ok(TopMenuSnapshot {
            id,
            label,
            mnemonic,
            items,
        })
    }

    fn read_item(&mut self, depth: usize) -> Result<MenuItemSnapshot, SnapshotError> {
        if depth > MAX_SNAPSHOT_DEPTH {
            return Err(SnapshotError::MaxDepthExceeded {
                limit: MAX_SNAPSHOT_DEPTH,
            });
        }
        let id = self.take_u32()?;
        let header = self.take_bytes(4)?;
        let (kind_tag, flags, toggle_tag, reserved) = (header[0], header[1], header[2], header[3]);
        if flags & !KNOWN_FLAGS != 0 {
            return Err(SnapshotError::ReservedBitsSet { field: "flags" });
        }
        if reserved != 0 {
            return Err(SnapshotError::ReservedBitsSet { field: "item" });
        }
        let toggle = decode_toggle(toggle_tag)?;
        let mnemonic = self.take_mnemonic()?;
        let label = self.take_str()?;
        let icon = self.take_opt_str()?;
        let accelerator = self.take_opt_str()?;
        let kind = self.read_kind(kind_tag, id, depth)?;
        Ok(MenuItemSnapshot {
            id,
            label,
            mnemonic,
            kind,
            enabled: flags & FLAG_ENABLED != 0,
            destructive: flags & FLAG_DESTRUCTIVE != 0,
            toggle,
            icon,
            accelerator,
        })
    }

    fn read_kind(
        &mut self,
        kind_tag: u8,
        id: u32,
        depth: usize,
    ) -> Result<MenuItemKind, SnapshotError> {
        match kind_tag {
            KIND_ACTION => {
                self.record_id(id, true)?;
                Ok(MenuItemKind::Action)
            }
            KIND_SUBMENU => {
                self.record_id(id, true)?;
                if depth >= MAX_SNAPSHOT_DEPTH {
                    return Err(SnapshotError::MaxDepthExceeded {
                        limit: MAX_SNAPSHOT_DEPTH,
                    });
                }
                let child_count = usize::from(self.take_u16()?);
                self.reserve_items(child_count)?;
                let mut children = Vec::with_capacity(child_count);
                for _ in 0..child_count {
                    children.push(self.read_item(depth + 1)?);
                }
                Ok(MenuItemKind::Submenu(children))
            }
            KIND_SEPARATOR => {
                self.record_id(id, false)?;
                Ok(MenuItemKind::Separator)
            }
            KIND_HEADING => {
                self.record_id(id, false)?;
                Ok(MenuItemKind::Heading)
            }
            other => Err(SnapshotError::InvalidTag {
                field: "kind",
                value: other,
            }),
        }
    }
}

fn decode_toggle(tag: u8) -> Result<ToggleState, SnapshotError> {
    match tag {
        TOGGLE_NONE => Ok(ToggleState::None),
        TOGGLE_CHECK_OFF => Ok(ToggleState::Checkbox(false)),
        TOGGLE_CHECK_ON => Ok(ToggleState::Checkbox(true)),
        TOGGLE_RADIO_OFF => Ok(ToggleState::Radio(false)),
        TOGGLE_RADIO_ON => Ok(ToggleState::Radio(true)),
        other => Err(SnapshotError::InvalidTag {
            field: "toggle",
            value: other,
        }),
    }
}
