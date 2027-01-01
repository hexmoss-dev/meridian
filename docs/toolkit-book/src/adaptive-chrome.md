# Toolbars and adaptive sidebars

`AppWindow` sizes sidebars and sheds toolbar controls automatically at every
window width so apps describe what their chrome holds without duplicating
breakpoint or collision logic.

## Organizing toolbar items

A `Page` divides its top toolbar into three regions:

- Leading controls (`Page::leading` and `Page::up`) sit at the start of the
  toolbar beside the sidebar toggle or back button.
- The center slot (`Page::middle`, or `Page::title` and `Page::subtitle`) holds
  the page title, a `path_bar`, or a `view_switcher`.
- Trailing actions (`Page::action`) sit on a capsule at the end of the toolbar
  before the window menu (`⋯`).

When horizontal room runs out at any window width, the toolbar sheds controls
in a fixed order so neighboring capsules stay separated by 8 px across every
density tier and stay at least as wide as their height:

1. Plain `Page::action` items and menu-backed `Dropdown` pickers leave the
   trailing capsule first (from last to first) and appear at the top of the
   window menu (`⋯`) in their toolbar order. A `Dropdown` becomes a submenu
   inside `⋯`, keeping every choice reachable without leaving the menu.
2. Once overflowable actions have moved into `⋯`, a `view_switcher` in
   `Page::middle` relocates to a floating bottom bar 12 px above the window's
   bottom whenever the remaining top lane cannot hold it, revealing
   `Page::title` in the top toolbar when one is set. Because relocation follows
   available width at every window size, a compact two-tab switcher stays in
   the top toolbar on narrow windows while a wide switcher moves to the bottom
   on wider windows once the toolbar gets crowded.
3. If top space still runs out after overflowable actions and the view switcher
   have moved, actions backed by custom popovers and excess secondary leading
   controls relocate to the floating bottom bar as well, wrapping into stacked
   floating rows when needed.

Window buttons, the window menu (`⋯`), the sidebar toggle, and the back button
stay in the top toolbar. A relocated control returns to the top toolbar once
the space between non-overflowable top controls exceeds what it needs by 28 px,
preventing flicker during resize and keeping returning actions from trapping a
view switcher at the bottom. Returning top-toolbar pills materialize in place
with a scaled fade on `Spring::QUICK` while edge-anchored controls stay pinned
to the window edges during resizes, and the floating bottom bar slides and fades
from the bottom edge on `Spring::SWIFT` across resizes; both switch to an
in-place opacity crossfade under reduced motion.

A few conventions keep overflow menus and relocated controls clear:

- Build icon-only toolbar actions with `icon_button(icon, label)` (or set
  `.accessible_name(...)` on custom buttons), since that label names the
  overflow item inside `⋯`. Attach unread dots or counts directly with
  `Button::badge_dot(bool)` or `Button::badge(u32)` instead of wrapping the
  button in an `overlay!`, so toolbar styling and window-menu overflow stay
  intact.
- Prefer `dropdown(...)` (menu-backed) over custom popovers for pickers and
  sort controls so they fold cleanly into a submenu under `⋯` before anything
  relocates to the bottom.
- Set `Page::title(...)` alongside `Page::middle(view_switcher(...))` so the
  top toolbar displays the page's title whenever the switcher relocates to the
  bottom.

```rust,ignore
let sort = dropdown(
    ["Name", "Date Modified", "Size"],
    self.sort_index,
    Msg::SortBy,
)
.accessible_name("Sort Order");

let page = Page::scrolled(self.content())
    .title("Library")
    .middle(view_switcher(["Grid", "List"], self.mode_index, Msg::Mode))
    .action(sort)
    .action(icon_button("list-add-symbolic", "Add Item").on_press(Msg::AddItem));
```

## Reading live bottom clearance

`Page::scrolled` adds bottom scroll clearance automatically for
`Page::bottom_bar`, `Page::action_pill`, and any relocated toolbar controls.

Full-bleed canvases, media viewers, and custom scroll views using
`Page::under_toolbar()` manage their own insets. Inside `App::body`, read
`cx.bottom_clearance()` from `Context` to get the live logical height reserved
at the bottom of the page (including the 12 px bottom inset and any stacked
relocated pills):

