# Glass and depth

Meridian splits glass into two materials that share blur pyramids, clarity
sliders, and opt-in accent tinting: physical refractive crystal glass and
theme-toned frosted glass.

Physical refractive crystal glass blurs what lies behind it, bends light along
free edges through crown-glass Snell bevel refraction, and draws a
gamma-encoded diagonal optical rim. It is divided into three roles:

- Adaptive physical crystal (`Contrast::AdaptiveDark` in dark mode,
  `Contrast::Adaptive` in light mode) keeps high-transmission optical contrast,
  per-surface backdrop luminance probing, and single-pass 9-tap Gaussian
  foreground legibility shadows with translucent cool-graphite tones (`#f5f6f9`
  at 94% on dark glass, `#18191c` at 88% on light glass). Light mode adds a
  subtle cool glass sheen (`#f2f4f8` at 8% to 3% across clarity) with neutral
  optical transmission; dark mode emits zero untinted solid fill paint and
  applies a soft dark-scheme contrast curve that lifts dark backdrops gently
  while keeping bright backdrops readable under dark ink. It covers
  non-transparent panels, dock plates, transparent-bar hover pills, the OSD,
  screenshot bars and the selection dimension badge, and lock and login bar
  pills (entry pill, layout switcher, corner capsule) at `frost` 2.
  Transparent plateless panels keep backdrop shade tracking without a glass
  plate. Toolkit application windows never use adaptive polarity probing.
- Scheme-anchored physical crystal (`Contrast::Dark` in dark mode,
  `Contrast::Light` in light mode) locks foreground ink with zero backdrop
  polarity probing and zero foreground ink shadows using symmetric perceptual
  soft-knee transfers. It covers compositor overlays (Alt+Tab, snap layouts,
  the performance overlay, the rotate button, Overview title pills, close
  buttons, and remote stream chips) and all floating physical crystal chrome
  in toolkit apps (`app_glass_surface(Tier::Bar)` at `frost` 3 for diffused
  blur matching docked scrolled headers so scrolled toolbars coalesce into one
  blur pyramid):
  - Standard app pages (`page_background.is_none()`, unscrolled or scrolled):
    top and bottom toolbar capsules, static title pills, floating document
    tabs, neutral floating window buttons, collapsible search bars, sidebar
    search pills, selection action pills, touch text-selection action pill
    bars, and opt-in `Button::floating()` controls anchor to the active light
    or dark style (with luminous accent-tinted and red-tinted `Contrast::Dark`
    tones for suggested and destructive buttons).
  - Custom-background pages (`Page::background(Some(color))`): anchor to
    `color`'s luminance (`Contrast::Dark` with `#f5f6f9` ink on dark stages,
    `Contrast::Light` with `#18191c` ink on light stages).
  - Dark-scrim `Lightbox` overlays (`scrim_opacity >= 0.5`) and `video_player`
    controls everywhere: lock to dark-anchored physical crystal
    (`Contrast::Dark` with `#f5f6f9` ink at `frost` 3) in both light and dark
    styles while keeping nested `menu_card` popovers locked to the active style.
- Clear optical glass and lenses (`Contrast::Clear`) transmit what lies behind
  without dark or light contrast compression or polarity probing. Interactive
  drag lenses (`frost` 0, zero blur at rest) lift knob sliders whenever master
  Glass is on, and lift switches, segmented toggle groups, and the touch text
  loupe when App Glass is on. In the compositor, the full-screen scratchpad
  (`frost` 6) and the edge-tiling snap preview (`frost` 4) use clear contrast
  over blurred backdrops, and the color picker loupe adds a specular optical
  edge rim with zero blur passes.

Theme-toned frosted glass (`Tier::Card` and `Tier::Menu`) anchors its fill to
the active light or dark style's sidebar tone (opacity 80% to 68% in light
mode, 82% to 70% in dark mode across clarity) over a calm `frost` 3 blur with
flat edges (`Contrast::None`, zero bevel refraction, zero shader rim), a
double-hairline rim (1 logical px dark outer outline and 1 logical px
vertical-gradient inner highlight), fixed scheme ink, zero backdrop probing,
and zero ink shadows.
It covers the Control Center, built-in and custom panel applet cards, App
Launcher, Search, context menus, dropdown, combo, and font-picker popovers,
tooltips, dock hover name pills, toasts, signal-tinted in-app banners,
notification banners, the power menu, shell pickers (clipboard, emoji, and
color picker card), lock and login cards and menus, on-screen keyboard popups
and preview bubbles, and narrow slide-over drawers (`Tier::Card`). On
notification banners and the power menu, interactive action pills and power
tiles mount directly over the frosted frame as physical crystal controls
(`frost` 3, `behind_window = true`), coalescing parent frame and mounted
controls into one shared blur pyramid with no double blur.

