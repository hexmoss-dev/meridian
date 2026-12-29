//! Shared multi-process E2E session harness built on `meridian-testing`.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use futures_util::StreamExt as _;
use meridian_config::groups::{Placement, Shading, Wallpaper};
use meridian_testing::{
    Client, Image, PATIENCE, Role, Session, SessionBuilder, View, WindowId, WindowInfo, wait_until,
};
use serde_json::Value;
use zbus::{Connection, MatchRule, MessageStream, OwnedVariant, Variant as ZValue, message};

pub const MERIDIAN_BIN: &str = env!("CARGO_BIN_EXE_meridian");
pub const SHELL_BUS_NAME: &str = "org.hexmoss.meridian.Shell";
pub const PORTAL_BUS_NAME: &str = "org.freedesktop.impl.portal.desktop.meridian";
pub const PORTAL_OBJECT_PATH: &str = "/org/freedesktop/portal/desktop";
pub const PORTAL_SETTINGS_IFACE: &str = "org.freedesktop.impl.portal.Settings";
pub const SETTINGS_APP_ID: &str = "org.hexmoss.meridian.Settings";
pub const SETTINGS_AT_SPI: &str = "meridian-settings";

pub fn without_gpu() -> bool {
    std::env::var_os("MERIDIAN_TESTS_WITHOUT_GPU").is_some()
}

pub fn target_bin_dir() -> PathBuf {
    if let Some(dir) = Path::new(MERIDIAN_BIN).parent()
        && dir.join("meridian-shell").is_file()
    {
        return dir.to_path_buf();
    }
    if let Ok(exe) = std::env::current_exe() {
        for ancestor in exe.ancestors().skip(1) {
            if ancestor.join("meridian-shell").is_file() || ancestor.join("meridian").is_file() {
                return ancestor.to_path_buf();
            }
        }
    }
    let fallback = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/debug");
    if fallback.is_dir() {
        return fallback;
    }
    Path::new(MERIDIAN_BIN)
        .parent()
        .expect("MERIDIAN_BIN directory")
        .to_path_buf()
}

pub fn workspace_bin(name: &str) -> Option<PathBuf> {
    let path = target_bin_dir().join(name);
    path.is_file().then_some(path)
}

pub fn require_workspace_bin(name: &str) -> PathBuf {
    workspace_bin(name).unwrap_or_else(|| {
        panic!(
            "workspace binary {name} not built in {}",
            target_bin_dir().display()
        )
    })
}

/// Configures a horizontal two-tone gradient wallpaper so frosted wallpaper and
/// glass backdrops allocate real blur pyramids rather than hitting the uniform
/// solid fast path.
pub fn with_gradient_wallpaper(builder: SessionBuilder) -> SessionBuilder {
    builder.config::<Wallpaper>(|wallpaper| {
        wallpaper.placement = Placement::None;
        wallpaper.shading = Shading::Horizontal;
        "#c84040".clone_into(&mut wallpaper.color);
        "#3060c8".clone_into(&mut wallpaper.second_color);
    })
}

/// Runs the real `meridian` CLI binary against the session's control socket and
/// asserts a valid JSON `ok: true` response.
#[track_caller]
pub fn meridian_json(session: &Session, args: &[&str]) -> Value {
    let output = session
        .command(MERIDIAN_BIN)
        .arg("-j")
        .args(args)
        .output()
        .expect("meridian CLI executes");
    assert!(
        output.status.success(),
        "meridian -j {args:?} failed ({}): stdout={} stderr={}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    let parsed: Value = serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "meridian -j {args:?} returned invalid JSON ({error}): {}",
            String::from_utf8_lossy(&output.stdout)
        )
    });
    assert_eq!(parsed["ok"], true, "meridian -j {args:?}: {parsed}");
    parsed
}

#[derive(Debug, Clone)]
pub struct GpuBucket {
    pub what: String,
    pub textures: usize,
    pub bytes: u64,
}

#[derive(Debug, Clone)]
pub struct GpuMemorySnapshot {
    pub held: Vec<GpuBucket>,
    pub spare_bytes: u64,
}

impl GpuMemorySnapshot {
    pub fn total_held_bytes(&self) -> u64 {
        self.held.iter().map(|bucket| bucket.bytes).sum()
    }

    pub fn bucket_textures(&self, what: &str) -> usize {
        self.held
            .iter()
            .filter(|bucket| bucket.what == what)
            .map(|bucket| bucket.textures)
            .sum()
    }

