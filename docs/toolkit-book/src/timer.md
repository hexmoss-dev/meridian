# A countdown timer

A countdown timer with `5 min`, `15 min`, and `25 min` presets, a progress bar,
Start/Pause and Reset buttons, keyboard shortcuts, and a toast at zero.

<img src="images/timer-light.png" alt="Timer window showing 24:58 in light style" width="49%">
<img src="images/timer-dark.png" alt="Timer window showing 24:58 in dark style" width="49%">

Source: `crates/meridian-toolkit-book/src/bin/timer.rs`:

```sh
cargo run -p meridian-toolkit-book --bin timer
```

## Presets and messages

`Message` lists every event the app handles. Messages are cloned when attached
to widgets, so derive `Clone` and box large variants (`Box<...>`) in bigger
apps.

```rust,ignore
{{#include ../../../crates/meridian-toolkit-book/src/bin/timer.rs:presets}}

{{#include ../../../crates/meridian-toolkit-book/src/bin/timer.rs:message}}
```

## State

The struct holds the countdown state and a `Sender` for toasts or background
tasks:

```rust,ignore
{{#include ../../../crates/meridian-toolkit-book/src/bin/timer.rs:state}}
```

## Updating state

`update` mutates state for each message. At zero, `self.sender.toast("Time is up")`
shows a toast at the bottom of the window.

```rust,ignore
{{#include ../../../crates/meridian-toolkit-book/src/bin/timer.rs:update}}
```

## Subscriptions

While `self.running` is `true`, `subscriptions` returns a one-second interval.
Returning an empty `Vec` stops the timer on pause or reset:

```rust,ignore
{{#include ../../../crates/meridian-toolkit-book/src/bin/timer.rs:subscriptions}}
```

`subscription::every` keeps firing while the window is hidden, which fits a
countdown that must reach zero in the background. For periodic UI refreshes or
polling that should stop while the window is hidden, minimized, or on another
workspace (`cx.suspended()` is `true`), use `Subscription::every_while_visible`:

```rust,ignore
fn subscriptions(&self, cx: &Context) -> Vec<Subscription<Message>> {
    vec![
        Subscription::every_while_visible(cx, Duration::from_secs(2))
            .map(|_| Message::Refresh),
    ]
}
```

When the window is suspended, the runtime cancels the timer until visibility
returns. Use `Subscription::every_while_visible_with_catch_up(cx, period)` when
a view should receive one immediate tick upon returning from suspension before
resuming normal periodic ticks.

## Body

- `toggle_group` groups the preset choices into one segmented control.
- `label` draws the remaining time with `Font::LARGE_TITLE`.
- `progress(paint::ACCENT, ...)` draws the progress bar.
- `button(...).suggested()` marks Start/Pause as the primary action; Reset
  disables itself at full duration.
- `clamp(360.0, 260.0)` caps content width at 360 px.
- `Body::page(Page::new(content))` attaches `space` and `r` shortcuts to the
  window.

```rust,ignore
{{#include ../../../crates/meridian-toolkit-book/src/bin/timer.rs:body}}
```

## Main

`Program::new` sets the app ID, window title, and initial size, then starts the
event loop:

```rust,ignore
{{#include ../../../crates/meridian-toolkit-book/src/bin/timer.rs:main}}
```
