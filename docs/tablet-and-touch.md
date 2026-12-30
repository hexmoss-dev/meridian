# Tablet and touch

Meridian works on a touchscreen as well as with a mouse. A finger on an app
reaches it as a touch, and the edges of the screen answer swipes. The desktop
is the same one either way; on a tablet the screen turns with the device, and
a finger swiping in from either side edge pulls out the on-screen keyboard.

## Gestures on the touchscreen

A finger landing on the edge a hidden dock is along waits until it is clear
whether it swipes away from it. If it rests there instead, it reaches what is
under it, so buttons along the edge still work. Swiping away brings the hidden
dock out with the finger and leaves it out for a few moments; pulling back down
or canceling dismisses it. With One Finger from the Bottom off, the bottom edge
over a fullscreen window stays the window's; with it on, the bottom edge mirrors
the top edge, so a first swipe up reveals the dock (or arms the edge briefly)
and a second swipe acts.

| Gesture | What it does |
| --- | --- |
| One finger in from a hidden dock's edge | Brings out the hidden dock for a few moments |
| One finger down from the top edge | Opens the Connectivity Shelf (over a fullscreen window, brings the panel in first; a second swipe opens the Connectivity Shelf) |
| Three or more fingers up or down | Opens or closes the overview, as on a touchpad |
| Three or more fingers sideways | Moves between workspaces |
| Three fingers spread apart, or pinched together | Makes the window in use fullscreen, or puts it back |

One or two fingers anywhere else reach the app, so pinching to zoom a picture or a
map works as the app has it.

A tablet held in one hand cannot make the three-finger swipes, so with One
Finger from the Bottom on, in Settings > Multitasking > Touch Gestures (shown
when a touchscreen or handheld device is present, or while enabled), one finger
from the bottom edge makes them instead:

- A quick flick up goes home, putting aside the windows on that display as Show
  Desktop does; opening the overview or an app brings them back.
- Pulling up and pausing opens the overview, which follows the finger and opens
  or falls back when lifted. While the overview is open, swiping up from the
  bottom edge closes it back to the active workspace.
- Swiping sideways along the bottom edge moves between workspaces, in the
  overview too.
- When the dock hides (Auto-hide or Dodge), pulling up reveals the dock first
  and continuing past it enters the overview; a short swipe still only brings
  out the dock, and pulling back down or canceling dismisses it. When the dock
  is always visible or absent on that display, the overview tracks immediately
  from the bottom bezel strip so dock icons stay tappable and draggable.
- Over a fullscreen window, a first swipe up reveals the dock (or arms the
  bottom edge for a few seconds), and a second swipe goes home, opens the
  overview, or switches workspaces.
- While Search, the app grid, the Control Center, Notification Center, the scratchpad,
  or any menu is open, bottom-edge and top-edge gestures wait until it closes.

It is off by default; nothing stands in for spreading and pinching, which
Super+F and the window menu do.

In the overview, a finger dragged across beside the windows moves the row of
workspaces, which settles on the nearest when let go. A finger on a window
still carries the window; dragging it down near the bottom of the screen or
flicking it down closes it, while tapping focuses it because the top-right
close button appears only for a hovering pointer.

A finger hides the pointer and puts it out of the way: nothing it was over
stays lit up or shows a tooltip for it, and after a finger has worked a
titlebar, the overview or an app that takes no touch, the pointer goes back
to where the mouse left it. It shows again there as soon as the mouse, the
touchpad or a pen is used.

Among the apps, a long press on an icon opens its menu; held and then moved,
the finger picks the icon up to drop it on the dock. Anything an app lets you
drag, a finger drags as well.

### Selecting text

While a finger moves the caret or a selection's handle in a text field, or
drags out a selection after a long press, a loupe shows the text under it
larger in a small glass pill just above the line. It slides along with the
finger, keeps to the line, and fades away as the finger lifts; a finger
scrolling the text shows none. It works in any app that tells where its text
cursor is, and in GTK 4 apps, whose own loupe the shell hides with a marked
block it adds to `~/.config/gtk-4.0/gtk.css` so the two never show at once.
The rest of that file is left alone; taking the block out brings GTK's loupe
back until the shell next starts.

## The screen going off on tablets

On a tablet the power button locks and turns the screen off when it
is lit, and lights it to the lock screen when it is dark; held, it opens the
power menu. A few seconds after the screen goes off, by the button or after
being left alone, the device sleeps, unless something plays or a window keeps
it awake, and it sleeps again the same way after waking for the charger or an
alarm. The lock comes 5 seconds after an idle screen goes off, so touching it
again at once needs no unlocking; the delay is in Settings > Privacy & Security
> Screen Lock.

