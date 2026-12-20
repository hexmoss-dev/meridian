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
backed by frosted glass when App Glass is on (or the sidebar's shade with a
1 px rim when off) and casting the bars' shadow when surface shadows are
enabled, so every control group reads as the same kind of thing. Back and
Forward share one capsule, Up has its own beside them where the page has a
parent (going up is not a step through history), a path bar or view switcher
sits on its own capsule, the page's actions share one, and the window menu has
its own. With Floating Panels on, a static page title sits on its own floating
pill so it stays legible over scrolled content; with Floating Panels off, a
static page title sits centered as plain heading text without a capsule wrapper
so it blends cleanly into the docked header band. The window's own
buttons are small circles off any capsule (Close alone by default, with
minimize and maximize optional in Settings). By default, Colored Window Buttons
is on: active windows paint red, yellow, and green circles with 1 px darkening
rims and subtle dark symbols for close, minimize, and maximize/restore,
sharpening the symbol ink on hover and deepening the fill when pressed, while
unfocused windows mute the circles to neutral gray and restore their color on
hover. Turning Colored Window Buttons off in Settings > Appearance > Windows
uses neutral circles (backed by frosted App Glass when floating over a page
with App Glass enabled, or flat on a panel's top row or inside a docked header
band).
A plain button on a capsule is a flat round icon, small; a suggested or
destructive one keeps its fill. The toolbar can hold a view switcher in its
middle, in the title's place.

As the window narrows, the toolbar gives way in a set order instead of
squeezing its pills together. The title or path in the middle keeps its
own width, or {{#include values.txt:toolbar-middle-least}} where that is
less, while anything can still leave the toolbar, and stays
{{#include values.txt:toolbar-spacing}} clear of the pills beside it. The
page's actions leave first, the last of them first, and each is then an
item of the window menu named as its button is. The window menu's button
and the window's own buttons never leave. Once nothing more can, the middle narrows past that width: a
title is cut short, a view switcher moves to a floating bottom bar
{{#include values.txt:bottom-bar-inset}} above the window's bottom so its tab
labels stay whole (showing the page's title in the top toolbar when one is
set), and a path gives way as described under
[Views and tabs](#views-and-tabs). A view switcher in the toolbar's middle
also moves to that floating bottom bar whenever the window is narrower than
{{#include values.txt:split-width}}, returning to the top toolbar once the
window is wide and has room. No pill is ever narrower than it is tall, as a
pill holding one button is.

A page that scrolls starts its content clear of the toolbar, with no header
strip or divider line while it rests at its top. With Floating Panels on (the
default), no full-width header strip or hairline appears as the page scrolls:
content flows full-bleed up behind the floating toolbar pills (including the
page title pill), with a progressive top-edge blur confined within the toolbar
height when App Glass is on (and sharp full-bleed scrolling with zero gradient
wash when App Glass is off). When Floating Panels is
turned off in Settings, scrolling brings up a full-width docked top header
band with a crisp 1 px bottom hairline: a calm window-matched frosted veil
blurring scrolled content behind it when App Glass is on (with interactive
toolbar capsules flattened to subtle borderless elevated fills so they never
double-frost), or an opaque window-surface strip when App Glass is off.
Scrolled content clips crisply with no scroll-edge fade in either mode. A
section's header can stay pinned under the toolbar while its rows are still in
sight. Each page keeps where it was scrolled to.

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
it. By default, either stands at the window's side as a solid panel
{{#include values.txt:panel-radius}} round, floating
{{#include values.txt:panel-inset}} in from the window's edges. When
Floating Panels is turned off in Settings, panels dock flush full-height
against the window edge with square inner corners and a 1 px hairline divider
along the inner edge, and scrolled pages gain a docked top header band with a
1 px bottom hairline. Wide panels stay solid neutral surfaces:

{{#include values.txt:panel-widths}}

A window narrower than {{#include values.txt:split-width}} has no room for
the panel:

- A sidebar is hidden, and a button at the start of the toolbar shows it
  over the page, as Show Sidebar in the window menu and F9 do; picking a
  page puts it away again.
- A list becomes the window's first page, and what is opened from it is
  pushed over it with a back button.

<img src="images/phone-sidebar-light.png" alt="A narrow window with its sidebar shown over the page, in the light style" width="49%">
<img src="images/phone-sidebar-dark.png" alt="A narrow window with its sidebar shown over the page, in the dark style" width="49%">

A wide, short window has room for the sidebar beside the page again, while
the info sidebar is left out:

<img src="images/turned-light.png" alt="A wide, short window with its sidebar beside the page and an alert over it, in the light style" width="49%">
<img src="images/turned-dark.png" alt="A wide, short window with its sidebar beside the page and an alert over it, in the dark style" width="49%">

In a sidebar, the area shown is filled, its icon and name in the accent.
Areas can be put in sections under short titles. The panel's top row holds
the window's buttons and the panel's own leading controls, title, and
actions, with {{#include values.txt:panel-row-sides}} at its ends; under
it, the sidebar is laid out as:

{{#include values.txt:sidebar}}

## Putting sidebars away

A sidebar comes and goes by sliding and fading, never by showing or vanishing
at once. Put away, it slides off the window's edge it stands at, as far as
it is wide and the room round it, fading out as it goes; brought back, it
slides in from that edge, fading in. Where it stood beside the page, the
page widens into its room, or narrows to give it room, as it moves. Both go
on {{#include values.txt:sidebar-slide}}.

This holds however the sidebar comes or goes: the window menu, F9 or F8, picking a page from a sidebar floating over a narrow window, or the
window being resized past the width where the sidebar stops fitting beside
the page or fits again. While a window is being resized, a sidebar already
on its way keeps sliding to its new target instead of jumping there.

A sidebar floating over the page shades the page under it, the shade fading
with it, and uses frosted App Glass when App Glass is on. While floating, the
panel is modal so clicks, tab focus, and keyboard shortcuts stay inside it
instead of reaching the page underneath. A press on the shade, or Escape, puts
the sidebar away.

## The info sidebar

Details of what the page shows, such as a file's properties or a contact's
history, go into an info sidebar at the window's other side. It stands
beside the page while the page keeps at least
{{#include values.txt:page-least}}; narrower, it floats modally over the
page from that edge with a close button at the end of its top row. F8 and
Show Details in the window menu show and hide it.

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

In narrow windows (below {{#include values.txt:split-width}}) or whenever a
toolbar view switcher runs out of room, primary navigation moves to the bottom
of the page as floating pills {{#include values.txt:bottom-bar-inset}} above
the bottom edge. Apps may use a single centered floating capsule, separate
floating pills for distinct roles, or a hybrid pairing a navigation capsule
with a detached search or action pill. Scrolled content flows full-bleed behind
the floating bottom controls with crisp scroll edges while keeping enough
bottom scroll clearance for the last item and keyboard focus to clear the bar.
Active toasts lift above it, and a selection action pill temporarily takes its
place while items are selected.

Documents open side by side are tabs along the top, each on a capsule of
its own as tall as the path's, {{#include values.txt:tabs-spacing}} apart.
A tab is as wide as its title, {{#include values.txt:tab-widths}}, and the
tabs scroll across when they do not fit. A tab's close button, or the
middle button of the pointer, closes it. The button for a new tab is on a
capsule of its own at the bar's end.

A tab is dragged along the bar to move it among the others, and onto
another window's bar to move it there. Dragged off every window of the
app, it opens in a window of its own, which follows the pointer until it
is let go of and stays there; where the compositor cannot carry a window,
the window opens as the tab is let go of. Escape puts the tab back where
it was.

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
