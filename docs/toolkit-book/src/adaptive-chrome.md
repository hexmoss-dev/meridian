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
  overflow item inside `⋯`.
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
