# Link against openSUSE's shared libopus by dropping opusic-sys's bundled default.
%bcond_without system_opus
# Install per-subpackage systemd presets directly for standalone repositories;
# pass --without bundled_presets when distribution presets carry these entries.
%bcond_without bundled_presets

# Filter the PAM module from automatic shared-library Provides.
%global __provides_exclude_from ^%{_libdir}/security/.*\\.so$

Name:           meridian
Version:        0.13.0
Release:        0
Summary:        Wayland desktop environment and compositor

# Own crates: GPL-3.0-or-later and (Apache-2.0 OR MIT).
# Statically linked dependency breakdown is installed in LICENSE.dependencies.
License:        (0BSD OR Apache-2.0 OR MIT) AND Apache-2.0 AND (Apache-2.0 OR Apache-2.0 WITH LLVM-exception OR MIT) AND (Apache-2.0 OR GPL-2.0-only) AND (Apache-2.0 OR ISC OR MIT) AND (Apache-2.0 OR MIT) AND (Apache-2.0 OR MIT OR Zlib) AND BSD-2-Clause AND BSD-3-Clause AND GPL-3.0-or-later AND ISC AND MIT AND (MIT OR Unlicense) AND Unicode-3.0 AND Zlib
URL:            https://meridian.hexmoss.org
Source0:        https://github.com/hexmoss-dev/meridian/archive/refs/tags/v%{version}.tar.gz#/%{name}-%{version}.tar.gz
# Offline vendored crate sources produced for each tagged release.
Source1:        https://github.com/hexmoss-dev/meridian/releases/download/v%{version}/%{name}-%{version}-vendor.tar.xz

# seccompiler 0.5 supports x86_64, aarch64, and riscv64 on Linux.
ExclusiveArch:  x86_64 aarch64 riscv64

BuildRequires:  cargo >= 1.92
BuildRequires:  clang-devel
BuildRequires:  desktop-file-utils
BuildRequires:  fontpackages-devel
BuildRequires:  gcc
BuildRequires:  glslang-devel
BuildRequires:  hicolor-icon-theme
BuildRequires:  memory-constraints
BuildRequires:  pkgconfig
BuildRequires:  rust >= 1.92
BuildRequires:  spirv-tools
BuildRequires:  systemd-rpm-macros
BuildRequires:  sysuser-tools
BuildRequires:  pkgconfig(fontconfig)
BuildRequires:  pkgconfig(gbm)
BuildRequires:  pkgconfig(libdisplay-info)
BuildRequires:  pkgconfig(libdrm)
BuildRequires:  pkgconfig(libinput)
BuildRequires:  pkgconfig(libpipewire-0.3)
BuildRequires:  pkgconfig(libseat)
BuildRequires:  pkgconfig(libspa-0.2)
BuildRequires:  pkgconfig(libudev)
BuildRequires:  pkgconfig(pam)
BuildRequires:  pkgconfig(wayland-client)
BuildRequires:  pkgconfig(wayland-server)
BuildRequires:  pkgconfig(xkbcommon)
%if %{with system_opus}
BuildRequires:  pkgconfig(opus) >= 1.5.0
BuildRequires:  python3-base
%else
BuildRequires:  cmake
%endif

Requires:       %{name}-cursor-themes = %{version}-%{release}
Requires:       %{name}-data = %{version}-%{release}
Requires:       %{name}-icon-theme = %{version}-%{release}
Requires:       %{name}-keyring%{?_isa} = %{version}-%{release}
Requires:       %{name}-manrope-fonts = %{version}-%{release}
Requires:       %{name}-picture-loader%{?_isa} = %{version}-%{release}
Requires:       %{name}-portal%{?_isa} = %{version}-%{release}
Requires:       %{name}-sound-theme = %{version}-%{release}
Requires:       dbus-1-common
Requires:       google-roboto-fonts
Requires:       pam
Requires:       polkit
# ash loads libvulkan.so.1 dynamically at run time.
Requires:       libvulkan.so.1()(64bit)
%{?systemd_ordering}

Recommends:     %{name}-stream%{?_isa} = %{version}-%{release}
Recommends:     Mesa-dri
%ifarch aarch64
Recommends:     (libvulkan_freedreno or libvulkan_panfrost or libvulkan_broadcom or libvulkan_radeon or libvulkan_intel or libvulkan_lvp)
%else
Recommends:     (libvulkan_radeon or libvulkan_intel or libvulkan_lvp)
%endif
Recommends:     NetworkManager
Recommends:     agora
Recommends:     blink
Recommends:     bluez
Recommends:     caret
Recommends:     chord
Recommends:     frame
Recommends:     google-noto-coloremoji-fonts
Recommends:     locus
Recommends:     power-profiles-daemon
Recommends:     pulse
Recommends:     reel
Recommends:     spiral
Recommends:     tally
Recommends:     udisks2
Recommends:     upower
Recommends:     wireplumber
Recommends:     xdg-user-dirs
Recommends:     xwayland >= 22.1

Suggests:       %{name}-dm%{?_isa} = %{version}-%{release}
Suggests:       libdav1d7%{?_isa}
Suggests:       libvpx12%{?_isa}
%ifnarch aarch64
Suggests:       libopenh264-8%{?_isa}
%endif

