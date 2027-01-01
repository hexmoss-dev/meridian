# The panel and the dock

Everything on the panel and in the dock is an applet: added, removed, moved and
set up on the Panel and Dock pages of Settings. Repeatable applets, such as
Space or System Monitor, can be placed more than once, each with settings of
its own.

## The panel

### Styles

Settings > Panel has these looks; Transparent is the one a panel starts with:

- Full Bar sits flush along the top screen edge, edge to edge, using adaptive
  physical shell glass when Glass is enabled and following the light or dark
  style when Glass is off.
- Solid is one color, black to begin with, picked with the color button
  shown while Solid is chosen; its text is white or black, whichever reads.
  It is the one style that never takes glass.
- Floating Islands leaves the bar clear, each lane of applets on an
  island of its own.
- Floating Bar rounds the whole bar and floats it clear of the edges.
- Attached hangs the bar from the top edge, its upper corners curving out
  into the edge.
- Transparent has no bar: the applets sit on whatever is under them,
  their text and icons light over what is dark and dark over what is light.
  Over something about as light as it is dark they stay as they were, with a
  500 ms settle cooldown so they do not flicker. While Glass is enabled,
  hovering or opening an applet lifts an adaptive glass pill behind it.
- App Color fills the bar with the color along the top of the window
  right under it, so that the app's header runs on up to the top of the
  display, its text white or near black by that color. Over the desktop,
  the apps or the overview it is Transparent. Settings shows it only while
  it is set.

Floating Islands, Floating Bar and Attached take a width, from 30% to 100% of
the display, centered. At 100% their sides line up with the edges of tiled
windows. Full Bar, the floating styles and Attached follow the glass setting;
when Glass is enabled, their glass plates use adaptive physical crystal glass
so text and icons crossfade smoothly to stay readable over passing bright or
dark windows.

### Laying it out

Settings > Panel > Applets shows the panel's three lanes, left, center and
right, each a list with drag handles. Add Applet opens the list of what can be
placed; each placed applet's menu opens its settings, where it has any, and
moves it. Each display can have a layout of its own: pick the display at the top
of the subpage. A display with no layout of its own takes the one shared by all.
Clock format options (date, weekday, seconds, and a shortcut to Date & Time)
live under Settings > Panel > Clock.

Reset to Defaults, on Settings > Panel > Applets, puts the default applets back
in their default order, for the display shown, after asking. Applets' own
settings stay.

### Applets for the panel

| Applet | What it shows | Settings |
| --- | --- | --- |
| Search | The magnifier that opens Search | |
| Workspace Squares | Rounded squares for each workspace, expanding the active one into a bar; click or scroll to switch, middle-click for the overview (default) | |
| Workspace Bars | A bar for each workspace; click or scroll to switch, middle-click for the overview | |
| Workspace Dots | A dot for each workspace | |
| Workspaces | The shown workspace's apps, with dots for the others | |
| Global Menu | The focused app's name and top-level menus, with overflow and fallback window actions; hides while Overview is active (default) | |
| Focused Window | The focused window's icon and name | Icon on or off; the title, the app's name or nothing |
| Notification Center | The time and Do Not Disturb indicator; opens notifications (one per display) | |
| Privacy Indicators | What records, films or shares the screen | |
| Tray | Apps' status icons; monochrome raster and pixmap icons tint to match panel ink while colored status badges stay untinted | |
| Keyboard Layout | The layout in use, to switch | |
| Network | Wi-Fi, wired, mobile, and Airplane Mode status (plus VPN and Tailscale status icons on the bar); opens Wi-Fi, wired, and mobile controls while VPN and Tailscale controls stay in Control Center; shown when network hardware is present | |
| Bluetooth | Bluetooth power and paired devices; shown while an adapter is present | |
| Volume | Output volume, scroll-wheel adjustment, middle-click mute, output devices, microphone volume, mute, and Sound Input selector (when input hardware exists), and per-app streams with localized app names; shown when audio output hardware is present | |
| Battery | Charge level, optional percentage, and remaining time card; shown on devices with a battery | |
| Control Center | Quick settings grid, sliders, and session actions; one per display | |
| System Monitor | Processor, memory, graphics, video memory, temperature and network | As numbers or graphs, with or without labels, which readings show |
| Now Playing | The song playing, with its cover and moving bars | The bars, colors from the cover, shown while nothing plays |
| Record | Starts and stops a screen recording | |
| Clipboard | Opens the clipboard history when enabled in Settings > Privacy & Security | |
| Keep Awake | Keeps the screen from blanking | |
| On-Screen Keyboard | Brings the on-screen keyboard up and sends it down, shown while it is running | |
| Do Not Disturb | Holds notifications back | |
| Space | Nothing: room kept empty, to keep applets off a camera's hole or a rounded corner | Width, in pixels or percent of the display |

