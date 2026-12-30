# Color

Meridian has a light and a dark style, and the person picks an accent
color. An app is drawn in both styles and in any accent; it names colors by
their part, such as the accent or the window's ground, and the style says
what they are.

## The accent

The accent marks state and the main action: a switch that is on, what is
picked, the focus ring, links, and the button that does what the window is
for. A session starts in {{#include values.txt:accent-default}}, and the
person can pick any of these, or one taken from their wallpaper:

{{#include values.txt:accents}}

It comes in four forms, worked out from the accent in either style:

{{#include values.txt:accent-forms}}

The fill is a switch that is on, progress and the focus ring. The button
is the fill darkened as far as white text on it needs to read at 4.5 to 1.
The soft tint lies behind a picked row or filter, and text and symbols in
the accent use the shade standing alone, which reads on the soft tint and
on the sidebar.

## Signal colors

Four colors carry a meaning of their own. Each has a fill, for a button or a
badge, and a shade that stands alone, for text and symbols on the window's
ground:

{{#include values.txt:signals}}

Destructive marks an action that loses something, such as deleting or
leaving; it is not for errors. Error marks what went wrong, warning what
needs attention soon, and success what was done. White text does not read
on the success and warning fills, so a destructive button is the only one
filled with a signal color.

## Surfaces

{{#include values.txt:surfaces}}

Parts are told apart by shade. Rows sit on the window's ground; the sidebar
is a shade apart from it, and raised parts are lighter. A dialog opens over
the rest as an opaque sheet in the window's ground with a shadow when surface
shadows are on. Floating chrome (toolbar capsules, floating tabs, floating window buttons,
sidebar search pills, collapsible search bars, and opt-in floating or dialog
action buttons, with tinted glass tones for suggested and destructive actions)
sits on physical crystal glass when App Glass is on ([Glass and
depth](glass.md)), while menus, popovers, tooltips, toasts, banners, and narrow
slide-over drawers sit on theme-toned frosted glass anchored to the sidebar
tone with a double-hairline rim (1 logical px dark outer outline and 1 logical
px vertical-gradient inner highlight); all fall back to solid surfaces carrying
the same double-hairline rim on floating menus and cards (`Tier::Menu` and
`Tier::Card`) when App Glass is off. Ordinary inline buttons, search fields,
dropdown triggers, and spin buttons on flat opaque pages stay flat or tinted
controls without glass. A wide sidebar, list panel, or info sidebar docks flush
full-height against the window's edge with a 1 px inner divider, using subdued
window-backed glass when App Glass is on and staying solid when App Glass is
off.
By default, these grays carry a trace of the accent's hue at 25% strength
(configurable or turned off in Settings, apart from the glass's own tint) using
perceptual Oklab toning with calibrated per-tier lightness: the window's ground,
the sidebar, raised parts, and overlays carry balanced chroma while cards stay
crisp in the light style and elevation steps stay uniform across accents in the
dark style. Turning surface tint off yields cool-neutral graphite grays, while
text and hairlines always keep their colors. An app names its surfaces by their
part and gets the tint with them.

A hairline, between groups and round an overlay, is
{{#include values.txt:line}} of the text's color.

## Quieter text

Text that matters less than what is around it, such as a row's subtitle or a
caption, is drawn in {{#include values.txt:dim}} of its color. What cannot
be used right now is drawn at {{#include values.txt:disabled}}, and does not
answer the pointer.

## Controls

A control is filled with a share of the color drawn on it, a little more
in the dark style, and the share grows under the pointer and as it is
pressed. A control set into the shell's glass is filled more lightly, for
the glass to show through; a row of a card list is not filled at all until
the pointer is over it:

{{#include values.txt:control-shades}}

The view with the keyboard's focus has a ring
{{#include values.txt:focus-ring-width}} wide inside its edge, in the
accent's fill. Selected text is drawn over
{{#include values.txt:selection-accent}} of the accent.

## Avatars

A person without a picture is shown by their initials on one of
{{#include values.txt:avatar-colors}} colors, each shading down from a
lighter to a deeper tone. The name picks the color, so the same person has
the same color in every app.
