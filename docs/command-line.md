# The meridian command

`meridian` is both the compositor and the command that talks to a running one.
With a command after it, it asks the compositor of the session it runs in,
found through `--socket PATH`, `MERIDIAN_SOCKET`, or the Wayland display, and
prints the answer as text, or as JSON with `-j` (`--json`). Every level takes
`-h`; `-V`, `-v`, or `--version` prints the binary version without connecting.

Commands are a noun and a verb; a bare noun lists or shows.

## Windows

    meridian window                     # every window
    meridian window app:browser         # those of an app (a regular expression)
    meridian window focused             # the focused one
    meridian window pick                # click one, print it

A window is named by its ID, `app:REGEX`, `title:REGEX`, `pid:N` or
`identifier:ID` (its external toplevel identifier); with several matches the
most recently focused is taken, and with no name at all, the focused window.

    meridian window focus app:terminal
    meridian window close title:Downloads
    meridian window kill                # kills its client forcefully
    meridian window maximize            # toggles; or on, off
    meridian window minimize 42 on
    meridian window fullscreen
    meridian window above app:player on # kept over the others
    meridian window sticky              # on every workspace
    meridian window move 100 80         # top left corner in the layout
    meridian window resize 1280 800     # the frame, titlebar included
    meridian window workspace 3         # to workspace 3 of its display

## Workspaces

    meridian workspace                  # every display's workspaces
    meridian workspace go 2
    meridian workspace go next --output DP-1

A workspace is a number from 1, `next`, `prev`, `back` (the one shown before),
`last` or `empty` (the first empty one). Without `--output` the display under
the pointer is meant.

## Displays

`meridian output` (aliased as `meridian display`) lists and configures displays:

    meridian output                     # every display
    meridian output --modes             # with the modes each can show
    meridian output focused             # the one the pointer is on
    meridian output DP-1                # one, in detail

Set a display up with any of `on`, `off`, `mode WIDTHxHEIGHT[@HZ]`,
`scale SCALE`, `position X,Y`, `transform normal|90|180|270|flipped|...`,
`vrr on|off`, `hdr on|off`, `hdr-peak NITS|edid` and `ten-bit on|off`, several
displays in one command:

    meridian output DP-1 mode 2560x1440@144 scale 1.25 HDMI-A-1 position 2560,0

The setup is kept for the next time the same displays are plugged in; `--once`
keeps nothing, and `--dry-run` only checks it.

    meridian output mirror              # the same on every display
    meridian output join                # side by side
    meridian output primary DP-1        # set primary display (or none to clear)
    meridian output DP-1 power off      # [NAME|all] power on|off; dark until any input
    meridian dim on                     # every display a quarter as bright until any input
    meridian output brightness          # list every display's brightness
    meridian output brightness 70%      # [NAME|current|all] brightness LEVEL|up [STEP]|down [STEP]
    meridian output current brightness 70%
    meridian output all brightness down 10
    meridian output brightness osd 70%  # show a brightness level on the OSD without setting it

## The look

    meridian style                      # everything in use
    meridian style dark                 # light, dark or toggle
    meridian style icon                 # what can be picked, what is in use marked
    meridian style icon Meridian        # pick one

`gtk`, `icon`, `cursor`, `sound`, `accent` and `wallpaper` each list and pick the
same way. `gtk` is the theme of GTK 3 apps; libadwaita apps have no theme to pick.
A name that isn't there is refused with status 1, so a script can tell.

    meridian style accent blue          # or wallpaper, for the wallpaper's own
    meridian style wallpaper Amber      # by the name listed, or an image file
    meridian style wallpaper ~/night.jpg --dark

A cursor or wallpaper picked goes for both styles unless `--light` or `--dark` says
one, as "Different in Dark Style" does in Settings. A file given as a wallpaper is
copied among the wallpapers added, as Settings does, so it stays when the file is
moved. `meridian style cursor --size 32` sets the cursor's size. With `-j`, `style`
answers with each part by name and a list answers with `choices`, each with its
`id`, `name` and the `uses` showing it now:

    meridian style -j | jq -r .icon
    meridian style cursor -j | jq -r '.choices[].id'

## Everything else

