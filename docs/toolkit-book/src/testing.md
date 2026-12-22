# Testing

`AppDriver` runs `update`, `body`, and `subscriptions` headlessly without a
Wayland compositor or GPU.

## Setup

Add `meridian-toolkit` with the `testing` feature under `[dev-dependencies]`:

```toml
[dev-dependencies]
meridian-toolkit = { version = "0.7", features = ["testing"] }
tempfile = "3"
```

## Testing Timer

`AppDriver` lays out the view tree and lets tests press controls by label, send
messages, resize the window, and assert visible text:

```rust,ignore
{{#include ../../../crates/meridian-toolkit-book/src/bin/timer.rs:tests}}
```

## Testing async storage in Notes

`run_until` drives the event loop until a predicate holds. Use
`tempfile::TempDir` so tests never touch your home directory:

```rust,ignore
{{#include ../../../crates/meridian-toolkit-book/src/bin/notes-3.rs:tests}}
```

Run the crate's tests:

```sh
cargo test -p meridian-toolkit-book
```