Inside apps, glass is controlled by **App Glass** under Settings > Appearance >
Glass (on by default, gated by the master Glass switch). Alongside the floating
crystal
chrome and theme-toned frosted overlays above, docked scrolled top header bands
render a flat window-matched frost (`frost` 3, opacity 68% to 52% light, 70% to
54% dark) directly behind lifted crystal toolbar pills in one shared backdrop
pyramid without double-blurring or hue seams, and wide docked sidebars, list
panels, and info sidebars use a subdued window-backed frost derived from the
sidebar surface tint (`frost` 4, opacity 86% to 78% across App Clarity) that
keeps text at 4.5:1 or better over any wallpaper or window behind it. Ordinary
inline buttons (without `Button::floating()`), search fields, dropdown
triggers, and spin buttons on flat opaque pages stay flat or tinted controls
without glass, and flat buttons or controls inside toolbar capsules, tab
strips, or search bars emit no nested glass.

Static content inside an app stays opaque: page backgrounds, cards and card
lists, form lists, drag-and-drop preview pills, and modal dialogs (action
buttons inside alerts and form dialogs opt into floating crystal glass while
the dialog sheets stay solid). A question asked on an app's behalf, such as
whether it may use the camera or share the screen, belongs to that app and
stays opaque as its dialogs are. The password asked for a system task belongs
to the shell and stays on `Tier::Dialog` glass over the dimmed desktop.

Turning off Glass in Settings reverts every shell and app surface to a solid
card of the same shape with no GPU blur passes, releases cached glass GPU
memory immediately, and skips client glass allocations. Turning off App Glass
alone keeps the shell on glass while making app floating chrome, sidebars, and
overlays solid. Enabling **Active Window Only** under App Glass (off by
default) keeps app glass on the focused window and renders unfocused windows
solid to save GPU work on slower devices. Covered desktop windows skip surface
traversal and cull their glass backdrops, borders, and shadows, while Overview
keeps live glass on every
visible window card and on its selection rings, title pills, close buttons,
workspace strip ring, and remote stream chips from the first frame, and Magic
Lamp preserves frosted desktop glass inside sidebars throughout minimize, dock
preview, and unminimize. Panes over pure wallpaper sample a cached pre-blurred
wallpaper texture (cleared immediately when Glass turns off) and switch
automatically to live dynamic blur whenever another window or icon moves
underneath.

## Tiers

