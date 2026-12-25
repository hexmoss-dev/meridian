# Glass and depth

Glass is Meridian's shared continuous adaptive material (`Contrast::Adaptive`)
for the shell (the panel, the dock, the Control Center, Search, notifications,
system menus, the lock and login screens, the screenshot tool and its dimension
badge, Overview window title pills, close buttons, and hollow selection rings,
the window switcher, snap layouts, the performance overlay, remote stream
cards, and the color picker loupe's optical rim) and for floating controls,
docked sidebars, and overlays inside apps. Each surface blurs what lies behind
it, applies polarity-coupled optical luminance compression scaled by tier
thickness so ink stays legible across the full clarity range, lays a subtle
polarity-matched matte backing over that, draws a linear-light Schlick Fresnel
rim along every free edge, and adapts its foreground ink, icons, and inset
controls to the real backdrop luminance behind it.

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
anything behind it, and full-screen backdrops keep scheme-matched tints.
Adaptive glass surfaces use a subtle polarity-matched frosted matte backing
(`#181a1e` for dark glass, `#f5f7fa` for light glass), with denser optical
thickness on `Tier::Card` and `Tier::Menu` than on `Tier::Bar`, crossfading
in sync with foreground ink, icons, inset rims, and accents when backdrop
polarity changes.

Every free edge of glass carries a shader-drawn optical rim computed in linear
light along a 45-degree diagonal: a transmitted-light-only 0.75 logical px
orthogonal dark contour and a tier-scaled inner bevel shadow that separate
bright glass while leaving dark backdrops free of a dark halo, paired with a
chroma-tinted diagonal catchlight driven by Schlick Fresnel reflectance
(`F0 = 0.04` for crown glass `n = 1.5`) from the bevel normal with specular
luminance clamped so highlights never bloom or wash out text. Edges that meet
the edge of the display, a flare, or a fade omit the rim.

## Adaptive ink, clarity and tint

Each mapped surface carrying adaptive glass asks the compositor to gauge the
real backdrop luminance behind its active adaptive glass bounds in perceptual
space (at up to 10 Hz while changing, with zero idle GPU work once settled,
and normalized to SDR white on HDR displays). Readings pass through shared
hysteresis aligned to the perceptual ink crossover (138/255 for white ink,
166/255 for dark `#121212` ink), with threshold crossings emitted immediately
without waiting for the step delta. A surface's first reading before reveal
snaps immediately so opening never flashes; live transitions enforce a 500 ms
settle cooldown between consecutive flips and crossfade text, icons, borders,
matte fills, and GPU optical polarity together over about 350 ms. When Glass
is off, **Always Dark** keeps solid shell surfaces dark in the light style;
while Glass is on, Always Dark is disabled because shell glass adapts
automatically.

Settings exposes one clarity slider per scope: **Clarity** (default 25%) for
shell glass, and **App Clarity** (default 25%) under App Glass for app windows
and popovers. Clarity runs continuously from frosted (0%) to clear (100%),
thinning the blur, tapering the matte backing alpha, and scaling inward
crown-glass bevel curvature smoothly while keeping primary ink at 4.5:1 WCAG
AA contrast or better across the entire range. Blur steps smoothly across
three tiers: Dual Kawase when heavily frosted (above 12 physical px sigma),
half-resolution linear FP16 separable Gaussian through medium clarity
(`4 < sigma <= 14` physical px), and full-resolution linear FP16 separable
Gaussian at high clarity (`sigma <= 4` physical px), backed by a 9-tap tent
downsample prefilter that keeps thin strokes free of shimmer.

Physical inward bevel refraction bends what lies behind along free edges using
crown-glass Snell refraction (`IOR = 1.5`) across a convex squircle bevel
derived smoothly from clarity (from a subtle optical bevel at 0% clarity to
full curvature at 100%). Frosted glass uses zero RGB channel dispersion
(relying on the linear chroma-tinted Fresnel rim for colored highlights),
while clear interactive lenses (`frost == 0`) add subtle corner-modulated
dispersion (`0.05`) and keep unattenuated transmission. The bevel pulls what
lies further in across a bezel 35% of the glass's shorter side deep (4 to 28
logical px through mid clarity, opening to 40% / 34 logical px at full
clarity) and clamps inward displacement inside the center axis so thin pills
never invert. An edge that meets the edge of the display, a flare, or a fade
runs on into it and bends nothing, and neither does a region an app asks to
have blurred.

Tint with Accent (off by default, opt-in at 25% strength when enabled) mixes a
little of the accent, luminance-normalized for the active glass polarity, into
shell, compositor, and app glass fills while preserving clarity-scaled
transparency; when off, glass stays neutral. Text stays neutral while optical
rims tint directly from the backdrop's linear chroma.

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