A finger on the dark screen reaches no app and does not light it. With Double
Tap to Wake on (Settings > Power > Buttons & Lid, on by default), two quick taps
close together light it. Where the touchscreen can tell a double tap itself, while
the device sleeps, it wakes the device the same way; whether it can depends
on its driver. Neither lights the screen while the proximity sensor, where
iio-sensor-proxy tells of one, reads something near it, as in a pocket.

## Vibration

On a device with a vibration motor, keys, long presses, gestures passing the
point where they act and switches give a short tick, and notifications buzz;
each kind and the strength are on the Sound page. The motor is the input
device that does force feedback and has no keys or axes, so a gamepad that
rumbles is never taken for it. Meridian opens it itself through logind.

What it plays follows what the driver can do. Most drivers get short pulses
of a sine, else of a constant force, else of a rumble; a motor that only
rumbles is usually one that spins, so its ticks are at least 30 ms long to
give it time to get going. A driver Meridian has a profile for plays clicks
worked out for its board instead: so far that is `qcom-spmi-haptics`, whose
clicks are a few cycles at the motor's resonance with a brake at the end, at
about 3.6 V for a key, 5 V for a switch or a gesture and 6 V for a long press.
Its buzzes stay at the rated voltage. The kernel caps the voltage and keeps
the motor within its heat budget whatever Meridian asks.

A board tunes its clicks through udev properties on the motor's input
device, which its support package can set in a rule:

```
SUBSYSTEM=="input", KERNEL=="event*", ATTRS{name}=="qcom-spmi-haptics", \
  ENV{MERIDIAN_HAPTICS_SOFT_MV}="3800"
```

`MERIDIAN_HAPTICS_RESONANCE_HZ` is the motor's resonance (165 Hz when
nothing tells it; the board's device tree, where it gives the motor's
period, comes first). `MERIDIAN_HAPTICS_SOFT_MV`, `MERIDIAN_HAPTICS_FIRM_MV`
and `MERIDIAN_HAPTICS_STRONG_MV` are the peak voltages of the key, switch
and long-press clicks, and `MERIDIAN_HAPTICS_BRAKE` is the brake's share of
full drive, from 0 to 1 (0.6 by default). A value that cannot be read is
left out with a warning in the log.

## The on-screen keyboard

`meridian-keyboard` opens in Floating mode by default and is always opened and
hidden manually: text-field focus, focus loss, and hardware keyboard input
never open or hide it automatically. Open it by pulling inward from either side
edge, clicking the On-Screen Keyboard panel applet, or running
`meridian on-screen-keyboard on`. Hide it with the Hide button, a swipe down on
the top bar, the panel toggle, or by dragging the floating keyboard more than a
third of its width past a side edge. Dragging the floating keyboard flush to
the bottom edge parks it cleanly at the bottom without hiding it. Over the
login screen and the lock screen it defaults to Centered mode along the bottom
in dark theme without Mode, Clipboard, or Resize controls, and hides as soon as
credentials are submitted.

Pulling inward from a side edge leads the floating keyboard ahead of the finger
until its top center drag handle aligns under the finger, then tracks 1:1 in
two dimensions. Releasing past a quarter of its width leaves it where released
(clamped on-screen) and saves that position for future openings; releasing
before that threshold slides it back off the edge.

In Docked mode along the bottom, a window that fills the screen is fitted into
the room above the keys, and a floating window in use moves up just far enough
to keep its text cursor above them. Docked keys take the dock's place, which is
hidden while they are up, and keep the same room from the screen's sides and
bottom as windows do while they tile. Going down, the room is given back, the
window goes back where it was, and the dock returns. Floating keys leave
windows at their size and the dock untouched: when they open over an active
text field, toolkit scroll views scroll the focused field clear of the plate,
and for non-scrolling or external clients the floating plate temporarily nudges
above or below the text cursor without overwriting its saved position.

### Typing

The letters come from the active keyboard layout in the session, so switching
layouts updates the keys as well. When more than one layout is configured, a
layout button sits beside Ctrl and Alt on the bottom row. Text goes into apps
through the input method where the text field supports it, and as key presses
everywhere else, such as in a terminal.

The main grid keeps Linux editing and navigation keys within reach without
switching layers: Esc and Tab on the left, Backspace and Enter on the right,
`,`, `.`, `/`, and `-` beside the bottom letter row, and `?123`, `Ctrl`, `Alt`,
a centered `Space`, `Controls`, and arrow keys along the bottom row.

- Shift gives one capital; tapped twice quickly it stays on. Holding Shift and
  sliding onto a key types that shifted key and releases Shift. A field that
  asks for it starts each sentence with a capital.
