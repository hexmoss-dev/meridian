# Introduction

`meridian-toolkit` is the Rust GUI library behind Meridian's panel, dock,
Settings, on-screen keyboard, and desktop apps such as Spiral, Caret, Chord,
and Blink.
Inside Meridian, the compositor draws app windows on its own canvas. Outside
Meridian or inside a sandbox, the toolkit draws them with the same Vulkan
renderer.

This book assumes Rust familiarity.

## Model

An app stores its state in a struct and implements `App`:

- `update` handles a **message** (a button press, typed text, timer tick, or
  completed async task) and mutates state.
- `body` returns the window view tree for the current state: sidebar, page,
  toolbar items, shortcuts, and overlays. Multi-window apps also implement
  `windows`.

After each `update`, the toolkit calls `body`, diffs the tree, and redraws the
changed regions. Apps keep state, never widget handles. Window frames,
docked sidebars, toolbar pills, and window menus come from the toolkit.

Shell surfaces such as panels and docks use the same model via `Component`,
whose `view` returns layer surfaces.

## Contents

Part one walks through two apps that follow the
[Human Interface Guidelines](../hig/introduction.html): a countdown timer and a
two-pane notes app with search, Undo, file storage, preferences, and tests.

Part two covers dialogs and menus, desktop portals and services, multiple
windows, tables and trees, custom drawing and media, and `surface::Component`.

## Compiled listings

Every code block is included from `crates/meridian-toolkit-book` and built with
the workspace. Run any chapter's binary directly:

```sh
cargo run -p meridian-toolkit-book --bin timer
```
