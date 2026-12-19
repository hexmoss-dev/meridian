# Notes: files and preferences

This version reads and writes `notes.tsv` on a background task, shows I/O
errors in a banner, and adds a Preferences dialog.

<img src="images/notes-3-light.png" alt="Notes window with Preferences dialog in light style" width="49%">
<img src="images/notes-3-dark.png" alt="Notes window with Preferences dialog in dark style" width="49%">

```sh
cargo run -p meridian-toolkit-book --bin notes-3
```

## File storage

Reads and writes run inside `sender.spawn` off the UI thread. Writes go to a
sibling temp file before renaming into place:

```rust,ignore
{{#include ../../../crates/meridian-toolkit-book/src/bin/notes-3.rs:storage}}
```

Read or write failures stay in `self.error` and show in a warning `banner`.

## Preferences

Deriving `Keys` and implementing `Group` maps the struct to
`~/.config/<app-id>/preferences.toml`:

```rust,ignore
{{#include ../../../crates/meridian-toolkit-book/src/bin/notes-3.rs:prefs}}
```

Subscribing to `self.settings.followed()` reloads external edits. The
Preferences dialog opens from the window menu or `<Control>comma`:

```rust,ignore
{{#include ../../../crates/meridian-toolkit-book/src/bin/notes-3.rs:prefs_dialog}}
```
