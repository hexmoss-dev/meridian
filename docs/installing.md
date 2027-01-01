# Installing

Packages are built from tagged releases for Fedora, openSUSE, and Arch Linux.
On other distributions, Meridian is built from source with Cargo and installed
with `just`.

## Packages

### Fedora

Fedora 44, 45, and Rawhide packages are built in the
[`sachesi/meridian`](https://copr.fedorainfracloud.org/coprs/sachesi/meridian/)
Copr repository:

    sudo dnf copr enable sachesi/meridian
    sudo dnf install meridian

Installing `meridian` pulls in the core session components, `meridian-stream`,
and the recommended companion apps (`agora`, `blink`, `caret`, `chord`,
`frame`, `locus`, `pulse`, `reel`, `spiral`, and `tally`). To use Meridian's
display manager as well, install `meridian-dm`:

    sudo dnf install meridian-dm

### openSUSE

openSUSE Tumbleweed and Slowroll packages are built in the
[`home:sachesi:meridian`](https://build.opensuse.org/project/show/home:sachesi:meridian)
OBS project. For Slowroll, replace `openSUSE_Tumbleweed` with
`openSUSE_Slowroll`; on `aarch64`, use `openSUSE_Factory_ARM`:

    sudo zypper addrepo https://download.opensuse.org/repositories/home:/sachesi:/meridian/openSUSE_Tumbleweed/home:sachesi:meridian.repo
    sudo zypper refresh
    sudo zypper install meridian

As on Fedora, installing `meridian` pulls in `meridian-stream` and the
recommended companion apps (`agora`, `blink`, `caret`, `chord`, `frame`,
`locus`, `pulse`, `reel`, `spiral`, and `tally`), and `meridian-dm` is
available as a separate package.

### Arch Linux

Arch Linux packages are published on the AUR under the
[`meridian-desktop`](https://aur.archlinux.org/pkgbase/meridian-desktop)
package base, which builds `meridian-desktop`, `meridian-dm`, and
`meridian-stream`:

    git clone https://aur.archlinux.org/meridian-desktop.git
    cd meridian-desktop
    makepkg -si

With an AUR helper, install `meridian-desktop` and optionally `meridian-dm`
and `meridian-stream`. After installing on Arch Linux, enable the optional
system and user units you want:

    sudo systemctl enable --now meridian-dmem.service meridian-ddc.socket
    systemctl --user enable meridian-connect.service

For `meridian-stream`, enable `meridian-stream.service` (user unit) and
`meridian-uinput.socket` (system unit).

Companion apps are published on the AUR under `meridian-*` names:
`meridian-agora`, `meridian-blink`, `meridian-caret`, `meridian-chord`,
`meridian-frame`, `meridian-locus`, `meridian-pulse`, `meridian-reel`,
`meridian-spiral`, and `meridian-tally`.

## Requirements

- A GPU with a Vulkan 1.3 driver supporting dmabuf format modifiers: AMD GCN
  1.0+ on `amdgpu` (RADV), Intel Gen 9+ Skylake onward (ANV), NVIDIA Maxwell+
  on recent drivers or Turing+ on NVK, or mobile GPUs with Vulkan 1.3 Mesa
  drivers (Adreno 6xx+ Turnip, Mali CSF PanVK). Older GPUs without Vulkan 1.3
  (Intel Ivy Bridge to Broadwell, pre-GCN AMD, legacy NVIDIA Kepler, Raspberry
  Pi 4) fall back to CPU rendering via Mesa lavapipe over shared memory, which
  works for headless testing and quick VM trials, not for daily desktop use.
- Linux with systemd, logind, DRM/KMS, and PipeWire: session parts run as
  systemd user units, apps run in per-app scopes, and PipeWire handles audio,
  cameras, and screen sharing.
- Optional newer stack: Linux 6.15+ for `dmem` VRAM priority, Flatpak 1.16+
  for `wp_security_context_v1` sandbox tagging, and Vulkan Video or V4L2 for
  hardware video encoding and decoding (CPU `openh264` fallback).

## What the build needs

- Rust 1.92 or newer, with Cargo
- [`just`](https://github.com/casey/just)
- clang, cmake, and pkg-config
- `glslangValidator` (`glslang`) and `spirv-val` (`spirv-tools`), to compile and
  validate shaders
- the development packages of fontconfig, libinput, libseat, libdrm, GBM,
  libdisplay-info, PipeWire, PAM, systemd's libudev, Wayland and xkbcommon
  (Opus builds via cmake if system Opus headers are absent)
- `desktop-file-utils` (for `just check`) and `libcap` (`setcap`, optional for
  live `just install`)

On Fedora these come from `dnf`; package names follow the tools and libraries
above (`fontconfig-devel`, `libinput-devel`, `glslang`, `spirv-tools`,
`desktop-file-utils` and so on).

At run time a few more things are used when they are there:

- Xwayland 22.1 or later, for X11 apps. Meridian starts and manages it
  itself.
- A Vulkan driver with video encoding, for recording the screen on the
  GPU in H.265 or H.264. Fedora's own Mesa leaves the encoders out; RPM
  Fusion's `mesa-vulkan-drivers-freeworld` has them. Without them, recordings
  are encoded in H.264 on the CPU by openh264, which then has to be
  installed.
- A file manager implementing the file chooser portal. Without one, the GTK
  file chooser is used.
- `xdg-desktop-portal-gtk`, for the portals Meridian does not answer:
  notifications, opening links and files, printing. Without it, sandboxed
  apps have none of them.
- NetworkManager, BlueZ, UPower, power-profiles-daemon, WirePlumber and
  logind, behind the Control Center and Settings. A page or control whose
  service is missing is omitted.

## Building

    just build

This runs a release build of every program (`cargo build --release --locked`)
with `BINDIR` and `LIBEXECDIR` set for the target prefix, then generates the
cursor themes (`meridian-cursor-theme`) and sound theme
(`meridian-sound-theme`). It leaves everything in `target/release`.

## Installing

    sudo just install                          # prefix /usr
    sudo systemctl enable --force meridian-dm  # the login screen, in place of the one there was

`just install` only copies what the build left in `target/release`; it never
builds. The two steps can therefore run as different users, for instance
building in a container and installing on the host from the same folder.

The default prefix is `/usr`. Another one is given as
`sudo just prefix=/usr/local install`. The PAM files, the kernel module list
and the fontconfig file go under `/etc` whatever the prefix, as nothing reads
them from `/usr/local`. Distributions without `/usr/libexec` pass their own, as
`libexec=/usr/lib/meridian`, and `PAM_MODULE_DIR` names where PAM looks for
modules when it is not `/usr/lib64/security`.

What gets installed:

- the programs in the prefix's `bin`: `meridian` (the unprivileged command,
  session launcher, and spawner), `mdm` (the display manager),
  `meridian-greeter`, `meridian-lock`, `meridian-shell`, `meridian-settings`,
  `meridian-recorder` and `meridian-stream`
- the helpers in `libexec`: `meridian-compositor`, `meridian-connect`,
  `meridian-daemon`, `meridian-ddc-helper`, `meridian-dmem`,
  `meridian-keyboard`, `meridian-keyring`, `meridian-picture-loader`,
  `meridian-polkit-agent`, `meridian-stream-serve`, `meridian-uinput-helper`
  and `xdg-desktop-portal-meridian` (`meridian-compositor` and
  `meridian-stream-serve` receive `cap_sys_nice=p` on live installs)
- the portal configuration, the session's desktop entry
  in `wayland-sessions`, the Settings app's desktop entry,
  `meridian-mimeapps.list`, `meridian-xdg-terminals.list`, file-manager desktop
  and item menu entries, and the translations
- the systemd units: `meridian-dm.service`, `meridian-dmem.service`,
  `meridian-ddc.socket`, `meridian-ddc.service`, `meridian-uinput.socket` and
  `meridian-uinput.service` for the system, and for each user the session
  target, `meridian-.service.d/part.conf`,
  `session-meridian\x2dapplets.slice`, the parts of the session (including
  `meridian-connect.service`, disabled by default until Connectivity is
  enabled), and the keyring's sockets
- the PAM services `meridian-login`, `meridian-greeter`, `meridian-lock`,
  `meridian-pin` and `meridian-stream`, and the keyring's PAM module
  `pam_meridian_keyring.so`
- the kernel module list that loads `i2c-dev` for `meridian-ddc-helper` (DDC/CI
  brightness of displays plugged in by cable)
- shell completions for `meridian` in bash, zsh and fish
- the Meridian icon theme (`share/icons/Meridian`) and hicolor desktop icons,
  the four cursor themes (`Meridian`, `Meridian-Light`, `Meridian-Classic` and
  `Meridian-Colour`), and the Meridian sound theme (`share/sounds/Meridian`)
- the on-screen keyboard word lists with their license in
  `share/meridian/words` (`eng.tsv`, `ukr.tsv`, `LICENSE.txt`) and the compiled
  CLDR locale data with its license (`share/meridian/locale-data.postcard` and
  `share/meridian/locale-data-LICENSE.txt`)
- the interface's faces, Manrope and Roboto with their licenses, in
  `share/meridian/fonts`, and `/etc/fonts/conf.d/60-meridian-fonts.conf`,
  which adds that folder to the fonts every program finds

`DESTDIR` stages an install for packaging; the caches (icons, desktop
database, fonts) and the system steps (users, tmpfiles, enabling `meridian-dmem`) are
then left to the package manager.

## The login screen

When installing from Copr, OBS, or the AUR, install the optional `meridian-dm`
package first. `systemctl enable --force meridian-dm` makes mdm, Meridian's
display manager, the one the computer starts, in place of whichever was
enabled. It shows the login screen on every display and starts the session of
whoever logs in. If it fails to start, a text login takes its place on the
first console.

Meridian also appears as a session in other display managers, through
`/usr/share/wayland-sessions/meridian.desktop`, which runs `meridian --session`.

## Trying it without logging in

From a text console, `meridian` runs on the displays directly. Inside another
Wayland or X11 session it opens in a window instead, which is handy for trying
things out:

    just run

runs the debug build that way, with nothing installed. `meridian --outputs 2
--output-size 1280x720` opens two windows, each standing in for a display.

## After an install

The parts of the session keep running the build they started with. A new
build runs after the next login, or once each part is restarted:

    systemctl --user restart meridian-shell meridian-polkit-agent meridian-keyboard meridian-daemon meridian-portal

`meridian-lock` and `meridian-keyring` are better left until the next login:
restarting the keyring locks every keyring until it is unlocked again. The
compositor itself only changes with a new session. See [the session](session.md)
for what each part is.

## Uninstalling

    sudo just uninstall

removes what `install` put in place, with the same prefix. Before that,
enable another display manager if mdm is the one in use.
