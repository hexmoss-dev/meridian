# Glass and depth

Glass is Meridian's shared continuous adaptive material (`Contrast::Adaptive`)
for the shell (the panel, the dock, the Control Center, Search, notifications,
system menus, the lock and login screens, the screenshot tool and its dimension
badge, Overview window title pills, close buttons, and hollow selection rings,
and the color picker loupe's optical rim) and for floating controls, docked
sidebars, and overlays inside apps. It blurs what is behind it without binary
dark or light luminance clamping, lays a thin whisper fill over that, draws a
backdrop-tinted optical rim along every free edge, and adapts each surface's
foreground ink, icons, and inset controls to the real backdrop luminance behind
it.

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
and dialogs, while the dialog sheets stay solid). Flat buttons and controls placed inside toolbar capsules, tab strips, or search
bars stay flat without nested glass. Floating app glass (menus, popovers,
toolbar capsules, floating tabs, floating window buttons, toasts, tooltips,
banners, and narrow drawers) shares continuous adaptive glass, gauging the
backdrop behind the surface's floating glass bounds and switching between dark
`#121212` ink over bright backdrops and white ink over dark backdrops. Docked
scrolled header bands derive their flat translucent frost directly from the
calibrated window ground behind lifted glass toolbar pills so scrolled content
glows softly underneath without double-blurring or hue seams; wide docked
sidebars use a subdued window-backed frost derived from the sidebar surface
tint (`frost` 4, opacity 86% to 78% across clarity) that keeps text at 4.5:1 or
better over any wallpaper or window behind it. While actively pressed or
dragged, knob sliders lift into a clear refractive optical lens whenever master
Glass is on, and switches, segmented toggle groups, tab indicators, and the
touch text loupe lift when App Glass is on, all with zero blur cost at rest.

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
anything behind it, and full-screen backdrops keep scheme-matched tints. All
adaptive glass surfaces (bars, docks, pills, cards, menus, tooltips, and
floating app chrome) share one polarity-invariant neutral whisper fill so
sliding light or dark windows behind them never shift the plate while
foreground ink, icons, inset rims, and accents crossfade smoothly.

Every free edge of glass carries a shader-drawn optical rim lit along a
45-degree diagonal: a transmitted-light-only 0.75 logical px orthogonal dark
contour and a subtle transmitted-only inner bevel shadow that separate bright
glass cleanly while leaving dark backdrops free of a dark halo, paired with a
linear chroma-amplified diagonal glint (a 1.2 to 1.5 logical px core with a
faint inward bleed) that carries the color of what lies behind it. Edges that
meet the edge of the display, a flare, or a fade omit the rim.

## Adaptive ink, clarity, refraction and tint

Each mapped surface carrying adaptive glass asks the compositor to gauge the
real backdrop luminance behind its active adaptive glass bounds (at up to 10 Hz
while changing, with zero idle GPU work once settled, and normalized to SDR
white on HDR displays). Readings pass through shared hysteresis: bright
backdrops select dark `#121212` ink, dark backdrops select white ink, and the
middle band holds the prior polarity while the glass plate fill stays steady.
A surface's first reading snaps immediately so opening never flashes;
live transitions enforce a 500 ms settle cooldown between consecutive flips and
crossfade text, symbolic icons, spinners, and inset fills together over about
350 ms. When Glass is off, **Always Dark** keeps solid shell surfaces dark in
the light style; while Glass is on, Always Dark is disabled because shell glass
adapts automatically.

Settings tunes shell glass and app glass independently: Clarity (default 25%)
and Refraction (default 25%) apply to the shell, while App Clarity (default
25%) and App Refraction (default 25%) under App Glass apply to app windows and
popovers. Bend Outward and Tint with Accent apply to both. Clarity runs
continuously from frosted (0%) to clear (100%), thinning the blur and tapering
the whisper fill alpha without dark or light luminance clamping. Blur steps
smoothly across three tiers: Dual Kawase when heavily frosted (above 12
physical px sigma), half-resolution linear FP16 separable Gaussian through
medium clarity (`4 < sigma <= 14` physical px), and full-resolution linear FP16
separable Gaussian at high clarity (`sigma <= 4` physical px), backed by a
9-tap tent downsample prefilter that keeps thin strokes free of shimmer.

Refraction bends what is behind along the edges of glass using crown-glass
Snell refraction (`IOR = 1.5`) across a convex squircle bevel with slab
thickness scaled by `refraction^0.55`, and intensifies the 45-degree diagonal
specular glint along curved edges. Frosted glass uses zero RGB channel
dispersion (relying on the linear chroma-amplified rim for colored highlights),
while clear interactive lenses add subtle corner-modulated dispersion (`0.05`).
By default the edge pulls what lies further in across a bezel 35% of the
glass's shorter side deep (from 4 to 28 logical pixels through 50% refraction),
widening smoothly past 50% up to 40% of the shorter side (34 logical pixels
max) and clamping inward displacement inside the center axis so thin pills
never invert. With Bend Outward the edge compresses what lies just outside into
a bezel 33% of the shorter side deep (4 to 24 logical pixels through 50%,
widening to 38% / 30 logical pixels max at full refraction), with slab
thickness from 1.8x to 2.25x the bezel depth. At no refraction, glass is seen
straight through with a quiet optical edge. An edge that meets the edge of the
display, a flare or a fade runs on into it and bends nothing, and neither does
a region an app asks to have blurred.

Tint with Accent (off by default, opt-in at 25% strength when enabled) mixes a
little of the accent into shell, compositor, and app glass fills while
preserving clarity-scaled transparency; when off, glass stays neutral. Text
stays neutral while optical rims tint directly from the backdrop's linear
chroma.

## What is on

A chosen control set into glass is tinted with
{{#include values.txt:glass-chosen}} of the accent, so the glass still shows
through it. A tile that is on, as in the Control Center, adapts to the glass
surface's active backdrop polarity: {{#include values.txt:tile-on-light}} of
the accent when dark ink is active over bright backdrops, and
{{#include values.txt:tile-on-dark}} when white ink is active over dark
backdrops. A round symbol lit on glass takes {{#include values.txt:lit}} of the
accent, with its accent and foreground tones matched to the surface's active
ink polarity so contrast stays at 4.5:1 or better over any backdrop.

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
