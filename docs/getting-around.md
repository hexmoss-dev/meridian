# Getting around

The desktop has a panel along the top of each display, a dock along the bottom,
and the windows in between, on as many workspaces as they need. Everything else
opens from one of those, or from a shortcut.

## The panel

Out of the box the panel uses the Transparent style and holds, from left to
right: the Search magnifier, Workspace Squares, and Global Menu at the left;
Privacy Indicators, the tray, the keyboard layout, Network, Bluetooth, Volume,
Battery, the Control Center, and Notification Center (the clock) at the right.
Network, Bluetooth, Volume, and Battery appear only on machines with matching
hardware. Each applet can be moved, removed, or joined by others; see
[the panel and the dock](panel-and-dock.md).

- **Workspace Squares** shows a rounded square for each workspace of the
  display, expanding the active workspace smoothly into a bar, drawing
  occupied workspaces dimmer than the active one, empty workspaces smaller
  and fainter, and each streamed computer ringed in the accent after a gap.
  Clicking a square switches to its workspace, scrolling steps through
  workspaces, middle-clicking opens the overview, and dragging over a
  square switches to it. A workspace with a window asking for attention
  pulses in the accent. **Workspace Bars**, **Workspace Dots**, and
  **Workspaces** (app icons for the active workspace) remain available in
  Settings > Panel > Applets.
- **Privacy** shows a microphone while an app records sound, a camera while
  one films, a display while the screen is shared and a remote control icon
  while an app controls input. Its menu stops screen sharing and remote
  control, and a button stops a screen recording being made.
- **The tray** holds the status icons apps put there. Icons can be kept
  behind a chevron in Settings > Panel > Applets.
- **Network, Bluetooth, Volume, and Battery** open compact popovers for their
  own controls. Scrolling over Volume adjusts the output level, and
  middle-clicking mutes it; its popover shows output devices, per-app streams
  with localized app names, and microphone volume, mute, and a Sound Input
  selector when input hardware is present.
- **Notification Center** shows the local time (and a crossed bell while Do Not
  Disturb is active) and opens the notifications list.

With a menu of the panel open, clicking another item opens that item's menu
immediately on the same click.

## Search

Super+X, the magnifier at the left of the panel, or typing a printable character
in the overview opens Search directly over the desktop: a field, one row tall
until something is typed, growing downward as results come. Triggering Search
or Show Apps from the overview exits the overview cleanly, passing any typed
character straight into the search field; arrow keys, Escape, and Enter keep
working inside the overview.

It finds apps, open windows by their titles, pages of Settings, the answer to
an arithmetic expression typed in, and the session's actions: Lock, Log Out, Restart, Power Off
and Sleep. The first result is highlighted; Enter opens it, Up and Down move.
Right-click an app for its menu: Open, New Window, the app's own actions, and
Pin to Dock or Unpin. Which kinds of results show is set on the Search page of
Settings.

## The apps

Super+A, or Show Apps on the dock, opens the floating launcher card with every
installed app in one dense flat grid, seven to a row, centered in the room
between the panel and the dock and three quarters as tall as it is wide. By
default apps are listed alphabetically from A to Z; enabling Sort Apps by Most
Used in Settings > Search orders them by launch frequency with alphabetical
tie-breaking.

- A single horizontally scrollable row of category chips sits under the search
  field: All, Web & Social, Media, Creativity, Productivity, Games,
  Development, Utilities, and Other (categories with no installed app are
  omitted). Clicking a chip filters the grid to that category; clicking it
  again or All returns to every app.
- The arrow keys move a highlight across the grid; Enter starts the highlighted
  app. Typing searches, showing the result rows in place of the grid.
- Right-click a tile, or press it long, for Open, New Window, the app's
  actions, Pin to Dock or Unpin, and App Details.
- The dock shows beside the card; an app dragged onto it is pinned.
- Sandboxed (Flatpak) apps carry a small mark on their icon.
- Launching an app displays the system progress cursor after a 120 ms grace
  period until its window maps (or up to 8 seconds).

## The overview

Super+S, the top left corner of the display, or three fingers swiped up on a
touchpad or a touchscreen opens the overview: every window of the workspace laid
out side by side, and a strip of the display's workspaces. While Overview is
active, desktop icons and the panel's Global Menu hide so the workspace canvas
stays clear. Selected and hovered windows
carry a hollow glass selection border (drawn ahead of the window so sidebar
glass stays unaffected), a glass close button, and a glass window title pill,
with a matching hollow glass ring on the workspace strip (and solid fallbacks
when Glass is off). Click a window to go to it, drag
it onto another workspace to move it there, or start typing to search. Three
fingers down, Super+S again or Escape leaves it; with One Finger from the
Bottom enabled on a touchscreen, pulling up from the bottom edge and pausing
opens the overview, and swiping up from the bottom edge while it is open leaves
it.

A window dragged down shrinks as it goes, and near the bottom of the display
its border turns red: let go there, or flick it down from anywhere, and it is
closed as its close button would. An app that asks first, to save something,
keeps it, and the window goes back to its place.

Settings > Multitasking decides whether the overview hides the panel or the
dock, and whether the hot corner opens it.

## Workspaces

