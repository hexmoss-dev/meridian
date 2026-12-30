# Motion

Everything in Meridian moves on springs. A spring carries the speed a thing
already has into where it is sent next, so turning a motion back half way, or
letting go of something being dragged, leaves no jolt. From rest, springs in
the default Depth Peel and Stack Lift styles settle without bouncing or
overshooting, while Magnetic Fan uses lightly underdamped springs for a subtle
buoyant settle.

There are four springs. Each is named by how long it seems to take, its
response; it settles within about one and a half of that:

{{#include values.txt:springs}}

The spring follows from what moves: the larger the thing and the more of the
screen it covers, the slower its spring. A button answering a press uses the
quick one, a dialog or a list row the swift one, a page being pushed the smooth one,
and full-screen transitions the slow one. A desktop-wide Motion Style preset
(Depth Peel by default, Magnetic Fan, or Stack Lift) tunes spring damping and
spatial choreography across the compositor, shell, and toolkit while keeping
1:1 pointer and touch scrub tracking, calm crossfades under reduced motion, and
immediate snapping when animations are off. Overview enter and exit keep the
wallpaper anchored full-bleed with a subtle scale breath across all three
styles.

## What moves how

A menu or a popover shows at once and fades away on the quick spring. A card or a group of things
fades in and out as one. A window opens at once and fades as it closes. A
sidebar slides and fades off the window's edge and back, the page widening
and narrowing with it, as told in
[Windows and pages](windows.md#putting-sidebars-away). Returning top-toolbar
pills materialize in place with a scaled fade on the quick spring while the
floating bottom bar slides and fades from the bottom edge on the swift spring,
and content-fitted sidebars spring back after item removals on the swift spring
(switching to in-place crossfades or immediate snaps under reduced motion). When a floating window resizes itself programmatically, its frame and centered origin glide on the swift spring from a single commit while keeping anchored content unstretched, unveiling added area on expand and tucking away the previous picture on collapse, and snapping immediately under reduced motion. Corner-size changes
morph smoothly on the GPU without freezing the screen, and grid or form-row
reflows glide on springs across discrete resizes while continuous pointer
resize drags stay snapped.

Motion follows a finger: what is dragged moves with it, and when it is let
go, it goes on with the finger's speed to wherever it was headed.

## Other timings

A wrong password shakes its field for {{#include values.txt:shake}}. Something
dragged over a place that can open, such as an app's icon over a folder or a
workspace, rests there {{#include values.txt:spring-loading}} before the
place opens to take it. When the backdrop behind an adaptive glass surface (such as a dock plate, a
panel bar, or a transparent-bar hover pill) crosses between bright
and dark, its text, symbolic icons, spinners, and inset fills crossfade
together over about 350 ms on a dedicated spring while layout animations keep
running, with a 500 ms settle cooldown between consecutive flips and an
immediate snap on first open or under reduced motion.