%description
Meridian is a Wayland desktop environment written in Rust with a Vulkan
renderer. This package installs the compositor, session launcher, shell,
screen locker, settings application, authentication agent, on-screen keyboard,
screen recorder, connectivity service, brightness and audio daemon, DDC/CI
helper, and memory management service.

%package dm
Summary:        Display manager and greeter for Meridian
License:        (0BSD OR Apache-2.0 OR MIT) AND Apache-2.0 AND (Apache-2.0 OR Apache-2.0 WITH LLVM-exception OR MIT) AND (Apache-2.0 OR GPL-2.0-only) AND (Apache-2.0 OR MIT) AND (Apache-2.0 OR MIT OR Zlib) AND BSD-2-Clause AND BSD-3-Clause AND GPL-3.0-or-later AND ISC AND MIT AND (MIT OR Unlicense) AND Unicode-3.0 AND Zlib
Requires:       %{name}%{?_isa} = %{version}-%{release}
Requires:       pam
Provides:       service(graphical-login) = %{name}-dm
%{?sysusers_requires}
%{?systemd_ordering}

%description dm
Display manager (mdm) and Wayland greeter for Meridian, including its PAM
service configurations, systemd unit, sysusers entry, and tmpfiles entry.
The service stays disabled on install until enabled with
"systemctl enable --force meridian-dm".

%package keyring
Summary:        Secret keyring daemon and PAM unlock module for Meridian
License:        (Apache-2.0 OR Apache-2.0 WITH LLVM-exception OR MIT) AND (Apache-2.0 OR GPL-2.0-only) AND (Apache-2.0 OR MIT) AND BSD-3-Clause AND GPL-3.0-or-later AND MIT AND (MIT OR Unlicense) AND Unicode-3.0
Requires:       pam%{?_isa}
%{?systemd_ordering}

%description keyring
Socket-activated secret storage and SSH agent daemon for Meridian, along with
pam_meridian_keyring.so to unlock the keyring during login and screen unlock.

%package portal
Summary:        XDG desktop portal backend for Meridian
License:        (0BSD OR Apache-2.0 OR MIT) AND Apache-2.0 AND (Apache-2.0 OR Apache-2.0 WITH LLVM-exception OR MIT) AND (Apache-2.0 OR GPL-2.0-only) AND (Apache-2.0 OR MIT) AND (Apache-2.0 OR MIT OR Zlib) AND BSD-2-Clause AND BSD-3-Clause AND GPL-3.0-or-later AND ISC AND MIT AND (MIT OR Unlicense) AND Unicode-3.0 AND Zlib
Requires:       %{name}%{?_isa} = %{version}-%{release}
Requires:       dbus-1-common
Requires:       xdg-desktop-portal
Recommends:     xdg-desktop-portal-gtk
%{?systemd_ordering}

%description portal
Portal backend implementing access, clipboard, global shortcuts, inhibit,
input capture, remote desktop, screencast, screenshot, secret, settings, and
wallpaper interfaces for sandboxed applications running under Meridian.

%package stream
Summary:        Remote display streaming client and host service for Meridian
License:        Apache-2.0 AND (Apache-2.0 OR Apache-2.0 WITH LLVM-exception OR MIT) AND (Apache-2.0 OR GPL-2.0-only) AND (Apache-2.0 OR MIT) AND (Apache-2.0 OR MIT OR Zlib) AND BSD-2-Clause AND BSD-3-Clause AND GPL-3.0-or-later AND ISC AND MIT AND (MIT OR Unlicense) AND Unicode-3.0
Requires:       pam
# ash loads libvulkan.so.1 dynamically at run time.
Requires:       libvulkan.so.1()(64bit)
Recommends:     %{name}-keyring%{?_isa} = %{version}-%{release}
%ifarch aarch64
Recommends:     (libvulkan_freedreno or libvulkan_panfrost or libvulkan_broadcom or libvulkan_radeon or libvulkan_intel or libvulkan_lvp)
%else
Recommends:     (libvulkan_radeon or libvulkan_intel or libvulkan_lvp)
%endif
Suggests:       libdav1d7%{?_isa}
Suggests:       libvpx12%{?_isa}
%ifnarch aarch64
Suggests:       libopenh264-8%{?_isa}
%endif
%{?systemd_ordering}

%description stream
Streaming player and host daemon for sharing a Meridian display with paired
devices, including its PAM configuration and socket-activated virtual gamepad
helper.

%package picture-loader
Summary:        Sandboxed out-of-process image decoder helper for Meridian
License:        (0BSD OR Apache-2.0 OR MIT) AND (Apache-2.0 OR Apache-2.0 WITH LLVM-exception OR MIT) AND (Apache-2.0 OR BSD-2-Clause OR MIT) AND (Apache-2.0 OR BSD-3-Clause) AND (Apache-2.0 OR MIT) AND (Apache-2.0 OR MIT OR Zlib) AND BSD-2-Clause AND BSD-3-Clause AND (BSD-3-Clause OR MIT) AND ISC AND MIT AND (MIT OR Unlicense) AND Unicode-3.0 AND Zlib
Suggests:       libdav1d7%{?_isa}
Suggests:       libvpx12%{?_isa}
%ifnarch aarch64
Suggests:       libopenh264-8%{?_isa}
%endif