    pub fn bucket_bytes(&self, what: &str) -> u64 {
        self.held
            .iter()
            .filter(|bucket| bucket.what == what)
            .map(|bucket| bucket.bytes)
            .sum()
    }

    pub fn glass_textures(&self) -> usize {
        self.bucket_textures("glass backdrop")
            + self.bucket_textures("blur")
            + self.bucket_textures("frosted wallpaper")
    }

    pub fn glass_bytes(&self) -> u64 {
        self.bucket_bytes("glass backdrop")
            + self.bucket_bytes("blur")
            + self.bucket_bytes("frosted wallpaper")
    }
}

pub fn gpu_memory(session: &Session) -> GpuMemorySnapshot {
    let answer = meridian_json(session, &["gpu-memory"]);
    let memory = &answer["gpu_memory"];
    let held = memory["held"]
        .as_array()
        .expect("gpu_memory.held array")
        .iter()
        .map(|entry| GpuBucket {
            what: entry["what"].as_str().expect("bucket name").to_owned(),
            textures: entry["textures"].as_u64().expect("texture count") as usize,
            bytes: entry["bytes"].as_u64().expect("bucket bytes"),
        })
        .collect();
    let spare_bytes = memory["spare_bytes"].as_u64().expect("spare_bytes");
    GpuMemorySnapshot { held, spare_bytes }
}

pub fn write_user_dirs(session: &Session) {
    fs::write(
        session.directory().join("config/user-dirs.dirs"),
        format!(
            "XDG_PICTURES_DIR=\"{}\"\nXDG_VIDEOS_DIR=\"{}\"\n",
            session.directory().join("pictures").display(),
            session.directory().join("videos").display(),
        ),
    )
    .expect("user-dirs.dirs written");
}

pub fn system_data_dirs(session: &Session) -> String {
    let folders = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|folders| !folders.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".to_owned());
    let mut shown = vec![session.directory().join("share")];
    for (index, folder) in folders.split(':').enumerate() {
        let mirror = session.directory().join(format!("system-data-{index}"));
        fs::create_dir_all(&mirror).expect("system data mirror directory");
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let link_path = mirror.join(entry.file_name());
            if entry.file_name() == "meridian" {
                fs::create_dir_all(&link_path).expect("meridian data mirror directory");
                for child in fs::read_dir(entry.path()).into_iter().flatten().flatten() {
                    if child.file_name() != "wallpapers" {
                        let _ = std::os::unix::fs::symlink(
                            child.path(),
                            link_path.join(child.file_name()),
                        );
                    }
                }
            } else {
                let _ = std::os::unix::fs::symlink(entry.path(), link_path);
            }
        }
        shown.push(mirror);
    }
    shown
        .into_iter()
        .map(|path| path.display().to_string())
        .collect::<Vec<_>>()
        .join(":")
}

pub struct PortalObserver {
    events: Arc<Mutex<Vec<(String, String, OwnedVariant)>>>,
}

impl PortalObserver {
    pub fn subscribe(connection: &Connection) -> Self {
        let rule = MatchRule::builder()
            .msg_type(message::Type::Signal)
            .interface(PORTAL_SETTINGS_IFACE)
            .member("SettingChanged")
            .path(PORTAL_OBJECT_PATH)
            .build()
            .expect("valid portal SettingChanged match rule");
        let mut stream = zbus::block_on(MessageStream::for_match_rule(rule, connection, None))
            .expect("SettingChanged match rule registered");
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&events);
        thread::spawn(move || {
            while let Some(message) = zbus::block_on(stream.next()) {
                let Ok(message) = message else { continue };
                if let Ok((namespace, key, value)) = message
                    .body()
                    .deserialize::<(String, String, OwnedVariant)>()
                {
                    sink.lock()
                        .expect("portal observer lock")
                        .push((namespace, key, value));
                }
            }
        });
        Self { events }
    }

    pub fn clear(&self) {
        self.events.lock().expect("portal observer lock").clear();
    }

    #[track_caller]
    pub fn wait_setting(
        &self,
        namespace: &str,
        key: &str,
        matches: impl Fn(&OwnedVariant) -> bool,
    ) {
        wait_until(&format!("portal SettingChanged {namespace}.{key}"), || {
            self.events
                .lock()
                .expect("portal observer lock")
                .iter()
                .any(|(ns, k, val)| ns == namespace && k == key && matches(val))
        });
    }
}

pub fn owned_as<T>(value: &OwnedVariant) -> Option<T>
where
    T: TryFrom<ZValue<'static>>,
    T::Error: Into<zbus::wire::Error>,
{
    ZValue::from(value.try_clone().ok()?).downcast::<T>().ok()
}

