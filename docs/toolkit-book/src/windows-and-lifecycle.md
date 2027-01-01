# Multiple windows and lifecycle

Apps that need a secondary inspector, detached viewer, or document window implement `App::windows`. The toolkit manages window chrome, size tracking, and shortcuts for every window in the list.

The complete program for this chapter is `crates/meridian-toolkit-book/src/bin/guide-windows.rs`:

```sh
cargo run -p meridian-toolkit-book --bin guide-windows
```

## Hybrid window chrome and App Glass

`AppWindow` applies Meridian's hybrid chrome model automatically from the
`Body` you return:

- Wide sidebars (`Body::sidebar`), list panels (`Body::list`), and info sidebars
  (`Body::info`) dock flush full-height against the window edge with a 1 px
  inner divider, using subdued window-backed glass when App Glass is on (the
  default in Meridian) and solid sidebar surface when off.
- Narrow-window drawers slide modally over the page flush to the window edge
  over a scrim (`Tier::Card` theme-toned frosted glass when App Glass is on).
- Top toolbar controls and static page titles sit on lifted `Tier::Bar`
  physical crystal glass capsules (`frost` 3 diffused blur matching the docked
  header band) that float over the page at its top (and over un-scrolled
  `Page::under_toolbar()` content) and coalesce into a full-width docked
  frosted header band with a 1 px bottom hairline once the page scrolls. On
  standard app pages (`page_background.is_none()`), floating crystal chrome
  anchors to the active light or dark style (`Contrast::Light` or
  `Contrast::Dark`) with zero backdrop probing; on custom-background pages
  (`Page::background(Some(color))`), it anchors to `color`'s luminance
  (`Contrast::Dark` on dark stages, `Contrast::Light` on light stages).
- Bottom controls (`Page::bottom_bar`, `Page::action_pill`, and relocated view
  switchers or toolbar capsules) float without a docked bottom panel while
  scrolled content flows full-bleed behind them.
- Attach `Body::sidebar_search(...)` on a `Body::sidebar` or `Body::list` window
  to pin an always-visible physical crystal glass search pill at the top of the
  panel while sidebar items scroll underneath with a soft top fade.
- Menus, dropdown popovers, tooltips, toasts, banners, and narrow drawers use
  theme-toned frosted glass (`Tier::Menu` and `Tier::Card`) anchored to the
  active light or dark style with a double-hairline rim (1 logical px dark
  outer outline and 1 logical px vertical-gradient inner highlight, kept in both
  frosted glass and solid fallback modes). Dark-scrim `Lightbox` overlays
  (`scrim_opacity >= 0.5`) and `video_player` controls everywhere lock to dark
  physical crystal (`Contrast::Dark` with light ink at `frost` 3) in both styles
  while keeping nested menus locked to the active style.
- Window buttons default to Minimize, Maximize, and Close on the right with
  Colored Window Buttons enabled by default (red, yellow, and green circles with
  subtle darkening rims on active windows, muted to neutral gray while unfocused
  and restoring color on hover; turning Colored Window Buttons off switches to
  neutral circles backed by `Tier::Bar` crystal glass when floating over a
  page). Ordinary inline buttons, `SearchEntry`, `Dropdown` triggers, and
  `SpinButton` controls on flat opaque pages stay flat or tinted controls
  without glass; call `Button::floating()` on standalone floating or dialog
  action buttons to opt into physical crystal glass (with tinted glass tones
  for `.suggested()` and `.destructive()` actions) without nesting glass inside
  toolbar capsules, tabs, or search bars.

## Secondary windows

Return one `ExtraWindow` per open secondary window from `App::windows(&self)`. Each `ExtraWindow::new` takes a stable hashable key, a title, and a closure that receives that secondary window's own `Context` (with its own width, narrow breakpoint, and scale).

```rust,ignore
{{#include ../../../crates/meridian-toolkit-book/src/bin/guide-windows.rs:extra_window}}
```

By default, an extra window is parented to the main window so auxiliary tool palettes keep their own remembered size. Call `.independent()` on `ExtraWindow` for peer document windows that stand on their own.

## Targeting windows and guarding close

