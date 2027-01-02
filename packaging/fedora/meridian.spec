# Link against Fedora's shared libopus by dropping opusic-sys's bundled default.
%bcond system_opus 1
# Install per-subpackage systemd presets directly for standalone repositories;
# pass --without bundled_presets when distribution presets carry these entries.
%bcond bundled_presets 1

# Filter the PAM module from automatic shared-library Provides.
%global __provides_exclude_from ^%{_libdir}/security/.*\\.so$
# Line-table debuginfo preserves -debuginfo/-debugsource packages with half the link memory.
%global rustflags_debuginfo 1

Name:           meridian
Version:        0.13.0
Release:        1%{?dist}
Summary:        Wayland desktop environment and compositor

# Own crates: GPL-3.0-or-later and (Apache-2.0 OR MIT).
# Statically linked dependency breakdown is installed in LICENSE.dependencies.
License:        (0BSD OR Apache-2.0 OR MIT) AND Apache-2.0 AND (Apache-2.0 OR Apache-2.0 WITH LLVM-exception OR MIT) AND (Apache-2.0 OR GPL-2.0-only) AND (Apache-2.0 OR ISC OR MIT) AND (Apache-2.0 OR MIT) AND (Apache-2.0 OR MIT OR Zlib) AND BSD-2-Clause AND BSD-3-Clause AND GPL-3.0-or-later AND ISC AND MIT AND (MIT OR Unlicense) AND Unicode-3.0 AND Zlib
URL:            https://meridian.hexmoss.org
Source0:        https://github.com/hexmoss-dev/meridian/archive/refs/tags/v%{version}.tar.gz#/%{name}-%{version}.tar.gz
# Offline vendored crate sources produced for each tagged release.
Source1:        https://github.com/hexmoss-dev/meridian/releases/download/v%{version}/%{name}-%{version}-vendor.tar.xz
# Per-subpackage systemd presets so each %%post finds its rules in any order.
Source2:        90-meridian.preset
Source3:        90-meridian-keyring.preset
Source4:        90-meridian-stream.preset
Source5:        90-meridian-stream-user.preset

# seccompiler 0.5 supports x86_64, aarch64, and riscv64 on Linux.
ExclusiveArch:  x86_64 aarch64 riscv64

BuildRequires:  cargo-rpm-macros >= 24
BuildRequires:  clang-devel
BuildRequires:  desktop-file-utils
BuildRequires:  fonts-filesystem
BuildRequires:  gcc
BuildRequires:  glslang
BuildRequires:  rust >= 1.92
BuildRequires:  spirv-tools
BuildRequires:  systemd-rpm-macros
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
BuildRequires:  python3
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
Requires:       dbus-common
Requires:       google-roboto-fonts
Requires:       pam
Requires:       polkit
# ash loads libvulkan.so.1 dynamically at run time.
Requires:       vulkan-loader%{?_isa}
%{?systemd_ordering}

Recommends:     %{name}-stream%{?_isa} = %{version}-%{release}
Recommends:     NetworkManager
Recommends:     agora
Recommends:     blink
Recommends:     bluez
Recommends:     caret
Recommends:     chord
Recommends:     frame
Recommends:     google-noto-color-emoji-fonts
Recommends:     locus
Recommends:     mesa-vulkan-drivers%{?_isa}
Recommends:     pixiee
Recommends:     power-profiles-daemon
Recommends:     pulse
Recommends:     reel
Recommends:     spiral
Recommends:     tally
Recommends:     udisks2
Recommends:     upower
Recommends:     wireplumber
Recommends:     xdg-user-dirs
Recommends:     xorg-x11-server-Xwayland >= 22.1

Suggests:       %{name}-dm%{?_isa} = %{version}-%{release}
Suggests:       libdav1d%{?_isa}
Suggests:       libvpx%{?_isa}
Suggests:       openh264%{?_isa}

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
Requires:       dbus-common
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
Requires:       vulkan-loader%{?_isa}
Recommends:     %{name}-keyring%{?_isa} = %{version}-%{release}
Recommends:     mesa-vulkan-drivers%{?_isa}
Suggests:       libdav1d%{?_isa}
Suggests:       libvpx%{?_isa}
Suggests:       openh264%{?_isa}
%{?systemd_ordering}

%description stream
Streaming player and host daemon for sharing a Meridian display with paired
devices, including its PAM configuration and socket-activated virtual gamepad
helper.

%package picture-loader
Summary:        Sandboxed out-of-process image decoder helper for Meridian
License:        (0BSD OR Apache-2.0 OR MIT) AND (Apache-2.0 OR Apache-2.0 WITH LLVM-exception OR MIT) AND (Apache-2.0 OR BSD-2-Clause OR MIT) AND (Apache-2.0 OR BSD-3-Clause) AND (Apache-2.0 OR MIT) AND (Apache-2.0 OR MIT OR Zlib) AND BSD-2-Clause AND BSD-3-Clause AND (BSD-3-Clause OR MIT) AND ISC AND MIT AND (MIT OR Unlicense) AND Unicode-3.0 AND Zlib
Suggests:       libdav1d%{?_isa}
Suggests:       libvpx%{?_isa}
Suggests:       openh264%{?_isa}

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
Requires:       hicolor-icon-theme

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
Requires:       fonts-filesystem

%description manrope-fonts
Variable-weight Manrope font installed as Meridian's primary interface
typeface.

%package bash-completion
Summary:        Bash completion for Meridian
License:        GPL-3.0-or-later
BuildArch:      noarch
Requires:       %{name} = %{version}-%{release}
Requires:       filesystem
Supplements:    (%{name} and bash-completion)