%description picture-loader
Standalone executable that decodes untrusted image and media poster bytes
inside a Landlock and seccomp sandbox for Meridian and meridian-toolkit
applications.

%package data
Summary:        Locale data, word lists, and translations for Meridian
License:        GPL-3.0-or-later AND Unicode-3.0 AND CC-BY-SA-4.0
BuildArch:      noarch

%description data
Architecture-independent CLDR locale data, on-screen keyboard word frequency
lists, and Fluent translation catalogs for Meridian.

%package icon-theme
Summary:        Icon theme for Meridian
License:        GPL-3.0-or-later
BuildArch:      noarch
Requires:       hicolor-icon-theme >= 0.17

%description icon-theme
Default icon theme and hicolor application and action icons for Meridian.

%package cursor-themes
Summary:        Cursor themes for Meridian
License:        GPL-3.0-or-later
BuildArch:      noarch

%description cursor-themes
Meridian, Meridian-Light, Meridian-Classic, and Meridian-Colour Xcursor
themes.

%package sound-theme
Summary:        Sound theme for Meridian
License:        GPL-3.0-or-later
BuildArch:      noarch

%description sound-theme
Default system event sound theme for Meridian.

%package manrope-fonts
Summary:        Manrope variable sans-serif font packaged for Meridian
License:        OFL-1.1
BuildArch:      noarch
%{?reconfigure_fonts_prereq}

%description manrope-fonts
Variable-weight Manrope font installed as Meridian's primary interface
typeface.

%package bash-completion
Summary:        Bash completion for Meridian
License:        GPL-3.0-or-later
BuildArch:      noarch
Requires:       %{name} = %{version}-%{release}
Supplements:    (%{name} and bash-completion)

%description bash-completion
Bash shell completion definitions for the meridian command.

%package zsh-completion
Summary:        Zsh completion for Meridian
License:        GPL-3.0-or-later
BuildArch:      noarch
Requires:       %{name} = %{version}-%{release}
Supplements:    (%{name} and zsh)

%description zsh-completion
Zsh shell completion definitions for the meridian command.

%package fish-completion
Summary:        Fish completion for Meridian
License:        GPL-3.0-or-later
BuildArch:      noarch
Requires:       %{name} = %{version}-%{release}
Supplements:    (%{name} and fish)

%description fish-completion
Fish shell completion definitions for the meridian command.

%package spiral-integration
Summary:        File manager menu entries for Meridian
License:        GPL-3.0-or-later
BuildArch:      noarch
Requires:       %{name} = %{version}-%{release}
Supplements:    (%{name} and spiral)

%description spiral-integration
Desktop and item context menu entries under %{_datadir}/spiral connecting
Meridian settings with spiral.

%prep
%autosetup -n %{name}-%{version} -b 1
# Upstream crates occasionally ship executable source files whose #![...]
# attributes trip brp-mangle-shebangs when copied into debugsource.
find vendor -type f \( -name '*.rs' -o -name '*.c' -o -name '*.h' \) -perm /111 -exec chmod -x {} +
%if %{with system_opus}
# opus 0.4 enables opusic-sys's bundled default unconditionally; drop it and
# remove the bundled C tree so pkg-config resolves openSUSE's shared libopus.
python3 - <<'PY'
import glob, hashlib, json, pathlib, shutil
manifests = sorted(glob.glob("vendor/opusic-sys*/Cargo.toml"))
if not manifests:
    raise SystemExit("no vendored opusic-sys crate found")
for manifest_str in manifests:
    manifest = pathlib.Path(manifest_str)
    original = manifest.read_text(encoding="utf-8")
    updated = original.replace('default = ["bundled"]', "default = []", 1)
    if updated == original:
        raise SystemExit(f"expected bundled default feature in {manifest}")
    manifest.write_text(updated, encoding="utf-8")
    bundled_dir = manifest.parent / "opus"
    if bundled_dir.is_dir():
        shutil.rmtree(bundled_dir)
    checksum_path = manifest.parent / ".cargo-checksum.json"
    checksum = json.loads(checksum_path.read_text(encoding="utf-8"))
    files = {k: v for k, v in checksum["files"].items() if not k.startswith("opus/")}
    files["Cargo.toml"] = hashlib.sha256(updated.encode("utf-8")).hexdigest()
    checksum["files"] = files
    checksum_path.write_text(json.dumps(checksum, separators=(",", ":")), encoding="utf-8")
PY
%endif

%build
# Limit concurrent thin-LTO debuginfo=1 rustc links by available worker memory.
%limit_build -m 6144
export CARGO_BUILD_JOBS="%{_smp_build_ncpus}"
export CARGO_HOME="$PWD/.cargo-home"
# Source0 tracks .cargo/config.toml for [env], overwriting Source1's vendor config.
mkdir -p "$CARGO_HOME"
cat > "$CARGO_HOME/config.toml" <<'EOF'
[source.crates-io]
replace-with = "vendored-sources"

