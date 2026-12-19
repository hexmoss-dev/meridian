# Notes: editing and search

Adds creating notes, sidebar search, empty states, and five-second Undo on
delete.

<img src="images/notes-2-light.png" alt="Notes window with sidebar search and Undo toast in light style" width="49%">
<img src="images/notes-2-dark.png" alt="Notes window in dark style" width="49%">

```sh
cargo run -p meridian-toolkit-book --bin notes-2
```

## Messages and filtering

```rust,ignore
{{#include ../../../crates/meridian-toolkit-book/src/bin/notes-2.rs:message}}
```

Search matches both title and body case-insensitively:

```rust,ignore
{{#include ../../../crates/meridian-toolkit-book/src/bin/notes-2.rs:filter}}
```

## Sidebar search

`search_entry` sits above the `sidebar` list. When nothing matches, a small
label replaces the list:

```rust,ignore
{{#include ../../../crates/meridian-toolkit-book/src/bin/notes-2.rs:sidebar}}
```

To pin search at the top of a `Body::sidebar` or `Body::list` panel while items
scroll underneath it (as Settings does), pass the scrollable list alone and
attach the entry through `Body::sidebar_search(...)`:

```rust,ignore
Body::sidebar(sidebar_scroll, page).sidebar_search(
    search_entry(&self.query, "Search…", Message::Search).key("search"),
)
```

`Body::sidebar_search` wraps the entry in a toolbar-height capsule (using
`Tier::Bar` App Glass when enabled, or solid sidebar surface with a 1 px rim
when off), aligns it with the page toolbar pills, reserves top scroll clearance
inside the sidebar scroll view, and fades scrolled content at the top edge. On
narrow windows, clicking the search pill or its clear button keeps the
slide-over drawer open.

## Toolbar actions and Undo

`Body::action` puts the `+` button in the window toolbar with `<Control>n`.
`Page::action` puts the destructive Delete button on the open note's toolbar.
`DeleteCurrent` stores the removed `(index, Note)` and shows an **Undo** toast
for five seconds:

```rust,ignore
{{#include ../../../crates/meridian-toolkit-book/src/bin/notes-2.rs:update}}
```

```rust,ignore
{{#include ../../../crates/meridian-toolkit-book/src/bin/notes-2.rs:body}}
```
