# Searching

A search field over the list keeps only the contacts that match what is
typed, by name or by number. Finding someone is a matter of typing a few
letters of their name or digits of their number.

<img src="images/search-light.png" alt="The search field holding 9876, the list showing the three contacts whose numbers hold those digits, in the light style" width="24%">
<img src="images/no-results-light.png" alt="A search that finds nobody, saying No Results, in the light style" width="24%">
<img src="images/search-dark.png" alt="The search by digits in the dark style" width="24%">
<img src="images/no-results-dark.png" alt="No Results in the dark style" width="24%">

The program is `crates/meridian-toolkit-book/src/bin/contacts-4.rs`:

```sh
cargo run -p meridian-toolkit-book --bin contacts-4
```

## What matches

```rust,ignore
{{#include ../../../crates/meridian-toolkit-book/src/bin/contacts-4.rs:matches}}
```

A name matches when it holds what is typed, whatever its case. A number
matches by its digits alone, so `9876` finds `+55 11 98765 4321`, spaces and
all. An empty search matches everyone, since every name holds the empty
text.

The state keeps the search's text in `search`, and `Message::Search` carries
each new text from the field to it.

## The field and what it finds

`list` now puts the field over the sections, and works out the contacts
found first:

```rust,ignore
{{#include ../../../crates/meridian-toolkit-book/src/bin/contacts-4.rs:search}}
```

- The contacts found keep their places in the full list, so pressing one
  still opens the right page, whatever the search leaves out around it.
- `search_entry` is a text field with a magnifier before it, a dimmed
  placeholder while it is empty, and a clear button while it holds text.
  Call `.autofocus()` when opening a search bar that should take keyboard
  focus immediately.
- With nothing found, an empty state says so and what to try instead.
- The sections are made as in the chapter before, from the contacts found
  instead of all of them. The index then holds only the letters left, and
  with a single section it is left out:

```rust,ignore
{{#include ../../../crates/meridian-toolkit-book/src/bin/contacts-4.rs:index}}
```

## Always-visible sidebar search (`Body::sidebar_search`)

When a `Body::sidebar` or `Body::list` window needs search pinned at the top of
its panel while items scroll cleanly underneath it (as Settings does), pass the
scrollable list alone to `Body::sidebar` or `Body::list` and attach the search
entry through `Body::sidebar_search(...)`:

```rust,ignore
Body::sidebar(sidebar_scroll, page).sidebar_search(
    search_entry(&self.query, "Search…", Message::Search).key("search"),
)
```

`Body::sidebar_search` wraps the entry in a lifted toolbar-height capsule (using
`Tier::Bar` App Glass when enabled, or solid sidebar surface with a 1 px rim
when off), aligns it with the page toolbar pills, reserves top scroll clearance
inside the sidebar scroll view, and adds a soft top fade with no hairline once
the sidebar scrolls past the top. On narrow windows, clicking the search pill or
its clear button keeps the slide-over drawer open.

## Next

The next chapter removes a contact at once, without asking, and offers a
way back from it for a few seconds.
