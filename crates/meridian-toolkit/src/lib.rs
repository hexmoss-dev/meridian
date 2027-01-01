//! Declarative Wayland user interface toolkit: an application describes views
//! over its state, and the runtime lays out, animates, and renders its
//! surfaces. On compositors that support the canvas protocol, surfaces render
//! through the compositor; on any other Wayland compositor, or inside a
//! sandbox, the `own-drawing` feature renders them in-process with Vulkan.
//!
//! # Choosing an entry point
//!
//! Most applications implement [`App`] and launch through [`Program`]. Desktop
//! components that manage layer surfaces, lock screens, or custom window
//! chrome implement [`surface::Component`] directly.
//!
//! | Entry point | Manages window chrome | Multiple windows | Layer and lock surfaces | Best for |
//! | --- | --- | --- | --- | --- |
//! | [`App`] + [`Program`] | Yes ([`Body`], [`Page`], menus, shortcuts, toasts) | Yes ([`App::windows`] + [`ExtraWindow`]) | No | Desktop applications |
//! | [`surface::Component`] | No (raw [`surface::Surface`] list) | Yes | Yes ([`surface::layer`], [`surface::lock_surface`]) | Panels, docks, overlays, custom shells |
//!
//! # Minimal counter
//!
//! Import [`prelude`] for everyday widgets, layout traits, and macros. Use
//! [`col!`] for vertical stacks so glob imports never collide with
//! `std::column!`.
//!
//! ```no_run
//! use meridian_toolkit::prelude::*;
//!
//! #[derive(Default)]
//! struct Counter {
//!     count: i32,
//! }
//!
//! #[derive(Clone)]
//! enum Msg {
//!     Increment,
//!     Reset,
//! }
//!
//! impl App for Counter {
//!     type Message = Msg;
//!
//!     fn update(&mut self, msg: Msg) {
//!         match msg {
//!             Msg::Increment => self.count += 1,
//!             Msg::Reset => self.count = 0,
//!         }
//!     }
//!
//!     fn body(&self, _cx: &Context) -> Body<Msg> {
//!         let content = col![
//!             label(self.count.to_string()).font(Font::TITLE),
//!             row![
//!                 button("Add One").suggested().on_press(Msg::Increment),
//!                 button("Reset").on_press(Msg::Reset),
//!             ]
//!             .spacing(8),
//!         ]
//!         .spacing(12)
//!         .align(Align::Center, Align::Center);
//!         Body::page(Page::new(content).title("Counter"))
//!     }
//! }
//!
//! fn main() {
//!     Program::new("org.example.Counter")
//!         .name("Counter")
//!         .run(|_| Counter::default());
//! }
//! ```
//!
//! # Module guide
//!
//! Everyday app modules:
//! - [`prelude`]: curated everyday widgets, layout builders, traits, and macros (`col!`, `row!`, `overlay!`, `wrap_box!`, `views!`, `about!`).
//! - [`paint`]: theme-reactive semantic color tokens.
//! - [`windowed`]: [`App`] and [`ExtraWindow`] for single- and multi-window apps.
//! - [`subscription`]: declarative [`Subscription`] streams and [`Stream`].
//! - [`files`]: XDG file open and save dialog builders ([`files::Asked`], [`files::Saving`]).
//! - [`clipboard`]: clipboard payload types ([`ClipboardImage`], [`ClipboardFiles`]) and [`Display`] clipboard helpers.
//! - [`annotate`]: shared image-space crop and annotation engine (brushes, undo/redo, live views, and pixel rasterization).
//!
//! Desktop services and utilities:
//! - [`global_shortcuts`]: global keyboard shortcuts through `org.freedesktop.portal.GlobalShortcuts`.
//! - [`notifications`]: desktop notifications with actions and inline replies.
//! - [`secrets`]: session keyring storage using redacted [`SecretBytes`].
//! - [`settings`]: live settings store and portal-backed configuration.
//! - [`tray`]: system tray icon and menu host client.
//! - [`wallpaper`]: XDG wallpaper setter.
//! - [`accelerator`]: keyboard shortcut parsing, canonicalization, and display labels.
//! - `audio` (feature `audio`): PipeWire audio calls, capture, and Opus codecs.
//! - `camera` (feature `video`): PipeWire camera portal discovery and capture.
//! - `video` (feature `video`, extended by `streaming`): media playback (`video::VideoPlayer`), HTTP(S)/HLS streaming, subtitles, MPRIS2, sleep inhibition, poster extraction, and live codecs.
//! - [`levels`] (`Levels`, `LevelsHandle`): GPU-rendered audio level bars updated in place per frame callback without rebuilding `App::body`.
//!
//! Low-level surfaces, protocols, and testing:
//! - [`surface`]: [`surface::Component`], [`surface::window`], [`surface::layer`], [`surface::lock_surface`], [`surface::WindowOptions`], [`surface::LayerOptions`], [`surface::Glass`], and [`surface::WidgetMaterial`].
//! - [`wayland`]: Wayland client handle types (`Connection`, `WlSurface`, `WlOutput`, `WlSeat`).
//! - `vulkan` (feature `own-drawing`): shared Vulkan device and format types (`SharedVulkan`, `Device`, `Format`, `vk`).
//! - [`meridian`]: desktop-specific Wayland extensions for shell components.
//! - `testing` (feature `testing`): headless `Driver` and `AppDriver` for unit and integration tests.
//!
//! # Cargo features
//!
//! | Feature | Default | Purpose |
//! | --- | --- | --- |
//! | `own-drawing` | Yes | In-process Vulkan rendering fallback on any Wayland compositor; exposes the `vulkan` module |
//! | `audio` | No | PipeWire audio capture/playback and Opus codecs (`audio` module) |
//! | `video` | No | Video player, subtitles, MPRIS2, sleep inhibition, poster frames, live codecs, and camera capture (`video` and `camera` modules) |
//! | `streaming` | No | Implies `video`; adds HTTP(S) range MP4/MKV and HLS streaming, remote subtitles, and quality switching (`MIT OR Apache-2.0`) |
//! | `symphonia` | No | Opt-in extra software audio codecs (MP3, FLAC, ALAC, Vorbis, PCM) via `MPL-2.0` `symphonia` |
//! | `testing` | No | Exposes the headless `testing` module (`Driver`, `AppDriver`) for integration tests |
//! | `verify-layout` | No | Enables extra layout geometry verification helpers |
//!
//! # Threading model
//!
//! The toolkit runs on a single UI thread driven by [`Loop`]. Widget views,
//! [`Display`], [`Sender`], [`FrameSink`], and service handles are `!Send` and
//! `!Sync`. To deliver messages back to the UI thread from background worker
//! threads, call [`Sender::remote`] to obtain a [`RemoteSender`], which is
//! `Send + Sync + Clone`.
//!
//! # Further reading
//!
//! - Localization and Fluent catalogs: `meridian-i18n`
//! - Step-by-step tutorial and guides: `docs/toolkit-book/`
//! - Design tokens and layout metrics: `docs/hig/`

