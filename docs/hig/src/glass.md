# Glass and depth

Glass is Meridian's shared material for the shell (the panel, the dock, the
Control Center, Search, notifications, system menus, the lock and login
screens, the screenshot tool and its dimension badge, Overview window title
pills, close buttons, and hollow selection rings, and the color picker loupe's
optical rim) and for floating controls, docked sidebars, and overlays inside
apps. It blurs what is behind it, lays a thin tint over that and draws an
optical rim along every free edge.

Inside apps, glass is controlled by **App Glass** under Appearance (on by
default, gated by the master Glass switch). When enabled, App Glass puts
frosted glass behind floating controls, overlays, docked chrome, and standalone
controls: menus, dropdown popovers, tooltips, floating top and bottom toolbar
capsules, floating document tabs, floating window control circles, selection
action pills, touch text-selection action bars, search bars, always-visible
sidebar search pills, toasts, floating banners, narrow slide-over drawers
(`Tier::Card`), the docked top header band once a page scrolls, wide docked
sidebars, list panels, and info sidebars (using subdued window-backed glass on
all windows by default, or on the focused window alone when Active Window Only
is enabled), and standalone buttons, search fields, dropdowns, and spin buttons. Suggested and destructive buttons use luminous
accent-tinted and red-tinted glass tones that keep white text at 4.5:1 or
better in both light and dark styles (including action buttons inside alerts
and dialogs, while the dialog sheets stay solid). Flat buttons and controls
placed inside toolbar capsules, tab strips, or search bars stay flat without
nested glass. In the dark style, floating app glass uses a lifted neutral
dark-graphite translucent fill so pills and menus stand visibly lighter than
the dark page canvas without tinting warm surfaces blue; docked scrolled header
bands derive their translucent frost directly from the calibrated window ground
behind lifted glass toolbar pills so scrolled content glows softly underneath
without double-blurring or hue seams; wide docked sidebars use a subdued
window-backed frost derived from the sidebar surface tint (`frost` 4, opacity
86% to 78% across clarity) that keeps text at 4.5:1 or better over any
wallpaper or window behind it. While actively pressed or dragged, sliders,
switches, segmented toggle groups, tab indicators and the touch text loupe lift
into a clear refractive optical lens with zero blur cost at rest.

Static content inside an app stays opaque: page backgrounds, cards and card
lists, form lists, drag-and-drop preview pills, and modal dialogs. A question
asked on an app's behalf, such as whether it may use the camera or share the
screen, belongs to that app and stays opaque as its dialogs are. The password
asked for a system task belongs to the shell and stays on glass over the dimmed
desktop.

Turning off Glass in Settings reverts every shell and app surface to a solid
card of the same shape with no GPU blur passes, immediately releases cached
glass GPU memory, and skips client glass allocations. Turning off App Glass
alone keeps the shell on glass while making app floating chrome and overlays
solid. Enabling **Active Window Only** under App Glass (off by default) keeps
app glass on the focused window and renders unfocused windows solid to save GPU
work on slower devices. Covered desktop windows cull their glass backdrops,
borders, and shadows, while Overview keeps live glass on every visible window
card and on its selection rings, title pills, close buttons, workspace strip
ring, and remote stream chips from the first frame, and Magic Lamp preserves
frosted desktop glass inside sidebars throughout minimize, dock preview, and
unminimize. Panes over pure wallpaper sample a cached pre-blurred wallpaper
texture (cleared immediately when Glass turns off) and switch automatically to
live dynamic blur whenever another window or icon moves underneath.

## Tiers

A piece of glass is one of five tiers. The tier sets how far what is behind
is blurred (its frost: how many times what is behind is halved, each time
about doubling the blur's reach) and how strongly it is tinted:

{{#include values.txt:glass-tiers}}

A dialog's glass is tinted strongly enough for body text to read over
anything behind it. The others stay clear, as their words are short and sit
on controls of their own.

Every free edge of glass carries an optical rim drawn by the glass shader: a
delicate outer grazing edge scaled to the brightness behind it, and a thin
directional specular highlight brightest along the top edge with a softer
bounce opposite. Edges that meet the edge of the display, a flare or a fade
omit the rim.

## Clarity, refraction and tint

Settings tunes shell glass and app glass independently: Clarity (default 50%)
and Refraction (default 50%) apply to the shell, while App Clarity (default
25%) and App Refraction (default 50%) under App Glass apply to app windows and
popovers. Bend Outward and Tint with Accent apply to both. Clarity, from
frosted (0%) through 50% to crystal clear (100%), thins the blur and lets more
of what lies behind through. From frosted through the 50% default,
primary text stays at 4.5:1 or better even over pure white or pure black on
dark and light glass alike (and dimmed secondary text stays at 4.5:1 or better
when frosted). Pushing clarity past 50% opens the upper half smoothly into a
light full-resolution Gaussian blur with minimal tint fill and wider optical
transmission so shapes, widgets, and bright colors shine clearly through the
glass.

Refraction bends what is behind along the edges of glass, each color bent
a little apart from the others, and intensifies the directional top-left and
bottom-right specular crystal catchlights along curved edges. By default the
edge shows what lies further in across a band a quarter of the glass's shorter
side deep (from 4 to 20 logical pixels through 50% refraction), widening
smoothly past 50% up to 32% of the shorter side (28 logical pixels max) with
deeper optical magnification and sharper prism dispersion at full refraction.
With Bend Outward the edge compresses what lies just outside into a band a
quarter of the shorter side deep (4 to 18 logical pixels through 50%, widening
to 30% / 24 logical pixels max at full refraction), reaching 1.8x to 2.25x the
band's depth past the edge. At no refraction, glass is seen straight through
with a quiet hairline edge. An edge that meets the edge of the display, a
flare or a fade runs on into it and bends nothing, and neither does a region
an app asks to have blurred.

Tint with Accent (off by default, opt-in at 50% strength when enabled) lays a
little of the accent over the glass's tint, slight even at full strength; when
off, shell and app glass stay neutral. Over dark glass the accent
is darkened, and over light glass lightened, as far as the glass keeps what is
behind it, so text reads on tinted glass as it does on plain glass. Rims and
text stay neutral.

## What is on

A chosen control set into glass is tinted with
{{#include values.txt:glass-chosen}} of the accent, so the glass still shows
through it. A tile that is on, as in the Control Center, is tinted with
{{#include values.txt:tile-on-light}} of the accent in the light style and
{{#include values.txt:tile-on-dark}} in the dark one. A round symbol lit on
glass takes {{#include values.txt:lit}} of the accent, enough to read over
any backdrop.

## Shadows

Meridian casts only shadows that fall straight down, blurred, in black. Surface
shadows are off by default and can be enabled in Settings. When enabled in an
app, overlays and what floats over a page cast them: a dialog casts the
dialogs' shadow; a menu, a popover, a tooltip, a toast, a sidebar search pill,
or a floating pill or bar over a page casts the bars' shadow; and a narrow
slide-over drawer over a page casts the cards' shadow. A wide docked sidebar,
list panel, or info sidebar sits flush against the window edge separated from
the page by a 1 px hairline divider without a drop shadow. The shell's glass
casts the rest:

{{#include values.txt:shadows}}

A window's corners are {{#include values.txt:window-radius}} round. Its
shadow is two blurred copies of its shape, grown and blurred by these, with a
sharp line one pixel wide round it that keeps its edge clear on a light
background:

{{#include values.txt:window-shadow}}
