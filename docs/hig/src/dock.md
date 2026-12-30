# The dock

The dock holds the apps kept at hand and the running ones, and applets of
its own: Show Apps, the minimized windows, Now Playing, transfers (local file
operations and active Connectivity transfers), folders, drives and the Trash.
Everything on it is an applet, added and moved under Settings > Dock > Applets;
on the dock itself, apps are dragged to reorder, pin and remove them.

## Where it is and when it shows

The dock runs along the bottom, left or right edge, chosen apart for a
display held wide and one held upright under Settings > Dock > Layout; it starts
along the bottom. It shows
always, hides while the active window or a tiled group containing it covers it (Dodge), or hides
until the pointer or a finger brings it, as set. It never shows over a fullscreen app, and goes while the Control Center or Notification Center card
reaches down to it or while an interactive window menu overlaps its plate in
Dodge mode.

## Look

The dock has the panel's styles, all but App Color. Its default is Floating Islands:
each group of applets on a separate plate, {{#include shell-values.txt:dock-radius}} round. In any
style it can span its whole edge, its applets set at its start, middle or
end. While Glass is on, Full Bar, Floating Bar, Floating Islands, and Attached
dock plates use adaptive high-transmission physical glass so running-app
indicators and separators adapt to what lies behind them, and hovering an icon
shows its name on a theme-toned frosted pill.

Its icons are {{#include shell-values.txt:dock-icons}}. When they do not fit
along the display, they shrink, and growing near the pointer is limited so
the icons at rest stay large enough to hit.

An icon taken up keeps its place while the pointer stays near, so the dock
does not close up and open again as a drag starts.

## The apps

Show Apps opens the apps on Search's card, centered between the panel and the
dock: every installed app in a flat grid sorted alphabetically by default (or by
usage when Sort Apps by Most Used is enabled in Settings > Search), its icon
{{#include shell-values.txt:apps-icons}} across, with a scrollable
row of category filter chips under the search field. The dock shows beside
the card however it hides otherwise, and an app dragged from the card onto
the dock is pinned there.