```rust,ignore
fn body(&self, cx: &Context) -> Body<Msg> {
    let bottom = cx.bottom_clearance();
    let stage = overlay![
        self.canvas().expand(),
        self.playback_hud()
            .align(Align::Center, Align::End)
            .margin(Insets {
                bottom: bottom + 12.0,
                ..Insets::default()
            }),
    ];
    let page = Page::new(stage)
        .under_toolbar()
        .title("Preview")
        .middle(self.mode_switcher())
        .action(self.export_button());
    Body::page(page)
}
```

When no bottom controls are shown, `cx.bottom_clearance()` returns `0.0`.

Pages using `Page::under_toolbar()` with a custom `Scroll`, `LazyList`, or `Table` that activate `Page::action_pill` can call `Page::action_pill_clearance(cx)` to reserve the exact bottom clearance for the pill (its 60 px height, 12 px bottom margin, breathing gap, corner inset, and any larger live `cx.bottom_clearance()`) starting on the first frame:

```rust,ignore
let bottom = if self.selecting {
    Page::action_pill_clearance(cx)
} else {
    cx.bottom_clearance()
};
let list = scroll(Axis::Down, self.lazy_rows())
    .scroll_insets(toolbar_height(cx.style().corner_scale), bottom)
    .expand();
```

Outside `App::body` (or when adding an explicit curved-display safe area in logical pixels), call `Page::action_pill_clearance_for(bottom_safe_area)`.

## Scrolling pages under the toolbar

Every vertically scrollable page belongs in `Page::scrolled` or
`Page::under_toolbar()` so content flows behind the floating toolbar pills and
activates the docked frosted header band once scrolled past the top. Plain
`Page::new` without `under_toolbar()` is for fixed, non-scrolling views that
sit statically below the toolbar.

Compute the active top toolbar height from the window style with
`toolbar_height(cx.style().corner_scale)` and pair it with
`cx.bottom_clearance()` for bottom controls.

### Standard vertical page (`Page::scrolled`)

Use `Page::scrolled` when the page owns one vertical body. It adds top toolbar
clearance, bottom clearance for `Page::bottom_bar`, `Page::action_pill`, and
relocated controls, and the docked scrolled header band automatically:

```rust,ignore
let page = Page::scrolled(self.sections())
    .title("Library")
    .pinned(self.filter_bar());
```

Attach `Page::pinned(...)` for a persistent search bar or banner that stays
visible directly beneath the toolbar while content starts and clips below it.

### Own `Scroll` container (`Page::under_toolbar()` + `Scroll::scroll_insets`)

When a page manages its own `scroll(Axis::Down, ...)` (for example a
virtualized `lazy_list`, `lazy_grid`, or split content column), mount it inside
`Page::under_toolbar()` and pass toolbar and bottom clearance into
`Scroll::scroll_insets`:

```rust,ignore
let top = toolbar_height(cx.style().corner_scale);
let bottom = cx.bottom_clearance();
let list = scroll(Axis::Down, self.lazy_rows())
    .scroll_insets(top, bottom)
    .expand();
let page = Page::new(list).title("Files").under_toolbar();
```

`Page::under_toolbar()` watches nested vertical `Scroll` views and mounts the
frosted scrolled header band automatically once the offset crosses `0.5` px.

### Tables with sticky headers (`Table::top_clearance`)

A `Table` scrolling under a floating toolbar overlays its sticky column header
row at `y = clearance` via `Table::top_clearance`, offsetting row 0 to
`clearance + header_height`. Once scrolled past the top, `AppWindow` suppresses
the separate toolbar hairline at `y = clearance` and renders one unified
frosted backdrop covering `0 .. clearance + header_height` with a single
1 px bottom hairline beneath the column headers:

```rust,ignore
let top = toolbar_height(cx.style().corner_scale);
let view = table(columns, self.rows.len(), |row, col| self.cell(row, col))
    .top_clearance(top)
    .scroll_insets(0.0, cx.bottom_clearance())
    .expand();
let page = Page::new(view).title("Processes").under_toolbar();
```