Workspaces come and go with windows by default: empty workspaces and workspaces
with only minimized windows are pruned once you leave them, keeping one empty
workspace ready at the end. On the Multitasking page they can be a fixed number
instead. Each display has its own row of workspaces, and going to a workspace on
one display leaves the others as they are.

- Super+Page Up and Super+Page Down, or Super+Alt+Left and Right go to the
  previous and next workspace. Add Shift to take the focused window along.
- Super+1 through Super+9 and Super+0 go directly to workspaces 1 through 10,
  and Super+Home and Super+End go to the first and the last; with Shift, they
  move the window there.
- Three fingers swiped sideways on a touchpad drag the whole row of
  workspaces, following the fingers and settling on the nearest one. In the
  overview, dragging across beside the windows does the same.

## Switching windows

Alt+Tab or Super+Tab switches between the windows of the workspace shown, most
recently used first. A quick press switches at once; held, a row of live
pictures shows until the keys are let go. Alt+` switches between the windows of
the app in use. Add Shift to go backward.

## The Control Center

The Control Center, beside Notification Center at the right of the panel, holds
the quick settings on a grid of four columns: the network and Bluetooth, the
media playing, Do Not Disturb, Night Light, Dark Style, Keep the Screen On,
Power Mode, and sliders for the displays' brightness and the sound. A row along
the top takes a screenshot, shows the battery, and opens Settings, the lock and
the power menu.

- A click on a small tile toggles it; a long press or a right-click on a
  built-in control opens its page in Settings.
- Edit Controls in the top row edits the card in place: drag controls to move
  them, resize them, remove them, add more with Add Controls (Glass, Mute
  Microphone, Animations, Performance Overlay and Rotation Lock
  among them), or Reset to the default layout. Reset asks for a second click within three seconds.
- Custom Tiles, buttons and toggles that run commands, are made on the
  Control Center page of Settings and then placed like the others.
- While an app records sound, the Sound slider gains a microphone row: mute,
  input volume, and the choice of input.
- The **Connectivity** tile is placed automatically on default layouts (or once
  Connectivity is enabled). Clicking its icon toggles Connectivity; clicking the
  tile body lists online paired peers alongside **Open Shelf** (for the
  top-center [Connectivity Shelf](connectivity.md#the-connectivity-shelf)) and
  **Open Settings**.
- With a mobile modem in the machine, a Mobile Data tile and an Airplane
  Mode tile are put on the card the first time the modem is seen. Mobile Data
  switches data alone and shows the operator and the network; its page has
  Data While Roaming. Airplane Mode switches Wi-Fi, Bluetooth and the modem
  off together, and Wi-Fi or Bluetooth can be switched back on while it stays
  on. On a machine without a modem, Airplane Mode is among Add Controls.

## Mobile networks

While a modem with a SIM is on, the panel shows its signal as bars beside the
Wi-Fi icon, with the network in small letters before them while mobile data is
on: G, E, 3G, H, H+, LTE or 5G, and R on another operator's network. Empty
bars pulse while the modem looks for a network. In Airplane Mode an airplane
stands in place of the radios' icons.

A SIM seen for the first time is set up by itself when the operator database
has its operator: mobile data on, roaming off. For an operator the database
lacks, a notification leads to Settings, where an access point is added.

A SIM locked with a PIN asks for it on a card once the session starts, with
the tries left, and for the PUK and a new PIN after too many wrong ones. The
PIN is kept in memory until the session ends, so a modem that starts again is
unlocked without asking; it is never written to disk. The lock screen does
not ask. A card that was dismissed leaves the offer to unlock on the Mobile
Data tile's page and in Settings > Mobile Network.

## Notifications

Notifications come in as banners at the top right and are kept in Notification
Center.

- A banner under the pointer waits. Drag a banner sideways to send it to the
  list; drag a listed one sideways to dismiss it.
- Links in a notification are clickable, and offered as an Open Link button.
- A notification with a one-time code gets a button that copies it.
- Apps that offer it get a reply field in the banner.
- Do Not Disturb holds banners back, by hand or on a schedule set in
  Settings > Notifications, where each app's notifications can also be
  limited or turned off.

## Notification Center

Clicking the clock opens Notification Center: incoming notifications grouped by
app with a Clear All control, or a "No notifications" placeholder when empty.

## Clipboard history and emoji

- Clipboard history is off by default; enable it in Settings > Privacy &
  Security. When enabled, Super+V opens the clipboard history at the pointer:
  the text copied while enabled, newest first, kept in memory only and without
  what password managers copy. Enter or a click puts an entry back on the
  clipboard, Delete forgets it. Entries that are a color show it. Turning it
  off forgets what was kept and stops reading copies.
- Super+. opens the emoji picker at the pointer. A click or Enter types the
  emoji into the window in use.

## Display zoom

Hold Super+Ctrl and scroll to zoom the display smoothly around the pointer (up
to 8x) and pan as the pointer moves. Press Super+Ctrl+0 to reset the zoom.

## What holds the desktop

While Search, the Control Center, Notification Center or any menu is
open, it holds the desktop: other shortcuts, the hot corner, touchpad gestures,
and screen-edge gestures wait until it closes. Its own shortcut, Escape or a click outside
closes it, and that click does nothing else. The volume and brightness keys,
screenshots and locking still work.