`Sender` provides window-targeted counterparts for toasts, fullscreen toggles, and closing:

- `Sender::toast_on(key, text)`, `Sender::toast_action_on(key, text, label, message)`, `Sender::toast_above_modal_on(key, text)`, `Sender::toast_action_above_modal_on(key, text, label, message)`, and `Sender::clear_toast_on(key)` show or dismiss toasts on the window matching `key` (or `"main"` for the main window).
- `Sender::fullscreen_window(key, fullscreen)` toggles fullscreen on a specific window.
- `Sender::close_window(key)` closes a secondary window (or the main window when `key` is `"main"`).
- `Sender::export_window(on_export)` and `Sender::export_window_on(key, on_export)` export a window via `xdg-foreign` and deliver `Option<Exported>` to your `update` method (`None` when no matching window is open or the compositor does not support `xdg-foreign`). Keep the `Exported` value alive while an external dialog or XDG desktop portal call uses `format!("wayland:{}", exported.handle())`; dropping the last clone destroys the export.
- `Sender::lock_pointer()`, `Sender::unlock_pointer()`, `Sender::lock_pointer_on(key)`, and `Sender::unlock_pointer_on(key)` request or release a Wayland pointer lock and relative pointer motion (`zwp_pointer_constraints_v1` and `zwp_relative_pointer_manager_v1`) on a managed window without exposing raw Wayland handles. Attach `WidgetInput::on_pointer_lock` to observe lock activation (`true`) and release (`false`), and `WidgetInput::on_relative_pointer_direct` (or `on_relative_pointer`) to receive `RelativePointerEvent` deltas (`dx`, `dy`, `dx_unaccel`, `dy_unaccel`, `time_us`). Closing a window, unlocking, losing pointer focus, or dropping the surface cleans up the constraint and relative pointer objects automatically, and lock requests are ignored when the compositor lacks those globals.

Attach `Body::on_close` to intercept close requests from the title bar button, Ctrl+W, Ctrl+Q, or the compositor. The window stays open until your `update` confirms the close with `sender.close()` or removes the extra window from `App::windows()`. Attach `Body::on_window_change` to receive `WindowGeometry` updates whenever a window's logical size, maximized/fullscreen state, or output changes.

```rust,ignore
{{#include ../../../crates/meridian-toolkit-book/src/bin/guide-windows.rs:window_controls}}
```

## Keyed subscriptions with `map_with`

When an app runs several identical subscriptions for different items (such as one timer or stream per open tab or channel), calling `Subscription::map` with a capturing closure is rejected at compile time so subscription identity stays deterministic. Use `Subscription::map_with(data, mapper)` to fold the per-item key into the subscription's identity with a non-capturing function or closure:

```rust,ignore
{{#include ../../../crates/meridian-toolkit-book/src/bin/guide-windows.rs:subscriptions}}
```

Adding a channel starts only its new subscription; removing one stops only that channel; keeping the same channel id leaves its running stream untouched.

## Sending messages from worker threads

`Sender<M>` is `!Send` because it wakes the single-threaded UI loop directly. When a background thread needs to push progress or completion messages back to your app, call `sender.remote()` once on the main thread to create a `RemoteSender<M>` (`Send + Sync + Clone`):

```rust,ignore
{{#include ../../../crates/meridian-toolkit-book/src/bin/guide-windows.rs:remote}}
```

`RemoteSender::send` queues the message onto the main loop and returns `false` once the app has stopped. For one-shot blocking work, `sender.spawn_blocking` remains the shortest option.

## Command-line help and version

`Program::run`, `Program::run_on`, and `Program::run_component` inspect command-line flags before connecting to the session D-Bus or Wayland display, so headless shells and packaging checks can query an app binary without a running compositor:

- `-h` and `--help` print the app display name, optional version and description from `Program::about`, a usage line reflecting `on_open` or `on_arguments`, and the built-in flags to stdout, then exit with status `0`.
- `-V` and `--version` print the app display name (plus version when configured on `Program::about`) to stdout and exit with status `0`.
- Scanning stops at `--`, so literal arguments such as `-- --help` pass through to `on_arguments` and `on_open`. D-Bus service activations (`--service`) skip CLI flag handling.