A piece of glass is one of five tiers. The tier sets how far what is behind
is blurred (its frost: how many times what is behind is halved, each time
about doubling the blur's reach) and how strongly it is tinted:

{{#include values.txt:glass-tiers}}

`Tier::Bar` drives physical crystal bars and pills (subtle `#f2f4f8` cool
sheen in light mode and zero untinted solid fill in dark mode): adaptive at
`frost` 2 on shell surfaces, and fixed-polarity at `frost` 3 inside toolkit
apps (scheme-anchored on standard pages, luminance-anchored on custom-background
pages, and dark-anchored inside dark-scrim lightboxes and on video controls).
`Tier::Card` and `Tier::Menu` drive theme-toned frosted containers (`frost` 3,
sidebar-toned fill, flat edges, double-hairline rim), covering the Control
Center, panel applet cards, App Launcher, Search, pickers, notification
banners, the power menu, and all in-app menus, popovers, tooltips, and drawers.
Mounted physical crystal controls on notification banners and the power menu
share `frost` 3 with their frosted parent frame. A dialog's glass is tinted
strongly enough for body text to read over anything behind it, and full-screen
backdrops keep scheme-matched tints.

Every free edge of physical crystal glass and clear lenses carries a
shader-drawn optical rim computed in gamma-encoded SDR color along a 45-degree
diagonal: a transmitted-light-only 0.75 logical px orthogonal dark contour and
a subtle inner bevel shadow (0.036) that separate bright glass while leaving
dark backdrops and lit arcs free of a dark halo, paired with a chroma-amplified
1.2 to 1.5 logical px diagonal glint and a faint inward bleed (0.21) tinted
directly from backdrop chroma. Running the rim in gamma-encoded space keeps
faint dark-backdrop glints thin without inflating them into a uniform gray
outline. Edges that meet the edge of the display, a flare, or a fade omit the
rim, and theme-toned frosted containers (`Tier::Card` and `Tier::Menu`) use a
double-hairline rim without shader rims.

## Ink polarity, clarity and tint

Theme-toned frosted containers (`Tier::Card`, `Tier::Menu`, docked sidebars,
and scrolled headers), compositor overlays, and all floating crystal chrome in
toolkit apps lock their translucent cool-graphite glass ink (`#f5f6f9` at 94%
on dark glass, `#18191c` at 88% on light glass) with zero backdrop probing and
zero ink shadows: standard app pages follow the active light or dark style,
custom-background pages follow the background color's luminance, and dark-scrim
lightboxes plus `video_player` controls lock to dark crystal with light
`#f5f6f9` ink in both styles. Adaptive physical crystal surfaces (panels,
docks, transparent-bar hover pills, the OSD, screenshot bars, and lock and
login bar pills) and plateless transparent panels ask the compositor to gauge
real backdrop luminance in perceptual space (at up to 10 Hz while changing,
with zero idle GPU work once settled, and normalized to SDR white on HDR
displays). Readings pass through shared hysteresis (138/255 for light ink,
166/255 for dark ink), with threshold crossings emitted immediately. A
surface's first reading before reveal snaps immediately so opening never
flashes; live transitions enforce a 500 ms settle cooldown between consecutive
flips and crossfade text, icons, spinners, borders, and inset fills together
over about 350 ms. On translucent adaptive glass, text and monochrome symbolic
icons carry a single-pass 9-tap Gaussian legibility shadow (dark drop shadow
under light ink, crisp light lift under dark ink, ramping to zero
mid-crossfade and suppressed inside opaque fills or on full-color icons and
color emoji). **Always Dark** keeps shell surfaces dark in the light style,
whether Glass is on or off.

Settings exposes one clarity slider per scope: **Clarity** (default 25%) for
shell glass, and **App Clarity** (default 25%) under App Glass for app windows
and popovers. Clarity runs continuously from frosted (0%) to clear (100%),
thinning the blur, tapering fill opacity, and scaling inward crown-glass bevel
curvature smoothly while keeping primary ink at 4.5:1 WCAG AA contrast or
better across the entire range. Blur steps smoothly across three tiers: Dual
Kawase when heavily frosted (above 8 physical px sigma or at least 2.4 logical
halvings), half-resolution linear FP16 separable Gaussian through medium
clarity (`3 < sigma <= 8` physical px), and full-resolution linear FP16
separable Gaussian at high clarity (`sigma <= 3` physical px), backed by a
9-tap tent downsample prefilter that keeps thin strokes free of shimmer.

Physical inward bevel refraction bends what lies behind along free edges using
crown-glass Snell refraction (`IOR = 1.5`) across a convex squircle bevel
derived smoothly from clarity (from a subtle optical bevel at 0% clarity to
full curvature at 100%). Frosted crystal uses zero RGB channel dispersion
(relying on the chroma-amplified optical rim for colored glints), while clear
interactive lenses (`frost == 0`) add subtle corner-modulated dispersion
(`0.05`) and 20% convex interior magnification with unattenuated transmission.
The bevel pulls what lies further in across a bezel 35% of the glass's shorter
side deep (4 to 28 logical px through mid clarity, opening to 40% / 34 logical
px at full clarity) and clamps inward displacement inside the center axis so
thin pills never invert. An edge that meets the edge of the display, a flare,
or a fade runs on into it and bends nothing, and neither do theme-toned frosted
containers (`Tier::Card`, `Tier::Menu`, docked sidebars, scrolled headers) or
regions an app asks to have blurred.

Tint with Accent (off by default, opt-in at 25% strength when enabled) mixes a
little of the accent into shell, compositor, and app glass fills while
preserving clarity-scaled transparency; when off, physical crystal stays
neutral and frosted containers take the active sidebar surface tone. Text stays
neutral while optical rims tint directly from backdrop chroma.

## What is on

A chosen control set into glass is tinted with
{{#include values.txt:glass-chosen}} of the accent, so the glass still shows
through it. A tile that is on, as in the Control Center, follows the glass surface's
resolved ink polarity:
{{#include values.txt:tile-on-light}} of the accent with dark ink on light
glass, and {{#include values.txt:tile-on-dark}} with light ink on dark glass. A
round symbol lit on glass takes {{#include values.txt:lit}} of the accent, with
its accent and foreground tones matched so contrast stays at 4.5:1 or better.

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

A window's corners are {{#include values.txt:window-radius}} round. Framed
rounded windows carry an opt-out window border (on by default at 1 px with
neutral style-matched colors under Settings > Appearance > Window Borders,
omitted on fullscreen and square windows) alongside a dedicated 1 logical px
outer rim drawn by the compositor and a baked drop shadow of two blurred copies
of the window's shape so edges stay crisp on light and dark backgrounds:

{{#include values.txt:window-shadow}}
