# Contributing

Bugs and ideas go to the [issue tracker](https://github.com/hexmoss-dev/meridian/issues);
security problems do not, see [SECURITY.md](SECURITY.md).

Before a change goes in:

- `just check` and `just test` pass. CI runs `just check`, rustdoc with
  `-D warnings` on the publishable crates, `just unit-test` (with
  `MERIDIAN_TESTS_WITHOUT_GPU=1` on lavapipe), doc-tests, a workspace
  `cargo check --workspace --all-targets --locked` against the minimum Rust
  version in `Cargo.toml`, `cargo deny check`, and `zizmor` on workflows.
  Hosted runners have no GPU, so the tests that start a compositor run on the
  machine the change was made on.
- Commit messages follow [Conventional Commits](https://www.conventionalcommits.org/):
  `fix:`, `feat:`, `perf:`, `docs:`, and so on, scoped by the program or crate
  they touch (`feat(dock): ...`), with a subject that says what changed for
  someone using the session.
- Every string the user sees is a Fluent message, written by its id with `tr!`
  (`tr!("applet-stopped-working", applet = name)`) and given its English in
  `locale/en-US/meridian.ftl`, or in
  `crates/meridian-toolkit/locale/en-US/meridian-toolkit.ftl` for the toolkit,
  alongside the sibling translations under `locale/` and
  `crates/meridian-toolkit/locale/`. The catalog tests in
  `crates/meridian-locale` fail on a missing or unused message, and check key
  and placeholder parity across translations.

## Where things are

### Session programs and services

    crates/meridian/              the compositor, its backends (displays on a console, a
                                  window of another session, headless memory) and the
                                  `meridian` command that talks to a running one
    crates/meridian-shell/        the top bar, dock, control center, app grid, search and
                                  pickers, as layer-shell surfaces
    crates/meridian-settings/     the settings app
    crates/meridian-lock/         the lock screen
    crates/meridian-greeter/      the login screen mdm shows
    crates/meridian-dm/           mdm, the display manager: logs a user in and starts the session
    crates/meridian-keyboard/     the on-screen keyboard
    crates/meridian-keyring/      Secret Service storage and ssh agent daemon
    crates/meridian-keyring-pam/  PAM module handing the login password to the keyring
    crates/meridian-portal/       xdg-desktop-portal-meridian
    crates/meridian-polkit-agent/ the password dialog polkit asks for
    crates/meridian-daemon/       sound, desktop sounds and brightness over D-Bus
    crates/meridian-dmem/         keeps the focused app's video memory in place
    crates/meridian-recorder/     screen recordings, encoded on the GPU where available
    crates/meridian-stream/       remote display streaming client and host service
    crates/meridian-picture-loader/ sandboxed out-of-process image decoder helper

### Shared libraries and toolkit

    crates/meridian-accent/       the accent color, resolved alike by every part
    crates/meridian-applets/      panel and dock applet definitions and layout
    crates/meridian-apps/         cached app names and icons for Settings
    crates/meridian-canvas/       meridian-canvas-v1 scene nodes, edits and tree
    crates/meridian-config/       TOML settings groups, atomic locked writes and watching
    crates/meridian-config-derive/ derive macros for settings group keys and defaults
    crates/meridian-control/      control socket client and event framing
    crates/meridian-desktop/      desktop entries, MIME types, default apps and launching
    crates/meridian-device/       hardware chassis and device classification
    crates/meridian-dirs/         XDG base directories
    crates/meridian-displays/     display layout storage and configuration command
    crates/meridian-drives/       UDisks2 removable and internal volumes, mounts and safe removal
    crates/meridian-eis/          libei sender client for remote input emulation
    crates/meridian-emoji/        emoji catalog and recent selections
    crates/meridian-face/         shared lock and login screen interface
    crates/meridian-files/        file watching and freedesktop trash support
    crates/meridian-glsl/         build-time GLSL-to-SPIR-V shader compiler
    crates/meridian-i18n/         Fluent catalog runtime and parameterized tr! macro
    crates/meridian-icons/        icon theme lookup and widget glyphs
    crates/meridian-kms/          DRM/KMS display management for the compositor
    crates/meridian-locale/       session Fluent catalog, default tr! macro and catalog checks
    crates/meridian-log/          shared tracing setup for session components
    crates/meridian-loop/         main loop and D-Bus helper runtime
    crates/meridian-malloc/       heap tuning to limit per-thread huge-page growth
    crates/meridian-media/        video and audio decode/encode, demuxing, HTTP/HLS and subtitles
    crates/meridian-modem/        ModemManager state for the shell and settings
    crates/meridian-motion/       spring animations shared by compositor, shell and toolkit
    crates/meridian-mpris/        MPRIS media player state
    crates/meridian-network/      routing-table reachability checks
    crates/meridian-pages/        Settings page index for Search and Settings search
    crates/meridian-paired/       paired streaming devices and trust state
    crates/meridian-picture/      images decoded via meridian-picture-loader
    crates/meridian-pipewire/     PipeWire card, pod and F32LE audio stream helpers
    crates/meridian-protocols/    Meridian's own Wayland protocols, as client and server code
    crates/meridian-realtime/     rtkit scheduling for loops and worker threads
    crates/meridian-renderer/     draws scenes, canvases, text, icons and glass on the GPU
    crates/meridian-services/     shared D-Bus service constants and network link labels
    crates/meridian-style/        typed theme and appearance values for compositor and apps
    crates/meridian-tailscale/    Tailscale state and controls
    crates/meridian-text/         text shaping and glyph layout with the session's fonts
    crates/meridian-themes/       installed themes and wallpapers
    crates/meridian-time/         CLDR date and time formatting
    crates/meridian-toolkit/      UI toolkit for Meridian components and standalone apps
    crates/meridian-typing/       virtual keyboard text and key injection
    crates/meridian-vulkan/       Vulkan device, memory and swapchain helpers
    crates/meridian-watchdog/     systemd readiness and watchdog notifications
    crates/meridian-words/        word frequency lists and input prediction

### Assets, demos, docs, and tests

    crates/meridian-icon-theme/   draws the Meridian icon theme and app icons into data/icons
    crates/meridian-cursor-theme/ builds the cursor themes from SVG sources
    crates/meridian-sound-theme/  synthesizes the sound theme from its notes
    crates/meridian-testing/      a private session for tests: compositor, buses, settings
    crates/meridian-toolkit-demo/ runnable showcase of toolkit widgets and patterns
    crates/meridian-toolkit-book/ example programs printed in docs/toolkit-book
    data/                         desktop entries, services, PAM files, icons, cursors, sounds, fonts
    docs/                         user and contributor guides, docs/hig and docs/toolkit-book mdBooks
    locale/                       Fluent catalogs for the session (en-US and translations)
    packaging/fedora/             RPM spec and systemd presets

## Running

    just build               # release build of all programs, cursor themes and sound theme
    just build-debug         # debug build of all workspace crates
    just run                 # the compositor's debug build, in a window of this session
    just demo                # the toolkit demo in the current session
    just check               # fmt, clippy -D warnings, the settings app's desktop entry
    just test                # every crate's tests with cargo-nextest, plus doc-tests
    just unit-test           # the tests inside the crates, as CI runs them
    just deny                # advisories, licenses and sources of the dependencies
    just icons               # redraw the icon theme into data/icons
    just locale-data         # regenerate data/locale-data.postcard with icu4x-datagen

## Before changing the tricky parts

The tests run a headless compositor on the GPU's render node, with private session and
system buses and settings, and start the programs under test in it. They need a GPU
and its render node, and stop every client they start; a test that leaves one running
keeps its video memory until it is killed. The tests inside the crates
(`just unit-test`) fail without a render node too, unless `MERIDIAN_TESTS_WITHOUT_GPU=1`
says the machine has none: then they draw on lavapipe, Mesa's software Vulkan, and
those of dmabufs, display buffers and explicit sync return early. See [docs/development.md](docs/development.md) for how tests run, how to drive
a headless session, and Meridian's Wayland protocols.

Unsafe code is denied across the workspace. The modules and functions that need it
(PAM in mdm and the lock screen, the VT and DDC/CI ioctls, GPU and PipeWire buffers,
real-time scheduling) say so with `#[expect(unsafe_code, reason = ...)]`, and every
unsafe block carries a `// SAFETY:` comment.

Wayland globals that reach beyond a client's own windows (capture, session lock, input
methods, output power, gamma, data control) return `security::unsandboxed(client)` from
`Binds::can_view`, so sandboxed clients never see them. `Binds::can_view` has no default:
every global explicitly declares whether all clients (`true`) or only unsandboxed clients
(`security::unsandboxed(client)`) can see it.

The session keeps its settings in TOML files, a group to each, whose keys are the
fields of the structs in `crates/meridian-config/src/groups.rs` (see
[docs/settings.md](docs/settings.md)). A key or group renamed loses what users have
set, so they are kept even when a name reads oddly.
