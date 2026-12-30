# Sizes and layout

Sizes on these pages are logical pixels. A display's scale turns them into
the screen's own pixels, so a button is as large to the finger on a phone at
scale 2.5 as it is to the pointer on a desktop at scale 1.

## Narrow and wide

A window narrower than {{#include values.txt:split-width}} is laid out as a
phone: one page at a time, a list's page pushed over the list, and a sidebar
opening as a fixed-width modal drawer over the page. From that width on, the
list or the sidebar stands beside the page as a docked panel at the window's
side:

{{#include values.txt:panel-widths}}

A list panel takes its proportional share of the window width within its bounds.
A navigation sidebar fits its content between its minimum width and its window
cap (the share and bounds above) using expansion-only sizing: it settles on
startup and environment changes, stays steady on dynamic additions while the
window width is stationary, grows 1:1 with user widening, and springs back on
dynamic removals that drop needed width past
{{#include values.txt:sidebar-shrink-deadband}}. Sidebars with live telemetry
can opt into proportional sizing.

A page keeps at least {{#include values.txt:page-least}} beside an info
sidebar at the window's other end, checked conservatively against the sidebar's
window cap; narrower, the info sidebar slides modally over the page flush to
that edge.

## A page's column

On a wide window, a page's content does not stretch across it: sections of
settings, a form or a contact's details stand in a column that grows to
{{#include values.txt:content-most}} at most, in the middle of the page,
{{#include values.txt:page-sides}} in from its sides. On a narrow window the
column takes the whole width, less
{{#include values.txt:narrow-page-sides}} at each side.

Sections stand {{#include values.txt:section-spacing}} apart, with the same
room at the page's top and bottom; what is inside a section, its title, its
description and its list, stands {{#include values.txt:in-section-spacing}}
apart. A section's title is always over what it holds.

## Forms

A page of settings is a form, and it is laid out the same way at every width,
so that a page looks the same however wide its window is. Each row's title
is at its start, its description under the title, and its control at the
row's end. A switch, a menu or a button takes the width it needs. A
control that stretches, a slider or a field, is
{{#include values.txt:control-width}} wide on every page, so sliders and
fields line up from row to row and from page to page; what belongs to it,
as a mute button before a volume, stands before it. Pictures, buttons and
cards in a section line up with the rows' titles. Pictures with varied
aspect ratios keep their natural proportions inside a maximum width and
height, reading PNG, JPEG (including EXIF orientation),
WebP, and GIF dimensions directly from the header before decoding finishes.

Only where a window is too narrow for a slider or a field beside its title
do the sliders and fields of the whole page go under their titles, each
{{#include values.txt:stacked-gap}} under it and as wide as the row.
Switches and menus stay at their rows' ends.

## Roundness

How round a part is follows from how large it is and what it holds:

{{#include values.txt:radii}}

Corners are continuous: the curve eases smoothly into the straight sides
instead of meeting them as a quarter circle does, bending over
{{#include values.txt:corner-span}} the radius along each side, which cuts
about as deep as a round corner of that radius. Where the corners would
bend past half the shorter side, all four shrink together. Controls,
buttons, fields, switches, checks, slider knobs, tooltips, toasts, banners,
avatars, swatches, and floating pills and popovers all use continuous squircle
corners scaled by the configured corner size, capping at full squircle span
while keeping eased transitions (Simple Corners reaches circular ends at
Largest). Only semantic circles (radios, a window's own buttons, and small
indicator dots) stay circular at every corner size. A group holding rounded
parts keeps its corners concentric with them so the gap between the two
edges stays even: a toggle group round its toggles, a capsule round its
buttons, a switch track round its thumb.

## The toolbar

The toolbar over a page is {{#include values.txt:toolbar}} tall at the default
corner size, growing and shrinking with the configured corner inset and density
tier so its pills align with the side panel at every corner size. Its pills are
{{#include values.txt:capsule}} tall at default density,
{{#include values.txt:toolbar-sides}} in from the window's edges at the default
corner size, and {{#include values.txt:toolbar-spacing}} apart. Both
{{#include values.txt:toolbar-spacing}} between pills and
{{#include values.txt:capsule-room}} inside a capsule around and between its
small buttons stay fixed across all three density tiers, so a button lit under
the pointer stays clear of a chosen one beside it and adjacent capsules stay
separated. Every toolbar pill stays at least as wide as its height and clips its
interior. When horizontal room runs out at any window width, overflowable
actions move into the window menu first, followed by fit-driven bottom
relocation of view switchers and any remaining non-menu popovers or excess
secondary leading controls, requiring
{{#include values.txt:toolbar-relocation-hysteresis}} of extra space before a
relocated control returns to the top.

## Touch

Buttons come in three heights:

{{#include values.txt:buttons}}

Regular buttons are the default. Large ones are a dialog's answers and a
page's main action, and small ones are for toolbars and capsules, where they
sit beside the window's own buttons. Rows are at least
{{#include values.txt:row}} tall under a pointer.

Row height, menu item height, and control padding follow the static **Density**
setting in the Layout section on Settings > Appearance (`Compact`, `Default`, or
`Comfortable`), so targets can be made larger for touch screens without
shifting layout when switching between touch and pointer input.
