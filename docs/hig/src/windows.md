# Windows and pages

An app has one main window, laid out the same way in every app: a page
under a toolbar, and for an app with more than one area, a panel at the
window's side. The toolkit builds this window, so an app says what it shows
and the window decides where it goes at each width.

<img src="images/window-light.png" alt="A window with its sidebar at the start, a list of settings in the middle and an info sidebar at the end, in the light style" width="49%">
<img src="images/window-dark.png" alt="A window with its sidebar at the start, a list of settings in the middle and an info sidebar at the end, in the dark style" width="49%">

## Pages

A page is what the window shows: a list of settings, a conversation, a
document. Its toolbar holds, from start to end:

- the window's own buttons, on the side the session puts them;
- a back button, when the page was opened from another;
- the page's title, in the toolbar's middle, which says what the page is
  and never the app's name (a page that is all the app shows has no title);
- the page's actions, then the window menu.

The title stays in the middle of the toolbar while the buttons at its ends
leave it room, and is cut short where they do not.

The toolbar has no ground of its own while a page sits at its top: its
controls float over the page on capsules, {{#include values.txt:capsule}} tall,
backed by physical crystal glass when App Glass is on (or the sidebar's shade
with a 1 px rim when off) and casting the bars' shadow when surface shadows are
enabled, so every control group reads as the same kind of thing. Back and
Forward share one capsule, Up has its own beside them where the page has a
parent (going up is not a step through history), a path bar or view switcher
sits on its own capsule, the page's actions share one, and the window menu has
its own. A static page title sits on its own pill so titles match path bars and tool
capsules across apps. The window's own buttons are small circles off any capsule (Minimize,
Maximize, and Close on the right by default, configurable in Settings). By
default, Colored Window Buttons is on: active windows paint red, yellow, and
green circles with 1 px darkening rims and subtle dark symbols, sharpening the
symbol ink on hover and deepening the fill when pressed, while unfocused
windows mute the circles to neutral gray and restore their color on hover.
Turning Colored Window Buttons off in Settings > Appearance > Window Controls
switches to neutral circles (backed by physical crystal App Glass over the page
or docked scrolled header when App Glass is enabled, or flat on a panel's top
row, with a red highlight on Close when hovered).
A plain button on a capsule is a flat round icon, small; a suggested or
destructive one keeps its fill. The toolbar can hold a view switcher in its
middle, in the title's place.

As top toolbar space runs short at any window width, the toolbar sheds controls
in a fixed order so capsules stay clear of each other. Every capsule keeps
{{#include values.txt:capsule-room}} inside its ends and
{{#include values.txt:toolbar-spacing}} from neighboring capsules across all
three density tiers, stays at least as wide as {{#include values.txt:capsule}},
and clips its interior so labels or badges stay inside their pill. The title or
path in the middle keeps its natural width, or
{{#include values.txt:toolbar-middle-least}} where that is less, while actions
can still leave the toolbar:

1. Overflowable page actions leave the trailing capsule first, from last to
   first, and appear at the top of the window menu in their toolbar order.
   Menu-backed dropdowns and choice pickers convert into submenus inside the
   window menu so every choice stays reachable there.
2. Once overflowable actions have moved into the window menu, a view switcher
   in the toolbar's middle relocates to a floating bottom bar
   {{#include values.txt:bottom-bar-inset}} above the window's bottom whenever
   the remaining top space cannot hold it, revealing the page's title in the
   top toolbar when one is set. Relocation depends on available toolbar width
   at every window size: a compact switcher stays at the top on narrow windows
   when it fits, and a wide switcher moves to the bottom on wider windows when
   the toolbar is crowded.
3. If top space still runs out after overflowable actions and the view switcher
   have moved, actions backed by custom popovers and excess secondary leading
   controls relocate to the floating bottom bar as well, wrapping into stacked
   floating rows when needed.

The window's own buttons, the window menu button, the sidebar toggle, and the
back button stay in the top toolbar. A relocated control returns to the top
toolbar once the space between non-overflowable top controls exceeds what it
needs by {{#include values.txt:toolbar-relocation-hysteresis}}, preventing
back-and-forth flicker during resize and keeping returning actions from trapping
a view switcher at the bottom. Controls returning to the top toolbar materialize
in place with a brief scaled fade on the quick spring while edge-anchored
capsules stay pinned to the window edges during resizes, and the floating bottom
bar enters and leaves from the bottom edge with a short vertical slide and fade
on the swift spring; under reduced motion, both crossfade in place without
spatial travel. Pages that draw under the toolbar
read the live bottom clearance measured from the floating bottom bar so media
and custom canvases clear relocated controls. Once nothing more can leave the
top toolbar, a title ellipsizes and a path folds as described under
[Views and tabs](#views-and-tabs).

A page that scrolls starts its content clear of the toolbar, with no header
strip or divider line while it rests at its top (and toolbar pills float
directly over un-scrolled `under_toolbar` media). Once the page scrolls past
its top, a full-width docked top header band appears with a 1 px bottom
hairline: a calm window-matched frosted band blurring scrolled content behind
it when App Glass is on (with toolbar and title pills staying lifted glass
capsules over the shared backdrop blur), or an opaque window-surface strip
when App Glass is off. Scrolled content clips crisply with no scroll-edge
fade. A section's header can stay pinned under the toolbar while its rows are
still in sight. Each page keeps where it was scrolled to.

Every vertically scrollable page lets its content flow behind the floating
toolbar through `Page::scrolled` or `Page::under_toolbar()`. A plain
`Page::new` without `under_toolbar()` is reserved for fixed, non-scrolling
layouts such as empty states or single-screen forms that fit inside the window.

- Standard vertical pages use `Page::scrolled`, which applies top toolbar
  clearance, bottom bar clearance, and the docked scrolled header band
  automatically.
- Pages that manage their own scroll container (such as a `LazyList`, a
  `LazyGrid`, or a split document view) use `Page::under_toolbar()` paired
  with `Scroll::scroll_insets` so content starts clear of the toolbar and
  bottom controls while scrolling full-bleed behind them.
- Data tables use `Page::under_toolbar()` with `Table::top_clearance` so the
  sticky column header row sits directly below the floating toolbar and
  scrolled rows flow behind a single unified top band ending in one bottom
  hairline under the column headers, with no second divider between the
  toolbar and the column titles.
- Code editors use `Page::under_toolbar()` with `CodeEditor::scroll_insets`
  so line 1 starts clear of the toolbar, scrolled lines and the line-number
  gutter pass behind the frosted header band, and caret reveal and scrollbars
  stay inside the unobstructed viewport.
- A persistent top search bar or status strip directly below the toolbar uses
  `Page::pinned`.
- Custom canvases and viewports without a toolkit `Scroll` or `CodeEditor`
  use `Page::under_toolbar()` and report scroll state through
  `Page::scrolled_past_top(bool)`.

A scrollbar lies over the content along its edge and takes no room from
it. It shows while the content scrolls and while the pointer is near it,
and goes a second after both stop. It is
{{#include values.txt:scrollbar}} thick, the wider under the pointer for a
drag to take, and its thumb is {{#include values.txt:scrollbar-thumb}}
long whatever share of the content shows. A finger scrolls without one.

## The window menu

The window menu opens from the ⋯ button at the toolbar's end, before the
window's own buttons when they are on that side. It is the same in every
window of the app, with the sidebar shown or hidden. It holds the app's
own items, such as Preferences, then Keyboard Shortcuts and About, which
every app has. Programs that keep running in the background after their
window closes get a trailing Quit section after About (or a custom footer
section). A window with a sidebar has Show Sidebar
or Hide Sidebar there, and one with an info sidebar Show Details or Hide
Details: the toolbar has no buttons for them, as the window's width decides
where they stand.
Items that act on what the page shows belong on the page or the toolbar,
where they can be seen. F10 opens it wherever the focus is, its first item
ready for the arrow keys. Actions the toolbar has no room for come first
in it, in the toolbar's order, and go back to the toolbar once it has room
again.

## Areas and lists

An app with a few areas, as Settings has its pages, shows them in a
**sidebar**. An app whose content is a list of things, as conversations or
contacts, shows the list in a **list panel**, and what is open from it beside
it. On wide windows, either docks flush full-height against the window's side
with a 1 px hairline divider along its inner edge, using subdued window-backed
glass when App Glass is on and staying solid when App Glass is off:

{{#include values.txt:panel-widths}}

A docked list panel takes its proportional share of the window width within
those bounds. A docked navigation sidebar uses expansion-only content-fitted
sizing between its minimum width and its window cap (the share and bounds
above):

- On startup (first populated layout), font-scale changes, density changes, or
  structural content switches, the sidebar settles directly to its widest item
  clamped to its minimum and window cap.
- Dynamic item additions at a stationary window width keep the sidebar steady
  so the page beside it does not shift. Actively widening the window grows the
  sidebar pixel-for-pixel with the extra width up to what its items need, and
  narrowing clamps smoothly to the window cap without widening.
- Dynamic removals whose needed width drops by more than
  {{#include values.txt:sidebar-shrink-deadband}} glide the sidebar narrower on
  the swift spring (snapping immediately under reduced motion); smaller swaps
  inside that deadband leave the width steady.
- Virtualized lists (`LazyList` and `LazyGrid`) use the window cap directly,
  empty-state placeholders do not inflate or shrink the sidebar, and an active
  or non-empty `Body::sidebar_search` freezes the sidebar width while filtering.
- Sidebars with rapidly changing live values can opt into proportional sizing
  with `Body::sidebar_proportional()`.

A window narrower than {{#include values.txt:split-width}} has no room for
the panel:

- A sidebar is hidden, and a button at the start of the toolbar shows it
  over the page at a fixed floating width (capped to leave a scrim strip,
  without dynamic content fitting), as Show Sidebar in the window menu and F9
  do; picking a page puts it away again.
- A list becomes the window's first page, and what is opened from it is
  pushed over it with a back button.

<img src="images/phone-sidebar-light.png" alt="A narrow window with its sidebar shown over the page, in the light style" width="49%">
<img src="images/phone-sidebar-dark.png" alt="A narrow window with its sidebar shown over the page, in the dark style" width="49%">

A wide, short window has room for the sidebar beside the page again, while
the info sidebar is left out:

<img src="images/turned-light.png" alt="A wide, short window with its sidebar beside the page and an alert over it, in the light style" width="49%">
<img src="images/turned-dark.png" alt="A wide, short window with its sidebar beside the page and an alert over it, in the dark style" width="49%">

In a sidebar, the area shown is filled, its icon and name in the accent.
Areas can be put in sections under short titles (`sidebar_title`), which use
symmetric 14 px horizontal padding and ellipsize when constrained. A sidebar or list panel with
search pins an always-visible search pill at its top (`Body::sidebar_search`,
as in Settings), using lifted App Glass when enabled and solid sidebar surface
with a 1 px rim when off; sidebar items scroll underneath the search pill with
a soft top fade and no divider hairline once scrolled past the top. The panel's
top row holds the window's buttons and the panel's own leading controls, title,
and actions, with {{#include values.txt:panel-row-sides}} at its ends; under
it, the sidebar is laid out as:

{{#include values.txt:sidebar}}

## Putting sidebars away

A sidebar comes and goes by sliding and fading, never by showing or vanishing
at once. Put away, it slides off the window's edge it stands at, as far as it is wide,
fading out as it goes; brought back, it slides in from that edge, fading in. Where it stood beside the page, the
page widens into its room, or narrows to give it room, as it moves. Both go
on {{#include values.txt:sidebar-slide}}.

This holds however the sidebar comes or goes: the window menu, F9 or F8,
picking a page from a sidebar sliding over a narrow window, or the window being
resized across the width where the sidebar stops fitting beside the page or
fits again (while resizes within the same breakpoint settle immediately without
layout motion). While a window is being resized across that breakpoint, a
sidebar already on its way keeps sliding to its new target instead of jumping
there.

On a narrow window, a sidebar slides over the page flush to the window's edge
over a scrim that fades with it, using frosted App Glass (`Tier::Card`) when
App Glass is on and solid sidebar surface when off. While open over the page,
the drawer is modal so clicks, tab focus, and keyboard shortcuts stay inside it
and do not reach the page underneath. A press on the scrim, or Escape, puts
the drawer away.

## The info sidebar

Details of what the page shows, such as a file's properties or a contact's
history, go into an info sidebar at the window's other side. While the page
keeps at least {{#include values.txt:page-least}} measured conservatively
against the navigation sidebar's window cap, the info sidebar docks flush
full-height beside the page with a 1 px inner divider (using subdued
window-backed glass when App Glass is on); narrower, it slides modally over the
page flush to that edge over a scrim with a close button at the end of its top
row. Using the window cap keeps sidebar content changes from flipping the info
panel between docked and modal states. F8 and Show Details in the window menu
show and hide it.

## Going back

A page pushed over another has a back button at its top left. Escape and
Alt+Left go back as well. In a stack of pages pushed one over another, a
finger or the pointer dragging the page to the right takes it back too.

## Views and tabs

A page with a few views of the same content, such as a dialog of settings
with several pages, chooses among them with a view switcher: the views as
small tabs on a capsule {{#include values.txt:capsule}} tall, matching the
other toolbar pills, with the active view marked. A window or dialog
switching views this way keeps its size: it is as large as its largest
view, and a smaller one sits at the top of that room.

Whenever a toolbar view switcher runs out of room in the top toolbar at any
window width, primary navigation moves to the bottom of the page as floating
pills {{#include values.txt:bottom-bar-inset}} above the bottom edge. Apps may
use a single centered floating capsule, separate floating pills for distinct
roles, or a hybrid pairing a navigation capsule with a detached search or action
pill. Scrolled content flows full-bleed behind the floating bottom controls with
crisp scroll edges while keeping enough bottom scroll clearance for the last
item and keyboard focus to clear the bar. Active toasts lift above it, and a
selection action pill temporarily takes its place while items are selected.

Documents open side by side are tabs along the top, each on a capsule of
its own as tall as the path's, {{#include values.txt:tabs-spacing}} apart,
using physical crystal App Glass when enabled (coalesced across the tab strip
into a single backdrop blur) and solid sidebar surface with a 1 px rim when
off.
A tab is as wide as its title, {{#include values.txt:tab-widths}}, and the
tabs scroll across when they do not fit, including with vertical wheel scrolling
over the tab bar. A tab's close button, or the middle button of the pointer,
closes it. The button for a new tab is on a capsule of its own at the bar's end.

A tab is dragged flat at `1.0x` scale (with no zoom or elevation shadow) along
the bar to move it among the others, and onto another window's bar to move it
there. Dragged off every window of the app, it opens in a window of its own,
which follows the pointer until it is let go of and stays there; where the
compositor cannot carry a window, the window opens as the tab is let go of.
Escape puts the tab back where it was.

Where a page is in a hierarchy, as a folder, can be shown as a path: the
steps leading to it on a capsule, the last one the page itself. Short of
room, the path folds its middle steps into "…", a menu of them, keeping
the first step and the last two. Shorter still, a long name is cut in its
middle, to 7 characters and 28 for the last step, which says where the
page is; past that, the path shows that last step alone, its name ending
in an ellipsis where even that does not fit.
While a location is typed in the path's place, the field is on a pill
as tall as the path's, so the toolbar keeps its shape; the button that
has it typed stays on its own pill beside it.

## Closing

Dialogs, info sidebars, toasts, and tabs close with a neutral circular close
button that turns destructive red under the pointer. Main and secondary windows
use the session's window button layout and Colored Window Buttons setting.

Ctrl+W and Ctrl+Q close the main window, as its close button does.