mod about;
pub mod accelerator;
mod access;
pub mod annotate;
mod app;
mod app_window;
#[cfg(feature = "audio")]
pub mod audio;
mod avatar;
mod button;
#[cfg(feature = "video")]
pub mod camera;
mod carry;
pub mod clipboard;
mod code_editor;
mod controls;
mod density;
mod dialog;
mod display;
mod draw;
#[cfg(feature = "own-drawing")]
mod drawing;
mod entry;
mod error;
mod export;
pub mod files;
mod focus;
mod fonts;
pub mod global_shortcuts;
mod haptics;
#[cfg(all(feature = "testing", feature = "own-drawing"))]
#[doc(hidden)]
pub mod hig;
mod i18n;
mod image;
mod input;
mod launch;
mod layout;
mod lens;
mod levels;
mod lock;
mod menu;
pub mod meridian;
mod navigation;
pub mod notifications;
mod outputs;
pub mod paint;
mod picture;
mod portal;
mod preferences;
/// Everyday app-facing widgets, layout builders, traits, and macros for
/// `use meridian_toolkit::prelude::*;`.
///
/// Re-exports the [`column()`] builder function without the `column!` macro
/// so glob imports never collide with Rust's built-in `std::column!`. Use
/// [`col!`] for vertical stacks with the prelude, or import
/// `use meridian_toolkit::column;` explicitly.
pub mod prelude {
    pub use crate::view::column;
    pub use crate::{
        About, Alert, Align, Answer, App, Avatar, Axis, BadgeKind, Band, Banner, Body, BoxShadow,
        BusyDialog, Button, CardList, Carousel, Charge, CheckState, Choice, ClipboardFiles,
        ClipboardImage, CodeBuffer, CodeEditor, CodeEditorHandle, CodeMatch, CodePos,
        CodeSelection, CodeSpan, Column, ColumnResize, Columns, ComboRow, Context, Crumb, Cursor,
        CursorBitmap, Dialog, Drag, DragData, DragPhase, DragPreview, DropAction, DropData,
        DropEvent, DropPhase, Dropdown, EmptyState, Entry, EntryRow, ExpanderRow, ExtraWindow,
        Fellow, Fill, Finger, Font, FontFamilyInfo, FontPickerRow, FormDialog, FrameFit,
        FramePusher, FrameSink, Grid, Haptic, Icon, Image, ImeEvent, Insets, IntoView, Key,
        Keystroke, Keysym, Label, LazyGrid, LazyList, Length, LevelBar, Levels, LevelsHandle,
        Lightbox, LineEnding, ListRow, MenuItem, Modifiers, NoHighlighter, OpenTarget, Overlay,
        Page, Paint, Phase, PillAction, Pinch, PixelBufferPool, Pixels, Placed, PointerButton,
        PointerEvent, Program, ProgressRow, RelativePointerEvent, RemoteSender, Reorder,
        ReorderDrop, ReorderEvent, ReorderItem, ReorderTarget, RichDrawContext, RichPaintFn,
        RichRun, RichSegment, RichStyle, RichText, RichTextBuilder, Role, Row, Scroll,
        ScrollBounds, ScrollDelta, ScrollSource, SearchComboRow, SearchEntry, SearchOptions,
        Secret, Section, Sections, Segment, Selection, Sender, SettingsDialog, ShortcutSection,
        Side, SidebarItem, Sorted, SpinButton, SpinRow, Spring, Stack, Steps, Subscription,
        SwitchRow, SyntaxHighlighter, TabBar, TabItem, Table, TableColumn, Task, TextArea,
        TextPurpose, TextSpan, Timer, Tint, Toast, Toggle, ToolbarItem, TopMenu, Touch, Trace,
        Transform, TreeRow, View, Weight, Widget, WidgetAccess, WidgetInput, WidgetLayout,
        WidgetLook, WidgetMotion, WindowGeometry, WindowState, WrapBox, about, action_pill, alert,
        avatar, badge, balance_slider, banner, battery, busy_dialog, button, callout_box, capsule,
        card_list, carousel, centered_row, check, check_state, code_editor, col, color_chooser,
        columns, combo_row, count_badge, desktop_icon, dialog, drag_handle, dropdown, empty,
        empty_state, entry, entry_row, expander_row, find_matches, first_fitting, fitted,
        fitted_image, fitted_picture, fitted_picture_bytes, floating_circle, floating_icon_button,
        floating_surface, font_picker_row, form_dialog, frame_sink, frame_sink_contain,
        frame_sink_exact, frame_sink_with, grid, icon, icon_button, image, image_part, index_bar,
        keycaps, label, lazy_grid, lazy_list, level, level_bar, level_slider, levels, lightbox,
        list_row, list_section, log_view, marquee, memo, menu, menu_at, menu_at_touch, menu_card,
        monospace_font_families, navigation, overlay, password_entry, path, path_bar,
        path_bar_with, path_bar_with_menu, picture, picture_bytes, pill, pixel_path, plain_text,
        popover_card, progress, progress_row, radio, responsive, revealer, rich_text, row,
        row_height, scrim, scroll, search_bar, search_combo_row, search_entry, section, sections,
        settings_dialog, sidebar, sidebar_item, sidebar_title, slider, spin_button, spin_row,
        spinner, stack, submenu, suffix, swatch, switch, switch_row, symbol, system_font_families,
        tab_bar, tab_bar_items, table, text_area, themed_icon, thumbnail, tinted_image, toast,
        toggle_group, view_switcher, views, volume_slider, with_style, wrap_box,
    };
}
mod program;
mod protocol;
mod reorder;
mod rich_text;
mod rows;
mod seat;
pub mod secrets;
mod selection;
mod sender;
pub mod settings;
mod shortcuts;
pub mod subscription;
pub mod surface;
mod syncobj;
mod table;
mod tabs;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
mod text_input;
pub mod tray;
mod tree;
#[cfg(feature = "video")]
pub mod video;
mod view;
/// Vulkan handle and format types shared with GPU media producers when the
/// `own-drawing` feature is enabled.
#[cfg(feature = "own-drawing")]
pub mod vulkan {
    pub use crate::display::SharedVulkan;
    pub use meridian_vulkan::{Device, Format, vk};
}
pub mod wallpaper;
/// Wayland protocol handle types exposed at the toolkit's surface and display
/// boundary.
pub mod wayland {
    pub use wayland_client::{
        Connection,
        protocol::{wl_output::WlOutput, wl_seat::WlSeat, wl_surface::WlSurface},
    };
}
mod widgets;
mod window_buttons;
pub mod windowed;