System Monitor's card has more, with graphs, and Now Playing's card has the
controls for the player. Applets that are programs, your own or from a source
you add, are listed too once enabled; see [writing applets](applets.md).

## The dock

### Where it goes

The dock goes along the bottom, the left or the right edge. Settings > Dock >
Layout sets it apart for a display wider than tall and for one taller than wide,
so a tablet can keep it along a side held upright and at the bottom once turned.
Along a side its icons run down the display, their names and menus open beside
it, and it fits between the panel and the bottom.

### Styles

The dock takes the panel's styles but App Color, set on its own, with its own
color for Solid. Floating Islands is the dock's default. Full Bar and Solid run
along the whole edge; the floating styles and Attached can too, with Along the
Whole Edge under Settings > Dock > Layout, and otherwise are as long as what is
on them, in the middle of the edge. Along the whole edge, the floating styles
end as far in from the display's ends, and from the panel, as tiled windows do.
When Glass is enabled, the dock's glass plate (Full Bar, Floating Bar, Floating
Islands, and Attached) uses adaptive high-transmission physical crystal glass
so wallpapers and passing windows stay luminous underneath while running-app
indicator dots and separators crossfade smoothly to match what lies behind
them. Hovering a dock icon shows its name on a theme-toned frosted pill
anchored to the active light or dark style.

### When it shows

Settings > Dock sets Auto-Hide to one of three modes:

- Off (`always`): shown, and windows keep clear of it.
- Smart (`dodge`): hidden while the window in use, or another tiled window beside it, covers it.
- Always (`autohide`): hidden until the pointer reaches its edge.

It never shows over an app in fullscreen. While the apps are open it always
shows, beside their card.

The same page sets the icon size, whether the dock shows only the apps with
windows on the workspace shown, whether minimized windows keep drawing in their
pictures, and magnification: off by default, icons grow under the pointer when
it is on (1.75 times unless set otherwise). Downloads and custom dock folders
are managed under Settings > Dock > Folders.

### Applets for the dock

Out of the box the dock holds Show Apps, Apps, a separator, Minimized Windows,
another separator, Now Playing, another separator, Transfers, Folders, Drives and Trash.

Settings > Dock > Applets lists the dock's applets in three parts, Start, Center
and End, as the panel's lanes are, with the same menu to move one to another
part. A dock along its whole edge (Settings > Dock > Layout) puts the start's
applets at its start, the end's at its end and the center's in the middle, so
the apps can sit at one end and Show Apps at the other; a shorter dock runs the
three together.

| Applet | What it shows |
| --- | --- |
| Show Apps | Opens the apps on Search's card; its icon can be changed in its settings |
| Apps | The pinned apps, then the running ones; its settings toggle Show Running Apps and opt-in Show Force Quit for running apps' menus |
| Separator | A line between applets; place as many as you like |
| Space | Room kept empty, its width in pixels or percent of the display |
| Minimized Windows | A live picture of each minimized window |
| Transfers | File copies, moves, archives, and active Connectivity (`meridian-connect`) file and folder transfers while they run |
| Folders | Downloads and folders of your choice, each opening to what is newest in it |
| Drives | The drives plugged in, ejected from their menu |
| Trash | What was thrown away, to open or empty; files dropped on it go there |
| System Monitor | Its readings in place of an icon |
| Now Playing | The song playing, as a pill |

A separator is not drawn at either end of the dock, next to another one, or
next to an applet that shows nothing.

Inside Apps, drag icons to reorder pinned apps, drag an app from the apps
onto the dock to pin it, and drag a pinned app off the dock to unpin it.
Right-click an icon for its menu. Applets themselves are moved only in
Settings.

Without Minimized Windows placed, a window minimizes into its app's icon. Its
settings decide whether an app that cannot open another window leaves the dock
while all its windows are minimized.

Without Apps placed, windows minimize toward Minimized Windows or the middle of
the dock, and an app dropped on the dock is refused.
