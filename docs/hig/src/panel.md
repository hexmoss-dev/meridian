# The panel

The panel runs along the top of each display. It holds applets: Search,
the workspaces, the global menu, privacy indicators, the tray, the
keyboard layout, standalone status applets (Network, Bluetooth, Volume,
and Battery), the Control Center, Notification Center, and anything else
placed there. Each display has a layout of its own, in three lanes,
start, middle and end, arranged under Settings > Panel > Applets, by
dragging or from each applet's menu, so it can be arranged by keyboard
as well.

## Styles

The panel takes one of these looks, Transparent unless another is chosen:

- Full Bar: a flush bar across the full width of the display, on shell glass
  while Glass is on and in the window color of the light or dark style with a
  1 px bottom hairline while Glass is off.
- Solid: a bar in one color of its own, black to begin with, its text
  white or black by contrast. Solid is never glass.
- Floating Bar: a bar that floats clear of the display's edges.
- Floating Islands: an island for each lane.
- Attached: a bar hanging from the top edge, its top corners curving out
  into it.
- Transparent: no plate at all; its text and icons are light over what
  is dark under them and dark over what is light, and hovering or opening an
  applet lifts an adaptive glass pill behind it while Glass is on.
- App Color: over an app the color of the app's top rows under it, and
  Transparent over the wallpaper. It is offered only while it is set. The
  dock has every style but this one.

Whatever its look, a press on the panel where no applet is opens the
Control Center.

Full Bar, Floating Bar, Floating Islands and Attached use adaptive physical
shell glass while Glass is on, and the window color of the style in use while
it is off.

## Size

The panel is {{#include shell-values.txt:panel-height}} tall. A taller
panel is easier to hit with a finger; its icons and text keep their size, and
its buttons take the whole height, so a press anywhere in that height hits
them.

A floating or attached panel is {{#include shell-values.txt:panel-width}}
wide, centered. At the full width its sides line up with the edges of tiled
windows. It never cuts its applets off: narrower than they need, it widens
just enough.

## Short of room

When the applets do not fit even across the whole display, those nearest
the middle of each lane leave for a button with three dots at the lane's
inner end, whose card holds them as the panel would. Search, Notification
Center, the Control Center, the privacy indicators, and the workspaces
always stay, and so does Record while a recording runs. Nothing on the
panel becomes unreachable.

## Global menu

By default, the start lane carries the Global Menu applet beside Search and
Workspace Squares. For an app that exports a menu bar, the applet shows the
app's name in bold followed by its top-level menus in regular weight.
Moving the pointer across sibling menus while one is open switches directly
between them, and Left and Right arrow keys step across visible menus. The
panel stays non-focusable so keyboard focus remains in the app window.

When horizontal room runs low, trailing top-level menus move into an
overflow button while the bold app name remains visible. If the focused
window does not export a menu bar, the applet shows the bold app name with
window actions (New Window and Quit). On an empty desktop and while Overview is
active, the applet hides. Focused Window remains available in Settings as an
optional standalone applet.

## Status applets and the tray

Standalone status applets (Network, Bluetooth, Volume, and Battery) open compact
frosted cards directly from the panel. The Volume applet shows output devices,
per-app streams labeled with localized desktop app names, and, when input
hardware is present, a microphone volume slider, mute toggle, and Sound Input
selector. In the Tray applet, monochrome raster and pixmap icons are tinted to
match panel ink while colored status badges stay untinted so they stay readable
on light and dark panels alike. Connectivity adds no permanent top-bar icon; its
interactions live on the top-center Connectivity Shelf, in the Control Center,
and in the dock's Transfers applet.

## What is on

Keep Awake, Do Not Disturb and the on-screen keyboard sit on a pill filled
in the accent while they are on, and say so to screen readers, since an
icon tinted alone is hard to tell on glass. Something recording or sharing
the screen is always shown: by the privacy applet, or by the Control
Center's button where that applet is not placed, and over a fullscreen app
by a small chip of its own.

## Space

An empty applet, Space, keeps the others off a camera hole or a screen's
rounded corner. Its width is set in pixels or as a share of the display.
