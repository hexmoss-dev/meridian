# The floating look

An app's window has no bars across it. The content fills the window from edge
to edge, and the controls sit on separate raised pieces that float over it:
a capsule of actions at the top, tabs on a pill or a search field at the
bottom, a back button in a corner.

## A page

The toolbar is {{#include values.txt:toolbar}} tall, with no ground of its own:
its controls float over the page on capsules backed by frosted App Glass when
enabled (or the sidebar's shade when App Glass is off). With Floating Panels on
(the default), the page title sits in its own floating pill and scrolled
content runs full-bleed up behind the floating toolbar pills with a progressive
toolbar-height top-edge blur when App Glass is on (no opaque gradient wash,
header band, or hairline); turning Floating Panels off switches to docked
sidebars, a plain centered heading title, and a full-width top header band with
a 1 px bottom hairline once a page scrolls.
Every capsule on the toolbar keeps the same single-line height
({{#include values.txt:capsule}}). A page's subtitle sits inline after the
title with a dim separator on that single line. The page's actions sit at its
end as plain round icons on a capsule, the window menu on the next, and a
pushed page has its back button at its start. Scrolled content flows full-bleed
behind floating bottom controls with crisp scroll edges and no fade while
keeping bottom scroll clearance for the final item and keyboard focus.

A page the person went to from another one, a pushed page, has a back button
at its top left. Where the page is about one thing, such as a contact, a
capsule in the middle of the top shows what it is about: an avatar and a name.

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

In a window on a desktop, a list or a sidebar is a panel at the window's
side: inset from the window's edges, as round as the window, with the
window's own buttons as small circles in its top row. The page opened from it
keeps a readable width in the middle of the room that is left. [Sizes and
layout](layout.md) gives the widths.

## Corners

Floating pieces keep clear of the window's corners. In a window on a desktop,
what floats in a corner, such as a back button or the window's own buttons,
stands {{#include values.txt:corner-room}} from it, and the side panel, inset
{{#include values.txt:panel-inset}} from the window's edges, is
{{#include values.txt:panel-radius}} round to match a window's
{{#include values.txt:window-radius}} corners.
