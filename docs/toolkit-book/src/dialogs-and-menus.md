# Dialogs, menus, and banners

Part I used a toast for reversible actions. When an action cannot be undone, needs structured input, or blocks the window while work finishes, the toolkit provides modal sheets, context menus, and inline banners.

The complete program for this chapter is `crates/meridian-toolkit-book/src/bin/guide-dialogs.rs`:

```sh
cargo run -p meridian-toolkit-book --bin guide-dialogs
```

## Alerts, forms, and busy sheets

An app keeps its active modal in state and attaches the rendered sheet to its page with `Page::dialog`. Each dialog brings a backdrop scrim, Escape handling, and narrow-window bottom-sheet adaptation automatically.

```rust,ignore
{{#include ../../../crates/meridian-toolkit-book/src/bin/guide-dialogs.rs:dialogs}}
```

- `alert` asks a focused question. Use `Answer::Plain` for canceling, `Answer::Suggested` for the primary choice, and `Answer::Destructive` for actions that lose data. Pressing Escape triggers the first plain answer unless overridden with `Alert::escape`.
- `form_dialog` wraps form rows with Cancel and Confirm buttons. Passing `Option<Message>` to `confirm` disables the confirm button automatically while input is invalid. `EntryRow::subtitle` adds context below a field, and `ComboRow`, `SearchComboRow`, `SpinRow`, and `TextArea` also provide `.error(...)` for inline validation feedback.
- `busy_dialog` shows a spinner and status text that stays open until the task ends. Clicking the scrim does not dismiss it; add `.cancel(...)` only when the operation can stop safely.

## Settings dialogs

Apps with more than a few preferences can show a tabbed `SettingsDialog` with `settings_dialog`. Tab switching works without state in your app unless you attach `.shown(...)`, and `.search(...)` filters across every section's title, description, and row labels.

```rust,ignore
{{#include ../../../crates/meridian-toolkit-book/src/bin/guide-dialogs.rs:settings}}
```

Because `SettingsDialog` implements `Widget`, you can attach `.key(...)` or `.whole_window()` directly on it.

Compact main windows (such as mini players or fixed-height utilities) can open the same `SettingsDialog` in a transient secondary window from `App::windows` with `SettingsDialog::into_extra_window`:

```rust,ignore
fn windows(&self) -> Vec<ExtraWindow<Msg>> {
    if !self.prefs_open {
        return Vec::new();
    }
    vec![
        settings_dialog("Preferences", Msg::ClosePrefs)
            .page("General", [self.general_section()])
            .page("Audio", [self.audio_section()])
            .into_extra_window("preferences"),
    ]
}
```

`into_extra_window` parents the window to the main window, sizes it from `.width(...)` and `.max_height(...)`, omits the built-in window menu (`⋯`), routes window close and Escape through the dialog's `close` message (preserving subpage-back and clear-search Escape precedence), and returns an `ExtraWindow` so you can chain `.modal(true)` or `.size(...)` when needed. When your settings content depends on the secondary window's `Context`, call `SettingsDialog::into_body` inside `ExtraWindow::new`.

## Menus and context menus

`menu` builds a menu card from sections of `MenuItem` values. Attach a menu to any widget with `.context_menu(...)`, which opens on secondary click, touch long-press, or `Shift+F10` / `Menu` while focused. The closure runs only when the menu opens, keeping `body` cheap.

```rust,ignore
{{#include ../../../crates/meridian-toolkit-book/src/bin/guide-dialogs.rs:menus}}
```

- `MenuItem::shortcut` renders a dimmed accelerator hint at the trailing end of the item (such as `"<Control>r"`). Wire the actual shortcut on `Body::shortcut` or `Body::shortcut_in`.
- `MenuItem::radio` renders an exclusive radio selection indicator (`Role::MenuItemRadio`), `MenuItem::mnemonic` sets a menu access key, and `MenuItem::icon` adds a leading symbolic icon.
- `MenuItem::map` translates a reusable sub-component's menu items into the parent's message type, including any nested submenus and icon strips.

### Menu bars and the global menu

Attach top-level menus to a window with `Body::menu_bar`, passing `TopMenu` values (`TopMenu::new(label, sections)` with optional `.mnemonic(char)`):

```rust,ignore
Body::page(page)
    .app_menu_preferences(
        MenuItem::new("Preferences", Msg::OpenPreferences).shortcut("<Control>comma"),
    )
    .menu_bar([
        TopMenu::new("File", [[
            MenuItem::new("Save", Msg::Save)
                .shortcut("<Control>s")
                .mnemonic('S'),
        ]])
        .mnemonic('F'),
        TopMenu::new("View", [[
            MenuItem::new("Compact", Msg::Density(Density::Compact))
                .radio(self.density == Density::Compact),
            MenuItem::new("Regular", Msg::Density(Density::Regular))
                .radio(self.density == Density::Regular),
        ]])
        .mnemonic('V'),
    ])
```

When `Body::menu_bar` is set, `AppWindow` synthesizes the leading App menu automatically in standard order: `About <App>`, `Preferences` (when `Body::app_menu_preferences` is attached), `Keyboard Shortcuts`, any extra items from `Body::app_menu_section`, and `Quit`.

When the display showing the window hosts the panel's Global Menu applet, the toolkit exports the menu bar over `meridian_app_menu_v1`, routes activations back into `App::update` while suppressing them during open modal sheets, and delegates unhandled `F10` and `Alt+<mnemonic>` keys to the panel. When no global menu host is active on that display, or when the app runs standalone under another compositor, `Body::menu_bar` collapses into submenus inside the window's toolbar menu (`⋯`) without shifting toolbar layout. Apps that use `Body::menu` or `Page::menu` without `Body::menu_bar` keep their existing `⋯` menu unchanged.

## Banners

A banner stays pinned above page content with `Page::pinned` while a condition holds, such as an offline state or a sync warning.

```rust,ignore
{{#include ../../../crates/meridian-toolkit-book/src/bin/guide-dialogs.rs:banner}}
```

The default tone uses the accent color; call `.success()`, `.warning()`, or `.error()` to pick a status tint. Add `.action(...)` for one recovery button and `.on_dismiss(...)` for a close button when the banner is optional.