### Code editors (`CodeEditor::scroll_insets`)

A `CodeEditor` on a `Page::under_toolbar()` page takes toolbar and bottom
clearance through `CodeEditor::scroll_insets`. Line 1 starts at `y = top` when
unscrolled, lines and the line-number gutter scroll behind the floating
toolbar, pointer hit-testing, caret reveal, and overlay scrollbars respect both
insets, and `Page::under_toolbar()` mounts the scrolled header band
automatically once `scroll_y > 0.5`:

```rust,ignore
let top = toolbar_height(cx.style().corner_scale);
let editor = code_editor(&self.editor)
    .scroll_insets(top, cx.bottom_clearance())
    .expand();
let page = Page::new(editor).title("main.rs").under_toolbar();
```

### Custom viewports (`Page::scrolled_past_top`)

Custom-rendered viewports without a toolkit `Scroll` or `CodeEditor` (such as a
terminal grid or custom canvas) use `Page::under_toolbar()` and drive the
scrolled header band explicitly through `Page::scrolled_past_top(bool)`:

```rust,ignore
let page = Page::new(self.custom_viewport().expand())
    .title("Console")
    .under_toolbar()
    .scrolled_past_top(self.scroll_y > 0.5);
```

## Sizing navigation sidebars and list panels

`Body::sidebar` and `Body::list` target different panel shapes on wide windows
(`>= 600 px`):

- `Body::sidebar` fits its content between its minimum width (200 px by
  default) and its window cap (25% of the window width, capped at 280 px, or
  the custom range from `Body::sidebar_width`).
- `Body::list` takes a proportional 30% share of the window width (280 px to
  360 px by default), because master-detail lists such as conversations or
  records fill available horizontal space with previews and timestamps.

`Body::sidebar` uses expansion-only content-fitted sizing so labels stay
readable without causing layout jitter during normal use:

- Startup and environment changes: on the first populated layout, font-scale
  changes, density changes, or structural key changes on the sidebar body, the
  sidebar settles directly to its widest item clamped to `min..window_cap`.
- Dynamic additions: inserting a longer row while the window width is
  stationary leaves the sidebar width unchanged so the page beside it stays
  put. Actively dragging the window wider grows the sidebar 1:1 with the extra
  width up to the needed width, and narrowing clamps smoothly down to the
  window cap without widening.
- Dynamic removals: removing rows whose needed width drops by more than 16 px
  glides the sidebar narrower on `Spring::SWIFT` (snapping immediately under
  reduced motion). Smaller drops inside that 16 px deadband keep the width
  steady so icon-to-spinner swaps do not wiggle the divider.

Several structural guards are built in:

- Virtualized containers (`LazyList` and `LazyGrid`) fall back to the window
  cap so scrolling long lists does not change sidebar width as rows recycle.
- `empty_state` placeholders are excluded from width measurement so loading
  screens or empty search states do not inflate or shrink the sidebar.
- `Body::sidebar_search` freezes the sidebar width while the search field holds
  focus or contains text, unfreezing once search is cleared and unfocused.

Sidebars that display live telemetry or rapidly changing numeric strings can
opt into proportional sizing with `Body::sidebar_proportional()`:

```rust,ignore
// Navigation sidebar: content-fitted by default, with search pinned at top.
// Use SidebarItem::new(...).badge(count) or .suffix(view) when rows need trailing indicators.
let nav = Body::sidebar(
    sidebar([(sidebar_title("Library"), self.section_rows())]),
    self.active_page(),
)
.sidebar_search(search_entry(&self.query, "Filter", Msg::QueryChanged));

// Live status sidebar: stays at its proportional window cap.
let monitor = Body::sidebar(self.live_metrics_sidebar(), self.detail_page())
    .sidebar_proportional();
```

Below 600 px, a `Body::sidebar` opens as a modal slide-over drawer at a fixed
floating width (leaving a scrim strip beside the drawer) without dynamic
content fitting. When an app also attaches `Body::info`, docking of the info
sidebar is evaluated conservatively against the navigation sidebar's window cap
(keeping at least 400 px for the page) so sidebar content changes do not flip
the info sidebar between docked and modal states.