- A long press on a letter or punctuation key shows its alternate forms above
  it (wrapping wide lists into two rows); slide the finger onto one and lift to
  type it, or lift where it is and tap one. On the top row of letters the digit
  in the key's corner comes first, and lifting types it.
- Backspace, Delete, and arrow keys repeat while held; sustained Backspace
  accelerates to whole-word deletion.
- `?123` switches to numbers and symbols (holding `?123` and sliding to a key
  or tapping with a second finger types a single symbol and returns to letters).
  `Controls` opens F1 through F12, Esc, Tab, Home, End, Page Up and Down,
  Delete, Super, modifiers, and arrows.

Shift, Ctrl, Alt, and Super work alike. Tapped, one holds for the next key, so
Ctrl and then C copies, and Shift and then an arrow selects. Tapped twice
quickly, it stays on, ringed, until tapped again. Held down with one finger, it
holds for every key the other fingers type meanwhile.

The Number Row switch in Settings, under Keyboard, puts a row of digits over
the letters, and the long press on the top row then shows only accents.

A key types as the finger lifts, the one it came down on even if it drifted a
little meanwhile, and a magnified key preview renders immediately above the
pressed key. A second finger coming down commits the first finger's key right
away so fast two-thumb typing keeps letters in order.

### Glide typing and words

Glide typing, word suggestions, and autocorrect are off by default for
deterministic Linux and terminal typing, and can be enabled individually in
Settings > Keyboard.

When enabled, word lists for English and Ukrainian power glide typing,
completions, and space-triggered autocorrect (undone by Backspace right after).
Suggestions appear in the center of the top bar without displacing the outer
buttons. A long press on a candidate saves it to your personal words list in
Settings. Word assistance is always suppressed in code editors, terminals,
passwords, PINs, URLs, emails, and while Ctrl, Alt, or Super is held.

### The top bar

Along the top of the plate sit Modes, Emoji, Clipboard (when Clipboard History
is enabled in Settings > Privacy & Security), a center lane (the floating drag
handle, or word candidates when word assistance is enabled and active), and
Hide.

- Modes opens the menu of layout modes, floating width presets (Compact,
  Default, Wide), the Extra Keys toggle (`~`, `|`, `\`, `_`, Home, End, Page
  Up, Page Down, Delete, Super, also shown automatically in terminals), and
  Resize.
- Emoji opens the emoji page, newest picked first, grouped along the bottom.
- Clipboard, shown when Clipboard History is enabled in Settings > Privacy &
  Security, opens the shell's clipboard history, newest first; tapping an entry
  types it and Clear All clears history. While locked or disabled, the button
  is hidden.

### Swipes on the keys

| On the keys | What it does |
| --- | --- |
| A finger moved across letters (when Glide Typing is on) | Glides a word |
| A finger slid left from Backspace | Deletes whole words without pre-deleting a character |
| A finger slid down the docked top bar | Hides the keyboard |
| A finger slid horizontally along the space bar | Moves the text cursor smoothly after a short deadzone |

### Modes and size

The Modes menu switches between five layouts:

- Floating (default): a compact keyboard over windows that takes no room from
  them, dragged anywhere by the handle in its top bar. Width presets (Compact,
  Default, Wide) sit in the Modes menu alongside Resize.
- Docked: along the bottom of the screen, full width.
- Centered: along the bottom, narrower than the screen, in its middle.
- Split: along the bottom in two halves at the sides, for thumbs.
- One-handed: along the bottom, narrowed to one side, with buttons to return to
  full width or swap sides.

Resize frames the keyboard with drag handles while blocking typing until Reset
or Done is tapped. Modes, sizes, and the floating position are stored in
`~/.config/meridian/keyboard.toml`, separately for landscape and portrait.

From scripts or a shortcut, `meridian on-screen-keyboard on`, `off` or
`toggle` brings the keyboard up or sends it down. The On-Screen Keyboard applet
can be added to the bar; it shows while the keyboard is running and is lit
while the keys are up.

## Turning the screen

The built-in display follows the device's orientation as the accelerometer
tells it, through iio-sensor-proxy on the system bus. With no
built-in display, the only display turns instead. The picture from before
stays where it was while the apps lay themselves out for the new orientation,
then fades into it. Fingers on the touchscreen, and a pen drawing on the
screen itself, turn with the display, and the keyboard lays out its keys for
it. The accelerometer is only read while it can
turn the display.

The Rotation Lock tile in the Control Center holds the screen as it is, turned
or not; it is kept as `rotation-locked` in `~/.local/state/meridian/toggles.toml`.
The login screen turns the same way.
