# The floating look

At the top of a page, an app's window has no top or bottom bar across its
content. The content fills its pane from edge to edge, and the controls sit on
separate raised pieces that float over it: a capsule of actions at the top,
tabs on a pill or a search field at the bottom, a back button in a corner.

## A page

The toolbar is {{#include values.txt:toolbar}} tall, with no ground of its own
while a page sits at its top (or over un-scrolled `under_toolbar` media): its
controls and the page title float over the page on capsules backed by physical
crystal App Glass when enabled (or the sidebar's shade with a hairline border
when App Glass is off; floating menus and cards use the shared double-hairline
rim in both glass and solid modes). Once a page scrolls past its top, a full-width docked
top header band with a 1 px bottom hairline frames the toolbar behind those
lifted pills (frosted when App Glass is on, opaque window ground when App Glass
is off).
Every capsule on the toolbar keeps the same single-line height
({{#include values.txt:capsule}}). A page's subtitle sits inline after the
title with a dim separator on that single line. The page's actions sit at its
end as plain round icons on a capsule, the window menu on the next, and a
pushed page has its back button at its start. Bottom controls (relocated view
switchers or toolbar capsules, page bottom bars, and selection action pills)
float without a bottom panel, and scrolled content flows full-bleed behind them
with crisp scroll edges and no fade while keeping bottom scroll clearance for
the final item and keyboard focus; pages drawing under the toolbar read the
live measured bottom clearance from the floating bar.

A page the person went to from another one, a pushed page, has a back button
at its top left. Where the page is about one thing, such as a contact, a
capsule in the middle of the top shows what it is about: an avatar and a name.
Circular on-screen controls over full-bleed media or camera views use
`floating_circle` or `floating_icon_button` so they share the same bar-tier App
Glass, shadow setting, and solid fallback with a 1 px hairline rim while
staying circular at every corner size.

## The bottom of the screen

The bottom holds what the thumb presses most. A page with several views shows
them as tabs on a floating pill there. A list shows its search field there,
with the main action, such as writing a new message, beside it. A
conversation's composer floats at the bottom too: an attach button, the
message field, and a separate send button at the end of the row; only flat
field-level controls such as reveal or clear sit inside a text field.

## Turned and wide

When a phone is turned on its side, a list and the page opened from it stand
side by side, the title takes one line, and each pane keeps its own bottom
controls at its own bottom.

In a window on a desktop, a wide sidebar, list panel, or info sidebar docks
flush full-height against the window's side with a 1 px inner divider (using
subdued window-backed glass when App Glass is on and staying solid when off),
with the window's own buttons as small circles in its top row when placed on
that side. A navigation sidebar fits its items between its minimum width and
window cap, while a list panel takes its proportional share of the window. A
sidebar with search pins an always-visible search pill at its top, and sidebar
items scroll underneath it with a soft top fade. The page opened from it keeps
a readable width in the middle of the room that is left. [Sizes and
layout](layout.md) gives the widths.

## Corners

Floating pieces keep clear of the window's corners. In a window on a desktop,
what floats in a corner, such as a back button, a sidebar search pill, or the
window's own buttons, stands {{#include values.txt:corner-room}} from the
window's {{#include values.txt:window-radius}} corners, while a docked sidebar
or narrow slide-over drawer meets the window's outer edge flush.
