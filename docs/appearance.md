# Appearance

The look is set on three pages of Settings: Appearance, Themes and Fonts.

## Light and dark

Appearance has two cards, Light and Dark. "Dark Style on a Schedule" switches
between them at the hours you set, by default dark from 20:00 to 07:00. Dark
Style is also a control in the Control Center, Super+Ctrl+T switches between the
two, and `meridian style` sets it and the rest of this page from a script, as
[command-line.md](command-line.md#the-look) tells.

**Always Dark**, under Settings > Appearance > Glass, keeps the panel, the dock,
and their menus dark in the light style, whether Glass is on or off.

## Accent color

Pick one of eight colors, teal by default, or **From Wallpaper**. From
Wallpaper takes one accent from the light style's picture and one from the dark
one's, and the accent follows the style. It keeps the picture's main hue but
takes a lightness that stands apart from the picture, with text on it readable.
Apps that only know the desktop's nine accent names are given the one nearest
the accent: violet is told as purple and amber as yellow.

## Corners

Corner size, under Settings > Appearance > Corners, rounds every corner more or
less: windows,
the sidebars, cards, menus and rows in them, and the panel, the dock and the
Control Center. Changing Corner size morphs corners smoothly on the GPU without
freezing the screen. Its five steps go from None, square everywhere, through Small,
Default and Large (the Meridian session default) to Largest, twice as round as
Default. Controls, buttons,
fields, switches, checks, slider knobs, avatars, swatches and floating pills
scale from square at None through continuous squircles up to full squircle span
at Large and Largest (reaching circular ends under Simple Corners); semantic
circles such as radio buttons, window buttons and small indicator dots stay
circular at every step. **Simple Corners** (off by default in Meridian) draws
each corner as a plain circular arc in place of the curve that eases into its
sides.

In a Meridian session, both keys live in `appearance.toml`. On another
compositor whose Settings portal does not serve `org.hexmoss.meridian.appearance`,
toolkit apps follow the active portal's light/dark style and accent color,
default to `default` corners (15 px window corners) with circular arcs
(`simple-corners = true`), and read an optional
`standalone-appearance.toml` instead of `appearance.toml` so dual-session
machines keep separate corner settings:

```toml
# ~/.config/meridian/standalone-appearance.toml
corners = "small"
simple-corners = false
```

A sandboxed app outside a Meridian session reads the file only when the
folder is shared with it, as `flatpak override --user
--filesystem=xdg-config/meridian:ro` does.

## Layout

**Density** adjusts row height, menu item height, and control padding across
apps in three steps: Compact, Default, and Comfortable (for larger touch
targets). **Submenus** chooses whether nested menus open side by side
(Cascading) or replace the current menu in place (Slide-in).

## Wallpaper

The Background grid lists the wallpapers installed for Meridian and your own;
Add Picture, or dropping image files on the grid, adds more. Installed
wallpapers are listed in XML files in `meridian/wallpapers` under the system's
data folders, such as `/usr/share/meridian/wallpapers`; other desktops' lists
are not read, and their pictures can be added like any other. With "Different in
Dark Style" on, each style has a picture of its own: the Light / Dark switch in
the group's header picks which style's choice the grid shows. Picture Position decides how a picture that does not fill the display is
placed, and Color what fills the rest (solid deep teal `#0d5c63` by default
when no picture is set). A file manager's menu of a picture can also set it as
the wallpaper.

Pictures added are copied into `~/.local/share/backgrounds`. The light and
dark pictures in use are also kept in `~/.cache/meridian/wallpapers`, scaled
down to just cover your displays, so that a change of style shows its picture
at once without decoding the original again; they are made again when the
picture or the displays change.

## Glass

Meridian divides glass into two materials that share blur, clarity, and opt-in
accent tinting:

- Physical refractive crystal glass bends light along free edges with
  crown-glass bevel refraction and a backdrop-tinted optical rim. Shell bars,
  docks, transparent-bar hover pills, the OSD, screenshot bars and selection
  badge, and lock and login bar pills use translucent cool-graphite ink
  (`#f5f6f9` on dark glass, `#18191c` on light glass) with adaptive optical
  contrast (`Contrast::Adaptive` and a subtle cool sheen in the light style,
  `Contrast::AdaptiveDark` with no untinted fill in the dark style), backdrop
  luminance probing, and soft foreground legibility shadows that crossfade over
  about 350 ms with a 500 ms settle cooldown when what lies behind crosses
  between bright and dark. Compositor overlays (Alt+Tab, snap layouts, the
  performance overlay, the rotate button, Overview pills, and remote stream
  chips) and all floating chrome in toolkit apps (toolbar capsules, tabs,
  window buttons, search bars, sidebar search pills, and opt-in floating or
  dialog action buttons, with deeper diffused `frost` 3 blur inside apps) use
  symmetric optical contrast curves with zero backdrop probing: standard app
  pages follow the active light or dark style, custom-background pages follow
  the background color's luminance, and dark-scrim lightboxes plus floating
  video controls lock to dark crystal with light ink in both styles while
  keeping nested menus matched to the active style.
- Theme-toned frosted glass uses a calm blur anchored to the active light or
  dark style with flat edges, fixed theme ink, and a double-hairline rim (1
  logical px dark outer outline and 1 logical px vertical-gradient inner
  highlight, matching floating opaque cards and menus). It
  covers the Control Center, Notification Center, panel applet cards, the app launcher, Search,
  menus, dropdowns, popovers, tooltips, dock hover labels, toasts, banners,
  notification banners, the power menu, shell pickers, lock and login cards
  and menus, the on-screen keyboard, narrow slide-over drawers, wide docked
  sidebars, and docked scrolled headers. Action buttons on notification
  banners and tiles in the power menu mount as physical crystal controls over
  their frosted frames in one shared blur.

Ordinary inline buttons, search fields, dropdown triggers, and spin buttons on
flat opaque app pages stay flat or tinted controls without glass. On Settings >
Appearance > Glass:

- Glass turns glass on or off across the shell and apps (also available in the
  Control Center). When Glass is on, knob sliders lift into a clear refractive
  optical lens while held or dragged. Turning Glass off switches every glass
  surface to an opaque card following the active style and releases cached
  glass GPU memory immediately.
- App Glass (on by default while Glass is enabled) enables physical crystal
  chrome (floating toolbar capsules, tabs, floating window buttons, sidebar
  search pills, collapsible search bars, floating video controls, and opt-in
  floating or dialog action buttons, including tinted accent and destructive
  tones), theme-toned frosted overlays (menus, popovers, tooltips, toasts,
  banners, narrow drawers, docked scrolled headers, and wide docked sidebars),
  and interactive optical drag lenses inside toolkit apps. Active Window Only
  (off by default) restricts app glass to the focused window to save GPU work
  on slower devices, and App Clarity (default 25%) sits directly under App
  Glass to tune app glass independently of shell glass.
- Clarity (default 25%) adjusts shell glass from frosted (0%) to clear (100%),
  stepping smoothly from Dual Kawase blur through half-resolution and
  full-resolution Gaussian blur while scaling fill opacity and physical inward
  crown-glass bevel refraction together.
- Tint with Accent (off by default, 25% strength when enabled) is shared
  between shell and app glass so glass stays neutral by default. The tint stays
  slight even at full strength while preserving clarity-scaled transparency;
  text stays neutral and optical rims tint from the backdrop.
- Always Dark keeps shell surfaces dark in the light style, whether Glass is on
  or off.

Under Style on the Appearance page, **Tint Surfaces with Accent** tints opaque
surfaces (windows, sidebars, cards, and menus) slightly with the accent by
default at 25% strength using perceptual Oklab toning so cards stay crisp and
elevation stays uniform across accents, and **Shadows** (soft shadows on cards,
bars, and menus) is off by default.

## Windows

Settings > Appearance > Window Controls sets which buttons titlebars show, on
which side, and whether they are colored. By default titlebars show Minimize,
Maximize, and Close on the right (`appmenu:minimize,maximize,close`); hover snap
layouts open from the maximize button, and drag edge tiling and Super+Arrows
work out of the box.

**Colored Window Buttons** (on by default) gives close, minimize, and maximize
buttons red, yellow, and green fills with subtle 1 px darkening rims and dark
symbols on active windows; unfocused windows mute the buttons to neutral gray
and restore their colors when hovered. Turning Colored Window Buttons off leaves
window buttons as neutral circles (with App Glass when floating over a page with
App Glass on, and a red highlight on Close when hovered). Dialog, info-sidebar,
and tab close buttons stay neutral in both modes.

## Window borders

Settings > Appearance > Window Borders configures borders around windows with
rounded corners (floating windows, plus tiled and maximized windows while window
gaps are on; fullscreen and square windows carry no border). Window Borders are
on by default (`enabled = true`) at 1 px with neutral style-matched colors
(`default-colors = true`) alongside a dedicated 1 logical px outer rim drawn by
the compositor so window edges stay crisp on light and dark backgrounds. Turning
default colors off unlocks solid or gradient borders for the focused window and
other windows, with widths from 1 to 4 px; turning Window Borders off removes
the border.

## Themes

The Themes page sets the icon theme, the theme of GTK 3 apps, and the cursor:
its theme, shown as tiles of each theme's pointer, hand and text cursor, and its
size. "Different in Dark Style" gives each style a cursor theme of its own.

Meridian has an icon theme of its own, called Meridian, which a Meridian
session uses until another is picked. It covers symbolic UI icons, folders and
places, file types, devices, and common desktop applications; for any icon it
does not include, apps fall back to other installed themes. Folders, places,
and lit device screens follow the session accent color and update with it,
including when the accent comes from the wallpaper. The session keeps
accent-colored copies under its runtime directory, ahead of installed themes
in the data directories apps receive, so external apps pick up the same color
when they next look icons up (some only after restart).

## Fonts

The Fonts page sets the interface, document, monospace and titlebar fonts, each
button showing its font, and hinting, antialiasing and a text scaling factor.
Until another is picked, the interface font is Manrope, with Roboto for the
characters Manrope has none of, such as polytonic Greek and mathematical
symbols. Meridian installs both, so they are there on any distribution.

## Animations

Settings > Appearance > Animations turns animations on or off, sets how fast they
play, from half as fast to twice as fast, chooses how windows minimize (Scale by
default, or Magic Lamp), and picks the desktop-wide Motion Style: Depth Peel by
default (critically damped, zero-overshoot transitions across windows,
workspaces, shell surfaces, and toolkit controls, with z-order peel stagger in
Overview and stationary inactive windows elsewhere), Magnetic Fan (lightly
underdamped buoyant springs with curved arcs and subtle mid-flight tilt that
settles flat at rest), or Stack Lift (crisp vertical detach lift and clean
set-down before lateral glides, and the chosen window diving back ahead of the
stack on Overview exit). All three styles share the center-focused Overview
layout, keep the Overview wallpaper anchored full-bleed with a subtle `1.0` to
`1.03` scale breath, and follow pointer and touch scrub gestures continuously.
Animations is also a control for the Control Center.

Meridian's animations run on a few shared springs. Menus and cards are there at
once and fade out; windows open at once and fade out when closed; dialogs fade
in growing slightly. In the default Depth Peel and Stack Lift styles, springs
settle without bouncing past their end (Magnetic Fan uses lightly underdamped
springs), and no animation holds up what you do while it plays. With animations
off, glass is still there from a card's first frame and only what is on it
fades.
