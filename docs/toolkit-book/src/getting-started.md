# Getting started

## What you need

- Rust 1.92 or newer, with Cargo.
- The development files of fontconfig.
  Most distributions name their packages after the library, with `-devel` or
  `-dev` at the end.
- A Wayland session to run the app in. Where the app draws its windows
  itself (sandboxed, or on another compositor), it draws them on the GPU
  through Vulkan, so it needs a Vulkan 1.3 driver there.
- The `meridian-picture-loader` helper binary on `PATH`, in `/usr/libexec`, or
  pointed to by `MERIDIAN_PICTURE_LOADER` if your app loads images with
  `picture`, `picture_bytes`, or `thumbnail` (installable via
  `cargo install meridian-picture-loader`).

## A new app

Add `meridian-toolkit` from crates.io in `Cargo.toml`:

```toml
[package]
name = "timer"
version = "0.1.0"
edition = "2024"

[dependencies]
meridian-toolkit = "0.13"
```

The toolkit brings the main loop it runs on. `use meridian_toolkit::prelude::*;`
brings in the everyday widgets, traits, `column()`, and the `col![]` macro
(omitting `column!` so glob imports do not collide with Rust's built-in
`std::column!`). An app that keeps preferences or files of its own adds `serde`
for its preferences' types, as the Notes app does later in the book.

Seven Cargo features control optional dependency boundaries:

- `own-drawing` (enabled by default): builds the Vulkan canvas renderer
  (`meridian_toolkit::vulkan`) used when an app runs sandboxed or on another
  Wayland compositor. Apps that only render through Meridian's compositor
  canvas protocol can disable default features (`default-features = false`).
- `audio` (opt-in): enables low-latency PipeWire call audio, acoustic echo
  cancellation, audio device enumeration (`meridian_toolkit::audio`), and Opus
  encode/decode.
- `video` (opt-in, implies `audio`): enables MP4 and WebM/MKV playback
  (`video::VideoPlayer`, `video::video_player`, `video::extract_poster`,
  `video::extract_poster_png`), camera portal and PipeWire capture
  (`meridian_toolkit::camera`), and realtime video codecs
  (`video::LiveVideoEncoder`, `video::LiveVideoDecoder`) backed by
  `meridian-media` and PipeWire.
- `streaming` (opt-in, implies `video`): enables HTTP(S) range MP4/MKV and
  unencrypted HLS (`.m3u8`) playback, remote subtitle fetching, mirror
  failover, and quality switching while staying strictly `MIT OR Apache-2.0`.
- `symphonia` (opt-in): adds software audio decoding for MP3, FLAC, ALAC,
  Vorbis, PCM, and additional container codecs (`MPL-2.0` dependency).
- `testing` (opt-in, for `[dev-dependencies]`): exposes
  `meridian_toolkit::testing` (`AppDriver` and `Driver`) for headless tests
  without a compositor or GPU.
- `verify-layout` (opt-in): enables extra debug layout invariant checks while
  developing custom layouts.

## An app id

Every app has an id, a reversed domain name such as `com.example.Timer`.
The session knows the app by it: it names the app's desktop entry and its
icon, and a second start of the app hands what it was started
with to the one already running, instead of opening another copy. The
programs in this book use ids under `com.example`; an app of your own takes
one under a domain you hold, or under `io.github.` and your account's name.
