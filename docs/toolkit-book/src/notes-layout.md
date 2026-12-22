# Notes: sidebar and layout

`Body::sidebar` places a docked sidebar beside a scrolled page (or a
slide-over drawer on narrow windows). This chapter starts a Notes app using
that layout.

<img src="images/notes-1-light.png" alt="Notes window with sidebar and editor in light style" width="49%">
<img src="images/notes-1-dark.png" alt="Notes window in dark style" width="49%">

```sh
cargo run -p meridian-toolkit-book --bin notes-1
```

## Model and messages

Each note has a numeric ID so editing its title keeps selection and widget keys
stable:

```rust,ignore
{{#include ../../../crates/meridian-toolkit-book/src/bin/notes-1.rs:data}}
```

## Sidebar

`sidebar` takes titled sections of `sidebar_item` rows. `.key(note.id)` tracks
each row across edits and reorders:

```rust,ignore
{{#include ../../../crates/meridian-toolkit-book/src/bin/notes-1.rs:sidebar}}
```

## Editor page

`Page::scrolled` puts the title inside a `card_list` `entry_row` above a
`text_area`. `clamp(640.0, 360.0)` caps line width in wide windows, and
`.title(title)` places the note title in the floating toolbar pill:

```rust,ignore
{{#include ../../../crates/meridian-toolkit-book/src/bin/notes-1.rs:editor}}
```

## Window

`Body::sidebar(self.sidebar(), self.editor())` adds the sidebar collapse button
and narrow-window drawer:

```rust,ignore
{{#include ../../../crates/meridian-toolkit-book/src/bin/notes-1.rs:body}}
```