[source.vendored-sources]
directory = "vendor"
EOF
# Undo -flto=auto from optflags so C archives built by cc-rs link cleanly with rustc.
export CFLAGS="%{optflags} -fno-lto"
export CXXFLAGS="%{optflags} -fno-lto"
# Line-table debuginfo preserves -debuginfo/-debugsource packages with half the link memory.
export RUSTFLAGS="-C debuginfo=1 -C strip=none -C link-arg=-Wl,-z,relro,-z,now"
export BINDIR="%{_bindir}"
export LIBEXECDIR="%{_libexecdir}"
export POLKIT_AGENT_HELPER="%{_libexecdir}/polkit-1/polkit-agent-helper-1"
# meridian-cursor-theme and meridian-sound-theme only run during build to
# render cursor bitmaps and Ogg Vorbis files; neither binary is packaged.
# system_opus drops opusic-sys's bundled/cmake feature, updating Cargo.lock offline.
cargo build --release --offline \
  -p meridian \
  -p meridian-connect \
  -p meridian-cursor-theme \
  -p meridian-daemon \
  -p meridian-dm \
  -p meridian-dmem \
  -p meridian-greeter \
  -p meridian-keyboard \
  -p meridian-keyring \
  -p meridian-keyring-pam \
  -p meridian-lock \
  -p meridian-picture-loader \
  -p meridian-polkit-agent \
  -p meridian-portal \
  -p meridian-recorder \
  -p meridian-settings \
  -p meridian-shell \
  -p meridian-sound-theme \
  -p meridian-stream

target/release/meridian-cursor-theme data/cursors target/release/icons
target/release/meridian-sound-theme data/sounds/sounds.toml target/release/sounds

cargo tree --offline --workspace \
  --edges=no-build,no-dev,no-proc-macro --prefix=none --format '{l}: {p}' \
  | sed 's/ (\*)$//' | sort -u > LICENSE.dependencies
cargo tree --offline --package=meridian-picture-loader \
  --edges=no-build,no-dev,no-proc-macro --prefix=none --format '{l}: {p}' \
  | sed 's/ (\*)$//' | sort -u > LICENSE.dependencies.picture-loader
chmod 0644 LICENSE.dependencies LICENSE.dependencies.picture-loader

%sysusers_generate_pre data/meridian-dm.sysusers meridian-dm meridian-dm.conf

%install
render_template() {
  sed \
    -e 's|@bindir@|%{_bindir}|g' \
    -e 's|@libexecdir@|%{_libexecdir}|g' \
    -e 's|@datadir@|%{_datadir}|g' \
    "$1" | install -Dpm 0644 /dev/stdin "$2"
}

for program in mdm meridian meridian-greeter meridian-lock meridian-recorder \
               meridian-settings meridian-shell meridian-stream; do
  install -Dpm 0755 "target/release/${program}" "%{buildroot}%{_bindir}/${program}"
done

for helper in meridian-compositor meridian-connect meridian-daemon \
              meridian-ddc-helper meridian-dmem meridian-keyboard \
              meridian-keyring meridian-picture-loader \
              meridian-polkit-agent meridian-stream-serve \
              meridian-uinput-helper xdg-desktop-portal-meridian; do
  install -Dpm 0755 "target/release/${helper}" "%{buildroot}%{_libexecdir}/${helper}"
done

install -Dpm 0755 target/release/libpam_meridian_keyring.so \
  %{buildroot}%{_libdir}/security/pam_meridian_keyring.so

target/release/meridian completions bash \
  | install -Dpm 0644 /dev/stdin %{buildroot}%{_datadir}/bash-completion/completions/meridian
target/release/meridian completions zsh \
  | install -Dpm 0644 /dev/stdin %{buildroot}%{_datadir}/zsh/site-functions/_meridian
target/release/meridian completions fish \
  | install -Dpm 0644 /dev/stdin %{buildroot}%{_datadir}/fish/vendor_completions.d/meridian.fish

install -Dpm 0644 data/meridian.portal \
  %{buildroot}%{_datadir}/xdg-desktop-portal/portals/meridian.portal
install -Dpm 0644 data/meridian-portals.conf \
  %{buildroot}%{_datadir}/xdg-desktop-portal/meridian-portals.conf

install -Dpm 0644 data/locale-data.postcard \
  %{buildroot}%{_datadir}/meridian/locale-data.postcard