pub use about::{About, about_dialog};
pub use access::{
    AccessHandle, AccessibleTerminal, AccessibleTextPosition, AccessibleTextRun, Role,
};
pub use app::{Context, Sender, Task, Timer};
pub use app_window::{Body, Page, TOOLBAR, ToolbarItem, WindowGeometry, toolbar_height};
pub use avatar::{Avatar, avatar};
pub use button::{Button, button, icon_button};
pub use clipboard::{ClipboardFiles, ClipboardImage};
pub use code_editor::{
    CodeBuffer, CodeEditor, CodeEditorHandle, CodeMatch, CodePos, CodeSelection, CodeSpan,
    LineEnding, NoHighlighter, SearchOptions, SyntaxHighlighter, code_editor,
};
pub use controls::{
    BadgeKind, CardList, Charge, CheckState, LevelBar, Tint, badge, balance_slider, battery,
    card_list, check, check_state, count_badge, level, level_bar, level_slider, progress, radio,
    slider, swatch, switch, symbol, volume_slider,
};
pub use density::{density, density_metrics, inline_submenus};
pub use dialog::{
    Alert, Answer, Banner, BusyDialog, Dialog, FormDialog, Lightbox, SHEET_RADIUS as DIALOG_RADIUS,
    Toast, alert, banner, busy_dialog, color_chooser, color_of, dialog, form_dialog, hex, lightbox,
    parse_hex, scrim, toast,
};
pub use display::{Display, DmabufFeedback, DmabufTranche, Error};
pub use error::ArcError;
pub use export::Exported;
pub use fonts::{
    FontFamilyInfo, FontPickerRow, font_picker_row, monospace_font_families, system_font_families,
};
pub use haptics::Haptic;
pub use image::{
    ColorEncoding, DamageRect, Dmabuf, DmabufPlane, FrameError, FramePusher, FrameSink, FrameSlot,
    Image, OwnedDmabuf, OwnedDmabufPlane, PixelBufferPool, Pixels, PngError, YuvMatrix,
};
pub use launch::LaunchError;
pub use levels::{Levels, LevelsHandle, MAX_LEVEL_BARS, levels};
pub use menu::{
    MAX_WIDTH as MENU_MAX_WIDTH, MenuItem, PADDING as MENU_PADDING, TopMenu, fitted, menu, menu_at,
    menu_at_touch, menu_card, submenu,
};
pub use meridian_canvas::{self as canvas, Transform};
pub use meridian_desktop::Icon as DesktopIcon;
pub use meridian_loop::Loop;
pub use meridian_motion::Spring;
pub use meridian_style as style;
pub use meridian_style::{Density, DensityMetrics};
pub use meridian_text::{Font, Weight};
pub use navigation::{
    Crumb, EmptyState, PillAction, action_pill, capsule, empty_state, floating_circle,
    floating_icon_button, floating_surface, index_bar, list_section, navigation, path_bar,
    path_bar_with, path_bar_with_menu, pill, view_switcher,
};
pub use picture::KeptPicture;
pub use portal::PortalError;
pub use preferences::{
    ButtonLayout, Following, Section, Sections, SettingsDialog, SidebarItem, WindowButton, section,
    sections, settings_dialog, sidebar, sidebar_item, sidebar_title,
};
pub use program::{ActionTarget, OpenTarget, Program};
pub use reorder::{Reorder, ReorderDrop, ReorderEvent, ReorderItem, ReorderTarget, drag_handle};
pub use rich_text::{
    RichDrawContext, RichPaintFn, RichRun, RichSegment, RichStyle, RichText, RichTextBuilder,
    callout_box, find_matches, plain_text, rich_text,
};
pub use rows::{
    Choice, ComboRow, Dropdown, EntryRow, ExpanderRow, ListRow, ProgressRow, SearchComboRow,
    SearchEntry, SpinButton, SpinRow, Steps, SwitchRow, TextArea, Toggle, combo_row, dropdown,
    entry_row, expander_row, list_row, log_view, popover_card, progress_row, revealer, row_height,
    search_bar, search_combo_row, search_entry, spin_button, spin_row, suffix, switch_row,
    text_area, toggle_group,
};
pub use secrets::SecretBytes;
pub use selection::Selection;
pub use sender::RemoteSender;
pub use settings::SettingsError;
pub use shortcuts::{ShortcutSection, keycaps, shortcuts_dialog};
pub use subscription::{Stream, Subscription};
pub use surface::WindowState;
pub use table::{ColumnResize, Sorted, Table, TableColumn, TreeRow, table};
pub use tabs::{TabBar, TabItem, tab_bar, tab_bar_items};
pub use view::{
    __extend_views, __into_view, __views_vec, Align, Axis, Band, BoxShadow, Cursor, CursorBitmap,
    CursorHandle, Drag, DragData, DragPhase, DragPreview, DropAction, DropData, DropEvent,
    DropPhase, Fellow, Fill, Finger, FrameFit, ImeEvent, ImeHandle, Insets, IntoView, Key,
    Keystroke, Keysym, Length, MAX_CURSOR_BITMAP_SIZE, Modifiers, Paint, Phase, Pinch, Placed,
    PointerButton, PointerEvent, RelativePointerEvent, ScrollBounds, ScrollDelta, ScrollSource,
    Secret, Segment, Side, TextPurpose, TextSpan, Touch, Trace, View, Widget, WidgetAccess,
    WidgetInput, WidgetLayout, WidgetLook, WidgetMotion, WindowControl, carousel, centered_row,
    column, columns, desktop_icon, empty, entry, first_fitting, fitted_image, fitted_picture,
    fitted_picture_bytes, frame_sink, frame_sink_contain, frame_sink_exact, frame_sink_with, grid,
    icon, image, image_part, label, lazy_grid, lazy_list, marquee, memo, overlay, password_entry,
    path, picture, picture_bytes, pixel_path, responsive, row, scroll, spinner, stack, themed_icon,
    thumbnail, tinted_image, with_style, wrap_box,
};
pub use widgets::{
    Carousel, Column, Columns, Entry, Grid, Icon, Label, LazyGrid, LazyList, Overlay, Path, Row,
    Scroll, Stack, WrapBox,
};
pub use window_buttons::window_buttons;
pub use windowed::{App, ExtraWindow};