%description bash-completion
Bash shell completion definitions for the meridian command.

%package zsh-completion
Summary:        Zsh completion for Meridian
License:        GPL-3.0-or-later
BuildArch:      noarch
Requires:       %{name} = %{version}-%{release}
Requires:       filesystem
Supplements:    (%{name} and zsh)

%description zsh-completion
Zsh shell completion definitions for the meridian command.

%package fish-completion
Summary:        Fish completion for Meridian
License:        GPL-3.0-or-later
BuildArch:      noarch
Requires:       %{name} = %{version}-%{release}
Requires:       filesystem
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
%cargo_prep -v vendor
# Upstream crates occasionally ship executable source files whose #![...]
# attributes trip brp-mangle-shebangs when copied into debugsource.
find vendor -type f \( -name '*.rs' -o -name '*.c' -o -name '*.h' \) -perm /111 -exec chmod -x {} +
%if %{with system_opus}
# opus 0.4 enables opusic-sys's bundled default unconditionally; drop it and
# remove the bundled C tree so pkg-config resolves Fedora's shared libopus.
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
# Limit concurrent thin-LTO debuginfo=1 rustc links to 3 on 8 GiB Copr builders.
# Export RPM_BUILD_NCPUS explicitly because RPM 6 expands %%{_smp_mflags} to it.
%constrain_build -m 2400
export RPM_BUILD_NCPUS="%{_smp_build_ncpus}"
export BINDIR="%{_bindir}"
export LIBEXECDIR="%{_libexecdir}"
export POLKIT_AGENT_HELPER="%{_prefix}/lib/polkit-1/polkit-agent-helper-1"
# meridian-cursor-theme and meridian-sound-theme only run during build to
# render cursor bitmaps and Ogg Vorbis files; neither binary is packaged.
%{cargo_build} \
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

target/rpm/meridian-cursor-theme data/cursors target/rpm/icons
target/rpm/meridian-sound-theme data/sounds/sounds.toml target/rpm/sounds

%cargo_license_summary
%{cargo_license} > LICENSE.dependencies
# Invoke cargo tree directly because cargo2rpm formats -p as literal "{package}".
%{__cargo} tree -Z avoid-dev-deps --package=meridian-picture-loader --offline \
  --edges=no-build,no-dev,no-proc-macro --prefix=none --format '{l}: {p}' \
  | sort -u > LICENSE.dependencies.picture-loader
%cargo_vendor_manifest
chmod 0644 LICENSE.dependencies LICENSE.dependencies.picture-loader cargo-vendor.txt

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
  install -Dpm 0755 "target/rpm/${program}" "%{buildroot}%{_bindir}/${program}"
done

for helper in meridian-compositor meridian-connect meridian-daemon \
              meridian-ddc-helper meridian-dmem meridian-keyboard \
              meridian-keyring meridian-picture-loader \
              meridian-polkit-agent meridian-stream-serve \
              meridian-uinput-helper xdg-desktop-portal-meridian; do
  install -Dpm 0755 "target/rpm/${helper}" "%{buildroot}%{_libexecdir}/${helper}"
done

install -Dpm 0755 target/rpm/libpam_meridian_keyring.so \
  %{buildroot}%{_libdir}/security/pam_meridian_keyring.so

target/rpm/meridian completions bash \
  | install -Dpm 0644 /dev/stdin %{buildroot}%{bash_completions_dir}/meridian
target/rpm/meridian completions zsh \
  | install -Dpm 0644 /dev/stdin %{buildroot}%{zsh_completions_dir}/_meridian
target/rpm/meridian completions fish \
  | install -Dpm 0644 /dev/stdin %{buildroot}%{fish_completions_dir}/meridian.fish

install -Dpm 0644 data/meridian.portal \
  %{buildroot}%{_datadir}/xdg-desktop-portal/portals/meridian.portal
install -Dpm 0644 data/meridian-portals.conf \
  %{buildroot}%{_datadir}/xdg-desktop-portal/meridian-portals.conf

install -Dpm 0644 data/locale-data.postcard \
  %{buildroot}%{_datadir}/meridian/locale-data.postcard
