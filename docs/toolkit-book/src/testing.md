# Testing

`AppDriver` runs `update`, `body`, and `subscriptions` headlessly without a
Wayland compositor or GPU.

## Setup

Add `meridian-toolkit` with the `testing` feature under `[dev-dependencies]`:

```toml
[dev-dependencies]
meridian-toolkit = { version = "0.12", features = ["testing"] }
tempfile = "3"
```

## Testing Timer

`AppDriver` lays out the view tree and lets tests press controls by label, send
messages, resize the window, and assert visible text:

```rust,ignore
{{#include ../../../crates/meridian-toolkit-book/src/timer_tests.rs}}
```

## Testing async storage in Notes

`run_until` drives the event loop until a predicate holds. Use
`tempfile::TempDir` so tests never touch your home directory:

```rust,ignore
{{#include ../../../crates/meridian-toolkit-book/src/notes_3_tests.rs}}
```

## Testing pointer lock and relative motion

`Driver` and `AppDriver` simulate Wayland pointer locks and relative pointer
deltas headlessly:

- `driver.pointer_locked()` and `driver.pointer_locked_on(key)` report whether
  a window currently holds a pointer lock requested via `Sender::lock_pointer`
  or `Sender::lock_pointer_on`.
- `driver.relative_pointer_move(dx, dy)` and
  `driver.relative_pointer_motion(event)` deliver `RelativePointerEvent`
  deltas to `on_relative_pointer_direct` and `on_relative_pointer` handlers.
- `driver.revoke_pointer_lock()` simulates a compositor `unlocked` event,
  clearing the lock and firing `on_pointer_lock(false)`.
- `driver.set_pointer_lock_supported(false)` simulates a compositor without
  pointer constraints.

Run the crate's tests:

```sh
cargo test -p meridian-toolkit-book
```