| Command | Does |
| --- | --- |
| `meridian overview [on\|off\|toggle]` | Opens or leaves the overview, or says whether it is open |
| `meridian keyboard-layout [next\|prev\|N]` | Lists the layouts, or switches |
| `meridian layer` | Lists layer surfaces: panels, docks, wallpapers |
| `meridian screenshot FILE` | Writes the screen, `--output NAME`, `--window ID` (add `--alone` for the window whole, on its own) or `--window-at X Y` to a PNG |
| `meridian color [--format F]` | Prints the color of the pixel clicked next |
| `meridian action [NAME ...]` | Runs what a shortcut can, or lists the actions |
| `meridian shortcut` | Every shortcut, and what it does |
| `meridian rule` | The window rules, and the windows each matches |
| `meridian spawn CMD ...` | Starts a program as apps are started, in a scope of its own |
| `meridian lock` | Locks the screen |
| `meridian input` | The input devices |
| `meridian input pointer ACTION ...` | Pointer events: `move`, `move-by`, `scroll`, `button`, `swipe`, `pinch` (run `meridian input pointer -h` for arguments) |
| `meridian input touch down\|move F X Y`, `up\|cancel F` | A finger on the touchscreen, as if there |
| `meridian input key KEYSYM\|MOD+KEY [press\|release\|tap]` | A key or modifier chord by keysym name (tapped by default) |
| `meridian input type TEXT ...` | Types text into the focused window |
| `meridian pointer` | Where the pointer is |
| `meridian on-screen-keyboard [on\|off\|toggle]` | Brings the on-screen keyboard up or sends it down, or says whether it is up |
| `meridian priority` | Which app CPU time and VRAM are put first for |
| `meridian performance` | The last second's frames: how many, how long the CPU and GPU took, how long input waited to show, how many were late |
| `meridian gpu` | The GPU drawing the desktop, by the name its driver gives it |
| `meridian gpu-memory` | The compositor's graphics memory by what holds it (window pictures, glyphs, glass, wallpaper) and how much it keeps for reuse |
| `meridian applet check [FOLDER]` | Checks an [applet](applets.md#trying-it-out) folder (defaults to `.`) for manifest or runtime problems |
| `meridian applet run [FOLDER] [--place panel\|dock]` | Runs an applet outside the bar as if placed in the panel (default) or dock |
| `meridian applet restart\|log INSTANCE` | Starts an applet's program again, or shows what it wrote to standard error |
| `meridian settings list\|get\|set\|reset\|restore\|diff\|check\|describe` | Reads, edits, resets, restores, diffs, checks, or describes [settings](settings.md#underneath-settings-files) files |
| `meridian version` | This command's and the compositor's versions, warning when they differ |
| `meridian quit [-y]` | Ends the session, asking first without `-y` |

Actions are the same as shortcuts have, with their arguments:

    meridian action tile left
    meridian action switch-workspace next
    meridian action screenshot-window

## Following events

`meridian event` keeps printing what happens, a line each, until stopped. Name
kinds to keep only those, or a kind and one of its changes:

    meridian event window:focus workspace
    meridian event -j --state           # first the state as it is, then changes

| Kind | Changes |
| --- | --- |
| `window` | `open`, `close`, `focus`, `title`, `state`, `workspace`, `frame` |
| `workspace` | How many a display has, or which is shown |
| `output` | `added`, `removed`, `changed` |
| `keyboard-layout` | The layout switched |
| `overview` | Opened or closed |
| `lock` | Locked or unlocked |
| `layer` | `mapped`, `unmapped` |
| `on-screen-keyboard` | The on-screen keyboard came up or went down, could be brought up or not, or took other room |
| `home` | Home was gone to, by the Home shortcut action |

`--state` prints everything there is as events first, so one connection is
enough to keep a status bar up to date.

## Scripts

The socket takes a line of words, the same words the commands are made of, and
answers with a line of JSON. `meridian msg` sends words as they are, and
`--batch` sends several on one connection, an answer each:

    meridian msg window focus 3
    meridian msg --batch 'workspace go 2; window focus app:terminal'

Every JSON answer has `"ok": true` and what was asked for, or `"ok": false` and an error, which suits `jq`:

    meridian window focused -j | jq -r .window.app_id

## Starting the compositor

Without a command, `meridian` is the compositor. These options are for running it
apart from a desktop session, as [development.md](development.md#driving-a-headless-session)
tells:

| Option | Does |
| --- | --- |
| `--headless` | Draws into memory without physical displays or nested windows |
| `-o`, `--output-size WxH` | The size of the outputs in memory or windows |
| `--outputs N` | The number of outputs drawn into memory or windows (default `1`) |
| `-c`, `--control PATH` | Where the control socket is |
| `--session` | Runs as the desktop session: enables autostart and exports the D-Bus and systemd environment |
| `--greeter` | Runs as the login screen compositor without session services or X11, exiting when `--startup` ends (requires `--startup`, conflicts with `--session`) |
| `-s`, `--startup COMMAND` | Runs a command once the compositor is up |
| `--end-with-startup` | With `--headless` and `--startup`: stops when the command ends, with its status |
| `--no-x11` | Runs no Xwayland, and starts programs with no `DISPLAY` |

## Completions

    meridian completions --install

puts the completion script for your shell (bash, zsh, fish, elvish or nushell,
taken from `$SHELL` unless named) under your home. `just install` puts bash, zsh
and fish ones in place for everyone. Completions ask the running session as you
type, so display names, window IDs, actions and layouts complete too.