install -Dpm 0644 -t %{buildroot}%{_datadir}/meridian/words data/words/*.tsv
cp -p data/words/LICENSE.txt words-LICENSE.txt

install -Dpm 0644 'data/fonts/Manrope[wght].ttf' \
  '%{buildroot}%{_fontbasedir}/meridian-manrope/Manrope[wght].ttf'

for service in meridian-lock meridian-stream meridian-login meridian-greeter meridian-pin; do
  install -Dpm 0644 "data/${service}.pam" "%{buildroot}%{_sysconfdir}/pam.d/${service}"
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
install -Dpm 0644 %{SOURCE2} %{buildroot}%{_presetdir}/90-meridian.preset
install -Dpm 0644 %{SOURCE3} %{buildroot}%{_userpresetdir}/90-meridian-keyring.preset
install -Dpm 0644 %{SOURCE4} %{buildroot}%{_presetdir}/90-meridian-stream.preset
install -Dpm 0644 %{SOURCE5} %{buildroot}%{_userpresetdir}/90-meridian-stream.preset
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
cp -a target/rpm/icons/. %{buildroot}%{_datadir}/icons/
chmod -R u=rwX,go=rX \
  %{buildroot}%{_datadir}/icons/Meridian \
  %{buildroot}%{_datadir}/icons/Meridian-Light \
  %{buildroot}%{_datadir}/icons/Meridian-Classic \
  %{buildroot}%{_datadir}/icons/Meridian-Colour

install -dpm 0755 %{buildroot}%{_datadir}/sounds
cp -a target/rpm/sounds/. %{buildroot}%{_datadir}/sounds/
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

%post
%systemd_post meridian-dmem.service meridian-ddc.socket
%systemd_user_post meridian-connect.service

%preun
%systemd_preun meridian-dmem.service meridian-ddc.socket
%systemd_user_preun meridian-connect.service

%postun
%systemd_postun_with_restart meridian-dmem.service meridian-ddc.socket
%systemd_user_postun_with_restart meridian-connect.service

%post dm
%systemd_post meridian-dm.service

# Leave meridian-dm.service stopped/untouched on upgrade so active sessions survive.
%preun dm
%systemd_preun meridian-dm.service

%post keyring
%systemd_user_post meridian-keyring.socket meridian-keyring-ssh.socket

# Keep the running keyring alive across upgrades so open secrets stay unlocked.
%preun keyring
%systemd_user_preun meridian-keyring.socket meridian-keyring-ssh.socket

%post stream
%systemd_post meridian-uinput.socket
%systemd_user_post meridian-stream.service

%preun stream
%systemd_preun meridian-uinput.socket
%systemd_user_preun meridian-stream.service

%postun stream
%systemd_postun_with_restart meridian-uinput.socket
%systemd_user_postun_with_restart meridian-stream.service

%files
%license LICENSE
%license LICENSE.dependencies
%license cargo-vendor.txt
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
%config(noreplace) %{_sysconfdir}/pam.d/meridian-lock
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
%config(noreplace) %{_sysconfdir}/pam.d/meridian-greeter
%config(noreplace) %{_sysconfdir}/pam.d/meridian-login
%config(noreplace) %{_sysconfdir}/pam.d/meridian-pin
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
%{_datadir}/xdg-desktop-portal/portals/meridian.portal
%{_datadir}/xdg-desktop-portal/meridian-portals.conf

%files stream
%license LICENSE
%license LICENSE.dependencies
%{_bindir}/meridian-stream
%caps(cap_sys_nice=p) %{_libexecdir}/meridian-stream-serve
%{_libexecdir}/meridian-uinput-helper
%config(noreplace) %{_sysconfdir}/pam.d/meridian-stream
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
%{_datadir}/sounds/Meridian/

%files manrope-fonts
%license data/fonts/Manrope-OFL.txt
%dir %{_fontbasedir}/meridian-manrope
%{_fontbasedir}/meridian-manrope/Manrope\[wght\].ttf

%files bash-completion
%{bash_completions_dir}/meridian

%files zsh-completion
%{zsh_completions_dir}/_meridian

%files fish-completion
%{fish_completions_dir}/meridian.fish

%files spiral-integration
%dir %{_datadir}/spiral
%dir %{_datadir}/spiral/desktop-menu
%{_datadir}/spiral/desktop-menu/meridian-background.desktop
%{_datadir}/spiral/desktop-menu/meridian-displays.desktop
%dir %{_datadir}/spiral/item-menu
%{_datadir}/spiral/item-menu/meridian-wallpaper.desktop

%changelog
* Sat Jan 02 2027 sachesi <xsachesi@pm.me> - 0.13.0-1
- Add session and toolkit Fluent catalogs plus localized desktop entries for de, es, fr, it, ja, ko, pl, pt-BR, and zh-CN alongside en-US, ru, and uk, and make Workspace Squares the default top-panel workspace indicator
- Add GlobalShortcuts portal integration, pointer lock and relative pointer motion, RGBA bitmap cursors, Sender::export_window and export_window_on, FrameSink transforms with triple-buffered SHM, visibility-paced periodic subscriptions, SettingsDialog::into_body and into_extra_window, and Page::action_pill_clearance in meridian-toolkit, and handle --help and --version before connecting to Wayland or D-Bus
- Defer Vulkan heap and staging frees past queue submit, skip inactive blur pyramid downsamples, cache privacy-blackout capture glass panes, reuse scene and glass draw scratch buffers, batch native-density window thumbnails with multi-step downsampling, prefetch HLS segments in the background, and move window screenshots, wl_shm readbacks, KMS display power-off, and Xcursor loading off the main thread
- Enforce lock-screen isolation by covering abandoned locks immediately and blocking EIS input, data-control clipboard, and remote-desktop clipboard while locked; detect sandboxed Wayland peers via SO_PEERCRED, verify Flatpak host instance identity, isolate keyring D-Bus signals per sandbox, enforce PAM account checks with PIN mutation throttling, cap control-socket idle time and command turns, and bound LAN pairing handshakes
- Apply lowered hdr-peak overrides to HDR_OUTPUT_METADATA, match monitors missing an EDID serial by connector, retain recent key-press serials for rapid popup grabs, scale outgoing DepthPeel clip rectangles with workspace travel, paint solid fallback fills on suppressed window snapshots, suppress inhibited idle notifications, honor negotiated PipeWire maxFramerate, and exit meridian-daemon with status 1 when its bus name is taken

* Fri Jan 01 2027 sachesi <xsachesi@pm.me> - 0.12.1-1
- Add programmatic toast dismissal (Sender::clear_toast and clear_toast_on) and above-modal toast layering (Sender::toast_above_modal* and Body::toast_above_modal) with AT-SPI scope exposure in meridian-toolkit
- Add synchronous clipboard presence queries on Sender, Entry::on_paste and TextArea::on_paste callbacks with native paste fallback, video decoder trait and buffer re-exports from meridian_toolkit::video, and web-browser symbolic icon links in the Meridian icon theme
- Attach xdg-desktop-portal-meridian lazily and via runtime-directory inotify watching when started before the Wayland compositor socket appears (consulting systemd's user environment on restarts), and drop removed D-Bus handlers outside the bus objects borrow on shutdown
- Verify VA-API driver VLD profile support per render node on open and defer recording video decode errors until CPU fallback fails
- Paint opaque theme-polarity fallback surfaces for unfrosted intra-window and compositor canvas glass panes, adapt check, radio, slider, and RichText highlight contrast on accent surfaces, fade overflowing SettingsDialog scroll edges, reserve top shadow room on the Connectivity Shelf, keep active Workspace Bars slabs aligned with inactive slabs, and bump zbus for RUSTSEC-2026-0752

* Thu Dec 31 2026 sachesi <xsachesi@pm.me> - 0.12.0-1
- Make gliding Workspace Bars the default top-panel workspace indicator while keeping Workspace Dots available as an optional applet, with spring-driven motion, click and wheel switching, middle-click overview, drag spring-load, urgent pulses, and independent per-output state
- Add runtime libavcodec VA-API hardware video decoding with dmabuf export across meridian-media, meridian-toolkit, and meridian-stream (covering V4L2, Vulkan Video, VA-API, and CPU fallback across video playback, streaming, and poster extraction, including VP8, VP9, and AV1) alongside zero-copy shared-memory video slot uploads through meridian-canvas-v1 v20
- Cache static canvas subtrees and live slot textures in meridian-renderer, scope canvas animation wakeups to visible surfaces on lit outputs while culling occluded wallpapers and background layers, preserve client buffers and YUV color encoding on live canvas slots for direct scanout and overlay planes, skip unchanged frames on fixed-refresh outputs, and report opaque window regions from meridian-toolkit
- Reduce resize buffer churn and GPU work for self-drawn meridian-toolkit windows on external Wayland compositors by clustering frosted glass backdrops, bucketing resize dmabufs cropped through wp_viewport, coalescing frame damage before slot history merges, gating Vulkan GPU timing queries, and handling input ahead of eager redraws with explicit sync deadlines
- Add instant Table::jump_to and preserve explicit mount scroll targets over lazy grids and lists in meridian-toolkit, preserve desktop context-menu activation grants so Display Settings and Change Wallpaper raise an already-running Settings window, enforce a 30-second wall-clock timeout on batch picture reads, and reap timed-out picture loader child processes before releasing worker slots

* Wed Dec 30 2026 sachesi <xsachesi@pm.me> - 0.11.2-1
- Replace the standalone battery panel popup with a charge bar and remaining-time view, suppress track-change media OSDs whenever the player window is visible on an active workspace, keep manually opened Connectivity Shelves open on touchscreens, pin auto-shown shelves on touch or scroll, and dismiss the shelf with an upward swipe on its header strip
- Keep receding Depth Peel workspace windows intact inside workspace bounds across switches and monitors with continuous canceled-swipe transitions, clamp floating interactive window resizes below outer top panels across stacked-display seams, raise modal parent chains together with focused dialogs from Overview, and restore full canvas resolution during Overview exit and gesture scrubbing
- Persist declined GlobalShortcuts portal permissions with a Reset action under Settings > Keyboard Shortcuts > Apps so denied applications stop prompting on every launch
- Remove the accent underline from active tab-bar tabs, center tab close buttons inside trailing pill caps across all density tiers, fade scrolled toolbar header bands smoothly across tab switches, and keep video player controls visible when tapping transport controls, touch-slop margins, or overlaid toolbar buttons

* Wed Dec 30 2026 sachesi <xsachesi@pm.me> - 0.11.1-1
- Open the Connectivity Shelf on a top-edge touch swipe, keep its width fixed and suppress it during Overview, move device pairing into Settings with device-kind icons across Settings and Control Center, auto-connect paired LAN peers over non-bridge interfaces, stop the config watcher from busy-spinning, enforce single-attempt pairing codes without burning attempts on malformed handshakes, and cap pending inbound handshakes per IP address
- Keep light ink over mid-tone transparent backdrops and re-seed floating glass polarity on Light and Dark scheme switches, avoid null-buffer glass commits on session lock surfaces, recover stale TTY SELinux labels and close PAM sessions cleanly on SIGTERM in meridian-dm, and reuse scoped glass styles and cached signals
- Keep behind-window glass live during Overview, minimize, and restore motion, keep Depth Peel workspace and scratchpad transitions opaque without ghosting, clear stale Overview title pills and theme fades, map Overview touch scrubs proportionally across travel, preserve rotation on deferred rounded corners and glass tints in meridian-renderer, and clamp window switcher titles to the switcher width
- Animate panel applet card heights inside fixed popup frames, prevent dock jumps while Control Center closes, show muted per-application audio streams, pin popup edges and scroll positions on inline submenus while aligning global menu popovers to the button start, jump level sliders directly on touch taps and drags, emit carousel page turns immediately, bound the on-screen keyboard clipboard page to keyboard dimensions, and confirm before removing keyboard shortcuts in Settings
- Prevent video and Now Playing timelines from drifting while paused or buffering, show the track OSD when switching tracks while paused, keep pre-paused media paused after Bluetooth calls while guarding stray AVRCP play-pause bursts, and document Connectivity, 0.11 defaults, motion helpers, and website links across the User Guide, HIG, and Toolkit Book

* Wed Dec 30 2026 sachesi <xsachesi@pm.me> - 0.11.0-1
- Add desktop-wide motion presets (Depth Peel, Magnetic Fan, and Stack Lift) across Overview, windows, workspaces, launcher, overlays, dock, banners, and the Connectivity Shelf, with rotated quad and glass rendering, resting cache retention, occlusion culling, folded overview dim, and stretched glass reuse
- Add meridian-connect for LAN device pairing, encrypted file and clipboard sharing, a top-center Connectivity Shelf with Control Center toggle and dock transfer bridging, and a unified Connectivity page with two-level subpage navigation across Settings
- Anchor application physical crystal chrome to scheme or custom background luminance, raise light glass ceilings and dark-backdrop floors, deliver panel backdrop polarity promptly without transient wipeouts, and draw double-hairline rims across framed windows, menus, and floating cards with snapped chrome edges
- Tint monochrome raster and pixmap tray icons to panel ink via meridian-canvas-v1 v19, show a startup progress cursor while applications launch, enable colored window buttons and flat mouse acceleration by default, and show microphone controls and localized application names in audio lists
- Hide desktop icons and the global menu while Overview is active, restore relocated bottom toolbar controls on resize, flatten dragged document tabs with wheel scrolling on tab bars, coordinate global shortcut rebinds in meridian-portal, and upgrade zbus to 6.11

* Tue Dec 29 2026 sachesi <xsachesi@pm.me> - 0.10.1-1
- Prepare session terminals in meridian-dm before pam_open_session and restore terminal ownership after pam_close_session so user logins succeed under enforcing SELinux policies
- Skip switching to a session virtual terminal in meridian-dm when the started session exits before taking over
- Accept OpenH264 2.6 and 2.7 in meridian-media, reject ABI-incompatible 2.3 through 2.5 libraries so software encoding falls back to libvpx VP9, and require openh264 0.9.10

* Tue Dec 29 2026 sachesi <xsachesi@pm.me> - 0.10.0-1
- Split glass materials into frosted containers and physical crystal controls with cool-graphite inks across the compositor, shell, and meridian-toolkit, honor Always Dark shell while glass is enabled, and draw a double-hairline rim on framed windows
- Add the meridian-app-menu-v1 protocol, declarative global menu bar with window-action fallback in meridian-toolkit, and a global-menu panel applet in meridian-shell
- Split Notification Center from Control Center, add hardware-gated standalone network, bluetooth, volume, and battery status applets with compact menu cards and dimmed disabled icons, and default top panels to transparent style
- Raise minimum touch targets to 44x44 logical pixels across meridian-toolkit and meridian-shell, offset touch menus with inline touch submenus, shift the floating on-screen keyboard clear of active text cursors, add touch controls to video_player, forward wl_touch shape and orientation events, resolve nested touch scroll by axis, and advertise wl_seat pointer capability dynamically
- Clamp mouse window drags below outer top panels, inset and focus grabbed layer popups while reporting them for dock dodging, reconcile per-output bar layout and dock menu state, upgrade zbus to 6.9, and enforce VRR commit-timing, screen-lock grab isolation, XWayland sync, stream recovery, and input bounds across session services

* Sat Dec 26 2026 sachesi <xsachesi@pm.me> - 0.9.0-1
- Unify shell, compositor, and application glass onto a single clarity slider per scope with derived inward crown-glass bevel refraction, neutral adaptive fills, per-panel glass for overview, switcher, snap layouts, performance overlay, and stream cards, foreground legibility shadows behind text and monochrome icons on translucent glass, scheme-matched ink inside opaque modal dialogs, and meridian-canvas-v1 v16 recolor animation
- Add a shared image annotation engine, virtualized Reorder::lazy_card and block reorder with edge scrolling, background handoff, live programmatic resize, SidebarItem, Button badge modifiers, floating circular icon buttons, and PixelBufferPool to meridian-toolkit, along with 320 px menu width caps, touch drag lifts after long-press menus, CodeEditor top-inset gutter clearance, batched live video presents with DMABUF slot reuse, and complex-scripts line breaking in meridian-text
- Emit xdg_toplevel suspended state for hidden windows, animate floating programmatic resizes, separate tiling states, read Magic Lamp glass previews asynchronously, restore cover culling with pooled frame and damage scratch buffers in meridian-renderer, pack Vulkan shared heap blocks oldest-first and retire underutilized blur atlases and oversized glass panes to reclaim transient GPU memory, and transfer single-plane linear DMABUF buffers in meridian-pipewire
- Expand Meridian symbolic icon aliases, add Russian and Ukrainian session desktop comments, load the shell app catalog and torch sysfs reads off the main loop, stop idle clock, marquee, and schedule timers when inactive, serve org.gtk.Actions Describe, and pin blocking below 1.7.0 so idle worker threads exit
- Warn on desktop and custom shortcut conflicts in meridian-portal, enforce explicit queue, session, and file-read bounds across the compositor, portal, shell, stream, lock, dm, keyring, desktop, files, and icons crates, use nonblocking keyring socket replies and atomic PIN writes, and configure a global HTTP timeout with cached TLS state in meridian-network

* Thu Dec 24 2026 sachesi <xsachesi@pm.me> - 0.8.3-1
- Apply DRM connector panel orientation at startup before accelerometer readings arrive and compose auto-rotation relative to the panel's base orientation
- Unify adaptive shell and application glass fills across light and dark backdrops, use a convex squircle bevel with transmitted-only orthogonal dark contours and linear chroma-amplified diagonal glints, and lower default opaque surface accent tint strength to 25%
- Demote compositor threads to SCHED_OTHER around blocking KMS modesets and system suspend, cache acknowledged session-lock configure sizes on surface commit, and preserve saved wallpaper accent colors when image loading fails
- Track PipeWire Bluetooth HFP profile transitions with a recording-stream grace window, pause browser media during calls in another tab, bind XF86AudioMedia to play-pause, recognize truncated AVRCP device names and KEY_PLAY, and route pause requests to an active playing player

* Thu Dec 24 2026 sachesi <xsachesi@pm.me> - 0.8.2-1
- Default shell and app glass clarity, refraction, and tint strength sliders to 25%, raise the Gaussian blur cap to 14 physical px for 2x scrolled bars, and lower Top Bar and Dock frost to level 2 while keeping floating app pills at level 3
- Hide the Smart auto-hide dock only when the active window or a peer window in its active tiled layout touches it, leaving the dock shown over background maximized or tiled windows
- Keep Super+V unbound in the compositor while clipboard history is disabled, and run a notification's default action on body clicks after the posting app exits
- Remove comments and Translators from the meridian-toolkit About sheet, keep memoized table header bands and scroll offsets intact across toolbar and clearance toggles, relocate toolbar menus containing inline submenus, headings, or strips cleanly, and block secondary clicks beneath window drag handles

* Thu Dec 24 2026 sachesi <xsachesi@pm.me> - 0.8.1-1
- Position hidden side panels through layout coordinates in meridian-toolkit so closed info panels keep their off-edge position across non-layout updates and relayouts

* Thu Dec 24 2026 sachesi <xsachesi@pm.me> - 0.8.0-1
- Migrate D-Bus services, desktop application IDs, portal names, and project URLs to org.hexmoss
- Introduce continuous backdrop-adaptive Liquid Glass with directional bevel refraction, specular rims, smooth ink crossfades, polarity-invariant dock plates, pre-show backdrop polarity probing for overlays and the on-screen keyboard, floating glass hover pills on transparent panels, source-over opt-in glass tinting, live blurred backdrops in Magic Lamp warps, and a multi-region dynamic blur scratch atlas
- Add expansion-only content-fitted sidebar widths, non-overlapping fit-driven toolbar relocation, scrolled header band overrides, Table top clearance, CodeEditor scroll insets, stacked combo-row alignment, and an About dialog Legal subpage with a version pill in meridian-toolkit
- Make clipboard history opt-in by default, disable the Always Dark shell toggle in Settings while glass is enabled, remove the outer PIN keypad card on lock and greeter screens while playing key click sounds, widen power menu tiles, and expand Meridian icon theme coverage
- Isolate streaming workspaces in overview and dynamic workspace pruning, fix one-finger bottom-edge touch gestures, resolve context menu collisions with the dock, add call audio focus and split media keys with AVRCP playback guards, and eliminate Settings page loading flashes by parallelizing NetworkManager D-Bus queries
- Fix screen recording frame serial tracking, audio gap synchronization, disjoint dmabuf handling, VP9 software fallback, cursor-plane captures, and HiDPI window captures, and bucket large Vulkan heap blocks while reusing stretched layer textures in meridian-renderer

* Tue Dec 22 2026 sachesi <xsachesi@pm.me> - 0.7.0-1
- Switch application chrome to full-height docked sidebars, frosted toolbar pills and titles over scrolled header bands, floating glass tabs, and optical press lenses across meridian-toolkit and meridian-style, with independent App Glass clarity and refraction controls and opt-in Active Window Only gating in Settings
- Enable App Glass by default, calibrate cool-neutral untinted grounds and Oklab surface tinting at 50% strength, make glass tinting, surface shadows, colored window buttons, and Magic Lamp minimize opt-in, default window controls to right-side minimize, maximize, and close, and cascade opening windows by default
- Add compositor screen loupe zoom on Super+Ctrl+Scroll, click-to-kill mode and meridian window kill, glass framing for overview chrome and lock and greeter surfaces, GPU corner-radius morphing, idle glass VRAM release, and coalesced glass backdrop draws
- Flatten the app launcher grid with usage sorting, replace the tablet power overlay with a glass popup card, exit overview directly into the floating search card, add opt-in Force Quit to the dock Apps applet, smooth dock magnification and drag targeting, and match floating keyboard edge-dismiss pacing to compositor pull
- Upgrade the Meridian icon theme to tiered sculpted satin tones without ground shadows, cache the icon theme index on disk, batch small picture loads in meridian-picture-loader, and preserve CodeEditor and variable-height lazy-list layouts across interactive resizes
- Resolve MPRIS player identities through desktop entries with bounded D-Bus calls, upgrade optional symphonia media decoding to 0.6.1, classify detachable SMBIOS devices as tablets, limit window rule refresh caps to seamless rates, and add the documentation guide book with Timer and Notes toolkit tutorials

* Fri Dec 18 2026 sachesi <xsachesi@pm.me> - 0.6.1-1
- Add Page::bottom_bar and move the narrow toolbar view switcher into a floating bottom bar in meridian-toolkit
- Keep login and lock screen password and PIN fields interactive during verification and refusal motion, queueing fast re-submissions
- Expose Button::active, mark_modified on CodeBuffer and CodeEditorHandle, WindowGeometry::scale, session 24-hour clock format on Session and Context, Sender::raise and VideoPlayer::set_mpris_raise, VideoPlayer::hold_controls, and measured file picture dimensions for aspect_fit across meridian-style and meridian-toolkit
- Add internal_volumes_in and PARTITION_IFACE to meridian-drives so unmounted internal partitions stay discoverable regardless of HintSystem while filtering firmware, boot, recovery, and non-root system mounts, and short-circuit remove() to Unmounted on non-ejectable drives
- Batch compositor touch frames, buffer multi-finger landings before forwarding to surfaces, tighten three-finger pinch detection, route three- and four-finger touchpad gestures to active display streams while reserving five-finger swipes, and abort withdrawn pointer presses and single canceled touch slots without synthetic clicks
- Align view switcher, toolbar, dialog, and Settings wallpaper and window-picker controls to active density metrics, skip auto-focus on destructive alert answers, key toolbar maps by page key, and allow forward seeks on unknown-duration videos
- Scale wallpapers into overview workspace thumbnails, keep the accent palette on paused dock Transfers tiles while switching only the center icon to pause, back off dark-screen suspend retries after failed sleep in meridian-lock, and cache the Vulkan loader while serializing device open and teardown in meridian-vulkan

* Thu Dec 17 2026 sachesi <xsachesi@pm.me> - 0.6.0-1
- Add runtime libavformat fallback, native MP4 AV1/VP9/VP8 and MKV header-removal support, multichannel audio downmixing, V4L2 8-bit 4:2:0 profile checks with CPU fallback, and synchronized dual-stream HTTP playback to meridian-media and meridian-toolkit
- Expose Button::on_toolbar and style buttons placed inside capsule() through ToolbarItem in meridian-toolkit, scoping active style density around deferred view builders
- Keep activatable D-Bus properties across service idle exits in meridian-loop so Settings Date & Time, About, and Users stay populated after systemd-timedated or systemd-hostnamed idle timeouts, with local read-only date, time, and IANA timezone fallbacks
- Move Time Format and Week Numbers in the Calendar onto Date & Time with bidirectional links to Panel Clock, move Overview and Window Tiling onto Multitasking, add loading, empty, and error states across Settings pages, index missing search rows in meridian-pages, and align custom Settings controls to density metrics and squircle radii
- Size the dock transfers applet tile and badges to match sibling dock applets and clamp level fills, clipboard clear buttons, keyboard grips, and polkit dialogs through control_radius
- Keep VRR fallback, tearing, and refresh pacing synchronized across tty commits, align fractional output layers, wallpapers, and hardware cursor planes, and add output-scaled glass reach, consistent luma derivation, and 8-bit dithering to meridian-renderer

* Thu Dec 17 2026 sachesi <xsachesi@pm.me> - 0.5.1-1
- Sync mounted filesystems with syncfs before unmounting or locking external drives in meridian-drives, report per-stage removal progress, guard active transfers targeting the drive before canceling or proceeding, and open unmounted MTP devices after left-click mount
- Hide the titlebar maximize button on fixed-size and non-maximizable windows in meridian-toolkit, ignore double-click maximize gestures, and disable the Maximize item in the shell window menu
- Restore DRM HDR capability probing, per-output HDR signaling, PQ and scRGB tone mapping, HDR glass and loupe compositing, and wp-color-management-v1 handling across hotplug and mode switches
- Align Default Applications MIME mappings for video, HLS playlists, and calendars, ship system default terminal configuration in meridian-xdg-terminals.list, and seed optional Settings and bar page availability synchronously before the first frame
- Block the top-left overview hot corner during pointer window drags until re-entry, release unencoded streaming frames with bounded send-queue wakeups in meridian-stream, and advance across pre-target audio packets in a single decode call after seeking in meridian-media

* Wed Dec 16 2026 sachesi <xsachesi@pm.me> - 0.5.0-1
- Add static Density (Compact, Default, Comfortable) and Submenus (Cascading, Slide-in) Appearance settings, replace dynamic touch-density switching with static DensityMetrics and SubmenuMode in meridian-toolkit, and unify pointer and touch text selection, floating edit controls, and meridian-canvas-v1 v13 text_loupe requests
- Clamp touch window drags to the top bar and screen edges with finger-tuned edge tiling and top-bar maximize
- Show removable MTP devices alongside block drives in the dock with open and unmount actions
- Hide unavailable Streaming, Bluetooth, Wi-Fi, and power-profile controls from Settings, search, and Control Center, show localized empty states for deep links to uninstalled components, and open the floating sidebar on Ctrl+F search in narrow Settings windows
- Calibrate display refresh periods from flip timestamps, pace fullscreen and virtual-display frames with GPU wake tracking and immediate signaled syncobj commits, track live refresh in stream clock steering, and tear down V4L2 hardware decoders cleanly on format switches
- Pace volume sliders, volume-key feedback, and PipeWire route synchronization across the daemon, shell, and settings, and draw a high-contrast circular dock transfers tile across light and dark themes

* Wed Dec 16 2026 sachesi <xsachesi@pm.me> - 0.4.1-1
- Add pause and resume controls to the dock Transfers applet and D-Bus service
- Blank displays before locking on handheld power-button presses, lid-close locks, and refused suspend fallbacks, and preserve fingerprint attempt lockouts across sleep
- Lead the edge-pulled on-screen keyboard onto its drag handle, center the login and lock keyboard with immediate dismissal on submit, clip cached glass backdrops to docked keyboard bounds, and clear dock space immediately when docking
- Keep rendering logout fade-out curtain frames while shutting down, re-apply refresh policy and notify outputs after seamless mode probes, release held stylus buttons and tool proximity on dark displays, and keep the battery charge history graph continuous across restarts and window edges
- Recommend udisks2 from the main package and use line-table debuginfo with higher build parallelism in RPM packaging

* Wed Dec 16 2026 sachesi <xsachesi@pm.me> - 0.4.0-1
- Add meridian-drives crate for UDisks2 block devices, mounts, LUKS unlock, and encrypted drive icons
- Add adaptive seamless refresh switching, lid and cover power policy, and suspend-resume reliability in the compositor and shell
- Add dock file transfer progress applet, battery charge history graph with power rate reporting, minimized and tray-hidden autostart modes, and grouped keyring dialogs in settings
- Add toolkit text baseline alignment, Wayland drag-and-drop surfaces, and Linux command-line vocabulary with hardware ergonomics for the on-screen keyboard
- Unify D-Bus clients across services, guard prompt lifetimes and portal sessions against peer exits, remove notification dots, and skip redundant UI rebuilds while keeping blocking I/O off UI threads

* Mon Dec 14 2026 sachesi <xsachesi@pm.me> - 0.3.0-1
- Add CodeEditor, selectable RichText, multi-document TabBar and TabItem controls, system font picker, mixed checkbox state, and single-instance file and URI forwarding to meridian-toolkit
- Support inline boxes, strikethrough metrics, single-paragraph editing, and line height on Editable in meridian-text
- Preserve queued frames across LiveVideoDecoder resizes, cap VBR peak bitrate at the requested rate, specialize 8-bit 4:2:0 YUV to BGRX conversion, pool SHM video pixel buffers, and keep CPU buffer preference during camera modifier fixation
- Auto-hide video_player controls during playback, keep toolbar pills single-line with readable inline subtitles, avoid clipping sliding-out carousel pages, clamp configured window sizes, require canvas wire v11 with own-drawing fallback on older compositors, keep pinned scroll subtrees mounted, skip redundant LazyRows re-layout, and drop meridian-loop tasks before clearing running state
- Preserve virtual display steer shifts across compositor ticks, align scaled stream dimensions to multiples of four, retry unturned GPU encoding before CPU fallback, gate trial samples, and batch UDP shard reads in meridian-stream
- Widen shell calendar day cells for long localized month headers, cap dock context menu widths, disable own-drawing on internal session binaries, wire core desktop applications into meridian-mimeapps.list, and recommend xdg-user-dirs and the desktop suite from the main package

* Sun Dec 13 2026 sachesi <xsachesi@pm.me> - 0.2.1-1
- Migrate D-Bus names, object paths, and application IDs to io.github.meridian_de
- Add max_size and resizable window options to meridian-toolkit and enforce fixed and maximum window size limits in the compositor
- Keep toolbar buttons, capsules, path bars, tab bars, and view switchers at fixed pointer dimensions under touch density
- Preserve ExtraWindow surface keys without double-hashing so targeted Sender methods find secondary windows

* Sun Dec 13 2026 sachesi <xsachesi@pm.me> - 0.2.0-1
- Rename meridian-video to meridian-media with feature-gated video, audio, opt-in symphonia codecs, HTTP range and HLS streaming, subtitles, MPRIS, and sleep inhibition
- Add GPU-rendered levels bar meter, opens_menu_with hover switching, and event and output constructors to meridian-toolkit
- Draw under_toolbar window buttons as floating circles, use opaque window surfaces for narrow dialog sheets, keep level_slider action buttons accessible, and close popovers via close_popover_at in Driver
- Propagate initial touch density across protocols, compositor, and toolkit, and drain initial libinput devices on tty startup
- Evict off-viewport renderer tiles and inactive group layers, and cap emptied Vulkan heap blocks while skipping oversized reuse
- Set session appearance defaults, standalone-appearance.toml support, default panel and dock applet layouts, and workspace 1 to 10 digit shortcuts
- Allow dragging windows from neighbor workspaces in overview
- Open the Print screenshot tool in photo mode and match window selection corners to level and shape
- Turn the enabled HDR tile into a peak brightness slider, open tray menus on hover while another panel menu is open, keep empty panel space from opening Control Center, hide the launcher category scrollbar, and remove the power button from search and launcher
- Supplement spiral-integration on either spiral or spiral-meridian

* Sat Dec 12 2026 sachesi <xsachesi@pm.me> - 0.1.2-1
- Add sidebar_hidden_by_default and sidebar_open controls on toolkit Body
- Add zero-fd dmabuf slot registration and presentation on toolkit FramePusher
- Render synthetic bold and oblique fonts across text layout, canvas, and Vulkan
- Propagate session monospace and interface font defaults, cluster-based styled spans, and integer pen snapping under full hinting
- Watch leaf icon theme folders on disk and invalidate cached renderer icon textures on reload
- Gate compositor text loupe popups on active text fields without an open menu grab
- Stack wide form controls on narrow layouts, wrap shortcut groups and empty-state titles, and align search bars and pinned headers
- Route Ctrl+Q quit with keeps_running, pick filtered combo rows on Return, fall through unhandled navigation keys, and keep text and lightbox pointer input scoped
- Speed up toolkit frame traversal, picture path lookup, and sandboxed image downscaling

* Fri Dec 11 2026 sachesi <xsachesi@pm.me> - 0.1.1-1
- Route vertical wheel events past nested horizontal scroll views
- Add App::update_changed forwarding in Windowed
- Preserve widened tile bounds when compositing rotated or scaled canvas groups
- Search leading full-color icon names across themes and base dirs before symbolic fallbacks

* Fri Dec 11 2026 sachesi <xsachesi@pm.me> - 0.1.0-1
- Initial Fedora package
