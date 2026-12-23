# Icons

Meridian has two kinds of icon. A symbolic icon is a drawing in one color,
the color of the text beside it: it sits on a button, in a row, in a menu, or
in the panel, and changes color with the text when the style or state
changes. A full-color icon stands for a thing of its own, such as an app, a
folder, a file, or a device, in the dock, among the apps, and in the file
manager.

An icon on a control is symbolic. An icon for something the person opens,
keeps, or plugs in is in color wherever that thing is shown as itself, in a
list of files as much as among the apps.

<img src="images/icons-light.png" alt="Meridian places, file types, devices, and app icons in the light style" width="49%">
<img src="images/icons-dark.png" alt="Meridian places, file types, devices, and app icons in the dark style" width="49%">

## Symbolic icons

A symbolic icon is drawn on a grid of
{{#include icon-values.txt:symbolic-grid}}, in strokes
{{#include icon-values.txt:symbolic-stroke}} wide with round ends and round
joins; a dot or another small part is filled, and rounded shapes use the
continuous corners windows have. From
{{#include icon-values.txt:symbolic-large-grid}} on the layout, the same
drawing stands on a grid of that side with its strokes the same width in that
grid's units, so a larger icon keeps finer strokes: a 32 px icon has 2 px
lines instead of 3. The drawing keeps
{{#include icon-values.txt:symbolic-margin}} clear of the grid's edges and
keeps separate parts at least one unit apart so they stay distinct at small
sizes. Every symbolic icon carries the same visual weight: a shape that looks
small is drawn larger on the grid, never with thicker strokes.

<img src="images/icons-symbolic-light.png" alt="Symbolic controls, level indicators, and corner cross off-states in the light style" width="49%">
<img src="images/icons-symbolic-dark.png" alt="Symbolic controls, level indicators, and corner cross off-states in the dark style" width="49%">

A drawing reads as what it stands for and as nothing else. Two dots over a
curve read as a face, whatever they were drawn for, and a line rising into an
open ring reads as the power button.

A state that is turned off, muted, or disabled, such as a muted microphone or
disabled Wi-Fi, keeps the base silhouette unbroken at full ink with a crisp
cross badge in the lower-right corner. Keeping the silhouette intact lets a
disabled control stay recognizable and avoids breaking 16 px icons into small
disconnected shards. Where a status icon distinguishes an offline state from
a disabled one, the offline variant dims the base silhouette to 30% ink while
keeping the corner cross badge at full strength.

An icon that shows a level, such as Wi-Fi strength, a battery's charge, or
volume, is one drawing at every level: the segments the level does not reach
are drawn at 30% ink, so the icon keeps its outline and nothing jumps as the
level changes.

## Full-color icons

Full-color icons are drawn on a grid of
{{#include icon-values.txt:colour-grid}} with a 4-unit safe margin around the
edges, keeping every path (including clipped highlights and outer contour
strokes) inside coordinates 4 to 60 so nothing clips against the canvas, with
the optical shape guides centered inside that box (reaching coordinates 5 to
59 on the wide guide). Rounded shapes use continuous
superellipse corners (`|x|^3 + |y|^3 = 1`) matching Meridian's window and
control curves. SVGs contain pure vector paths and gradients only: no
circular `<rect rx>` corners, no `<text>`, no `<filter>` primitives, and no
CSS `var(--)` custom properties.

### Sculpted satin finish

Every full-color icon uses one finish under a single overhead light source:

- Body fill: soft vertical or diagonal gradients in OKLCH tones of one hue,
  plus a seven-stop graphite ramp for hardware. Full-color icons step chroma
  in tiers across the same eight named hues (keeping slate restrained across
  every tier): hardware stays neutral graphite and file-type sheets stay calm
  tinted vellum; places, folders, lit device screens, and live accent
  recoloring use a mid-rich satin ramp (lightness 0.34 to 0.92) that stays
  balanced in dense file grids; app icons and fixed-hue file-type marks and
  folds use a richer satin ramp (lightness 0.33 to 0.94 with higher chroma on
  chromatic accents) so apps stay distinct over wallpapers and tinted glass
  and file categories scan at a glance. No primary body fill is pure white or
  near black, so one drawing holds its edge on light, dark, and glass
  surfaces.
- Top inner bevel: a clipped, contour-following highlight stroke along the
  top edge with round joins.
- Contour stroke: a faint bottom-weighted outer outline with round joins that
  keeps pale silhouettes clear on light backgrounds and dark silhouettes
  separated on dark backgrounds.

Icons sit clean on their surface without an external floor grounding shadow,
relying on the top inner bevel and contour stroke for separation on light,
dark, and glass backgrounds. Internal cast shadows between overlapping parts of
an icon remain part of its geometry.

### Optical shape guides

A drawing fills the guide for its shape around the middle of the 64 × 64
grid:

- a square, {{#include icon-values.txt:guide-square}}
- a round shape, {{#include icon-values.txt:guide-circle}}
- an upright shape, such as a page or a phone,
  {{#include icon-values.txt:guide-portrait}}
- a wide shape, such as a folder or a laptop,
  {{#include icon-values.txt:guide-landscape}}

A square is drawn narrower than a wide shape because it covers more of its
bounding box. Fitting each silhouette to its nearest guide keeps icons of
different shapes at equal optical weight side by side.

<img src="images/icons-guides-light.png" alt="The four optical shape guides on the 64 by 64 grid in the light style" width="49%">
<img src="images/icons-guides-dark.png" alt="The four optical shape guides on the 64 by 64 grid in the dark style" width="49%">

### Small sizes

Full-color icons are drawn again for two smaller sizes because the 64-unit
drawing loses clarity when shrunk that far:

- At {{#include icon-values.txt:middle-size}}, the drawing simplifies to a
  two-plane vertical gradient with a subtle top bevel. Folder emblems and
  file-type marks sit on whole pixels so edges stay sharp.
- At {{#include icon-values.txt:small-size}}, a folder or place uses its
  symbolic outline in the session accent, a device uses its symbolic outline
  in mid gray, and a file shows a small page in its type's hue with the mark
  on whole pixels.

The large drawing is shown from {{#include icon-values.txt:colour-from}} up.
Sizes follow layout pixels regardless of display scale: `@2` and `@3`
fixed-size mirrors ensure that a 16 px or 24 px icon on a 2× or 3× display
uses the layout-size drawing scaled cleanly instead of switching to the
64-unit art.

## Places, file types, and devices

### Folders and live accent recoloring

Folders, file-manager places, and lit device screens follow the session
accent color and update live whenever the accent or wallpaper tint changes.
Their SVG gradient stops carry `.accent*-stop` classes so both Meridian's GPU
renderer and the session's runtime icon copies for external apps recolor them
without redrawing from source.

A folder's emblem is drawn as closed filled contours recessed into the front
pocket in two passes: a faint pale catch-light shifted downward along the
bottom ridge beneath an ink-to-deep vertical gradient. Cuts inside a solid
shape are {{#include icon-values.txt:emblem-cut}} wide and line-like parts are
{{#include icon-values.txt:emblem-line}} wide with round ends. Closed folders
center the emblem at `(32, 37)`; open folders (`folder-*-open`) reveal a pale
paper sheet inside the pocket and shift the emblem down to `(32, 40.5)`.

An emblem fills a guide for its shape around that center, scaled down from
the four icon guides:

- a square, {{#include icon-values.txt:emblem-square}}
- a round shape, {{#include icon-values.txt:emblem-circle}}
- an upright shape, {{#include icon-values.txt:emblem-portrait}}
- a wide shape, {{#include icon-values.txt:emblem-landscape}}

### File types

A file type is a calm tinted vellum sheet fitted to the upright guide
({{#include icon-values.txt:guide-portrait}}), paired with a richer satin fold
and vector mark in the hue of its category (such as documents, audio, video,
images, code, or archives) so categories remain scannable without turning
dense file lists loud. The top-right corner folds forward with filleted
dog-ear curves and a soft curl shadow beneath it. A single vector mark sits
centered below the fold at `(32, 37.5)`, sized to
{{#include icon-values.txt:mark-scale}} times an emblem's span, with no text
labels. Where a place and a file type share a meaning (such as pictures,
music, video, code, or archives), both use the same picture across sizes so
icons stay recognizable between sidebars, lists, and grids.

### Devices

Devices are drawn as orthographic front elevations in the seven-stop graphite
ramp so hardware reads neutrally beside colored folders and app icons. The
session accent appears only on lit displays and screens, and status lights
use green or pink. Small mechanical details such as drive slots, buttons, and
indicator lights follow the same 2-unit gap and 3-unit stroke grammar as
emblems.

## App icons

An app's icon is a free sculpted silhouette in the same sculpted satin finish
and eight named OKLCH hues as the rest of the theme, using the richer app tone
ramp so icons stay vivid over wallpapers and tinted glass while folders stay
a step quieter. Each drawing fits the four optical shape guides without a
uniform background tile. A tile or plate is used only when the app's own
object is naturally a screen, card, or badge.

Each Meridian app installs its full-color icon under its reverse-DNS app ID
into the `hicolor` theme from its own repository, alongside a `-symbolic`
icon for monochrome contexts. The Meridian icon theme also ships free
sculpted silhouettes under `scalable/apps` for desktop utilities and common
applications so the dock and app launcher stay visually cohesive across
installed software.