pub fn claim_portal_desktop(connection: &Connection) {
    const DO_NOT_QUEUE: u32 = 4;
    const PRIMARY_OWNER: u32 = 1;
    let reply: u32 = zbus::block_on(connection.call_method(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        Some("org.freedesktop.DBus"),
        "RequestName",
        &("org.freedesktop.portal.Desktop", DO_NOT_QUEUE),
    ))
    .expect("RequestName for org.freedesktop.portal.Desktop succeeds")
    .body()
    .deserialize()
    .expect("RequestName reply code");
    assert_eq!(
        reply, PRIMARY_OWNER,
        "E2E harness must own org.freedesktop.portal.Desktop"
    );
}

pub fn portal_read(connection: &Connection, namespace: &str, key: &str) -> Option<OwnedVariant> {
    zbus::block_on(connection.call_method(
        Some(PORTAL_BUS_NAME),
        PORTAL_OBJECT_PATH,
        Some(PORTAL_SETTINGS_IFACE),
        "Read",
        &(namespace, key),
    ))
    .ok()?
    .body()
    .deserialize()
    .ok()
}

/// Full multi-process session holding real workspace child binaries.
/// Child fields are declared before `session` so every child process is killed
/// and reaped before the compositor and D-Bus daemons tear down.
pub struct E2eSession {
    apps: Vec<Client>,
    settings: Option<Client>,
    portal: Option<Client>,
    shell: Client,
    pub session: Session,
}

impl E2eSession {
    pub fn start(builder: SessionBuilder, with_portal: bool, with_settings: bool) -> Self {
        let session = builder.start();
        write_user_dirs(&session);

        let shell_bin = require_workspace_bin("meridian-shell");
        let mut shell_cmd = session.command(&shell_bin);
        if let Some(keyboard) = workspace_bin("meridian-keyboard") {
            shell_cmd.env("MERIDIAN_KEYBOARD_EXE", keyboard);
        }
        let shell = session.client(shell_cmd);
        let bus = session.session_bus();
        let connection = bus.connect();
        wait_until("meridian-shell on session bus", || {
            bus.has_owner(&connection, SHELL_BUS_NAME)
        });
        wait_until("meridian-shell layer surfaces mapped", || {
            !session.compositor().layers().is_empty()
        });

        let portal = if with_portal {
            workspace_bin("xdg-desktop-portal-meridian").map(|bin| {
                let child = session.client(session.command(&bin));
                wait_until("xdg-desktop-portal-meridian on session bus", || {
                    bus.has_owner(&connection, PORTAL_BUS_NAME)
                });
                child
            })
        } else {
            None
        };

        let settings = if with_settings {
            let settings_bin = require_workspace_bin("meridian-settings");
            let mut cmd = session.command(&settings_bin);
            cmd.env("XDG_DATA_DIRS", system_data_dirs(&session));
            let child = session.client(cmd);
            session.compositor().wait_window(SETTINGS_APP_ID);
            Some(child)
        } else {
            None
        };

        session.compositor().settle();
        Self {
            apps: Vec::new(),
            settings,
            portal,
            shell,
            session,
        }
    }

    pub fn has_portal(&self) -> bool {
        self.portal.is_some()
    }

    pub fn settings_window(&self) -> WindowInfo {
        self.session
            .compositor()
            .windows()
            .into_iter()
            .find(|window| window.app_id == SETTINGS_APP_ID)
            .expect("meridian-settings window open")
    }

    pub fn open_settings_page(&self, page: &str) {
        let settings_bin = require_workspace_bin("meridian-settings");
        let mut cmd = self.session.command(&settings_bin);
        cmd.env("XDG_DATA_DIRS", system_data_dirs(&self.session))
            .arg(page);
        let status = cmd.status().expect("meridian-settings page switch");
        assert!(status.success(), "meridian-settings {page} exited {status}");
        self.session.compositor().settle();
    }

    pub fn spawn_toolkit_app(
        &mut self,
        app_id: &str,
        title: &str,
        width: u32,
        height: u32,
    ) -> WindowInfo {
        let exe = std::env::current_exe().expect("test executable path");
        let mut cmd = self.session.command(exe);
        cmd.args([
            "--ignored",
            "--exact",
            "e2e::client_app::toolkit_app_process",
            "--nocapture",
        ])
        .env("E2E_APP_ID", app_id)
        .env("E2E_APP_TITLE", title)
        .env("E2E_APP_WIDTH", width.to_string())
        .env("E2E_APP_HEIGHT", height.to_string());
        let child = self.session.client(cmd);
        let window = self.session.compositor().wait_window(app_id);
        self.apps.push(child);
        self.session.compositor().settle();
        window
    }