install -Dpm 0644 -t %{buildroot}%{_datadir}/meridian/words data/words/*.tsv
cp -p data/words/LICENSE.txt words-LICENSE.txt

install -Dpm 0644 'data/fonts/Manrope[wght].ttf' \
  '%{buildroot}%{_ttfontsdir}/meridian-manrope/Manrope[wght].ttf'

for service in meridian-lock meridian-stream meridian-login meridian-greeter meridian-pin; do
  install -Dpm 0644 "data/${service}.pam" "%{buildroot}%{_pam_vendordir}/${service}"
done

install -Dpm 0644 data/meridian-dm.sysusers %{buildroot}%{_sysusersdir}/meridian-dm.conf
install -Dpm 0644 data/meridian-dm.tmpfiles %{buildroot}%{_tmpfilesdir}/meridian-dm.conf
install -dpm 0750 %{buildroot}%{_sharedstatedir}/meridian-greeter
install -dpm 0700 %{buildroot}%{_sharedstatedir}/meridian-dm

for unit in meridian-dm meridian-dmem meridian-ddc meridian-uinput; do
  render_template "data/${unit}.service.in" "%{buildroot}%{_unitdir}/${unit}.service"
done
for socket in meridian-ddc meridian-uinput; do
  install -Dpm 0644 "data/${socket}.socket" "%{buildroot}%{_unitdir}/${socket}.socket"
done
install -Dpm 0644 data/meridian-i2c.conf %{buildroot}%{_modulesloaddir}/meridian-i2c.conf

install -Dpm 0644 data/meridian-session.target \
  %{buildroot}%{_userunitdir}/meridian-session.target
install -Dpm 0644 data/meridian-.service.d/part.conf \
  %{buildroot}%{_userunitdir}/meridian-.service.d/part.conf
install -Dpm 0644 'data/session-meridian\x2dapplets.slice' \
  '%{buildroot}%{_userunitdir}/session-meridian\x2dapplets.slice'
for unit in meridian-shell meridian-lock meridian-polkit-agent meridian-keyboard \
            meridian-daemon meridian-connect meridian-portal meridian-stream \
            meridian-keyring; do
  render_template "data/${unit}.service.in" "%{buildroot}%{_userunitdir}/${unit}.service"
done
for socket in meridian-keyring meridian-keyring-ssh; do
  install -Dpm 0644 "data/${socket}.socket" "%{buildroot}%{_userunitdir}/${socket}.socket"
done

%if %{with bundled_presets}
install -Dpm 0644 packaging/fedora/90-meridian.preset \
  %{buildroot}%{_presetdir}/90-meridian.preset
install -Dpm 0644 packaging/fedora/90-meridian-keyring.preset \
  %{buildroot}%{_userpresetdir}/90-meridian-keyring.preset
install -Dpm 0644 packaging/fedora/90-meridian-stream.preset \
  %{buildroot}%{_presetdir}/90-meridian-stream.preset
install -Dpm 0644 packaging/fedora/90-meridian-stream-user.preset \
  %{buildroot}%{_userpresetdir}/90-meridian-stream.preset
%endif

render_template data/meridian.desktop.in \
  %{buildroot}%{_datadir}/wayland-sessions/meridian.desktop
render_template data/org.hexmoss.meridian.Settings.desktop.in \
  %{buildroot}%{_datadir}/applications/org.hexmoss.meridian.Settings.desktop
install -Dpm 0644 data/meridian-mimeapps.list \
  %{buildroot}%{_datadir}/applications/meridian-mimeapps.list
install -Dpm 0644 data/meridian-xdg-terminals.list \
  %{buildroot}%{_datadir}/xdg-terminal-exec/meridian-xdg-terminals.list

for entry in meridian-background meridian-displays; do
  render_template "data/desktop-menu/${entry}.desktop.in" \
    "%{buildroot}%{_datadir}/spiral/desktop-menu/${entry}.desktop"
done
render_template data/item-menu/meridian-wallpaper.desktop.in \
  %{buildroot}%{_datadir}/spiral/item-menu/meridian-wallpaper.desktop

install -Dpm 0644 data/icons/screen-time-symbolic.svg \
  %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/screen-time-symbolic.svg
for icon in data/icons/*.svg; do
  install -Dpm 0644 "$icon" \
    "%{buildroot}%{_datadir}/icons/hicolor/scalable/actions/$(basename "$icon")"
done
for icon in data/icons/apps/*.svg; do
  case "$icon" in
    *-symbolic.svg) kind=symbolic ;;
    *) kind=scalable ;;
  esac
  install -Dpm 0644 "$icon" \
    "%{buildroot}%{_datadir}/icons/hicolor/${kind}/apps/$(basename "$icon")"
done

install -dpm 0755 %{buildroot}%{_datadir}/icons/Meridian
cp -a data/icons/Meridian/. %{buildroot}%{_datadir}/icons/Meridian/
rm -rf %{buildroot}%{_datadir}/icons/Meridian/cursors
cp -a target/release/icons/. %{buildroot}%{_datadir}/icons/
chmod -R u=rwX,go=rX \
  %{buildroot}%{_datadir}/icons/Meridian \
  %{buildroot}%{_datadir}/icons/Meridian-Light \
  %{buildroot}%{_datadir}/icons/Meridian-Classic \
  %{buildroot}%{_datadir}/icons/Meridian-Colour

install -dpm 0755 %{buildroot}%{_datadir}/sounds
cp -a target/release/sounds/. %{buildroot}%{_datadir}/sounds/
chmod -R u=rwX,go=rX %{buildroot}%{_datadir}/sounds/Meridian

render_template data/org.hexmoss.meridian.Daemon.service.in \
  %{buildroot}%{_datadir}/dbus-1/services/org.hexmoss.meridian.Daemon.service
render_template data/org.freedesktop.impl.portal.desktop.meridian.service.in \
  %{buildroot}%{_datadir}/dbus-1/services/org.freedesktop.impl.portal.desktop.meridian.service

# English strings are compiled in; tag runtime Fluent catalogs with %%lang.
: > meridian-data.lang
for catalog in locale/*/meridian.ftl crates/meridian-toolkit/locale/*/meridian-toolkit.ftl; do
  lang=$(basename "$(dirname "$catalog")")
  [ "$lang" = "en-US" ] && continue
  rpm_lang="${lang//-/_}"
  filename=$(basename "$catalog")
  install -Dpm 0644 "$catalog" "%{buildroot}%{_datadir}/locale/${lang}/${filename}"
  if [ "${rpm_lang}" != "${lang}" ]; then
    echo "%%lang(${rpm_lang}) %%dir %{_datadir}/locale/${lang}" >> meridian-data.lang
  fi
  echo "%%lang(${rpm_lang}) %{_datadir}/locale/${lang}/${filename}" >> meridian-data.lang
done
sort -u -o meridian-data.lang meridian-data.lang
# Clear inherited setgid or default ACL bits on staged directories outside /var/lib.
find %{buildroot} -type d ! -path '%{buildroot}%{_sharedstatedir}/meridian-*' -exec chmod 00755 {} +

%check
desktop-file-validate %{buildroot}%{_datadir}/applications/org.hexmoss.meridian.Settings.desktop
for entry in \
  %{buildroot}%{_datadir}/wayland-sessions/meridian.desktop \
  %{buildroot}%{_datadir}/spiral/desktop-menu/meridian-background.desktop \
  %{buildroot}%{_datadir}/spiral/desktop-menu/meridian-displays.desktop \
  %{buildroot}%{_datadir}/spiral/item-menu/meridian-wallpaper.desktop; do
  test -s "$entry"
  ! grep -q '@[a-z]*dir@' "$entry"
  check_copy="$(mktemp --suffix=.desktop)"
  sed -e '/^DesktopNames=/d' -e '/^OnlyShowIn=meridian;$/d' "$entry" > "$check_copy"
  desktop-file-validate "$check_copy"
  rm -f "$check_copy"
done

%pre
%service_add_pre meridian-dmem.service meridian-ddc.socket meridian-ddc.service
%systemd_user_pre meridian-connect.service

%post
%service_add_post meridian-dmem.service meridian-ddc.socket meridian-ddc.service
%systemd_user_post meridian-connect.service

%preun
%service_del_preun meridian-dmem.service meridian-ddc.socket meridian-ddc.service
%systemd_user_preun meridian-connect.service

%postun
%service_del_postun_with_restart meridian-dmem.service meridian-ddc.socket meridian-ddc.service
%systemd_user_postun_with_restart meridian-connect.service

%pre dm -f meridian-dm.pre
%service_add_pre meridian-dm.service

%post dm
%service_add_post meridian-dm.service

%preun dm
%service_del_preun meridian-dm.service

# Leave meridian-dm.service untouched on upgrade so active sessions survive.
%postun dm
%service_del_postun_without_restart meridian-dm.service

%pre keyring
%systemd_user_pre meridian-keyring.socket meridian-keyring-ssh.socket

%post keyring
%systemd_user_post meridian-keyring.socket meridian-keyring-ssh.socket

%preun keyring
%systemd_user_preun meridian-keyring.socket meridian-keyring-ssh.socket

# Keep the running keyring alive across upgrades so open secrets stay unlocked.
%postun keyring
%systemd_user_postun meridian-keyring.socket meridian-keyring-ssh.socket

%pre stream
%service_add_pre meridian-uinput.socket meridian-uinput.service
%systemd_user_pre meridian-stream.service

%post stream
%service_add_post meridian-uinput.socket meridian-uinput.service
%systemd_user_post meridian-stream.service

%preun stream
%service_del_preun meridian-uinput.socket meridian-uinput.service
%systemd_user_preun meridian-stream.service

%postun stream
%service_del_postun_with_restart meridian-uinput.socket meridian-uinput.service
%systemd_user_postun_with_restart meridian-stream.service

%{?reconfigure_fonts_scriptlets:%reconfigure_fonts_scriptlets -n %{name}-manrope-fonts}

%files
%license LICENSE
%license LICENSE.dependencies
%doc README.md
%{_bindir}/meridian
%{_bindir}/meridian-lock
%{_bindir}/meridian-recorder
%{_bindir}/meridian-settings
%{_bindir}/meridian-shell
%caps(cap_sys_nice=p) %{_libexecdir}/meridian-compositor
%{_libexecdir}/meridian-connect
%{_libexecdir}/meridian-daemon
%{_libexecdir}/meridian-ddc-helper
%{_libexecdir}/meridian-dmem
%{_libexecdir}/meridian-keyboard
%{_libexecdir}/meridian-polkit-agent
%{_pam_vendordir}/meridian-lock
%dir %{_modulesloaddir}
%{_modulesloaddir}/meridian-i2c.conf
%{_unitdir}/meridian-dmem.service
%{_unitdir}/meridian-ddc.socket
%{_unitdir}/meridian-ddc.service
%{_userunitdir}/meridian-session.target
%dir %{_userunitdir}/meridian-.service.d
%{_userunitdir}/meridian-.service.d/part.conf
%{_userunitdir}/session-meridian\\x2dapplets.slice
%{_userunitdir}/meridian-connect.service
%{_userunitdir}/meridian-daemon.service
%{_userunitdir}/meridian-keyboard.service
%{_userunitdir}/meridian-lock.service
%{_userunitdir}/meridian-polkit-agent.service
%{_userunitdir}/meridian-shell.service
%if %{with bundled_presets}
%{_presetdir}/90-meridian.preset
%endif
%dir %{_datadir}/wayland-sessions
%{_datadir}/wayland-sessions/meridian.desktop
%{_datadir}/applications/org.hexmoss.meridian.Settings.desktop
%{_datadir}/applications/meridian-mimeapps.list
%dir %{_datadir}/xdg-terminal-exec
%{_datadir}/xdg-terminal-exec/meridian-xdg-terminals.list
%{_datadir}/dbus-1/services/org.hexmoss.meridian.Daemon.service

%files dm
%license LICENSE
%license LICENSE.dependencies
%{_bindir}/mdm
%{_bindir}/meridian-greeter
%{_pam_vendordir}/meridian-greeter
%{_pam_vendordir}/meridian-login
%{_pam_vendordir}/meridian-pin
%{_sysusersdir}/meridian-dm.conf
%{_tmpfilesdir}/meridian-dm.conf
%{_unitdir}/meridian-dm.service
%ghost %dir %attr(0750,meridian-greeter,meridian-greeter) %{_sharedstatedir}/meridian-greeter
%ghost %dir %attr(0700,root,root) %{_sharedstatedir}/meridian-dm

%files keyring
%license LICENSE
%license LICENSE.dependencies
%{_libexecdir}/meridian-keyring
%{_libdir}/security/pam_meridian_keyring.so
%{_userunitdir}/meridian-keyring.service
%{_userunitdir}/meridian-keyring.socket
%{_userunitdir}/meridian-keyring-ssh.socket
%if %{with bundled_presets}
%{_userpresetdir}/90-meridian-keyring.preset
%endif

%files portal
%license LICENSE
%license LICENSE.dependencies
%{_libexecdir}/xdg-desktop-portal-meridian
%{_userunitdir}/meridian-portal.service
%{_datadir}/dbus-1/services/org.freedesktop.impl.portal.desktop.meridian.service
%dir %{_datadir}/xdg-desktop-portal
%dir %{_datadir}/xdg-desktop-portal/portals
%{_datadir}/xdg-desktop-portal/portals/meridian.portal
%{_datadir}/xdg-desktop-portal/meridian-portals.conf

%files stream
%license LICENSE
%license LICENSE.dependencies
%{_bindir}/meridian-stream
%caps(cap_sys_nice=p) %{_libexecdir}/meridian-stream-serve
%{_libexecdir}/meridian-uinput-helper
%{_pam_vendordir}/meridian-stream
%{_unitdir}/meridian-uinput.socket
%{_unitdir}/meridian-uinput.service
%{_userunitdir}/meridian-stream.service
%if %{with bundled_presets}
%{_presetdir}/90-meridian-stream.preset
%{_userpresetdir}/90-meridian-stream.preset
%endif

%files picture-loader
%license crates/meridian-picture-loader/LICENSE-MIT
%license crates/meridian-picture-loader/LICENSE-APACHE
%license LICENSE.dependencies.picture-loader
%{_libexecdir}/meridian-picture-loader

%files data -f meridian-data.lang
%license LICENSE
%license data/locale-data-LICENSE.txt
%license words-LICENSE.txt
%dir %{_datadir}/meridian
%{_datadir}/meridian/locale-data.postcard
%dir %{_datadir}/meridian/words
%lang(en) %{_datadir}/meridian/words/eng.tsv
%lang(uk) %{_datadir}/meridian/words/ukr.tsv

%files icon-theme
%license LICENSE
%{_datadir}/icons/hicolor/scalable/actions/control-center-symbolic.svg
%{_datadir}/icons/hicolor/scalable/actions/display-brightness-auto-symbolic.svg
%{_datadir}/icons/hicolor/scalable/actions/display-hdr-symbolic.svg
%{_datadir}/icons/hicolor/scalable/actions/file-transfer-symbolic.svg
%{_datadir}/icons/hicolor/scalable/actions/keep-awake-symbolic.svg
%{_datadir}/icons/hicolor/scalable/actions/keyboard-floating-symbolic.svg
%{_datadir}/icons/hicolor/scalable/actions/network-mesh-symbolic.svg
%{_datadir}/icons/hicolor/scalable/actions/preferences-desktop-multitasking-symbolic.svg
%{_datadir}/icons/hicolor/scalable/actions/screen-time-symbolic.svg
%{_datadir}/icons/hicolor/scalable/actions/system-monitor-symbolic.svg
%{_datadir}/icons/hicolor/scalable/actions/torch-symbolic.svg
%{_datadir}/icons/hicolor/scalable/apps/meridian.svg
%{_datadir}/icons/hicolor/scalable/apps/org.hexmoss.meridian.Settings.svg
%{_datadir}/icons/hicolor/scalable/apps/screen-time-symbolic.svg
%{_datadir}/icons/hicolor/symbolic/apps/meridian-symbolic.svg
%{_datadir}/icons/hicolor/symbolic/apps/org.hexmoss.meridian.Settings-symbolic.svg
%{_datadir}/icons/Meridian/
%exclude %{_datadir}/icons/Meridian/cursors
%ghost %attr(0644,root,root) %{_datadir}/icons/Meridian/icon-theme.cache

%files cursor-themes
%license LICENSE
%dir %{_datadir}/icons/Meridian
%{_datadir}/icons/Meridian/cursors/
%{_datadir}/icons/Meridian-Light/
%{_datadir}/icons/Meridian-Classic/
%{_datadir}/icons/Meridian-Colour/

%files sound-theme
%license LICENSE
%dir %{_datadir}/sounds
%{_datadir}/sounds/Meridian/

%files manrope-fonts
%license data/fonts/Manrope-OFL.txt
%dir %{_ttfontsdir}
%dir %{_ttfontsdir}/meridian-manrope
%{_ttfontsdir}/meridian-manrope/Manrope\[wght\].ttf

%files bash-completion
%dir %{_datadir}/bash-completion
%dir %{_datadir}/bash-completion/completions
%{_datadir}/bash-completion/completions/meridian

%files zsh-completion
%dir %{_datadir}/zsh
%dir %{_datadir}/zsh/site-functions
%{_datadir}/zsh/site-functions/_meridian

%files fish-completion
%dir %{_datadir}/fish
%dir %{_datadir}/fish/vendor_completions.d
%{_datadir}/fish/vendor_completions.d/meridian.fish

%files spiral-integration
%dir %{_datadir}/spiral
%dir %{_datadir}/spiral/desktop-menu
%{_datadir}/spiral/desktop-menu/meridian-background.desktop
%{_datadir}/spiral/desktop-menu/meridian-displays.desktop
%dir %{_datadir}/spiral/item-menu
%{_datadir}/spiral/item-menu/meridian-wallpaper.desktop

%changelog
* Sat Jan 02 2027 sachesi <xsachesi@pm.me> - 0.13.0-0
- Add session and toolkit Fluent catalogs plus localized desktop entries for de, es, fr, it, ja, ko, pl, pt-BR, and zh-CN alongside en-US, ru, and uk, and make Workspace Squares the default top-panel workspace indicator
- Add GlobalShortcuts portal integration, pointer lock and relative pointer motion, RGBA bitmap cursors, Sender::export_window and export_window_on, FrameSink transforms with triple-buffered SHM, visibility-paced periodic subscriptions, SettingsDialog::into_body and into_extra_window, and Page::action_pill_clearance in meridian-toolkit, and handle --help and --version before connecting to Wayland or D-Bus
- Defer Vulkan heap and staging frees past queue submit, skip inactive blur pyramid downsamples, cache privacy-blackout capture glass panes, reuse scene and glass draw scratch buffers, batch native-density window thumbnails with multi-step downsampling, prefetch HLS segments in the background, and move window screenshots, wl_shm readbacks, KMS display power-off, and Xcursor loading off the main thread
- Enforce lock-screen isolation by covering abandoned locks immediately and blocking EIS input, data-control clipboard, and remote-desktop clipboard while locked; detect sandboxed Wayland peers via SO_PEERCRED, verify Flatpak host instance identity, isolate keyring D-Bus signals per sandbox, enforce PAM account checks with PIN mutation throttling, cap control-socket idle time and command turns, and bound LAN pairing handshakes
- Apply lowered hdr-peak overrides to HDR_OUTPUT_METADATA, match monitors missing an EDID serial by connector, retain recent key-press serials for rapid popup grabs, scale outgoing DepthPeel clip rectangles with workspace travel, paint solid fallback fills on suppressed window snapshots, suppress inhibited idle notifications, honor negotiated PipeWire maxFramerate, and exit meridian-daemon with status 1 when its bus name is taken

* Fri Jan 01 2027 sachesi <xsachesi@pm.me> - 0.12.1-0
- Add programmatic toast dismissal (Sender::clear_toast and clear_toast_on) and above-modal toast layering (Sender::toast_above_modal* and Body::toast_above_modal) with AT-SPI scope exposure in meridian-toolkit
- Add synchronous clipboard presence queries on Sender, Entry::on_paste and TextArea::on_paste callbacks with native paste fallback, video decoder trait and buffer re-exports from meridian_toolkit::video, and web-browser symbolic icon links in the Meridian icon theme
- Attach xdg-desktop-portal-meridian lazily and via runtime-directory inotify watching when started before the Wayland compositor socket appears (consulting systemd's user environment on restarts), and drop removed D-Bus handlers outside the bus objects borrow on shutdown
- Verify VA-API driver VLD profile support per render node on open and defer recording video decode errors until CPU fallback fails
- Paint opaque theme-polarity fallback surfaces for unfrosted intra-window and compositor canvas glass panes, adapt check, radio, slider, and RichText highlight contrast on accent surfaces, fade overflowing SettingsDialog scroll edges, reserve top shadow room on the Connectivity Shelf, keep active Workspace Bars slabs aligned with inactive slabs, and bump zbus for RUSTSEC-2026-0752

* Thu Dec 31 2026 sachesi <xsachesi@pm.me> - 0.12.0-0
- Package Meridian 0.12.0 for openSUSE OBS with modular subpackages, offline vendored crate builds, unbundled libopus, and system font integration