    pub fn close_last_toolkit_app(&mut self, id: WindowId) {
        self.session.compositor().close(id);
        wait_until("toolkit window closed", || {
            !self
                .session
                .compositor()
                .windows()
                .iter()
                .any(|window| window.id == id)
        });
        if let Some(mut app) = self.apps.pop() {
            let _ = app.wait();
        }
        self.session.compositor().settle();
    }

    pub fn check_children_alive(&mut self) {
        assert!(
            self.shell.running(),
            "meridian-shell exited unexpectedly: {:?}",
            self.shell.heard()
        );
        if let Some(portal) = &mut self.portal {
            assert!(
                portal.running(),
                "xdg-desktop-portal-meridian exited unexpectedly: {:?}",
                portal.heard()
            );
        }
        if let Some(settings) = &mut self.settings {
            assert!(
                settings.running(),
                "meridian-settings exited unexpectedly: {:?}",
                settings.heard()
            );
        }
    }

    #[track_caller]
    pub fn settings_view(&self, within: &[(Role, &str)], role: Role, name: &str) -> View {
        let window = self.settings_window();
        let view = self
            .session
            .access()
            .view_within(SETTINGS_AT_SPI, within, role, name);
        View {
            x: window.x + view.x,
            y: window.y + view.y,
            ..view
        }
    }

    #[track_caller]
    pub fn click_settings(&self, role: Role, name: &str) {
        let (x, y) = self.settings_view(&[], role, name).middle();
        self.session.compositor().click(x, y);
        self.session.compositor().settle();
    }

    pub fn click_at(&self, (x, y): (i32, i32)) {
        self.session.compositor().click(x, y);
        self.session.compositor().settle();
    }
}

pub fn along(view: &View, share: f64) -> (i32, i32) {
    let x = view.x + (f64::from(view.width) * share) as i32;
    (x, view.y + view.height / 2)
}

pub fn mean_brightness(image: &Image, (left, top, width, height): (i32, i32, i32, i32)) -> f64 {
    let x_end = (left + width).min(i32::try_from(image.width).expect("image width"));
    let y_end = (top + height).min(i32::try_from(image.height).expect("image height"));
    let mut sum = 0u64;
    let mut count = 0u64;
    for py in top.max(0)..y_end {
        for px in left.max(0)..x_end {
            let [red, green, blue] = image.pixel(px, py);
            sum += u64::from(red) + u64::from(green) + u64::from(blue);
            count += 1;
        }
    }
    assert!(
        count > 0,
        "empty sample rect ({left}, {top}, {width}, {height})"
    );
    sum as f64 / (count as f64 * 3.0)
}

pub fn region_diff_count(
    before: &Image,
    after: &Image,
    (left, top, width, height): (i32, i32, i32, i32),
    threshold: u8,
) -> usize {
    let x_end = (left + width).min(i32::try_from(before.width).expect("image width"));
    let y_end = (top + height).min(i32::try_from(before.height).expect("image height"));
    let mut changed = 0usize;
    for py in top.max(0)..y_end {
        for px in left.max(0)..x_end {
            let before_px = before.pixel(px, py);
            let after_px = after.pixel(px, py);
            if before_px
                .iter()
                .zip(after_px)
                .any(|(&channel_a, channel_b)| channel_a.abs_diff(channel_b) > threshold)
            {
                changed += 1;
            }
        }
    }
    changed
}

pub fn decode_png(path: &Path) -> (i32, i32, Vec<u8>) {
    let bytes = fs::read(path).expect("PNG file readable");
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().expect("valid PNG header");
    let mut pixels = vec![0; reader.output_buffer_size().expect("PNG buffer size")];
    let frame = reader.next_frame(&mut pixels).expect("decoded PNG frame");
    assert_eq!(frame.color_type, png::ColorType::Rgba);
    pixels.truncate(frame.buffer_size());
    (
        i32::try_from(frame.width).expect("PNG width"),
        i32::try_from(frame.height).expect("PNG height"),
        pixels,
    )
}

pub fn wait_for_png_count(folder: &Path, expected: usize) -> Vec<PathBuf> {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let mut paths: Vec<PathBuf> = fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "png"))
            .collect();
        paths.sort();
        if paths.len() >= expected {
            return paths;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {expected} PNGs in {}",
            folder.display()
        );
        thread::sleep(Duration::from_millis(50));
    }
}
