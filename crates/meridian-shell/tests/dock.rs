//! The dock in a session of its own, with two installed apps of which the
//! first is pinned, driven with the pointer as a person would. The apps
//! leave a line in a file of their own each time they start; their windows
//! are the test's.

use std::{
    collections::{BTreeMap, HashMap},
    fs,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::Command,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use meridian_config::groups::{self, AppletValue};
use meridian_testing::{
    Client, Fake, Image, KeyAction, OutputInfo, PLAYER_PATH, Rect, Reply, Service, Session,
    SessionBuilder, Song, TouchAction, Window, WindowId, WindowInfo, value, wait_until,
};
use zbus::{OwnedObjectPath, OwnedVariant};

const SHELL: &str = env!("CARGO_BIN_EXE_meridian-shell");
const ALPHA: &str = "org.example.Alpha";
const BETA: &str = "org.example.Beta";
const CARD: u32 = 0x2b3435;

fn centre(rect: Rect) -> (i32, i32) {
    (rect.x + rect.width / 2, rect.y + rect.height / 2)
}

fn close_to(pixel: [u8; 3], color: u32, tolerance: u8) -> bool {
    let [_, red, green, blue] = color.to_be_bytes();
    meridian_testing::close_to(pixel, [red, green, blue], tolerance)
}

fn color_of(pixel: [u8; 3]) -> u32 {
    let [red, green, blue] = pixel;
    u32::from_be_bytes([0, red, green, blue])
}

fn pause(msec: u64) {
    thread::sleep(Duration::from_millis(msec));
}

struct Dock {
    session: Session,
    shell: Client,
    width: i32,
    height: i32,
}

/// What the tests have on the dock unless they say otherwise: all but Show
/// Apps and the Trash.
const APPLETS: [&str; 6] = [
    "apps",
    "separator",
    "minimized",
    "separator#2",
    "folders",
    "drives",
];

fn applets(more: &[&str]) -> Vec<(String, String)> {
    list(&APPLETS.iter().chain(more).copied().collect::<Vec<_>>())
}

fn list(items: &[&str]) -> Vec<(String, String)> {
    items
        .iter()
        .map(|item| ("center".to_owned(), (*item).to_owned()))
        .collect()
}

fn lanes(placed: &[(&str, &str)]) -> Vec<(String, String)> {
    placed
        .iter()
        .map(|&(lane, item)| (lane.to_owned(), item.to_owned()))
        .collect()
}

impl Dock {
    /// Icons at rest where they are measured, and the pinned app in the
    /// middle; tests turn the rest on.
    fn builder() -> SessionBuilder {
        Session::builder()
            .size(1280, 800)
            .dark()
            .config::<groups::Dock>(move |dock| {
                dock.favorite_apps = vec![format!("{ALPHA}.desktop")];
            })
            .config::<groups::Dock>(|dock| dock.magnification = false)
            .config::<groups::Dock>(|dock| dock.show_downloads = false)
            .config::<groups::Dock>(|dock| dock.applets = applets(&[]))
    }

    fn start() -> Self {
        Self::start_with(Self::builder())
    }

    fn start_with(builder: SessionBuilder) -> Self {
        Self::start_running(builder, |session| session.command(SHELL))
    }

    fn start_running(builder: SessionBuilder, shell: impl FnOnce(&Session) -> Command) -> Self {
        Self::start_installed(builder, &[ALPHA, BETA], shell)
    }

    fn start_installed(
        builder: SessionBuilder,
        apps: &[&str],
        shell: impl FnOnce(&Session) -> Command,
    ) -> Self {
        let dock = Self::started(builder, apps, shell);
        wait_until("the dock to take room", || {
            let area = dock.usable();
            dock.usable_bottom() < dock.height || area.x > 0 || area.x + area.width < dock.width
        });
        dock.settle();
        dock
    }

    fn started(
        builder: SessionBuilder,
        apps: &[&str],
        shell: impl FnOnce(&Session) -> Command,
    ) -> Self {
        let session = builder.start();
        fs::create_dir_all(session.directory().join("data/applications"))
            .expect("the applications directory");
        for app in apps {
            install(&session, app, &mark(&session, app), "");
        }
        let shell = session.client(shell(&session));
        let output = session.compositor().outputs()[0].clone();
        Self {
            session,
            shell,
            width: output.width,
            height: output.height,
        }
    }

    fn settle(&self) {
        self.session.compositor().settle();
    }

    fn usable(&self) -> Rect {
        self.session.compositor().outputs()[0].usable
    }

    fn usable_bottom(&self) -> i32 {
        let usable = self.usable();
        usable.y + usable.height
    }

    fn dock_centre(&self) -> (i32, i32) {
        let top = self.usable_bottom();
        (self.width / 2, top + (self.height - top) / 2)
    }

    fn open(&self, app_id: &str) -> (Window, WindowInfo) {
        let window = Window::open(self.session.compositor(), app_id);
        let info = self.session.compositor().wait_window(app_id);
        (window, info)
    }

    fn info(&self, window: WindowId) -> WindowInfo {
        self.session.compositor().window(window)
    }

    fn focused(&self, window: WindowId) -> bool {
        self.info(window).focused
    }

    #[track_caller]
    fn icon_of(&self, window: WindowId) -> Rect {
        let mut icon = None;
        wait_until("the dock to place the window", || {
            icon = self.info(window).icon;
            icon.is_some()
        });
        icon.expect("an icon")
    }

    #[track_caller]
    fn resting_icon(&self, window: WindowId) -> Rect {
        let mut seen = vec![self.icon_of(window)];
        wait_until("the icon to come to rest", || {
            pause(200);
            seen.push(self.icon_of(window));
            seen[seen.len() - 1] == seen[seen.len() - 2]
        });
        seen[seen.len() - 1]
    }

    #[track_caller]
    fn moved_icon(&self, window: WindowId, icon: Rect) -> Rect {
        wait_until("the window's place in the dock to move", || {
            self.icon_of(window) != icon
        });
        self.settle();
        self.icon_of(window)
    }

    fn screenshot(&self) -> Image {
        self.session.compositor().screenshot()
    }

    fn move_pointer(&self, x: i32, y: i32) {
        self.session.compositor().move_pointer(x, y);
    }

    fn click(&self, (x, y): (i32, i32)) {
        self.session.compositor().click(x, y);
    }

    fn motion(&self, change: impl FnOnce(&mut groups::Motion)) {
        (self.session.config())
            .update(change)
            .expect("the motion settings written");
    }

    fn appearance(&self, change: impl FnOnce(&mut groups::Appearance)) {
        (self.session.config())
            .update(change)
            .expect("the appearance written");
    }

    fn dock_settings(&self) -> groups::Dock {
        self.session.config().get()
    }

    fn change_dock(&self, change: impl FnOnce(&mut groups::Dock)) {
        (self.session.config().update(change)).expect("the dock's settings written");
    }

    fn launches(&self, app: &str) -> usize {
        fs::read_to_string(launched(&self.session, app)).map_or(0, |text| text.lines().count())
    }

    #[track_caller]
    fn wait_launched(&self, app: &str) {
        wait_until(&format!("{app} to start"), || self.launches(app) > 0);
    }

    fn plate_ends(&self) -> (i32, i32) {
        let image = self.screenshot();
        let y = self.dock_centre().1;
        let on_plate: Vec<i32> = (0..self.width)
            .filter(|&x| close_to(image.pixel(x, y), CARD, 8))
            .collect();
        (
            *on_plate.first().expect("a plate"),
            *on_plate.last().expect("a plate"),
        )
    }

    fn card_x_bounds(&self) -> Option<(i32, i32)> {
        let image = self.screenshot();
        let top = self.usable().y;
        let bottom = self.usable_bottom() - 10;
        let mut left = None;
        let mut right = None;
        for x in 0..self.width {
            let count = (top..bottom)
                .filter(|&y| {
                    let pixel = image.pixel(x, y);
                    close_to(pixel, CARD, 8) && pixel[2] >= pixel[0].saturating_add(5)
                })
                .take(8)
                .count();
            if count >= 8 {
                left.get_or_insert(x);
                right = Some(x);
            }
        }
        Some((left?, right?))
    }

    fn card_width(&self) -> i32 {
        self.card_x_bounds().map_or(0, |(left, right)| right - left)
    }

    fn card_middle(&self) -> Option<i32> {
        let (left, right) = self.card_x_bounds()?;
        Some(left.midpoint(right))
    }
}

fn launched(session: &Session, app: &str) -> PathBuf {
    session.directory().join(format!("{app}.launched"))
}

fn mark(session: &Session, app: &str) -> String {
    format!("echo >> {}", launched(session, app).display())
}

fn install(session: &Session, app: &str, command: &str, more: &str) {
    fs::write(
        session
            .directory()
            .join(format!("data/applications/{app}.desktop")),
        format!(
            "[Desktop Entry]\nType=Application\nName={app}\nExec=sh -c \"{command}\" {app} %u\n\
             Icon=application-x-executable\n{more}"
        ),
    )
    .expect("the app installed");
}

fn handle(session: &Session, kind: &str, app: &str) {
    fs::write(
        session.directory().join("config/mimeapps.list"),
        format!("[Default Applications]\n{kind}={app}.desktop\n"),
    )
    .expect("the default app set");
}

#[test]
fn the_dock_keeps_the_bottom_of_the_display_to_itself() {
    let dock = Dock::start_with(
        Dock::builder().config::<groups::WindowBorders>(|borders| borders.enabled = false),
    );
    let area = dock.usable();
    assert_eq!((area.x, area.width), (0, dock.width));
    assert!(dock.usable_bottom() > dock.height - 150, "{area:?}");
    // Down to the top of its plate, the clear margin above left to the
    // room kept around windows.
    let (left, _) = dock.plate_ends();
    let plate_top = dock.screenshot().pixel(left + 30, dock.usable_bottom() + 2);
    assert!(close_to(plate_top, CARD, 8), "{plate_top:02x?}");

    // Maximized, tiled over what the dock leaves, 8 pixels kept around it.
    let (_big, window) = dock.open("big");
    dock.session.compositor().maximize(window.id, true);
    dock.settle();
    assert_eq!(dock.info(window.id).height, area.height - 16);
}

#[test]
fn a_dock_along_a_side_keeps_that_side_to_itself() {
    let dock = Dock::start_with(
        Dock::builder().config::<groups::Dock>(|dock| dock.edge_landscape = groups::DockEdge::Left),
    );
    let area = dock.usable();
    assert!(area.x > 40 && area.x < 150, "{area:?}");
    assert_eq!(dock.usable_bottom(), dock.height);
    let (_alpha, alpha) = dock.open(ALPHA);
    let icon = dock.resting_icon(alpha.id);
    assert!(
        icon.x + icon.width <= area.x && icon.y > area.y,
        "{icon:?} beside {area:?}"
    );
    dock.change_dock(|dock| dock.edge_landscape = groups::DockEdge::Right);
    wait_until("the dock along the right", || {
        let area = dock.usable();
        area.x == 0 && area.x + area.width < dock.width - 40
    });
    let icon = dock.moved_icon(alpha.id, icon);
    let area = dock.usable();
    assert!(icon.x >= area.x + area.width, "{icon:?} beside {area:?}");
}

#[test]
fn a_display_taller_than_wide_takes_the_portrait_edge() {
    let dock = Dock::start_with(
        Dock::builder()
            .size(800, 1280)
            .config::<groups::Dock>(|dock| dock.edge_landscape = groups::DockEdge::Left)
            .config::<groups::Dock>(|dock| dock.edge_portrait = groups::DockEdge::Right),
    );
    let area = dock.usable();
    assert!(
        area.x == 0 && area.x + area.width < dock.width - 40,
        "{area:?}"
    );
}

#[test]
fn a_dock_moved_to_a_side_keeps_its_size() {
    let dock = Dock::start_with(
        Dock::builder()
            .size(400, 869)
            .config::<groups::Dock>(|dock| dock.applets = list(&["show-apps", "apps"])),
    );
    let from_bottom = dock.height - dock.usable_bottom();
    for (edge, room) in [
        (
            groups::DockEdge::Right,
            Box::new(|area: Rect| dock.width - area.x - area.width) as Box<dyn Fn(Rect) -> i32>,
        ),
        (groups::DockEdge::Left, Box::new(|area: Rect| area.x)),
    ] {
        dock.change_dock(|dock| dock.edge_portrait = edge);
        wait_until("the dock to take room on the side", || {
            dock.usable_bottom() == dock.height && room(dock.usable()) > 0
        });
        dock.settle();
        pause(500);
        assert_eq!(room(dock.usable()), from_bottom, "along the {edge:?}");
    }
}

#[test]
fn a_space_widens_the_plate_by_its_width() {
    let dock = Dock::start_with(
        Dock::builder()
            .config::<groups::Dock>(|dock| {
                dock.style = groups::EdgeStyle::FloatingBar;
                dock.applets = applets(&["space"]);
            })
            .config::<groups::Panel>(|panel| {
                panel.applet_settings = BTreeMap::from([(
                    "space".to_owned(),
                    BTreeMap::from([("width".to_owned(), AppletValue::Number(0))]),
                )]);
            }),
    );
    let (left, right) = dock.plate_ends();
    let before = right - left;
    let widened = |by: i32| {
        dock.settle();
        let (left, right) = dock.plate_ends();
        (right - left - before - by).abs() <= 1
    };
    let space = |settings: &[(&str, AppletValue)]| {
        let settings = (settings.iter())
            .map(|(key, value)| ((*key).to_owned(), value.clone()))
            .collect();
        (dock.session.config())
            .update(|panel: &mut groups::Panel| {
                panel.applet_settings = BTreeMap::from([("space".to_owned(), settings)]);
            })
            .expect("the panel's settings written");
    };
    space(&[("width", AppletValue::Number(100))]);
    wait_until("the plate 100 pixels wider", || widened(100));
    space(&[
        ("width", AppletValue::Number(10)),
        ("unit", AppletValue::Text("percent".to_owned())),
    ]);
    wait_until("the plate a tenth of the display wider", || {
        widened(dock.width / 10)
    });
}

/// Default and Solid draw the dock as a bar along the whole bottom edge,
/// Solid in the color chosen; the plate floats clear of it otherwise.
#[test]
fn the_dock_s_default_and_solid_styles_are_a_bar_along_the_whole_edge() {
    const RED: u32 = 0xc0_1c_28;
    let dock = Dock::start();
    let corners =
        |image: &Image| [2, dock.width - 3].map(|x| color_of(image.pixel(x, dock.height - 2)));
    let clear = corners(&dock.screenshot());
    dock.change_dock(|dock| dock.solid_color = "#c01c28".to_owned());
    dock.change_dock(|dock| dock.style = groups::EdgeStyle::Solid);
    wait_until("a red bar from end to end", || {
        let image = dock.screenshot();
        [2, dock.width / 4, dock.width - 3]
            .iter()
            .all(|&x| close_to(image.pixel(x, dock.height - 1), RED, 4))
    });
    dock.change_dock(|dock| dock.style = groups::EdgeStyle::Scheme);
    wait_until("a bar of the style's colours from end to end", || {
        let corners = corners(&dock.screenshot());
        corners[0] == corners[1] && corners != clear && corners[0] != RED
    });
}

/// Attached hangs the plate from the bottom edge, as wide as its icons.
#[test]
fn an_attached_dock_hangs_from_the_edge() {
    let dock = Dock::start();
    let (left, right) = dock.plate_ends();
    let at_edge = |image: &Image, x: i32| image.pixel(x, dock.height - 1);
    let image = dock.screenshot();
    let (middle, corner) = (at_edge(&image, left.midpoint(right)), at_edge(&image, 2));
    dock.change_dock(|dock| dock.style = groups::EdgeStyle::Attached);
    wait_until("the plate down to the edge, and only there", || {
        let image = dock.screenshot();
        !close_to(at_edge(&image, left.midpoint(right)), color_of(middle), 16)
            && at_edge(&image, 2) == corner
    });
}

#[test]
fn a_dock_along_its_whole_edge_puts_its_start_and_end_at_its_ends() {
    let dock = Dock::start_with(
        Dock::builder()
            .config::<groups::Dock>(|dock| {
                dock.applets = lanes(&[("start", "apps"), ("end", "trash")]);
            })
            .config::<groups::Dock>(|dock| dock.whole_edge = true),
    );
    let (left, right) = dock.plate_ends();
    assert!((left - 8).abs() <= 2, "{left}");
    assert!(
        (dock.width - 1 - right - 8).abs() <= 2,
        "{right} of {}",
        dock.width
    );
    let (_alpha, alpha) = dock.open(ALPHA);
    let icon = dock.resting_icon(alpha.id);
    assert!(icon.x < left + 40, "{icon:?} from {left}");

    // A shorter one has them one after the other in its middle.
    dock.change_dock(|dock| dock.whole_edge = false);
    let icon = dock.moved_icon(alpha.id, icon);
    assert!(icon.x > dock.width / 2 - 100, "{icon:?}");
}

#[test]
fn a_dock_in_floating_islands_parts_its_groups_where_lines_are() {
    let dock = Dock::start_with(Dock::builder().config::<groups::Dock>(|dock| {
        dock.style = groups::EdgeStyle::FloatingBar;
        dock.applets = list(&["apps", "separator", "trash"]);
    }));
    let islands = || {
        let image = dock.screenshot();
        let y = dock.usable_bottom() + 2;
        let on: Vec<i32> = (0..dock.width)
            .filter(|&x| close_to(image.pixel(x, y), CARD, 8))
            .collect();
        1 + on.windows(2).filter(|pair| pair[1] - pair[0] > 1).count()
    };
    assert_eq!(islands(), 1);
    dock.change_dock(|dock| dock.style = groups::EdgeStyle::Floating);
    wait_until("two islands", || islands() == 2);
}

#[test]
fn a_dock_too_wide_for_its_display_shrinks_its_icons_to_fit_in_the_middle() {
    let dock = Dock::start_with(
        Dock::builder()
            .size(240, 600)
            .config::<groups::Dock>(|dock| dock.icon_size = 128)
            .config::<groups::Dock>(move |dock| {
                dock.favorite_apps = vec![format!("{ALPHA}.desktop"), format!("{BETA}.desktop")];
            }),
    );
    let (left, right) = dock.plate_ends();
    assert!(left > 0 && right < dock.width - 1, "{left}..{right}");
    assert!(
        (left - (dock.width - 1 - right)).abs() <= 2,
        "{left}..{right} of {}",
        dock.width
    );
}

#[test]
fn a_pinned_app_starts_from_the_dock_in_the_overview() {
    let dock = Dock::start();
    let compositor = dock.session.compositor();
    compositor.tap("Super_L");
    wait_until("the overview to open", || compositor.overview_shown());
    dock.settle();
    dock.click(dock.dock_centre());
    dock.wait_launched(ALPHA);
}

const SYSTEMD_XML: &str = r#"<node>
  <interface name="org.freedesktop.systemd1.Manager">
    <method name="StartTransientUnit">
      <arg type="s" direction="in"/>
      <arg type="s" direction="in"/>
      <arg type="a(sv)" direction="in"/>
      <arg type="a(sa(sv))" direction="in"/>
      <arg type="o" direction="out"/>
    </method>
  </interface>
</node>"#;

type TransientUnit = (
    String,
    String,
    Vec<(String, OwnedVariant)>,
    Vec<(String, Vec<(String, OwnedVariant)>)>,
);

#[test]
fn an_app_started_from_the_dock_runs_in_a_scope_of_its_own() {
    let dock = Dock::start();
    let systemd = Service::builder("org.freedesktop.systemd1")
        .object("/org/freedesktop/systemd1", SYSTEMD_XML, |_| {
            let unit =
                OwnedObjectPath::try_from("/org/freedesktop/systemd1/unit/app").expect("a path");
            Ok(Reply::with((unit,)))
        })
        .start(dock.session.session_bus().address());
    dock.click(dock.dock_centre());
    dock.wait_launched(ALPHA);
    wait_until("a scope asked for", || {
        !systemd.calls_to("StartTransientUnit").is_empty()
    });
    let call = &systemd.calls_to("StartTransientUnit")[0];
    let (name, _, properties, _): TransientUnit = call.args();
    let pid = name
        .strip_prefix("app-meridian-org.example.Alpha-")
        .and_then(|rest| rest.strip_suffix(".scope"))
        .and_then(|pid| pid.parse::<u32>().ok());
    assert!(pid.is_some(), "{name}");
    let property = |key: &str| {
        properties
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, val)| val)
    };
    assert_eq!(property("Slice"), Some(&value("app.slice")));
    let pids = property("PIDs")
        .and_then(|pids| Vec::<u32>::try_from(pids.try_clone().expect("value")).ok());
    assert!(
        pids.is_some_and(|pids| pids.len() == 1 && pids[0] > 0),
        "{properties:?}"
    );
}

#[test]
fn a_pinned_app_starts_and_its_minimized_window_comes_back_from_its_place() {
    let dock = Dock::start();
    dock.click(dock.dock_centre());
    dock.wait_launched(ALPHA);
    let (_alpha, window) = dock.open(ALPHA);
    wait_until("the new window to have the focus", || {
        dock.focused(window.id)
    });

    let icon = dock.resting_icon(window.id);
    assert!(icon.y >= dock.usable_bottom(), "{icon:?}");
    assert!(
        (centre(icon).0 - dock.width / 2).abs() < icon.width,
        "{icon:?}"
    );

    // Clicked while the app has the focus, the icon neither puts it away
    // nor starts it again.
    dock.click(centre(icon));
    pause(500);
    assert!(!dock.info(window.id).minimized);
    assert_eq!(dock.launches(ALPHA), 1);

    // Minimized, the window has a place of its own after the apps.
    dock.session.compositor().minimize(window.id, true);
    let place = dock.moved_icon(window.id, icon);
    assert!(place.x > icon.x, "{place:?} is not after {icon:?}");
    dock.click(centre(place));
    wait_until("its place to bring the window back", || {
        let info = dock.info(window.id);
        info.focused && !info.minimized
    });
    wait_until("the window's place to go", || {
        dock.icon_of(window.id) == icon
    });
}

#[test]
fn an_icon_brings_its_apps_windows_forward() {
    let dock = Dock::start();
    let compositor = dock.session.compositor();
    let (_older, older) = dock.open(ALPHA);
    let _newer = Window::open(compositor, ALPHA);
    let mut windows = Vec::new();
    wait_until("both of the app's windows", || {
        windows = compositor
            .windows()
            .into_iter()
            .filter(|window| window.app_id == ALPHA)
            .map(|window| window.id)
            .collect();
        windows.len() == 2
    });
    let newer = *windows
        .iter()
        .find(|&&id| id != older.id)
        .expect("the newer window");
    dock.settle();
    let icon = dock.icon_of(older.id);
    assert_eq!(dock.icon_of(newer), icon);

    let (_other, other) = dock.open("other");
    // The dock makes room for the other app's icon.
    let icon = dock.moved_icon(older.id, icon);
    dock.click(centre(icon));
    wait_until("the app to come forward", || dock.focused(newer));
    assert!(!dock.focused(other.id));

    for window in [older.id, newer] {
        compositor.minimize(window, true);
    }
    wait_until("the app's windows to be minimized", || {
        dock.info(older.id).minimized && dock.info(newer).minimized
    });

    // Only the window used last comes back from minimized. The app's icon
    // is next to the other app's, which the minimized windows pushed.
    dock.settle();
    let beside = dock.icon_of(other.id);
    dock.click((beside.x - 2 - beside.width / 2, centre(beside).1));
    wait_until("the last window to come back", || dock.focused(newer));
    assert!(dock.info(older.id).minimized);
}

#[test]
fn minimized_windows_show_as_pictures_after_the_apps() {
    let dock = Dock::start_with(
        Dock::builder().config::<groups::Dock>(|dock| dock.hide_minimized_apps = false),
    );
    let (_alpha, alpha) = dock.open(ALPHA);
    let (green_window, green) = dock.open("green");
    green_window.paint(0x30_c0_60);
    dock.settle();
    let icon = dock.resting_icon(green.id);
    dock.session.compositor().minimize(green.id, true);
    let place = dock.moved_icon(green.id, icon);
    // After the two apps and the line.
    assert!(
        place.x > dock.icon_of(alpha.id).x + 2 * icon.width,
        "{place:?}"
    );
    // The window's picture, not an icon: its color in the middle, and
    // the place is the picture's own, the window's shape to its corner.
    let (x, y) = centre(place);
    let image = dock.screenshot();
    assert!(
        close_to(image.pixel(x, y), 0x30_c0_60, 12),
        "the place does not show the window"
    );
    assert!(
        close_to(image.pixel(place.x + 4, place.y + 4), 0x30_c0_60, 12),
        "the place is larger than the picture: {place:?}"
    );
    let shape = |width: i32, height: i32| f64::from(width) / f64::from(height);
    assert!(
        (shape(place.width, place.height) - shape(green.width, green.height)).abs() < 0.1,
        "the place is not the window's shape: {place:?}"
    );

    dock.session.compositor().minimize(green.id, false);
    wait_until("the dock to drop the window's place", || {
        dock.icon_of(green.id) == icon
    });
}

#[test]
fn an_app_that_is_not_pinned_goes_while_its_windows_are_minimized() {
    let dock = Dock::start();
    let (_alpha, alpha) = dock.open(ALPHA);
    let (_green_window, green) = dock.open("green");
    dock.settle();
    let icon = dock.resting_icon(green.id);
    dock.session.compositor().minimize(green.id, true);
    let place = dock.moved_icon(green.id, icon);
    // Its picture right after the pinned app and the line.
    assert!(
        place.x < dock.icon_of(alpha.id).x + 2 * icon.width,
        "{place:?}"
    );
    dock.session.compositor().minimize(green.id, false);
    wait_until("the app to come back", || dock.icon_of(green.id) == icon);
}

#[test]
fn a_minimized_app_goes_even_pinned_unless_it_can_have_another_window() {
    let dock = Dock::start();
    install(
        &dock.session,
        BETA,
        &mark(&dock.session, BETA),
        "SingleMainWindow=true\n",
    );
    dock.change_dock(|dock| {
        dock.favorite_apps = vec![format!("{ALPHA}.desktop"), format!("{BETA}.desktop")];
    });
    let (_alpha, alpha) = dock.open(ALPHA);
    let (_beta, beta) = dock.open(BETA);
    let (_green, green) = dock.open("green");
    dock.settle();
    let icon = dock.resting_icon(green.id);
    // How far into the dock the app after the pinned ones is.
    let into = || dock.icon_of(green.id).x - dock.plate_ends().0;
    let pinned_both = into();
    let compositor = dock.session.compositor();

    let alpha_icon = dock.resting_icon(alpha.id);
    compositor.minimize(alpha.id, true);
    dock.moved_icon(alpha.id, alpha_icon);
    dock.resting_icon(green.id);
    assert!(
        (into() - pinned_both).abs() <= 2,
        "Alpha, which can have another window, went"
    );

    let beta_icon = dock.resting_icon(beta.id);
    compositor.minimize(beta.id, true);
    dock.moved_icon(beta.id, beta_icon);
    wait_until("Beta, which keeps to one window, to go", || {
        into() <= pinned_both - icon.width / 2
    });
}

#[test]
fn pictures_leaving_with_their_workspace_stay_before_the_trash() {
    let dock = Dock::start_with(
        Dock::builder()
            .animated(1.0)
            .config::<groups::Workspaces>(|workspaces| {
                workspaces.dynamic = false;
                workspaces.count = 2;
            })
            .config::<groups::Dock>(|dock| dock.current_workspace_only = true)
            .config::<groups::Dock>(|dock| dock.applets = applets(&["trash"])),
    );
    dock.motion(|motion| motion.speed = 0.25);
    pause(1000);
    let colors = [0xc0_30_30, 0x30_c0_60, 0x30_30_c0];
    let compositor = dock.session.compositor();
    let mut windows = Vec::new();
    let mut icon_width = 0;
    for (index, &color) in colors.iter().enumerate() {
        let (window, info) = dock.open(&format!("picture{index}"));
        window.paint(color);
        dock.settle();
        let icon = dock.resting_icon(info.id);
        icon_width = icon.width;
        compositor.minimize(info.id, true);
        dock.moved_icon(info.id, icon);
        windows.push((window, info));
    }
    for (_, info) in &windows {
        dock.resting_icon(info.id);
    }
    let (_, right) = dock.plate_ends();
    let trash = right - icon_width;
    let y = dock.dock_centre().1;

    compositor.show_workspace(2);
    let deadline = Instant::now() + Duration::from_millis(1500);
    while Instant::now() < deadline {
        let image = dock.screenshot();
        let past = (trash..dock.width).find(|&x| {
            colors
                .iter()
                .any(|&color| close_to(image.pixel(x, y), color, 12))
        });
        assert_eq!(past, None, "a picture went past the Trash");
    }
}

#[test]
fn only_apps_on_the_workspace_shown_when_set() {
    let dock = Dock::start_with(
        Dock::builder().config::<groups::Dock>(|dock| dock.current_workspace_only = true),
    );
    let (_green_window, green) = dock.open("green");
    dock.settle();
    dock.resting_icon(green.id);
    let compositor = dock.session.compositor();
    compositor.show_workspace(2);
    wait_until("the app to go", || dock.info(green.id).icon.is_none());
    compositor.show_workspace(1);
    wait_until("the app to come back", || {
        dock.info(green.id).icon.is_some()
    });
}

#[test]
fn the_wheel_over_the_dock_goes_between_workspaces() {
    let dock = Dock::start();
    let (_green_window, _) = dock.open("green");
    let compositor = dock.session.compositor();
    wait_until("a second workspace", || compositor.workspaces() >= 2);
    let (x, y) = dock.dock_centre();
    compositor.move_pointer(x, y);
    // The dock hears of the second workspace after the compositor counts
    // it, so a notch before then finds no workspace to go to. There is
    // none past the second either way, so turning again cannot overshoot.
    wait_until("the second workspace shown", || {
        compositor.scroll(0.0, 1.0);
        compositor.shown_workspace() == 2
    });
    wait_until("the first workspace shown again", || {
        compositor.scroll(0.0, -1.0);
        compositor.shown_workspace() == 1
    });
}

#[test]
fn the_wheel_over_the_dock_is_ignored_while_the_apps_card_is_open() {
    let dock = Dock::start();
    let (_green_window, _) = dock.open("green");
    let compositor = dock.session.compositor();
    wait_until("a second workspace", || compositor.workspaces() >= 2);
    open_apps(&dock);
    let (x, y) = dock.dock_centre();
    compositor.move_pointer(x, y);
    for _ in 0..3 {
        compositor.scroll(0.0, 1.0);
        dock.settle();
    }
    assert_eq!(
        compositor.shown_workspace(),
        1,
        "dock wheel must not switch workspaces while the apps card is open"
    );
}

#[test]
fn a_minimized_window_is_pictured_live_when_set() {
    let dock =
        Dock::start_with(Dock::builder().config::<groups::Dock>(|dock| dock.live_previews = true));
    let (green_window, green) = dock.open("green");
    green_window.paint(0x30_c0_60);
    dock.settle();
    let icon = dock.resting_icon(green.id);
    dock.session.compositor().minimize(green.id, true);
    dock.moved_icon(green.id, icon);
    let (x, y) = centre(dock.resting_icon(green.id));
    assert!(close_to(dock.screenshot().pixel(x, y), 0x30_c0_60, 12));

    // More times than there are buffers to show pictures in.
    for color in [0xc0_30_30, 0x30_30_c0, 0xc0_c0_30, 0x30_c0_c0, 0xc0_30_c0] {
        green_window.paint(color);
        wait_until("the picture to follow the window", || {
            close_to(dock.screenshot().pixel(x, y), color, 12)
        });
    }
}

#[test]
fn a_window_comes_back_out_of_its_picture_before_its_place_closes() {
    let dock = animated();
    dock.motion(|motion| motion.speed = 0.25);
    // The app's icon, coming back, would widen the dock at once.
    dock.change_dock(|dock| dock.hide_minimized_apps = false);
    pause(1000);
    let (green_window, green) = dock.open("green");
    green_window.paint(0x30_c0_60);
    dock.settle();
    let icon = dock.resting_icon(green.id);
    let compositor = dock.session.compositor();
    compositor.minimize(green.id, true);
    dock.moved_icon(green.id, icon);
    dock.resting_icon(green.id);
    let ends = dock.plate_ends();

    compositor.minimize(green.id, false);
    pause(300);
    assert_eq!(
        dock.plate_ends(),
        ends,
        "the place closed as the window came out of it"
    );
    wait_until("the place to close", || dock.plate_ends() != ends);
}

#[test]
fn apps_that_are_not_pinned_join_the_dock_while_they_have_windows() {
    let dock = Dock::start();
    let (_alpha, alpha) = dock.open(ALPHA);
    dock.settle();
    let pinned = dock.icon_of(alpha.id);

    let (stray_window, stray) = dock.open("stray");
    wait_until("the unpinned app after the pinned one", || {
        dock.icon_of(stray.id).x > dock.icon_of(alpha.id).x
    });
    // The dock grows around its center.
    assert!(dock.icon_of(alpha.id).x < pinned.x);

    drop(stray_window);
    wait_until("the dock to shrink back once it closed", || {
        dock.icon_of(alpha.id) == pinned
    });
}

#[test]
fn with_running_apps_not_shown_only_the_pinned_apps_are_on_the_dock() {
    let dock = Dock::start();
    dock.change_dock(|dock| dock.show_running_apps = false);
    let (_alpha, alpha) = dock.open(ALPHA);
    let (_stray_window, stray) = dock.open("stray");
    dock.icon_of(alpha.id);
    dock.settle();
    pause(300);
    assert_eq!(
        dock.info(stray.id).icon,
        None,
        "the unpinned app on the dock"
    );
}

#[test]
fn a_dialog_goes_under_its_window_s_icon_rather_than_one_of_its_own() {
    let dock = Dock::start();
    let (window, info) = dock.open("stray");
    let icon = dock.resting_icon(info.id);
    window.open_dialog(dock.session.compositor(), "Dialog");
    dock.settle();
    pause(300);
    assert_eq!(dock.resting_icon(info.id), icon);
}

#[test]
fn a_long_window_title_is_cut_short_in_the_menu() {
    let dock = Dock::start();
    let (_window, window) =
        dock.open("A window whose title goes on and on, much further than a menu is wide");
    let (x, y) = centre(dock.resting_icon(window.id));
    dock.session.compositor().right_click(x, y);
    wait_until("the menu to open", || dock.card_width() > 0);
    dock.settle();
    let width = dock.card_width();
    assert!(width < 360, "the menu is {width} wide");
}

#[test]
fn a_right_click_on_another_icon_opens_its_menu_and_a_left_click_only_closes() {
    let dock = Dock::start();
    let (_alpha_window, alpha) = dock.open(ALPHA);
    let (_beta_window, beta) = dock.open(BETA);
    dock.settle();
    let compositor = dock.session.compositor();
    let (alpha_x, y) = centre(dock.resting_icon(alpha.id));
    let (beta_x, _) = centre(dock.resting_icon(beta.id));
    let over = |x: i32| {
        dock.card_middle()
            .is_some_and(|middle| (middle - x).abs() < (beta_x - alpha_x).abs() / 2)
    };
    compositor.right_click(alpha_x, y);
    wait_until("Alpha's menu", || over(alpha_x));
    dock.settle();
    compositor.right_click(beta_x, y);
    wait_until("Beta's menu in its place", || over(beta_x));
    dock.settle();
    compositor.click(alpha_x, y);
    wait_until("the menu to close", || dock.card_width() == 0);
    pause(300);
    dock.settle();
    assert!(dock.card_width() == 0, "a menu opened again");
    assert!(dock.focused(beta.id), "the click went on to Alpha's icon");
}

#[test]
fn a_finger_held_on_an_icon_opens_its_menu() {
    let dock = Dock::start();
    let (_alpha_window, alpha) = dock.open(ALPHA);
    let (_beta_window, beta) = dock.open(BETA);
    dock.settle();
    dock.session.compositor().fake(Fake::Touchscreen(true));
    let (x, y) = centre(dock.resting_icon(alpha.id));
    long_press(&dock, (x, y), (x, y));
    wait_until("Alpha's menu", || {
        dock.card_middle()
            .is_some_and(|middle| (middle - x).abs() < 20)
    });
    assert!(dock.focused(beta.id), "the finger went on to Alpha's icon");
}

#[test]
fn a_finger_held_on_an_icon_and_moved_drags_it_into_order() {
    let dock = Dock::start();
    dock.change_dock(|dock| {
        dock.favorite_apps = vec![format!("{ALPHA}.desktop"), format!("{BETA}.desktop")];
    });
    let (_alpha, alpha) = dock.open(ALPHA);
    let (_beta, beta) = dock.open(BETA);
    wait_until("the pinned apps in their order", || {
        dock.icon_of(beta.id).x > dock.icon_of(alpha.id).x
    });
    dock.settle();
    dock.session.compositor().fake(Fake::Touchscreen(true));
    let beta_icon = dock.icon_of(beta.id);
    long_press(
        &dock,
        centre(dock.icon_of(alpha.id)),
        (beta_icon.x + beta_icon.width - 4, centre(beta_icon).1),
    );
    wait_until("the icons to change order", || {
        dock.dock_settings().favorite_apps
            == [format!("{BETA}.desktop"), format!("{ALPHA}.desktop")]
    });
    dock.settle();
    assert_eq!(dock.card_width(), 0, "the menu left open");
}

#[test]
fn the_dock_shows_in_the_overview_over_a_fullscreen_window() {
    let dock = Dock::start();
    let (_window, window) = dock.open(ALPHA);
    let compositor = dock.session.compositor();
    let y = dock.dock_centre().1;
    let on_plate = || {
        let image = dock.screenshot();
        (0..dock.width).any(|x| close_to(image.pixel(x, y), CARD, 8))
    };
    wait_until("the plate", on_plate);
    compositor.fullscreen(window.id, true);
    wait_until("the dock hidden", || !on_plate());
    compositor.key("Super_L", KeyAction::Tap);
    wait_until("the overview", || compositor.overview_shown());
    wait_until("the dock over the overview", on_plate);
}

#[test]
fn an_icon_s_menu_has_what_its_app_s_entry_offers() {
    let greeted = |session: &Session| session.directory().join("greeted");
    let dock = Dock::start_running(
        Dock::builder().config::<groups::Dock>(|dock| {
            dock.favorite_apps = vec!["00greeter.desktop".to_owned()];
        }),
        |session| {
            install(
                session,
                "00greeter",
                "true",
                &format!(
                    "Actions=greet;\n\n[Desktop Action greet]\nName=Greet\n\
                     Exec=sh -c \"echo >> {}\"\n",
                    greeted(session).display()
                ),
            );
            session.command(SHELL)
        },
    );
    let compositor = dock.session.compositor();
    let (x, y) = dock.dock_centre();
    compositor.right_click(x, y);
    wait_until("the menu to open", || dock.card_width() > 0);
    dock.settle();
    // The app's own action comes after New Window, with no window open.
    dock.click((x, y - 105));
    wait_until("the app's own action run", || {
        greeted(&dock.session).exists()
    });
}

#[test]
fn force_quit_in_an_app_s_menu_kills_a_window_that_ignores_close() {
    let dock = Dock::start();
    let (alpha_window, alpha) = dock.open(ALPHA);
    alpha_window.ignore_close();
    let (_beta_window, beta) = dock.open(BETA);
    let compositor = dock.session.compositor();
    let (x, y) = centre(dock.resting_icon(alpha.id));

    let open_menu = || {
        compositor.right_click(x, y);
        wait_until("the app's menu to open", || dock.card_width() > 0);
        dock.settle();
        let middle = dock.card_middle().expect("the app's menu");
        let image = dock.screenshot();
        let on_card = |row: i32| {
            let pixel = image.pixel(middle, row);
            close_to(pixel, CARD, 8) && pixel[2] >= pixel[0].saturating_add(5)
        };
        let card_top = (dock.usable().y..dock.usable_bottom() - 14)
            .find(|&row| (row..row + 4).all(on_card))
            .expect("the menu's top edge");
        let card_bottom = (dock.usable().y..dock.usable_bottom() - 10)
            .rev()
            .find(|&row| on_card(row))
            .expect("the menu's bottom edge");
        (middle, card_top, card_bottom)
    };

    // By default Force Quit is hidden, so the bottom item is polite Quit and
    // leaves an unresponsive window open.
    let (middle, default_top, default_bottom) = open_menu();
    let default_height = default_bottom - default_top;
    compositor.click(middle, default_bottom - 20);
    wait_until("the menu to close after default Quit", || {
        dock.card_width() == 0
    });
    pause(300);
    dock.settle();
    assert!(
        compositor
            .windows()
            .iter()
            .any(|window| window.id == alpha.id),
        "Force Quit must stay hidden by default so bottom item triggers polite Quit"
    );
    assert!(!alpha_window.disconnected());

    // Opting into Force Quit adds the destructive row at the bottom of the menu.
    dock.change_dock(|dock| dock.show_force_quit = true);
    pause(300);
    dock.settle();

    // Polite Quit (above Force Quit) does not remove an unresponsive window.
    let (middle, enabled_top, card_bottom) = open_menu();
    let enabled_height = card_bottom - enabled_top;
    assert!(
        enabled_height > default_height + 20,
        "enabling show_force_quit must add the Force Quit row ({default_height} -> {enabled_height})"
    );
    compositor.click(middle, card_bottom - 52);
    wait_until("the menu to close after Quit", || dock.card_width() == 0);
    pause(300);
    dock.settle();
    assert!(
        compositor
            .windows()
            .iter()
            .any(|window| window.id == alpha.id),
        "unresponsive window should ignore polite Quit"
    );
    assert!(!alpha_window.disconnected());

    // Force Quit (bottom item) kills the client through meridian_control.
    let (middle, _, card_bottom) = open_menu();
    compositor.click(middle, card_bottom - 20);
    wait_until("the unresponsive window to be force-killed", || {
        compositor
            .windows()
            .iter()
            .all(|window| window.id != alpha.id)
    });
    wait_until("the killed client connection to close", || {
        alpha_window.disconnected()
    });
    assert!(
        compositor
            .windows()
            .iter()
            .any(|window| window.id == beta.id),
        "unrelated window must stay open after Force Quit"
    );
}

#[test]
fn a_menu_opens_with_no_item_lit() {
    let dock = Dock::start();
    let (_window, window) = dock.open(ALPHA);
    let (x, y) = centre(dock.resting_icon(window.id));
    dock.session.compositor().right_click(x, y);
    wait_until("the menu to open", || dock.card_width() > 0);
    pause(400);
    dock.settle();
    let image = dock.screenshot();
    // An item lit is a row a tenth lighter than the card; a separator is a
    // line of about the same.
    let lit = (dock.usable().y..dock.usable_bottom())
        .flat_map(|y| (0..dock.width).map(move |x| (x, y)))
        .filter(|&(x, y)| close_to(image.pixel(x, y), 0x4a_4a_4d, 2))
        .count();
    assert!(lit < 1000, "{lit} pixels lit");
}

#[test]
fn a_hidden_dock_gives_its_room_back_and_comes_out_at_the_edge() {
    let dock = Dock::start();
    let (_alpha, window) = dock.open(ALPHA);
    dock.change_dock(|dock| dock.visibility = groups::DockVisibility::Autohide);
    wait_until("the dock to give its room back", || {
        dock.usable_bottom() == dock.height
    });

    dock.move_pointer(dock.width / 2, dock.height / 2);
    wait_until("the dock to hide", || {
        dock.icon_of(window.id).y >= dock.height
    });

    dock.move_pointer(dock.width / 2, dock.height - 1);
    wait_until("the dock to come out at the edge", || {
        let icon = dock.icon_of(window.id);
        icon.y + icon.height <= dock.height
    });

    dock.move_pointer(dock.width / 2, dock.height / 2);
    wait_until("the dock to hide again", || {
        dock.icon_of(window.id).y >= dock.height
    });
}

#[test]
fn a_hidden_dock_comes_out_for_the_overview() {
    let dock = Dock::start();
    let compositor = dock.session.compositor();
    let (_alpha, window) = dock.open(ALPHA);
    dock.change_dock(|dock| dock.visibility = groups::DockVisibility::Autohide);
    dock.move_pointer(dock.width / 2, dock.height / 2);
    let hidden = || dock.icon_of(window.id).y >= dock.height;
    wait_until("the dock to hide", hidden);

    compositor.tap("Super_L");
    wait_until("the overview to open", || compositor.overview_shown());
    wait_until("the dock to come out", || {
        let icon = dock.icon_of(window.id);
        icon.y + icon.height <= dock.height
    });
    pause(1000);
    assert!(!hidden(), "the dock hid again in the overview");

    compositor.tap("Super_L");
    wait_until("the overview to close", || !compositor.overview_shown());
    wait_until("the dock to hide again", hidden);
}

#[test]
fn a_dock_out_of_a_maximized_window_s_way_goes_with_the_overview() {
    let dock = Dock::start();
    let compositor = dock.session.compositor();
    let (_alpha, window) = dock.open(ALPHA);
    compositor.maximize(window.id, true);
    dock.change_dock(|dock| dock.visibility = groups::DockVisibility::Dodge);
    dock.move_pointer(dock.width / 2, dock.height / 2);
    let hidden = || dock.icon_of(window.id).y >= dock.height;
    wait_until("the dock to hide", hidden);

    compositor.tap("Super_L");
    wait_until("the dock to come out", || !hidden());
    compositor.tap("Super_L");
    let closed = Instant::now();
    wait_until("the dock to hide again", hidden);
    // As the overview goes, not after the dock's delay for windows moving
    // over it.
    assert!(
        closed.elapsed() < Duration::from_millis(300),
        "the dock stayed out {:?} after the overview closed",
        closed.elapsed()
    );
}

#[test]
fn a_hidden_dock_rises_with_a_finger_up_from_the_bottom() {
    let dock = Dock::start();
    let compositor = dock.session.compositor();
    let (_alpha, window) = dock.open(ALPHA);
    dock.change_dock(|dock| dock.visibility = groups::DockVisibility::Autohide);
    compositor.fake(Fake::Touchscreen(true));
    dock.move_pointer(dock.width / 2, dock.height / 2);
    let hidden = || dock.icon_of(window.id).y >= dock.height;
    wait_until("the dock to hide", hidden);

    let middle = f64::from(dock.width / 2);
    let bottom = f64::from(dock.height - 2);
    // At a finger's pace: one resting on the edge a while is the app's.
    compositor.touch(TouchAction::Down {
        finger: 0,
        x: middle,
        y: bottom,
    });
    for rise in [10.0, 20.0, 30.0, 40.0] {
        compositor.touch(TouchAction::Move {
            finger: 0,
            x: middle,
            y: bottom - rise,
        });
    }
    let part_way = || {
        let icon = dock.icon_of(window.id);
        icon.y < dock.height && icon.y + icon.height > dock.height
    };
    wait_until("the dock part of the way out", part_way);
    // Held there, not sent on out.
    pause(1000);
    assert!(part_way(), "the dock not where the finger holds it");
    compositor.touch(TouchAction::Up { finger: 0 });
    wait_until("the dock out", || {
        let icon = dock.icon_of(window.id);
        icon.y + icon.height <= dock.height
    });
    wait_until("the dock to hide again", hidden);
}

#[test]
fn the_overview_keeps_its_card_above_the_dock_that_comes_out_for_it() {
    let dock = Dock::start();
    let compositor = dock.session.compositor();
    let (_alpha, window) = dock.open(ALPHA);
    dock.change_dock(|dock| dock.visibility = groups::DockVisibility::Autohide);
    dock.move_pointer(dock.width / 2, dock.height / 2);
    wait_until("the dock to hide", || {
        dock.icon_of(window.id).y >= dock.height
    });

    compositor.tap("Super_L");
    wait_until("the overview to open", || compositor.overview_shown());
    wait_until("the dock to come out", || {
        let icon = dock.icon_of(window.id);
        icon.y + icon.height <= dock.height
    });
    let icon = dock.resting_icon(window.id);
    // Along a column clear of the dock, down to where the card ends.
    let card_bottom = || {
        let shot = dock.screenshot();
        (0..dock.height)
            .rev()
            .find(|&y| !close_to(shot.pixel(dock.width / 2 - 100, y), 0x1b_1b_1b, 4))
            .map_or(0, |y| y + 1)
    };
    wait_until("the card to keep above the dock", || {
        card_bottom() <= icon.y - 8
    });
    assert!(
        card_bottom() > dock.height - 300,
        "the card shrank too far: {}",
        card_bottom()
    );
}

const SPIRAL: &str = "org.hexmoss.Spiral";

/// How wide the plate is with `pinned`, or the pins the schema gives, Alpha
/// being the default browser and Beta the default terminal; the default file
/// manager is hidden over any the system has unless `spiral`.
fn width_of_pins(pinned: Option<Vec<String>>, spiral: bool) -> i32 {
    let mut builder = Session::builder()
        .size(1280, 800)
        .dark()
        .config::<groups::Dock>(|dock| dock.magnification = false)
        .config::<groups::Dock>(|dock| dock.show_downloads = false)
        .config::<groups::Dock>(|dock| dock.applets = applets(&[]));
    if let Some(pinned) = pinned {
        builder = builder.config::<groups::Dock>(|dock| dock.favorite_apps = pinned);
    }
    let dock = Dock::start_installed(builder, &[ALPHA, BETA], |session| {
        handle(session, "x-scheme-handler/https", ALPHA);
        fs::write(
            session.directory().join("config/xdg-terminals.list"),
            format!("{BETA}.desktop\n"),
        )
        .expect("the terminal listed");
        install(
            session,
            SPIRAL,
            "true",
            if spiral { "" } else { "Hidden=true\n" },
        );
        session.command(SHELL)
    });
    let (left, right) = dock.plate_ends();
    right - left
}

#[test]
fn the_browser_spiral_and_the_terminal_are_pinned_by_default_and_a_missing_one_leaves_no_gap() {
    let all = width_of_pins(None, true);
    let without_spiral = width_of_pins(None, false);
    let two = width_of_pins(
        Some(vec![format!("{ALPHA}.desktop"), format!("{BETA}.desktop")]),
        false,
    );
    assert!(
        all > without_spiral,
        "default file manager is pinned: {without_spiral} then {all}"
    );
    assert_eq!(
        without_spiral, two,
        "the browser and the terminal, and no empty slot"
    );
}

#[test]
fn a_dodging_dock_hides_only_while_a_window_covers_it() {
    let dock = Dock::start();
    let compositor = dock.session.compositor();
    let (_alpha, window) = dock.open(ALPHA);
    compositor.move_window(window.id, 0, 0);
    dock.change_dock(|dock| dock.visibility = groups::DockVisibility::Dodge);
    wait_until("the dock to give its room back", || {
        dock.usable_bottom() == dock.height
    });
    let shown = || {
        let icon = dock.icon_of(window.id);
        icon.y + icon.height <= dock.height
    };
    let hidden = || dock.icon_of(window.id).y >= dock.height;

    dock.move_pointer(dock.width - 1, 0);
    pause(1000);
    assert!(shown(), "the dock hid with nothing over it");

    compositor.move_window(
        window.id,
        (dock.width - window.width) / 2,
        dock.height - window.height,
    );
    wait_until("the dock to get out of the window's way", hidden);

    dock.move_pointer(dock.width / 2, dock.height - 1);
    wait_until("the dock to come out at the edge", shown);
    dock.move_pointer(dock.width - 1, 0);
    wait_until("the dock to hide under the window again", hidden);

    compositor.minimize(window.id, true);
    wait_until("the dock to come back once the window went", shown);
}

#[test]
fn a_finger_lifted_off_a_dodging_dock_lets_it_hide_under_a_window() {
    let dock = Dock::start();
    let compositor = dock.session.compositor();
    let (_alpha, window) = dock.open(ALPHA);
    compositor.move_window(window.id, 0, 0);
    dock.change_dock(|dock| dock.visibility = groups::DockVisibility::Dodge);
    wait_until("the dock to give its room back", || {
        dock.usable_bottom() == dock.height
    });
    dock.move_pointer(dock.width - 1, 0);
    let hidden = || dock.icon_of(window.id).y >= dock.height;

    compositor.fake(Fake::Touchscreen(true));
    let (x, y) = centre(dock.resting_icon(window.id));
    compositor.touch(TouchAction::Down {
        finger: 0,
        x: f64::from(x),
        y: f64::from(y),
    });
    compositor.touch(TouchAction::Up { finger: 0 });
    pause(500);
    compositor.move_window(
        window.id,
        (dock.width - window.width) / 2,
        dock.height - window.height,
    );
    wait_until("the dock to get out of the window's way", hidden);
}

#[test]
fn a_dodging_dock_ignores_inactive_tiled_and_maximized_windows() {
    let dock = Dock::start();
    let compositor = dock.session.compositor();
    let (_beta, back) = dock.open(BETA);
    let _alpha = Window::open_decorated(compositor, ALPHA);
    let front = compositor.wait_window(ALPHA);
    compositor.move_window(back.id, 0, 0);
    compositor.move_window(front.id, dock.width - front.width, 60);
    dock.change_dock(|dock| dock.visibility = groups::DockVisibility::Dodge);
    wait_until("the dock to give its room back", || {
        dock.usable_bottom() == dock.height
    });
    let shown = || {
        let icon = dock.icon_of(front.id);
        icon.y + icon.height <= dock.height
    };
    let hidden = || dock.icon_of(front.id).y >= dock.height;
    dock.move_pointer(dock.width / 2, dock.height / 2);
    pause(1000);
    assert!(shown(), "the dock hid with nothing over it");

    compositor.focus(back.id);
    compositor.maximize(back.id, true);
    wait_until("the dock to hide under the active maximized window", hidden);
    compositor.focus(front.id);
    wait_until(
        "the dock to come back over an inactive maximized window",
        shown,
    );

    compositor.focus(back.id);
    compositor.maximize(back.id, false);
    compositor.chord(&["Super_L", "Left"]);
    wait_until("Beta tiled down the left half", || {
        dock.info(back.id).height > dock.height / 2
    });
    wait_until("the dock to hide under the active tiled window", hidden);
    compositor.focus(front.id);
    wait_until(
        "the dock to come back over an inactive tiled window while floating is active",
        shown,
    );

    // Dragging the clear window into the top-right quarter makes both part of an active tiled layout.
    let info = dock.info(front.id);
    compositor.drag((info.x + info.width / 2, info.y + 12), (dock.width - 1, 60));
    wait_until("Alpha tiled to the top-right quarter", || {
        let now = dock.info(front.id);
        now.width > front.width
            && now.x >= dock.width / 2 - 20
            && now.y + now.height <= dock.height / 2 + 40
    });
    wait_until(
        "the dock to hide under the peer left-half tile while top-right quarter is active",
        hidden,
    );

    // Once the covering peer tile is minimized, the lone top-right quarter leaves the dock shown.
    compositor.minimize(back.id, true);
    wait_until(
        "the dock to come back with only a clear top-right quarter tiled",
        shown,
    );
}

#[test]
fn a_dodging_dock_comes_out_as_the_desktop_is_shown() {
    let dock = Dock::start();
    let compositor = dock.session.compositor();
    let (_alpha, window) = dock.open(ALPHA);
    dock.change_dock(|dock| dock.visibility = groups::DockVisibility::Dodge);
    wait_until("the dock to give its room back", || {
        dock.usable_bottom() == dock.height
    });
    let shown = || {
        let icon = dock.icon_of(window.id);
        icon.y + icon.height <= dock.height
    };
    let hidden = || dock.icon_of(window.id).y >= dock.height;
    dock.move_pointer(dock.width / 2, dock.height / 2);
    compositor.maximize(window.id, true);
    wait_until("the dock to hide under the window", hidden);

    compositor.chord(&["Super_L", "d"]);
    wait_until("the dock to come out over the desktop", shown);
}

#[test]
fn a_dock_out_over_a_window_stays_while_an_icon_is_dragged() {
    let dock = Dock::start();
    let compositor = dock.session.compositor();
    let (_beta, still) = dock.open(BETA);
    let (_alpha, window) = dock.open(ALPHA);
    compositor.move_window(still.id, 0, 0);
    compositor.move_window(window.id, 0, 0);
    dock.change_dock(|dock| dock.visibility = groups::DockVisibility::Dodge);
    wait_until("the dock to give its room back", || {
        dock.usable_bottom() == dock.height
    });
    // By the icon not dragged, which keeps its place.
    let shown = || {
        let icon = dock.icon_of(still.id);
        icon.y + icon.height <= dock.height
    };
    let hidden = || dock.icon_of(still.id).y >= dock.height;
    wait_until("the dock out with nothing over it", shown);
    compositor.move_window(
        window.id,
        (dock.width - window.width) / 2,
        dock.height - window.height,
    );
    wait_until("the dock to get out of the window's way", hidden);

    dock.move_pointer(dock.width / 2, dock.height - 1);
    wait_until("the dock to come out at the edge", shown);
    dock.settle();
    let icon = centre(dock.icon_of(window.id));
    compositor.hold_dragged(icon, (icon.0, dock.height / 2));
    pause(1000);
    assert!(shown(), "the dock hid under the icon dragged");
    compositor.release();
    dock.move_pointer(dock.width - 1, 0);
    wait_until("the dock to hide once the drag is over", hidden);
}

#[test]
fn a_dodging_dock_hides_only_for_the_window_in_use() {
    let dock = Dock::start();
    let compositor = dock.session.compositor();
    let (_alpha, over) = dock.open(ALPHA);
    let (_beta, beside) = dock.open(BETA);
    compositor.move_window(
        over.id,
        (dock.width - over.width) / 2,
        dock.height - over.height,
    );
    compositor.move_window(beside.id, 0, 40);
    dock.change_dock(|dock| dock.visibility = groups::DockVisibility::Dodge);
    dock.move_pointer(dock.width - 1, 0);
    let hidden = || dock.icon_of(over.id).y >= dock.height;
    for _ in 0..2 {
        compositor.focus(over.id);
        wait_until("the dock to get out of the window's way", hidden);
        compositor.focus(beside.id);
        wait_until("the dock to come back for the window beside it", || {
            !hidden()
        });
    }
}

#[test]
fn icons_grow_under_the_pointer_over_the_windows_not_into_their_room() {
    let dock = Dock::start();
    let compositor = dock.session.compositor();
    let (_alpha, window) = dock.open(ALPHA);
    dock.change_dock(|dock| dock.magnification = true);
    dock.change_dock(|dock| dock.magnification_scale = 2.5);
    dock.move_pointer(dock.width - 1, 0);
    dock.settle();
    let rest = dock.resting_icon(window.id);
    let usable = dock.usable().height;

    let (x, y) = centre(rest);
    dock.move_pointer(x, y);
    wait_until("the icon to grow as far as set", || {
        f64::from(dock.icon_of(window.id).height) > f64::from(rest.height) * 2.2
    });
    assert_eq!(dock.usable().height, usable);
    dock.move_pointer(dock.width - 1, 0);
    wait_until("the icon to shrink back", || {
        dock.icon_of(window.id) == rest
    });

    // The room the icons grow into still belongs to the window below.
    compositor.maximize(window.id, true);
    let (_other, other) = dock.open("other");
    compositor.move_window(other.id, 0, 0);
    dock.settle();
    dock.click((dock.width / 2, usable - 5));
    wait_until("the window below to take the click", || {
        dock.focused(window.id)
    });
}

#[test]
fn icons_grown_go_back_to_rest_as_a_menu_opens() {
    let dock = Dock::start();
    let (_alpha, window) = dock.open(ALPHA);
    dock.change_dock(|dock| dock.magnification = true);
    dock.change_dock(|dock| dock.magnification_scale = 2.0);
    dock.move_pointer(dock.width - 1, 0);
    dock.settle();
    let rest = dock.resting_icon(window.id);
    let (x, y) = centre(rest);
    dock.move_pointer(x, y);
    wait_until("the icon to grow", || {
        dock.icon_of(window.id).height > rest.height
    });
    dock.session.compositor().right_click(x, y);
    wait_until("the icon back at rest under its menu", || {
        dock.icon_of(window.id) == rest
    });
}

#[test]
fn closing_a_window_whose_dock_menu_is_open_restores_magnification() {
    let dock = Dock::start();
    let (_alpha, alpha_win) = dock.open(ALPHA);
    let (beta, beta_win) = dock.open(BETA);
    dock.change_dock(|dock| dock.magnification = true);
    dock.change_dock(|dock| dock.magnification_scale = 2.0);
    dock.move_pointer(dock.width - 1, 0);
    dock.settle();

    let alpha_rest = dock.resting_icon(alpha_win.id);
    let (beta_x, beta_y) = centre(dock.resting_icon(beta_win.id));
    dock.session.compositor().right_click(beta_x, beta_y);
    wait_until("Beta's menu to open", || dock.card_width() > 0);
    dock.settle();

    drop(beta);
    wait_until("Beta's icon to disappear", || {
        dock.session
            .compositor()
            .windows()
            .into_iter()
            .all(|win| win.id != beta_win.id)
    });
    dock.settle();

    let (alpha_x, alpha_y) = centre(dock.resting_icon(alpha_win.id));
    dock.move_pointer(alpha_x, alpha_y);
    wait_until(
        "Alpha's icon to magnify after Beta's menu anchor vanished",
        || dock.icon_of(alpha_win.id).height > alpha_rest.height,
    );
}

#[test]
fn an_icon_grown_under_the_pointer_bounces_inside_the_dock() {
    let dock = Dock::start_with(Dock::builder().animated(1.0));
    let compositor = dock.session.compositor();
    // Slowed for screenshots, each a good part of a leap, to catch it.
    dock.motion(|motion| motion.speed = 0.25);
    dock.change_dock(|dock| dock.magnification_scale = 2.0);
    dock.change_dock(|dock| dock.magnification = true);
    let (_alpha, window) = dock.open(ALPHA);
    compositor.move_window(window.id, 0, 0);
    let (x, y) = centre(dock.resting_icon(window.id));
    compositor.move_pointer(x, y);
    let grown = dock.resting_icon(window.id);
    let top = compositor
        .layers()
        .into_iter()
        .find(|layer| layer.namespace == "dock")
        .expect("the dock's layer")
        .y;

    // Started again from the dock, the app's icon bounces as it grew: its
    // bottom, over the plate, goes up as far as its top does.
    dock.settle();
    let bottom = grown.y + grown.height - 1;
    let backdrop = color_of(dock.screenshot().pixel(5, grown.y));
    let lowest = |under: i32| {
        let image = dock.screenshot();
        (top..=under).rev().find(|&row| {
            let pixel = image.pixel(x, row);
            !close_to(pixel, CARD, 12) && !close_to(pixel, backdrop, 12)
        })
    };
    let resting = lowest(bottom).expect("the icon");
    compositor.middle_click(x, y);
    let mut lift = 0;
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(2800) {
        // Above where the icon rests, clear of the dot, which moves too.
        if let Some(now) = lowest(resting) {
            lift = lift.max(resting - now);
        }
    }
    let highest = grown.y - lift;
    assert!(lift > 4, "the icon did not bounce");
    assert!(highest >= top, "the icon went up to {highest}, past {top}");
}

#[test]
fn icons_are_as_large_at_rest_whether_or_not_they_grow() {
    let dock = Dock::start();
    let (_alpha, window) = dock.open(ALPHA);
    dock.move_pointer(dock.width - 1, 0);
    let still = dock.resting_icon(window.id);

    dock.change_dock(|dock| dock.magnification_scale = 2.5);
    dock.change_dock(|dock| dock.magnification = true);
    pause(500);
    let growing = dock.resting_icon(window.id);
    for (side, have, want) in [
        ("x", growing.x, still.x),
        ("y", growing.y, still.y),
        ("width", growing.width, still.width),
        ("height", growing.height, still.height),
    ] {
        assert!((have - want).abs() <= 1, "{side}: {have} is not {want}");
    }
}

#[test]
fn icons_are_dragged_into_order_and_off_the_dock() {
    let dock = Dock::start();
    let compositor = dock.session.compositor();
    dock.change_dock(|dock| {
        dock.favorite_apps = vec![format!("{ALPHA}.desktop"), format!("{BETA}.desktop")];
    });
    let (_alpha, alpha) = dock.open(ALPHA);
    let (_beta, beta) = dock.open(BETA);
    wait_until("the pinned apps in their order", || {
        dock.icon_of(beta.id).x > dock.icon_of(alpha.id).x
    });
    compositor.move_window(alpha.id, 0, 0);
    compositor.move_window(beta.id, 0, 0);
    dock.settle();

    let beta_icon = dock.icon_of(beta.id);
    compositor.drag(
        centre(dock.icon_of(alpha.id)),
        (beta_icon.x + beta_icon.width - 4, centre(beta_icon).1),
    );
    let favorites = || dock.dock_settings().favorite_apps;
    wait_until("the icons to change order", || {
        favorites() == [format!("{BETA}.desktop"), format!("{ALPHA}.desktop")]
    });
    wait_until("the icons to trade places", || {
        dock.icon_of(beta.id).x < dock.icon_of(alpha.id).x
    });

    // Off the dock, a pinned app is unpinned and stays while it runs.
    dock.settle();
    compositor.drag(
        centre(dock.icon_of(beta.id)),
        (dock.width / 2, dock.height / 3),
    );
    wait_until("the icon to be unpinned", || {
        favorites() == [format!("{ALPHA}.desktop")]
    });
    wait_until("the running app to stay on the dock", || {
        dock.icon_of(beta.id).x > dock.icon_of(alpha.id).x
    });
}

#[test]
fn the_default_browser_and_terminal_stay_pinned_as_such() {
    let dock = Dock::start_with(Dock::builder().config::<groups::Dock>(|dock| {
        dock.favorite_apps = vec!["default:browser".to_owned(), "default:terminal".to_owned()];
    }));
    let compositor = dock.session.compositor();
    handle(&dock.session, "x-scheme-handler/https", ALPHA);
    fs::write(
        dock.session.directory().join("config/xdg-terminals.list"),
        format!("{BETA}.desktop\n"),
    )
    .expect("the terminal listed");
    // Opened last, the browser still comes first, where it is pinned.
    let (_beta, beta) = dock.open(BETA);
    let (_alpha, alpha) = dock.open(ALPHA);
    wait_until("the browser before the terminal", || {
        dock.icon_of(alpha.id).x < dock.icon_of(beta.id).x
    });
    compositor.move_window(alpha.id, 0, 0);
    compositor.move_window(beta.id, 0, 0);
    dock.settle();

    let beta_icon = dock.icon_of(beta.id);
    compositor.drag(
        centre(dock.icon_of(alpha.id)),
        (beta_icon.x + beta_icon.width - 4, centre(beta_icon).1),
    );
    let favorites = || dock.dock_settings().favorite_apps;
    wait_until("the defaults to change order", || {
        favorites() == ["default:terminal", "default:browser"]
    });

    dock.settle();
    compositor.drag(
        centre(dock.icon_of(alpha.id)),
        (dock.width / 2, dock.height / 3),
    );
    wait_until("the browser to be unpinned", || {
        favorites() == ["default:terminal"]
    });
}

#[test]
fn an_icon_darkens_while_it_is_pressed() {
    let dock = Dock::start();
    let compositor = dock.session.compositor();
    let (_alpha, alpha) = dock.open(ALPHA);
    compositor.move_window(alpha.id, 0, 0);
    dock.settle();
    let at = centre(dock.resting_icon(alpha.id));
    compositor.move_pointer(at.0, at.1);
    let icon = dock.resting_icon(alpha.id);
    let light = || {
        let image = dock.screenshot();
        (icon.x..icon.x + icon.width)
            .flat_map(|x| (icon.y..icon.y + icon.height).map(move |y| (x, y)))
            .flat_map(|(x, y)| image.pixel(x, y))
            .map(u32::from)
            .sum::<u32>()
    };
    let lit = light();
    compositor.hold_dragged(at, at);
    wait_until("the icon darker under the press", || light() * 10 < lit * 9);
    compositor.release();
}

#[test]
fn an_icon_dropped_goes_from_the_pointer_into_its_place() {
    let dock = Dock::start_with(Dock::builder().animated(1.0));
    dock.motion(|motion| motion.speed = 0.25);
    let compositor = dock.session.compositor();
    dock.change_dock(|dock| {
        dock.favorite_apps = vec![format!("{ALPHA}.desktop"), format!("{BETA}.desktop")];
    });
    let (_alpha, alpha) = dock.open(ALPHA);
    let (_beta, beta) = dock.open(BETA);
    compositor.move_window(alpha.id, 0, 0);
    compositor.move_window(beta.id, 0, 0);
    let alpha_icon = dock.resting_icon(alpha.id);
    let beta_icon = dock.resting_icon(beta.id);
    let backdrop = color_of(dock.screenshot().pixel(5, beta_icon.y));
    let rim = {
        let (left, _) = dock.plate_ends();
        let image = dock.screenshot();
        // Past the plate's corner, which bends along its top for 1.4 times
        // its radius.
        (beta_icon.y - 60..beta_icon.y + beta_icon.height)
            .find(|&row| !close_to(image.pixel(left + 40, row), backdrop, 12))
            .expect("the plate")
    };
    // How far above the plate's rim something is drawn over Beta's place.
    let above_rim = || {
        let image = dock.screenshot();
        (rim - 60..rim - 1)
            .find(|&row| {
                (beta_icon.x..beta_icon.x + beta_icon.width)
                    .any(|column| !close_to(image.pixel(column, row), backdrop, 12))
            })
            .map_or(0, |row| rim - row)
    };
    compositor.hold_dragged(
        (centre(alpha_icon).0, alpha_icon.y + alpha_icon.height - 4),
        (beta_icon.x + beta_icon.width - 4, beta_icon.y + 4),
    );
    compositor.release();
    let mut heights = Vec::new();
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(600) {
        heights.push(above_rim());
    }
    wait_until("Alpha in Beta's place", || {
        let now = dock.icon_of(alpha.id);
        (now.y - alpha_icon.y).abs() <= 1 && (now.x - beta_icon.x).abs() <= 2
    });
    dock.settle();
    assert_eq!(above_rim(), 0, "Alpha in its place, under the rim");
    assert!(
        heights.iter().any(|&height| height >= 12),
        "Alpha was in its place at once: {heights:?} above the rim"
    );
}

fn drag_apart(magnified: bool) {
    let dock = Dock::start();
    let compositor = dock.session.compositor();
    dock.change_dock(|dock| {
        dock.favorite_apps = vec![format!("{ALPHA}.desktop"), format!("{BETA}.desktop")];
    });
    let (_alpha, alpha) = dock.open(ALPHA);
    let (_beta, beta) = dock.open(BETA);
    wait_until("the pinned apps in their order", || {
        dock.icon_of(beta.id).x > dock.icon_of(alpha.id).x
    });
    compositor.move_window(alpha.id, 0, 0);
    compositor.move_window(beta.id, 0, 0);
    dock.settle();
    let (alpha_icon, beta_icon) = (dock.icon_of(alpha.id), dock.icon_of(beta.id));
    if magnified {
        dock.change_dock(|dock| dock.magnification_scale = 2.5);
        dock.change_dock(|dock| dock.magnification = true);
        dock.settle();
    }

    compositor.hold_dragged(
        centre(alpha_icon),
        (beta_icon.x + beta_icon.width - 4, centre(beta_icon).1),
    );
    wait_until("Beta to move into Alpha's place", || {
        let moved = dock.icon_of(beta.id);
        (moved.x - alpha_icon.x).abs() <= 2 && (moved.width - beta_icon.width).abs() <= 2
    });
    compositor.release();
    wait_until("the icons in their new order", || {
        dock.dock_settings().favorite_apps
            == [format!("{BETA}.desktop"), format!("{ALPHA}.desktop")]
    });
    compositor.move_pointer(0, 0);
    dock.settle();
    wait_until("each where the other was", || {
        (dock.icon_of(alpha.id).x - beta_icon.x).abs() <= 2
            && (dock.icon_of(beta.id).x - alpha_icon.x).abs() <= 2
    });
}

#[test]
fn icons_move_apart_where_one_dragged_would_go() {
    drag_apart(false);
}

#[test]
fn icons_do_not_grow_while_one_is_dragged() {
    drag_apart(true);
}

#[test]
fn icons_grown_shrink_as_a_drag_starts() {
    let dock = Dock::start_with(Dock::builder().animated(1.0));
    let compositor = dock.session.compositor();
    dock.change_dock(|dock| {
        dock.favorite_apps = vec![format!("{ALPHA}.desktop"), format!("{BETA}.desktop")];
    });
    let (_alpha, alpha) = dock.open(ALPHA);
    let (_beta, beta) = dock.open(BETA);
    compositor.move_window(alpha.id, 0, 0);
    compositor.move_window(beta.id, 0, 0);
    let rest = dock.resting_icon(beta.id);
    dock.change_dock(|dock| dock.magnification_scale = 2.0);
    dock.change_dock(|dock| dock.magnification = true);
    let (x, y) = centre(dock.resting_icon(alpha.id));
    compositor.move_pointer(x, y);
    wait_until("Beta to grow beside the pointer", || {
        dock.icon_of(beta.id).width > rest.width
    });

    // Taken up quickly towards Beta, as a flick does.
    compositor.hold_dragged((x, y), (x, y));
    for step in 1..=4 {
        pause(8);
        compositor.move_pointer(x + 3 * step, y - 5 * step);
    }
    wait_until("Beta back to its size at rest", || {
        dock.icon_of(beta.id).width == rest.width
    });
    compositor.release();
}

#[test]
fn an_icon_held_over_its_place_keeps_it() {
    // Growing under the pointer, as icons do unless turned off.
    let dock = Dock::start_with(
        Dock::builder()
            .animated(1.0)
            .config::<groups::Dock>(move |dock| {
                dock.favorite_apps = vec![format!("{ALPHA}.desktop"), format!("{BETA}.desktop")];
            })
            .config::<groups::Dock>(|dock| dock.magnification = true),
    );
    let compositor = dock.session.compositor();
    let (_alpha, alpha) = dock.open(ALPHA);
    let (_beta, beta) = dock.open(BETA);
    compositor.move_window(alpha.id, 0, 0);
    compositor.move_window(beta.id, 0, 0);
    compositor.move_pointer(0, 0);
    let beta_icon = dock.resting_icon(beta.id);
    let (x, y) = centre(dock.resting_icon(alpha.id));
    compositor.move_pointer(x, y);
    wait_until("Beta to grow beside the pointer", || {
        dock.icon_of(beta.id).width > beta_icon.width
    });

    compositor.hold_dragged((x, y), (x, y));
    let mut seen = Vec::new();
    for step in 1..=40 {
        compositor.move_pointer(x + step.min(12), y - step.min(4));
        seen.push(dock.icon_of(beta.id).x);
        pause(16);
    }
    compositor.release();
    // Shrinking back to its size at rest, and no further.
    assert!(
        seen.iter().all(|&at| at >= beta_icon.x - 2),
        "Beta went into Alpha's place: {seen:?} from {}",
        beta_icon.x
    );
}

#[test]
fn the_name_of_an_icon_taken_up_stays_away() {
    let dock = animated();
    let compositor = dock.session.compositor();
    dock.change_dock(|dock| {
        dock.favorite_apps = vec![format!("{ALPHA}.desktop"), format!("{BETA}.desktop")];
    });
    let (_alpha, alpha) = dock.open(ALPHA);
    let (_beta, beta) = dock.open(BETA);
    compositor.move_window(alpha.id, 0, 0);
    compositor.move_window(beta.id, 0, 0);
    dock.resting_icon(beta.id);
    let icon = dock.resting_icon(alpha.id);
    let (x, y) = centre(icon);
    compositor.move_pointer(x, y);
    // Over the first icon its name reaches out past the plate's end.
    let backdrop = color_of(dock.screenshot().pixel(2, icon.y));
    let beside = |image: &Image, rows: std::ops::Range<i32>| {
        rows.flat_map(|y| (icon.x - 70..icon.x - 16).map(move |x| (x, y)))
            .filter(|&(x, y)| !close_to(image.pixel(x, y), backdrop, 40))
            .count()
    };
    wait_until("the name over the icon", || {
        beside(&dock.screenshot(), icon.y - 50..icon.y - 20) > 100
    });
    compositor.hold_dragged((x, y), (x, y));
    let mut most = 0;
    for step in 1..=24 {
        compositor.move_pointer(x + step.min(14), y - 3 * step.min(14));
        // Lower than the name was, where it came back as the place closed.
        most = most.max(beside(&dock.screenshot(), icon.y - 10..icon.y + 30));
    }
    compositor.release();
    assert!(most < 50, "the name is back: {most} pixels of it");
}

#[test]
fn an_icon_taken_up_grown_shrinks_as_it_goes() {
    let dock = animated();
    let compositor = dock.session.compositor();
    let (_alpha, alpha) = dock.open(ALPHA);
    compositor.move_window(alpha.id, 0, 0);
    let rest = dock.resting_icon(alpha.id);
    dock.change_dock(|dock| dock.magnification_scale = 2.0);
    dock.change_dock(|dock| dock.magnification = true);
    dock.motion(|motion| motion.speed = 0.25);
    // The keyfile backend passes changes on at most so often.
    pause(1000);
    let (x, y) = centre(rest);
    compositor.move_pointer(x, y);
    wait_until("the icon to grow under the pointer", || {
        dock.icon_of(alpha.id).width > rest.width * 3 / 2
    });
    pause(1000);

    // Well off the dock, where only what is dragged shows.
    let held = (x + 200, y - 300);
    compositor.hold_dragged((x, y), (x, y));
    compositor.move_pointer(x + 20, y - 30);
    compositor.move_pointer(held.0, held.1);
    // How far across its blue reaches, whichever part the pointer holds.
    let across = |image: &Image| {
        let blue = |x: i32, y: i32| {
            let [red, _, blue] = image.pixel(x, y);
            blue > red.saturating_add(60)
        };
        let drawn: Vec<i32> = (held.0 - 120..held.0 + 120)
            .filter(|&x| (held.1 - 120..held.1 + 120).any(|y| blue(x, y)))
            .collect();
        drawn.last().map_or(0, |last| last - drawn[0] + 1)
    };
    let mut widths = Vec::new();
    wait_until("the icon back to its size at rest", || {
        let width = across(&dock.screenshot());
        widths.push(width);
        width > 0 && width <= rest.width + 2
    });
    compositor.release();
    assert!(
        widths
            .iter()
            .any(|&width| width > rest.width + 8 && width < rest.width * 2),
        "{widths:?} across, {} at rest",
        rest.width
    );
}

#[test]
fn what_a_drop_off_the_dock_would_do_is_said_on_glass() {
    let dock = glass();
    let compositor = dock.session.compositor();
    let (red_window, red) = dock.open(ALPHA);
    compositor.resize_window(red.id, 400, 400);
    red_window.paint(0xe0_20_20);
    compositor.move_window(red.id, 100, 100);
    dock.settle();
    let icon = dock.resting_icon(red.id);
    // Held by its middle on the window's right edge.
    let held = (500, 300);
    compositor.hold_dragged(centre(icon), held);
    // Through the pill over its word, either side of the edge.
    let row = held.1 - icon.height / 2 - 35;
    wait_until("the pill over the icon", || {
        let [_, green, _] = dock.screenshot().pixel(held.0 - 20, row);
        green > 0x26
    });
    dock.settle();
    let image = dock.screenshot();
    compositor.release();
    let [red_left, green_left, _] = image.pixel(held.0 - 20, row);
    let [red_right, green_right, _] = image.pixel(held.0 + 1, row);
    assert!(
        red_left > green_left.saturating_add(20),
        "the red does not show through the pill: left={:?}",
        image.pixel(held.0 - 20, row)
    );
    assert!(
        red_right > green_right.saturating_add(2),
        "the red is not blurred past where it ends: right={:?}",
        image.pixel(held.0 + 1, row)
    );
}

#[test]
fn what_is_said_over_an_icon_thrown_away_keeps_its_glass_as_it_fades() {
    let dock = Dock::start_with(Dock::builder().glass().light().animated(1.0));
    dock.motion(|motion| motion.speed = 0.25);
    let compositor = dock.session.compositor();
    let (red_window, red) = dock.open(ALPHA);
    compositor.resize_window(red.id, 400, 400);
    red_window.paint(0xe0_20_20);
    compositor.move_window(red.id, 100, 100);
    dock.settle();
    let icon = dock.resting_icon(red.id);
    let held = (500, 300);
    let (x, y) = centre(icon);
    compositor.hold_dragged((x, y), (x, y));
    compositor.move_pointer(x + 20, y - 30);
    compositor.move_pointer(held.0, held.1);
    let row = held.1 - icon.height / 2 - 35;
    // How much of the pill shows over the window, and how far the red
    // spills past the window's edge under it.
    let tint = |image: &Image| i32::from(image.pixel(held.0 - 20, row)[1]) - 0x20;
    let spill = |image: &Image| {
        let [red, green, _] = image.pixel(held.0 + 1, row);
        i32::from(red) - i32::from(green)
    };
    wait_until("the pill over the icon", || tint(&dock.screenshot()) > 6);
    pause(1000);
    let rest = dock.screenshot();
    let (rest_spill, rest_tint) = (spill(&rest), tint(&rest));
    assert!(
        rest_spill > 2,
        "the red is not blurred at rest: spill={rest_spill}, tint={rest_tint}"
    );

    compositor.release();
    let mut fading = 0;
    for _ in 0..20 {
        let image = dock.screenshot();
        let now_tint = tint(&image);
        if now_tint <= 3 {
            break;
        }
        fading += 1;
        // The glass fades along with the pill, keeping about the share of
        // the red it shows at rest.
        let now_spill = spill(&image);
        assert!(
            now_spill * rest_tint * 4 > now_tint * rest_spill * 3,
            "the glass went before the pill: now=({now_spill}, {now_tint}) rest=({rest_spill}, {rest_tint})"
        );
    }
    assert!(fading >= 2, "the pill was gone at once");
}

#[test]
fn an_icon_let_go_before_its_drag_starts_stays_in_its_place() {
    let dock = Dock::start();
    let compositor = dock.session.compositor();
    let (_alpha, alpha) = dock.open(ALPHA);
    compositor.move_window(alpha.id, 0, 0);
    let icon = dock.resting_icon(alpha.id);
    let (x, y) = centre(icon);

    // Let go of before the compositor hears of the drag, which it turns
    // down then.
    compositor.hold_dragged((x, y), (x, y));
    dock.shell.while_stopped(|| {
        compositor.move_pointer(x + 8, y - 20);
        compositor.move_pointer(x + 16, y - 60);
        compositor.release();
    });
    pause(1000);
    assert_eq!(dock.resting_icon(alpha.id), icon);
    assert_eq!(
        dock.dock_settings().favorite_apps,
        [format!("{ALPHA}.desktop")]
    );
}

#[test]
fn the_trash_shows_something_is_in_it_and_a_click_opens_it() {
    let dock = Dock::start_running(Dock::builder(), |session| away_from_drives(session, ""));
    install(
        &dock.session,
        "org.example.Trash",
        &mark(&dock.session, "trash"),
        "MimeType=x-scheme-handler/trash;\n",
    );
    handle(&dock.session, "x-scheme-handler/trash", "org.example.Trash");
    let trash = dock.session.directory().join("data/Trash/files");
    fs::create_dir_all(&trash).expect("the Trash");
    dock.change_dock(|dock| dock.applets = applets(&["trash"]));
    pause(1000);
    dock.settle();

    let empty = dock.screenshot();
    fs::write(trash.join("junk.txt"), "junk").expect("something in the Trash");
    wait_until("the Trash to look full", || dock.screenshot() != empty);

    let (_, right) = dock.plate_ends();
    dock.click((right - 30, dock.dock_centre().1));
    dock.wait_launched("trash");
}

#[test]
fn the_trash_on_a_drive_fills_the_trash_and_is_emptied_with_it() {
    let dock = start_with_a_drive(
        "for wait in $(seq 600); do [ -e \"$1/trash\" ] && break; sleep 0.1; done
         trash=/media/USB/.Trash-$(id -u)
         mkdir -p \"$trash/files\" \"$trash/info\" && echo junk > \"$trash/files/junk.txt\"
         for wait in $(seq 600); do
             [ -z \"$(ls -A \"$trash/files\")\" ] && touch \"$1/emptied\" && break
             sleep 0.1
         done",
    );
    dock.change_dock(|dock| dock.applets = applets(&["trash"]));
    fs::write(dock.session.directory().join("plug"), "").expect("the drive plugged in");
    pause(1000);
    dock.settle();

    let (_, right) = dock.plate_ends();
    let trash = (right - 30, dock.dock_centre().1);
    let trash_icon = || {
        let image = dock.screenshot();
        (-20..20)
            .flat_map(|dy| (-20..20).map(move |dx| (dx, dy)))
            .map(|(dx, dy)| image.pixel(trash.0 + dx, trash.1 + dy))
            .collect::<Vec<_>>()
    };
    let empty = trash_icon();
    fs::write(dock.session.directory().join("trash"), "").expect("something in its Trash");
    wait_until("the Trash to look full", || trash_icon() != empty);
    dock.settle();

    let compositor = dock.session.compositor();
    let beside = (20, 200);
    let undimmed = compositor.screenshot().pixel(beside.0, beside.1);
    compositor.right_click(trash.0, trash.1);
    wait_until("the menu to open", || dock.card_width() > 0);
    dock.settle();
    let middle = dock.card_middle().expect("the Trash's menu");
    // Empty Trash, the second of its items, just over the dock.
    compositor.click(middle, dock.dock_centre().1 - 71);
    wait_until("the question", || {
        compositor.screenshot().pixel(beside.0, beside.1) != undimmed
    });
    compositor.settle();
    compositor.chord(&["Alt_L", "e"]);
    wait_until("the drive's Trash emptied", || {
        dock.session.directory().join("emptied").exists()
    });
    wait_until("the Trash to look empty", || trash_icon() == empty);
}

/// The shell run as `session.command(SHELL)` is, where every drive of the
/// computer is read-only: so that it finds no Trash on them, and could
/// delete nothing on them if it tried. `then` is run first, in `sh` with
/// the session's directory as `$1`.
fn away_from_drives(session: &Session, then: &str) -> Command {
    let signals = session.directory().display().to_string();
    let mut command = session.command("unshare");
    command
        .args(["--map-current-user", "--mount", "--keep-caps", "sh", "-c"])
        .arg(format!(
            "awk '$4 ~ /(^|,)rw(,|$)/ && $1 ~ /^\\/dev\\// {{ print $2 }}' /proc/self/mounts |
                 while read -r top; do
                     mount -o remount,bind,ro \"$(printf %b \"$top\")\" || exit 1
                 done || exit 1
             {then}
             exec \"$0\""
        ))
        .args([SHELL, &signals]);
    command
}

fn start_with_a_drive(plugged: &str) -> Dock {
    Dock::start_running(Dock::builder(), |session| {
        away_from_drives(
            session,
            &format!(
                "mount -t tmpfs none /media && mkdir /media/USB || exit 1
                 (
                     for wait in $(seq 600); do [ -e \"$1/plug\" ] && break; sleep 0.1; done
                     mount -t ramfs USB /media/USB
                     {plugged}
                 ) &"
            ),
        )
    })
}

const UDISKS_MANAGER_XML: &str = r#"<node><interface name="org.freedesktop.DBus.ObjectManager">
  <method name="GetManagedObjects"><arg type="a{oa{sa{sv}}}" direction="out"/></method>
  <signal name="InterfacesAdded"><arg type="o"/><arg type="a{sa{sv}}"/></signal>
  <signal name="InterfacesRemoved"><arg type="o"/><arg type="as"/></signal>
</interface></node>"#;
const FILESYSTEM_XML: &str = r#"<node><interface name="org.freedesktop.UDisks2.Filesystem">
  <method name="Mount"><arg type="a{sv}" direction="in"/><arg type="s" direction="out"/></method>
  <method name="Unmount"><arg type="a{sv}" direction="in"/></method>
</interface></node>"#;
const DRIVE_XML: &str = r#"<node><interface name="org.freedesktop.UDisks2.Drive">
  <method name="Eject"><arg type="a{sv}" direction="in"/></method>
  <method name="PowerOff"><arg type="a{sv}" direction="in"/></method>
</interface></node>"#;
const STICK_DRIVE: &str = "/org/freedesktop/UDisks2/drives/Stick";
const STICK_BLOCK: &str = "/org/freedesktop/UDisks2/block_devices/sdb1";

type Interfaces = HashMap<String, HashMap<String, OwnedVariant>>;

fn clone_interfaces(interfaces: &Interfaces) -> Interfaces {
    interfaces
        .iter()
        .map(|(iface, props)| {
            let props = props
                .iter()
                .map(|(name, val)| (name.clone(), val.try_clone().expect("value")))
                .collect();
            (iface.clone(), props)
        })
        .collect()
}

struct Stick {
    udisks: Service,
    objects: Arc<Mutex<HashMap<OwnedObjectPath, Interfaces>>>,
    root: PathBuf,
}

impl Stick {
    fn start(
        session: &Session,
        unmount: impl Fn(&meridian_testing::Call) -> meridian_testing::Answer + Send + 'static,
    ) -> Self {
        let root = session.directory().join("media/STICK");
        fs::create_dir_all(&root).expect("the stick's folder");
        let objects = Arc::new(Mutex::new(HashMap::<OwnedObjectPath, Interfaces>::new()));
        let managed = Arc::clone(&objects);
        let udisks = Service::builder("org.freedesktop.UDisks2")
            .object("/org/freedesktop/UDisks2", UDISKS_MANAGER_XML, move |_| {
                let snapshot: HashMap<OwnedObjectPath, Interfaces> = managed
                    .lock()
                    .expect("the objects")
                    .iter()
                    .map(|(path, ifaces)| (path.clone(), clone_interfaces(ifaces)))
                    .collect();
                Ok(Reply::with((snapshot,)))
            })
            .object(STICK_BLOCK, FILESYSTEM_XML, unmount)
            .object(STICK_DRIVE, DRIVE_XML, |_| Ok(Reply::empty()))
            .start(session.system_bus().address());
        Self {
            udisks,
            objects,
            root,
        }
    }

    fn interfaces_with_mounts(mounts: Vec<Vec<u8>>) -> [(&'static str, Interfaces); 2] {
        let properties = |pairs: Vec<(&str, OwnedVariant)>| {
            pairs
                .into_iter()
                .map(|(name, prop)| (name.to_owned(), prop))
                .collect::<HashMap<_, _>>()
        };
        let drive = OwnedObjectPath::try_from(STICK_DRIVE).expect("an object path");
        [
            (
                STICK_DRIVE,
                HashMap::from([(
                    "org.freedesktop.UDisks2.Drive".to_owned(),
                    properties(vec![
                        ("Removable", value(true)),
                        ("Ejectable", value(true)),
                        ("ConnectionBus", value("usb")),
                    ]),
                )]),
            ),
            (
                STICK_BLOCK,
                HashMap::from([
                    (
                        "org.freedesktop.UDisks2.Block".to_owned(),
                        properties(vec![
                            ("Drive", value(drive)),
                            ("HintSystem", value(false)),
                            ("IdLabel", value("STICK")),
                        ]),
                    ),
                    (
                        "org.freedesktop.UDisks2.Filesystem".to_owned(),
                        properties(vec![("MountPoints", value(mounts))]),
                    ),
                ]),
            ),
        ]
    }

    fn interfaces(&self) -> [(&'static str, Interfaces); 2] {
        let mut mount_point = self.root.as_os_str().as_encoded_bytes().to_vec();
        mount_point.push(0);
        Self::interfaces_with_mounts(vec![mount_point])
    }

    fn plug(&self) {
        self.plug_interfaces(self.interfaces());
    }

    fn plug_unmounted(&self) {
        self.plug_interfaces(Self::interfaces_with_mounts(Vec::new()));
    }

    fn plug_interfaces(&self, items: [(&'static str, Interfaces); 2]) {
        for (path, interfaces) in items {
            let path = OwnedObjectPath::try_from(path).expect("an object path");
            self.objects
                .lock()
                .expect("the objects")
                .insert(path.clone(), clone_interfaces(&interfaces));
            self.udisks.emit(
                "/org/freedesktop/UDisks2",
                "org.freedesktop.DBus.ObjectManager",
                "InterfacesAdded",
                &(path, interfaces),
            );
        }
    }

    fn unplug(&self) {
        for (path, interfaces) in self.interfaces() {
            let path = OwnedObjectPath::try_from(path).expect("an object path");
            self.objects.lock().expect("the objects").remove(&path);
            let names: Vec<String> = interfaces.into_keys().collect();
            self.udisks.emit(
                "/org/freedesktop/UDisks2",
                "org.freedesktop.DBus.ObjectManager",
                "InterfacesRemoved",
                &(path, names),
            );
        }
    }
}

fn by_force(call: &meridian_testing::Call) -> bool {
    let options: HashMap<String, OwnedVariant> = call.args();
    meridian_loop::bus::get::<bool>(&options, "force").unwrap_or(false)
}

#[test]
fn a_drive_plugged_in_joins_the_applets_opens_and_leaves_when_taken_out() {
    let dock = Dock::start_with(Dock::builder().system_bus());
    let stick = Stick::start(&dock.session, |_| Ok(Reply::empty()));
    install(
        &dock.session,
        "org.example.Files",
        &mark(&dock.session, "files"),
        "MimeType=inode/directory;\n",
    );
    handle(&dock.session, "inode/directory", "org.example.Files");
    let before = dock.plate_ends();

    stick.plug();
    wait_until("the drive to join the dock", || {
        let (left, right) = dock.plate_ends();
        right - left > before.1 - before.0
    });
    dock.settle();
    let (_, right) = dock.plate_ends();
    dock.click((right - 30, dock.dock_centre().1));
    dock.wait_launched("files");

    let compositor = dock.session.compositor();
    compositor.right_click(right - 30, dock.dock_centre().1);
    wait_until("the menu to open", || dock.card_width() > 0);
    dock.settle();
    let middle = dock.card_middle().expect("the drive's menu");
    // Eject, the second of its items, just over the dock.
    compositor.click(middle, dock.dock_centre().1 - 71);
    wait_until("the drive unmounted and ejected", || {
        stick.udisks.calls_to("Eject").len() == 1
    });
    assert_eq!(stick.udisks.calls_to("Unmount").len(), 1);
    stick.unplug();
    wait_until("the drive to leave the dock", || {
        dock.plate_ends() == before
    });
}

#[test]
fn a_drive_in_use_names_its_apps_and_is_taken_out_by_force_once_asked() {
    let dock = Dock::start_with(Dock::builder().system_bus());
    let stick = Stick::start(&dock.session, |call| {
        if by_force(call) {
            Ok(Reply::empty())
        } else {
            Err((
                "org.freedesktop.UDisks2.Error.DeviceBusy".to_owned(),
                "target is busy".to_owned(),
            ))
        }
    });
    let before = dock.plate_ends();
    stick.plug();
    wait_until("the drive to join the dock", || dock.plate_ends() != before);
    pause(1000);
    dock.settle();

    let compositor = dock.session.compositor();
    let beside = (20, 200);
    let undimmed = compositor.screenshot().pixel(beside.0, beside.1);
    let (_, right) = dock.plate_ends();
    compositor.right_click(right - 30, dock.dock_centre().1);
    wait_until("the menu to open", || dock.card_width() > 0);
    dock.settle();
    let middle = dock.card_middle().expect("the drive's menu");
    compositor.click(middle, dock.dock_centre().1 - 71);
    wait_until("the question", || {
        compositor.screenshot().pixel(beside.0, beside.1) != undimmed
    });
    compositor.settle();
    compositor.chord(&["Alt_L", "e"]);
    wait_until("the drive unmounted by force", || {
        stick.udisks.calls_to("Unmount").iter().any(by_force)
    });
}

#[test]
fn a_drive_that_cannot_be_taken_out_says_why() {
    let dock = Dock::start_with(Dock::builder().system_bus());
    let stick = Stick::start(&dock.session, |_| {
        Err((
            "org.freedesktop.UDisks2.Error.Failed".to_owned(),
            "the drive is gone".to_owned(),
        ))
    });
    let before = dock.plate_ends();
    stick.plug();
    wait_until("the drive to join the dock", || dock.plate_ends() != before);
    pause(1000);
    dock.settle();

    let compositor = dock.session.compositor();
    // A banner under the bar, at its right end.
    let banner = (dock.width - 110, 100);
    let backdrop = dock.screenshot().pixel(banner.0, banner.1);
    let (_, right) = dock.plate_ends();
    compositor.right_click(right - 30, dock.dock_centre().1);
    wait_until("the menu to open", || dock.card_width() > 0);
    dock.settle();
    let middle = dock.card_middle().expect("the drive's menu");
    compositor.click(middle, dock.dock_centre().1 - 71);
    wait_until("a banner", || {
        dock.screenshot().pixel(banner.0, banner.1) != backdrop
    });
}

#[test]
fn an_unmounted_drive_joins_the_dock_and_mounts_and_opens_on_click() {
    let dock = Dock::start_with(Dock::builder().system_bus());
    let mount_path = dock.session.directory().join("media/STICK");
    let reply_path = mount_path.to_string_lossy().into_owned();
    let stick = Stick::start(&dock.session, move |call| {
        if call.method == "Mount" {
            Ok(Reply::with((reply_path.clone(),)))
        } else {
            Ok(Reply::empty())
        }
    });
    install(
        &dock.session,
        "org.example.Files",
        &mark(&dock.session, "files"),
        "MimeType=inode/directory;\n",
    );
    handle(&dock.session, "inode/directory", "org.example.Files");
    let before = dock.plate_ends();

    stick.plug_unmounted();
    wait_until("unmounted drive joins the dock", || {
        let (left, right) = dock.plate_ends();
        right - left > before.1 - before.0
    });
    dock.settle();
    let (_, right) = dock.plate_ends();
    dock.click((right - 30, dock.dock_centre().1));
    wait_until("unmounted drive mounts via UDisks2", || {
        stick.udisks.calls_to("Mount").len() == 1
    });
    dock.wait_launched("files");
}

struct Stack {
    dock: Dock,
    folder: PathBuf,
}

impl Stack {
    fn start() -> Self {
        let dock = Dock::start();
        install(
            &dock.session,
            "org.example.Viewer",
            &mark(&dock.session, "viewer"),
            "MimeType=text/plain;\n",
        );
        handle(&dock.session, "text/plain", "org.example.Viewer");
        let folder = dock.session.directory().join("Documents");
        fs::create_dir_all(&folder).expect("the folder");
        for (age, name) in [(0, "notes.txt"), (1, "picture.png")] {
            let path = folder.join(name);
            fs::write(&path, "x").expect("a file in the folder");
            fs::File::options()
                .write(true)
                .open(&path)
                .and_then(|file| {
                    file.set_modified(
                        std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1000 - age),
                    )
                })
                .expect("the file dated");
        }
        dock.change_dock(|dock| dock.folders = vec![format!("file://{}", folder.display())]);
        pause(1000);
        dock.settle();
        Self { dock, folder }
    }

    fn icon(&self) -> (i32, i32) {
        let (_, right) = self.dock.plate_ends();
        (right - 30, self.dock.dock_centre().1)
    }

    fn first_file(&self) -> (i32, i32) {
        let dock = &self.dock;
        let (x, y) = self.icon();
        dock.click((x, y));
        // The grid opens once the folder is read, over the dock.
        let grid_top = |image: &Image| {
            (dock.usable().y..y - 40).find(|&row| close_to(image.pixel(x, row), CARD, 8))
        };
        wait_until("the grid's card", || grid_top(&dock.screenshot()).is_some());
        dock.settle();
        let image = dock.screenshot();
        let top = grid_top(&image).expect("the grid's card");
        let mut card_left = x;
        while close_to(image.pixel(card_left - 1, top + 36), CARD, 8) {
            card_left -= 1;
        }
        (card_left + 12 + 41, top + 69)
    }
}

#[test]
fn the_applets_go_in_the_order_set() {
    let stack = Stack::start();
    let dock = &stack.dock;
    install(
        &dock.session,
        "org.example.Trash",
        &mark(&dock.session, "trash"),
        "MimeType=x-scheme-handler/trash;\n",
    );
    handle(&dock.session, "x-scheme-handler/trash", "org.example.Trash");
    dock.change_dock(|dock| {
        dock.applets = list(&[
            "apps",
            "separator",
            "minimized",
            "separator#2",
            "folders",
            "trash",
        ]);
    });
    pause(1000);
    dock.settle();
    dock.click(stack.icon());
    dock.wait_launched("trash");
    dock.change_dock(|dock| {
        dock.applets = list(&[
            "apps",
            "separator",
            "minimized",
            "separator#2",
            "trash",
            "folders",
        ]);
    });
    pause(1000);
    dock.settle();
    dock.click(stack.icon());
    wait_until("the folder's card", || dock.card_width() > 0);
    assert_eq!(dock.launches("trash"), 1, "the Trash opened again");
}

#[test]
fn separators_draw_one_line_between_what_shows() {
    let dock = Dock::start();
    let width = |applets: &[&str]| {
        dock.change_dock(|dock| dock.applets = list(applets));
        pause(1000);
        dock.settle();
        let (left, right) = dock.plate_ends();
        right - left
    };
    let one = width(&["apps", "separator", "trash"]);
    assert!(width(&["apps", "trash"]) < one);
    for applets in [
        &["apps", "separator", "separator#2", "trash"][..],
        &["apps", "separator", "minimized", "separator#2", "trash"],
        &["separator", "apps", "separator#2", "trash", "separator#3"],
    ] {
        assert_eq!(width(applets), one, "{applets:?}");
    }
}

#[test]
fn show_apps_goes_where_it_is_placed() {
    let dock = Dock::start_with(
        tall().config::<groups::Dock>(|dock| dock.applets = list(&["apps", "trash", "show-apps"])),
    );
    dock.settle();
    let (_, right) = dock.plate_ends();
    dock.click((right - 30, dock.dock_centre().1));
    wait_until("the apps to show", || apps_shown(&dock));
}

#[test]
fn a_window_minimizes_into_its_icon_without_minimized_windows() {
    let dock = Dock::start_with(
        Dock::builder()
            .config::<groups::Dock>(|dock| dock.applets = list(&["apps", "separator", "trash"])),
    );
    let (_green_window, green) = dock.open("green");
    dock.settle();
    let icon = dock.resting_icon(green.id);
    let ends = dock.plate_ends();
    dock.session.compositor().minimize(green.id, true);
    pause(1000);
    dock.settle();
    assert!(dock.info(green.id).minimized);
    assert_eq!(dock.icon_of(green.id), icon);
    assert_eq!(dock.plate_ends(), ends);
}

#[test]
fn without_the_apps_windows_go_to_the_middle_of_the_dock() {
    let dock = Dock::start_with(
        Dock::builder().config::<groups::Dock>(|dock| dock.applets = list(&["folders", "trash"])),
    );
    let (_green_window, green) = dock.open("green");
    dock.settle();
    let icon = dock.resting_icon(green.id);
    let (left, right) = dock.plate_ends();
    assert!(
        (centre(icon).0 - i32::midpoint(left, right)).abs() <= 2,
        "{icon:?} on a plate from {left} to {right}"
    );
}

#[test]
fn the_system_monitor_in_the_dock_opens_its_card() {
    let dock = Dock::start_with(Dock::builder().config::<groups::Dock>(|dock| {
        dock.applets = list(&["apps", "separator", "system-monitor"]);
    }));
    let (_, right) = dock.plate_ends();
    dock.click((right - 30, dock.dock_centre().1));
    wait_until("its card", || dock.card_width() > 0);
    // Wait until the second sample has added the blue CPU section before
    // recording the settled card bounds.
    wait_until("CPU reading on the card", || {
        let image = dock.screenshot();
        (dock.usable().y..dock.usable_bottom() - 10).any(|y| {
            (0..dock.width).any(|x| {
                let [red, green, blue] = image.pixel(x, y);
                blue > green.saturating_add(25) && blue > red.saturating_add(50)
            })
        })
    });
    dock.settle();
    // Its size, kept as the readings go on.
    let size = || {
        let image = dock.screenshot();
        let x = right - 30;
        let top = (dock.usable().y..dock.usable_bottom())
            .find(|&y| close_to(image.pixel(x, y), CARD, 8))
            .expect("the card");
        (dock.card_width(), top)
    };
    let opened = size();
    pause(2500);
    dock.settle();
    assert_eq!(size(), opened, "the card took another size");
}

#[test]
fn the_system_monitor_in_the_dock_is_in_line_with_the_icons() {
    const TILE: u32 = 0x1c_1c_20;
    let dock = Dock::start_with(
        Dock::builder()
            .config::<groups::Dock>(|dock| dock.applets = list(&["trash", "system-monitor"])),
    );
    pause(1000);
    dock.settle();
    let (left, right) = dock.plate_ends();
    let quarter = (right - left) / 4;
    let image = dock.screenshot();
    let top = dock.dock_centre().1 - 40;
    // Where what is drawn in column `x` starts and ends, between the
    // plate's top and bottom edges.
    let span = |x: i32, drawn: &dyn Fn([u8; 3]) -> bool| {
        let plate: Vec<i32> = (top..dock.height)
            .filter(|&y| close_to(image.pixel(x, y), CARD, 8))
            .collect();
        let shown: Vec<i32> = (plate[0]..plate[plate.len() - 1])
            .filter(|&y| drawn(image.pixel(x, y)))
            .collect();
        (shown[0], shown[shown.len() - 1])
    };
    let trash = span(left + quarter, &|pixel| !close_to(pixel, CARD, 8));
    let tile = span(right - quarter, &|pixel| close_to(pixel, TILE, 6));
    assert!(
        (tile.0 + tile.1 - trash.0 - trash.1).abs() <= 4,
        "the tile spans {tile:?}, the Trash {trash:?}"
    );
}

#[test]
fn now_playing_in_the_dock_shows_what_plays() {
    let dock = Dock::start_with(Dock::builder().config::<groups::Dock>(|dock| {
        dock.applets = list(&["apps", "separator", "now-playing"]);
    }));
    pause(1000);
    dock.settle();
    let (_, bare) = dock.plate_ends();
    let cover = dock.session.directory().join("cover.png");
    Image {
        width: 8,
        height: 8,
        pixels: [255, 0, 0, 255].repeat(64),
    }
    .write_png(&cover)
    .expect("the cover written");
    let song = Song {
        cover: Some(cover),
        playing: false,
        ..Song::new()
    };
    let player = meridian_testing::player(&dock.session, "Tester", &song);
    let y = dock.dock_centre().1;
    let red = || {
        let image = dock.screenshot();
        (bare - 20..dock.width).find(|&x| {
            let [r, g, b] = image.pixel(x, y);
            i32::from(r) > i32::from(g) + 60 && i32::from(r) > i32::from(b) + 60
        })
    };
    wait_until("the pill", || red().is_some());
    dock.settle();
    assert!(dock.plate_ends().1 > bare + 60, "the plate kept its width");
    let x = red().expect("the pill") + 10;
    dock.session.compositor().middle_click(x, y);
    wait_until("the player told to play", || {
        !player.calls_to("PlayPause").is_empty()
    });
    dock.click((x, y));
    wait_until("its card", || dock.card_width() > 0);
}

fn card_bounds(dock: &Dock) -> Option<(i32, i32, i32, i32)> {
    let image = dock.screenshot();
    let sx = image.width.cast_signed() / dock.width.max(1);
    let sy = image.height.cast_signed() / dock.height.max(1);
    let y_start = dock.usable().y * sy;
    let y_end = (dock.usable_bottom() - 10) * sy;
    let mut bounds: Option<(i32, i32, i32, i32)> = None;
    for y in y_start..y_end {
        for x in 0..image.width.cast_signed() {
            if close_to(image.pixel(x, y), CARD, 8) {
                bounds = Some(match bounds {
                    None => (x, y, x, y),
                    Some((min_x, min_y, max_x, max_y)) => {
                        (min_x.min(x), min_y.min(y), max_x.max(x), max_y.max(y))
                    }
                });
            }
        }
    }
    bounds.map(|(x0, y0, x1, y1)| (x0 / sx, y0 / sy, x1 / sx, y1 / sy))
}

fn custom_mpris_player(
    session: &Session,
    bus_name: &str,
    identity: &str,
    desktop_entry: &str,
    song: &Song,
    can_seek: bool,
) -> Service {
    const APP_XML: &str = r#"<node><interface name="org.mpris.MediaPlayer2">
      <method name="Raise"/>
      <property name="Identity" type="s" access="read"/>
      <property name="DesktopEntry" type="s" access="read"/>
      <property name="CanRaise" type="b" access="read"/>
    </interface></node>"#;
    const PL_XML: &str = r#"<node><interface name="org.mpris.MediaPlayer2.Player">
      <method name="PlayPause"/>
      <method name="Next"/>
      <method name="Previous"/>
      <method name="SetPosition"><arg type="o" direction="in"/><arg type="x" direction="in"/></method>
      <property name="PlaybackStatus" type="s" access="read"/>
      <property name="Metadata" type="a{sv}" access="read"/>
      <property name="Position" type="x" access="read"/>
      <property name="CanPlay" type="b" access="read"/>
      <property name="CanPause" type="b" access="read"/>
      <property name="CanSeek" type="b" access="read"/>
      <property name="CanGoNext" type="b" access="read"/>
      <property name="CanGoPrevious" type="b" access="read"/>
      <property name="CanControl" type="b" access="read"/>
    </interface></node>"#;
    let mut metadata = HashMap::from([
        ("xesam:title", value(song.title.as_str())),
        ("xesam:artist", value(vec![song.artist.clone()])),
        (
            "mpris:trackid",
            value(OwnedObjectPath::try_from("/org/example/track/1").expect("track path")),
        ),
    ]);
    if let Some(cover) = &song.cover {
        metadata.insert(
            "mpris:artUrl",
            value(meridian_desktop::exec::uri_of_path(cover)),
        );
    }
    if let Some(length) = song.length {
        metadata.insert("mpris:length", value(length));
    }
    let status = if song.playing { "Playing" } else { "Paused" };
    Service::builder(bus_name)
        .object_with_properties(
            PLAYER_PATH,
            APP_XML,
            [
                ("Identity", value(identity)),
                ("DesktopEntry", value(desktop_entry)),
                ("CanRaise", value(true)),
            ],
            |_, _| Ok(Reply::empty()),
        )
        .object_with_properties(
            PLAYER_PATH,
            PL_XML,
            [
                ("PlaybackStatus", value(status)),
                ("Metadata", value(metadata)),
                ("Position", value(song.position)),
                ("CanPlay", value(true)),
                ("CanPause", value(true)),
                ("CanSeek", value(can_seek)),
                ("CanGoNext", value(true)),
                ("CanGoPrevious", value(true)),
                ("CanControl", value(true)),
            ],
            |_, _| Ok(Reply::empty()),
        )
        .start(session.session_bus().address())
}

fn install_colored_app(dir: &std::path::Path, app_id: &str, name: &str, rgba: [u8; 4]) {
    let icon = dir.join(format!("{app_id}.png"));
    Image {
        width: 32,
        height: 32,
        pixels: rgba.repeat(32 * 32),
    }
    .write_png(&icon)
    .expect("app icon written");
    fs::write(
        dir.join(format!("data/applications/{app_id}.desktop")),
        format!(
            "[Desktop Entry]\nType=Application\nName={name}\nExec=true\nIcon={}\n",
            icon.display()
        ),
    )
    .expect("desktop entry written");
}

fn find_chip_pixel(
    dock: &Dock,
    (x0, _, x1, y1): (i32, i32, i32, i32),
    pred: impl Fn([u8; 3]) -> bool,
) -> Option<(i32, i32)> {
    let image = dock.screenshot();
    for py in (y1 - 56)..(y1 - 8) {
        for px in (x0 + 8)..(x1 - 8) {
            if pred(image.pixel(px, py)) {
                return Some((px, py));
            }
        }
    }
    None
}

fn find_slider_y(dock: &Dock, (x0, y0, x1, y1): (i32, i32, i32, i32)) -> i32 {
    let image = dock.screenshot();
    ((y0 + 340)..(y1 - 105))
        .find(|&py| {
            let mut accent_run = 0_u32;
            for px in (x0 + 16)..(x1 - 16) {
                let [red, green, blue] = image.pixel(px, py);
                if i32::from(green) > i32::from(red) + 25 && i32::from(blue) > i32::from(red) + 25 {
                    accent_run += 1;
                }
            }
            accent_run >= 12
        })
        .unwrap_or(y1 - 140)
}

fn open_now_playing_card(dock: &Dock, bare: i32) -> (i32, i32, i32, i32) {
    let dock_y = dock.dock_centre().1;
    let red = || {
        let image = dock.screenshot();
        (bare - 20..dock.width).find(|&px| {
            let [red, green, blue] = image.pixel(px, dock_y);
            i32::from(red) > i32::from(green) + 60 && i32::from(red) > i32::from(blue) + 60
        })
    };
    wait_until("the dock pill", || red().is_some());
    dock.click((red().expect("the pill") + 10, dock_y));
    wait_until("its card", || card_bounds(dock).is_some());
    dock.move_pointer(20, 20);
    dock.settle();
    card_bounds(dock).expect("card bounds")
}

#[test]
fn now_playing_card_resolves_player_identity_switches_and_gates_seek() {
    let dock = Dock::start_with(Dock::builder().config::<groups::Dock>(|dock| {
        dock.applets = list(&["apps", "separator", "now-playing"]);
    }));
    let dir = dock.session.directory();
    install_colored_app(dir, "org.mozilla.firefox", "Firefox", [0, 220, 255, 255]);
    install_colored_app(dir, "org.example.Jukebox", "Jukebox", [255, 220, 0, 255]);
    pause(700);
    dock.settle();
    let (_, bare) = dock.plate_ends();

    let cover = dir.join("ff-cover.png");
    Image {
        width: 16,
        height: 16,
        pixels: [255, 0, 0, 255].repeat(256),
    }
    .write_png(&cover)
    .expect("cover written");
    let firefox = custom_mpris_player(
        &dock.session,
        "org.mpris.MediaPlayer2.firefox.instance_1_42",
        "Mozilla org.mozilla.firefox",
        "firefox",
        &Song {
            title: "Broadcast".to_owned(),
            artist: "Station".to_owned(),
            cover: Some(cover),
            playing: true,
            length: Some(180_000_000),
            position: 30_000_000,
        },
        false,
    );
    let jukebox = custom_mpris_player(
        &dock.session,
        "org.mpris.MediaPlayer2.jukebox",
        "Jukebox",
        "org.example.Jukebox",
        &Song {
            title: "Album Track".to_owned(),
            artist: "Artist".to_owned(),
            cover: None,
            playing: false,
            length: Some(200_000_000),
            position: 80_000_000,
        },
        true,
    );

    let bounds = open_now_playing_card(&dock, bare);
    let is_cyan = |[red, green, blue]: [u8; 3]| red < 80 && green > 150 && blue > 180;
    let is_yellow = |[red, green, blue]: [u8; 3]| red > 180 && green > 150 && blue < 80;
    wait_until("resolved player icons in switcher row", || {
        find_chip_pixel(&dock, bounds, is_cyan).is_some()
            && find_chip_pixel(&dock, bounds, is_yellow).is_some()
    });

    let (slider_start, slider_end) = (bounds.0 + 32, bounds.2 - 32);
    let disabled_y = find_slider_y(&dock, bounds);
    dock.session
        .compositor()
        .drag((slider_start, disabled_y), (slider_end, disabled_y));
    pause(250);
    assert!(
        firefox.calls_to("SetPosition").is_empty(),
        "SetPosition sent while CanSeek=false"
    );

    let (jx, jy) = find_chip_pixel(&dock, bounds, is_yellow).expect("second player icon");
    dock.click((jx + 16, jy + 4));
    wait_until("second player moved to active chip slot", || {
        match (
            find_chip_pixel(&dock, bounds, is_yellow),
            find_chip_pixel(&dock, bounds, is_cyan),
        ) {
            (Some((yellow_x, _)), Some((cyan_x, _))) => yellow_x < cyan_x,
            _ => false,
        }
    });
    dock.click((bounds.0.midpoint(bounds.2), jy - 42));
    wait_until("second player told to PlayPause", || {
        !jukebox.calls_to("PlayPause").is_empty()
    });
    assert!(
        firefox.calls_to("PlayPause").is_empty(),
        "PlayPause went to inactive first player"
    );

    let active_y = find_slider_y(&dock, bounds);
    dock.session
        .compositor()
        .drag((slider_start, active_y), (slider_end, active_y));
    wait_until("second player told to SetPosition", || {
        !jukebox.calls_to("SetPosition").is_empty()
    });
    assert_eq!(
        jukebox.calls_to("SetPosition").len(),
        1,
        "scrubbing should send one SetPosition on release, not flood during drag"
    );

    drop(jukebox);
    drop(firefox);
    wait_until("the card dismissed after all players leave", || {
        card_bounds(&dock).is_none()
    });
}

#[test]
fn now_playing_card_frames_wide_cover_art_on_hidpi_scale() {
    let kept = groups::KeptDisplay {
        identity: groups::DisplayIdentity {
            connector: "HEADLESS-1".to_owned(),
            ..groups::DisplayIdentity::default()
        },
        enabled: true,
        width: 0,
        height: 0,
        refresh: 0,
        x: 0,
        y: 0,
        transform: 0,
        scale: 2.0,
        primary: false,
        variable_refresh_rate: false,
        hdr: false,
    };
    let dock = Dock::start_with(
        Dock::builder()
            .size(2560, 1600)
            .config::<groups::Displays>(move |displays| displays.layouts = vec![vec![kept]])
            .config::<groups::Dock>(|dock| {
                dock.applets = list(&["apps", "separator", "now-playing"]);
            }),
    );
    wait_until("2x logical output dimensions", || {
        let out = &dock.session.compositor().outputs()[0];
        (out.width, out.height) == (1280, 800)
    });
    pause(500);
    dock.settle();

    // 16:9 cover with bright red outer 12% edges (cropped off if square-covered) and green center.
    let (cover_width, cover_height) = (960_u32, 540_u32);
    let mut pixels = Vec::with_capacity((cover_width * cover_height * 4) as usize);
    for _y in 0..cover_height {
        for px in 0..cover_width {
            if px < 115 || px >= cover_width - 115 {
                pixels.extend_from_slice(&[240, 32, 32, 255]);
            } else {
                pixels.extend_from_slice(&[32, 220, 72, 255]);
            }
        }
    }
    let cover = dock.session.directory().join("wide-cover.png");
    Image {
        width: cover_width,
        height: cover_height,
        pixels,
    }
    .write_png(&cover)
    .expect("wide cover written");
    let song = Song {
        cover: Some(cover),
        playing: false,
        ..Song::new()
    };
    let _player = meridian_testing::player(&dock.session, "Cinema", &song);

    let dock_y = dock.dock_centre().1;
    let green_in_pill = || {
        let image = dock.screenshot();
        let py = dock_y * 2;
        (image.width.cast_signed() / 2..image.width.cast_signed()).find(|&px| {
            let [red, green, blue] = image.pixel(px, py);
            i32::from(green) > i32::from(red) + 60 && i32::from(green) > i32::from(blue) + 60
        })
    };
    wait_until("the dock pill cover at 2x", || green_in_pill().is_some());
    let pill_x = green_in_pill().expect("pill cover") / 2 + 12;
    dock.click((pill_x, dock_y));
    wait_until("the HiDPI card", || card_bounds(&dock).is_some());
    dock.move_pointer(20, 20);
    dock.settle();

    let (x0, y0, x1, y1) = card_bounds(&dock).expect("card bounds");
    let image = dock.screenshot();
    assert_eq!((image.width, image.height), (2560, 1600));
    let (mut red_px, mut green_px) = (0_u32, 0_u32);
    // Inspect upper 560x560 physical cover region of the card.
    for py in (y0 * 2)..((y0 + 300).min(y1) * 2) {
        for px in (x0 * 2)..(x1 * 2) {
            let [red, green, blue] = image.pixel(px, py);
            if i32::from(red) > 180 && i32::from(green) < 90 && i32::from(blue) < 90 {
                red_px += 1;
            } else if i32::from(green) > 160 && i32::from(red) < 90 && i32::from(blue) < 120 {
                green_px += 1;
            }
        }
    }
    assert!(
        red_px > 5000 && green_px > 20_000,
        "expected uncropped 16:9 outer red edges and green center in 2x card, got red={red_px}, green={green_px}"
    );
}

#[test]
fn an_applet_s_card_holds_a_hidden_dock_out() {
    let dock = Dock::start_with(Dock::builder().config::<groups::Dock>(|dock| {
        dock.applets = list(&["apps", "separator", "system-monitor"]);
    }));
    pause(1000);
    dock.settle();
    let (_, right) = dock.plate_ends();
    let tile = (right - 30, dock.dock_centre().1);
    let on = |(x, y): (i32, i32)| close_to(dock.screenshot().pixel(x, y), CARD, 8);
    dock.change_dock(|dock| dock.visibility = groups::DockVisibility::Autohide);
    wait_until("the dock to give its room back", || {
        dock.usable_bottom() == dock.height
    });
    dock.move_pointer(tile.0, dock.height - 1);
    wait_until("the dock out", || on((right - 2, tile.1)));
    dock.settle();
    dock.click(tile);
    let on_card = (tile.0, tile.1 - 150);
    wait_until("its card", || on(on_card));
    dock.move_pointer(on_card.0, on_card.1);
    pause(1000);
    dock.settle();
    assert!(on(on_card), "the card went");
    assert!(on((right - 2, tile.1)), "the dock hid under its card");
    dock.session.compositor().key("Escape", KeyAction::Tap);
    wait_until("the dock to hide", || !on((right - 2, tile.1)));
}

#[test]
fn a_folder_shows_what_came_last() {
    let stack = Stack::start();
    let before = stack.dock.screenshot();
    fs::write(stack.folder.join("song.mp3"), "x").expect("a new file");
    wait_until("the folder's icon to change", || {
        stack.dock.screenshot() != before
    });
}

#[test]
fn a_click_on_a_folder_shows_the_newest_first_and_opens_it() {
    let stack = Stack::start();
    let dock = &stack.dock;
    let (x, y) = stack.icon();
    dock.click((x, y));
    dock.settle();
    // The grid is a card over the icon: its top left, then its first file.
    let corner = || {
        let image = dock.screenshot();
        let top =
            (dock.usable().y..dock.height).find(|&row| close_to(image.pixel(x, row), CARD, 8))?;
        let mut left = x;
        // Below the card's rounded corner.
        while close_to(image.pixel(left - 1, top + 36), CARD, 8) {
            left -= 1;
        }
        Some((left, top))
    };
    // The icons grow under the pointer, and the card moves along with its
    // icon until they are done.
    let mut seen = vec![corner()];
    wait_until("the card to come to rest", || {
        pause(200);
        seen.push(corner());
        seen[seen.len() - 1].is_some() && seen[seen.len() - 1] == seen[seen.len() - 2]
    });
    let (left, top) = seen[seen.len() - 1].expect("the grid's card");
    dock.click((left + 12 + 41, top + 69));
    dock.wait_launched("viewer");
}

#[test]
fn a_file_dropped_on_an_app_opens_with_it() {
    let stack = Stack::start();
    let dock = &stack.dock;
    let opened = dock.session.directory().join("opened");
    let script = dock.session.directory().join("bin/opener");
    fs::write(
        &script,
        format!("#!/bin/sh\necho \"$@\" >> '{}'\n", opened.display()),
    )
    .expect("the opener");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("the opener runs");
    fs::write(
        dock.session
            .directory()
            .join("data/applications/org.example.Opener.desktop"),
        format!(
            "[Desktop Entry]\nType=Application\nName=Opener\nExec={} %U\n\
             Icon=application-x-executable\n",
            script.display()
        ),
    )
    .expect("the opener installed");
    dock.change_dock(|dock| dock.favorite_apps = vec!["org.example.Opener.desktop".to_owned()]);
    pause(1000);
    dock.settle();
    let (left, _) = dock.plate_ends();
    let opener_icon = (left + 30, dock.dock_centre().1);
    dock.session
        .compositor()
        .drag(stack.first_file(), opener_icon);
    wait_until("the file opened with the app", || {
        fs::read_to_string(&opened).is_ok_and(|args| args.contains("notes.txt"))
    });
}

#[test]
fn a_file_dropped_on_the_trash_goes_in_it_with_its_info() {
    let stack = Stack::start();
    let dock = &stack.dock;
    let width = |(left, right): (i32, i32)| right - left;
    let before = dock.plate_ends();
    // The Trash just before the folder, which stays last.
    dock.change_dock(|dock| {
        dock.applets = list(&[
            "apps",
            "separator",
            "minimized",
            "separator#2",
            "trash",
            "folders",
        ]);
    });
    pause(1000);
    dock.settle();
    let after = dock.plate_ends();
    let trash_icon = (
        after.1 - 30 - (width(after) - width(before)),
        dock.dock_centre().1,
    );
    dock.session
        .compositor()
        .drag(stack.first_file(), trash_icon);
    let trash = dock.session.directory().join("data/Trash");
    wait_until("the file in the Trash", || {
        trash.join("files/notes.txt").exists()
    });
    assert!(!stack.folder.join("notes.txt").exists());
    assert!(trash.join("info/notes.txt.trashinfo").exists());
}

#[test]
fn a_file_held_on_an_app_brings_its_windows_forward() {
    let stack = Stack::start();
    let dock = &stack.dock;
    let (_alpha, alpha) = dock.open(ALPHA);
    let (_other, other) = dock.open("other");
    wait_until("the other app in front", || dock.focused(other.id));
    dock.settle();
    let icon = dock.icon_of(alpha.id);
    let compositor = dock.session.compositor();
    compositor.hold_dragged(stack.first_file(), centre(icon));
    wait_until("the app held on to come forward", || dock.focused(alpha.id));
    compositor.release();
}

#[test]
fn a_folder_leaves_the_dock_with_its_setting() {
    let stack = Stack::start();
    let before = stack.icon();
    stack.dock.change_dock(|dock| dock.folders = Vec::new());
    wait_until("the folder to leave the dock", || stack.icon() != before);
}

fn glass() -> Dock {
    Dock::start_with(Dock::builder().glass().light())
}

fn plate_top(dock: &Dock, image: &Image) -> i32 {
    // Where the column looked down steps from one row to the next: a
    // shadow above the plate, the dock's or a window's, darkens a little
    // a row, and light glass can be as close to the backdrop as that.
    let x = dock.width / 2 + 6;
    (dock.usable_bottom() - 20..dock.height)
        .find(|&y| !close_to(image.pixel(x, y), color_of(image.pixel(x, y - 1)), 8))
        .expect("the plate's top")
}

#[test]
fn the_plate_is_glass() {
    let dock = glass();
    let compositor = dock.session.compositor();
    let x = dock.width / 2;
    // Red up to the middle of the dock, the gray backdrop past it. The
    // pinned app's, so that no other icon moves the dock.
    let (red_window, red) = dock.open(ALPHA);
    compositor.resize_window(red.id, 400, 400);
    red_window.paint(0xe0_20_20);
    compositor.move_window(red.id, x - 400, dock.height - 400);
    dock.settle();
    let image = dock.screenshot();
    let top = plate_top(&dock, &image);
    let [red_left, green_left, _] = image.pixel(x - 6, top + 4);
    let [red_right, green_right, _] = image.pixel(x + 2, top + 4);
    assert!(
        red_left > green_left.saturating_add(40),
        "the red does not show through the plate"
    );
    assert!(
        red_right > green_right.saturating_add(10),
        "the red is not blurred past where it ends"
    );
}

#[test]
fn the_plate_takes_the_accent_when_glass_is_tinted() {
    let dock =
        Dock::start_with(Dock::builder().glass().dark().config(
            |appearance: &mut groups::Appearance| appearance.accent = groups::Accent::Green,
        ));
    dock.settle();
    let at = |image: &Image| {
        let top = plate_top(&dock, image);
        image.pixel(dock.width / 2 + 6, top + 4)
    };
    let [red, green, blue] = at(&dock.screenshot());
    (dock.session.config())
        .update(|glass: &mut groups::Glass| {
            glass.tint = true;
            glass.tint_strength = 1.0;
        })
        .expect("the glass settings written");
    wait_until("the plate tinted green", || {
        let [tinted_red, tinted_green, tinted_blue] = at(&dock.screenshot());
        let green_vs_red = i16::from(green) - i16::from(red);
        let green_vs_blue = i16::from(green) - i16::from(blue);
        let tinted_vs_red = i16::from(tinted_green) - i16::from(tinted_red);
        let tinted_vs_blue = i16::from(tinted_green) - i16::from(tinted_blue);
        tinted_vs_red >= green_vs_red + 6 && tinted_vs_blue >= green_vs_blue + 6
    });
}

#[test]
fn a_menu_keeps_its_glass_as_it_fades_away() {
    let dock = Dock::start_with(Dock::builder().glass().light().animated(1.0));
    dock.motion(|motion| motion.speed = 0.25);
    let compositor = dock.session.compositor();
    let (red_window, red) = dock.open(ALPHA);
    let icon = dock.resting_icon(red.id);
    compositor.resize_window(red.id, 400, 600);
    red_window.paint(0xe0_20_20);
    let (x, icon_y) = centre(icon);
    compositor.move_window(red.id, x - 400, dock.height - 700);
    dock.settle();
    compositor.right_click(x, icon_y);
    let spill = |image: &Image, y: i32| {
        let [red, green, _] = image.pixel(x + 1, y);
        i32::from(red) - i32::from(green)
    };
    let inside_red = |image: &Image, y: i32| {
        let [red, green, _] = image.pixel(x - 30, y);
        i32::from(red) - i32::from(green)
    };
    let card_delta = |image: &Image, y: i32| {
        let [red, green, blue] = image.pixel(x - 30, y);
        (i32::from(red) - 0xe0).abs()
            + (i32::from(green) - 0x20).abs()
            + (i32::from(blue) - 0x20).abs()
    };
    wait_until("the menu to open", || {
        let image = dock.screenshot();
        (icon.y - 300..icon.y).any(|y| {
            spill(&image, y) > 2 && inside_red(&image, y) > 20 && card_delta(&image, y) > 15
        })
    });
    pause(1000);
    // A plain glass row well inside the card, where the red spills past the edge.
    let open = dock.screenshot();
    let rows: Vec<i32> = (icon.y - 300..icon.y)
        .filter(|&y| spill(&open, y) > 2 && inside_red(&open, y) > 20 && card_delta(&open, y) > 15)
        .collect();
    let y = *rows
        .get(rows.len() / 2)
        .expect("the red blurred into the card");
    let open_delta = card_delta(&open, y);

    compositor.key("Escape", KeyAction::Tap);
    let mut fading = 0;
    for _ in 0..20 {
        let image = dock.screenshot();
        if card_delta(&image, y) <= (open_delta / 5).max(6) {
            break;
        }
        fading += 1;
        assert!(
            spill(&image, y) > 0,
            "the card fades without its glass: {:?} past the edge",
            image.pixel(x + 1, y)
        );
    }
    assert!(fading > 0, "the menu was gone before it was seen fading");
}

#[test]
fn the_plate_follows_the_dark_style() {
    let dock = Dock::start_with(Dock::builder().light());
    let x = dock.width / 2;
    let brightness = |image: &Image| {
        image
            .pixel(x + 6, plate_top(&dock, image) + 4)
            .iter()
            .map(|&channel| u32::from(channel))
            .sum::<u32>()
    };
    let light = brightness(&dock.screenshot());
    dock.appearance(|appearance| appearance.style = groups::Style::Dark);
    wait_until("the plate to darken in the dark style", || {
        brightness(&dock.screenshot()) + 150 < light
    });
}

#[test]
fn a_shell_kept_dark_stays_dark_in_the_light_style() {
    let dock = Dock::start_with(Dock::builder().light());
    let x = dock.width / 2;
    let brightness = |image: &Image| {
        image
            .pixel(x + 6, plate_top(&dock, image) + 4)
            .iter()
            .map(|&channel| u32::from(channel))
            .sum::<u32>()
    };
    let light = brightness(&dock.screenshot());
    dock.appearance(|appearance| appearance.shell_dark = true);
    wait_until("the plate to darken while the shell is kept dark", || {
        brightness(&dock.screenshot()) + 150 < light
    });
}

fn animated() -> Dock {
    Dock::start_with(Dock::builder().animated(1.0))
}

fn icon_top(dock: &Dock, x: i32, start: i32) -> i32 {
    let image = dock.screenshot();
    let backdrop = color_of(image.pixel(x, start));
    (start..dock.height)
        .find(|&y| {
            let pixel = image.pixel(x, y);
            !close_to(pixel, backdrop, 20) && !close_to(pixel, CARD, 20)
        })
        .unwrap_or(dock.height)
}

fn highest(dock: &Dock, x: i32, start: i32, msec: u64) -> i32 {
    let started = Instant::now();
    let mut highest = dock.height;
    while started.elapsed() < Duration::from_millis(msec) {
        highest = highest.min(icon_top(dock, x, start));
    }
    highest
}

#[test]
fn an_icon_leaps_while_its_app_starts() {
    let dock = animated();
    let (x, y) = dock.dock_centre();
    let rest = icon_top(&dock, x, dock.height / 2);
    dock.click((x, y));
    dock.move_pointer(dock.width - 1, 0);
    let highest = highest(&dock, x, dock.height / 2, 1500);
    assert!(
        highest < rest - 12,
        "the icon did not leap: {highest}, at rest {rest}"
    );
}

#[test]
fn an_icon_finishes_its_leap_when_the_window_comes_at_once() {
    let dock = animated();
    let (x, y) = dock.dock_centre();
    // Below where the window opens.
    let start = dock.usable_bottom() - 60;
    let rest = icon_top(&dock, x, start);
    dock.click((x, y));
    dock.move_pointer(dock.width - 1, 0);
    dock.wait_launched(ALPHA);
    let (_alpha, _) = dock.open(ALPHA);
    let highest = highest(&dock, x, start, 1000);
    assert!(
        highest < rest - 12,
        "the icon came down as the window showed: {highest}, at rest {rest}"
    );
}

#[test]
fn a_window_goes_into_its_icon_and_out_again() {
    let dock = animated();
    let compositor = dock.session.compositor();
    let (_alpha, window) = dock.open(ALPHA);
    let icon = dock.resting_icon(window.id);
    wait_until("the window to have the focus", || dock.focused(window.id));
    for effect in [
        groups::MinimizeEffect::Scale,
        groups::MinimizeEffect::MagicLamp,
    ] {
        dock.motion(|motion| motion.minimize_effect = effect);
        compositor.minimize(window.id, true);
        wait_until(&format!("the window to minimize ({effect:?})"), || {
            dock.info(window.id).minimized
        });
        dock.click(centre(dock.moved_icon(window.id, icon)));
        wait_until(&format!("the icon to bring it back ({effect:?})"), || {
            dock.focused(window.id)
        });
        dock.settle();
        assert!(
            close_to(
                dock.screenshot().pixel(window.x + 20, window.y + 60),
                0x30_70_b0,
                12
            ),
            "the window is not drawn where it came back to ({effect:?})"
        );
        wait_until("the window's place to go", || {
            dock.icon_of(window.id) == icon
        });
    }
}

fn lamp(dock: &Dock) {
    dock.motion(|motion| {
        motion.minimize_effect = groups::MinimizeEffect::MagicLamp;
        motion.speed = 0.25;
    });
    // The keyfile backend passes changes on at most so often.
    pause(1000);
}

#[test]
fn a_window_coming_back_bends_out_above_the_window_in_front() {
    let dock = animated();
    let compositor = dock.session.compositor();
    let (behind_window, behind) = dock.open("behind");
    behind_window.paint(0xc0_30_30);
    compositor.resize_window(behind.id, 500, 360);
    let (front_window, front) = dock.open("front");
    front_window.paint(0x30_c0_60);
    dock.settle();
    let front = dock.info(front.id);
    dock.icon_of(front.id);
    lamp(&dock);
    compositor.minimize(front.id, true);
    wait_until("the window behind to have the focus", || {
        dock.focused(behind.id)
    });
    pause(2000);
    compositor.minimize(front.id, false);
    // Past half way its top has come back where it was, over the other.
    pause(1300);
    let x = front.x + front.width / 2;
    assert!(
        close_to(dock.screenshot().pixel(x, front.y + 60), 0x30_c0_60, 12),
        "the window came back behind the one in front"
    );
}

#[test]
fn a_bending_window_has_smooth_sides() {
    let dock = animated();
    let compositor = dock.session.compositor();
    let (bent_window, window) = dock.open("bent");
    bent_window.paint(0xc0_30_30);
    compositor.resize_window(window.id, 500, 360);
    dock.settle();
    let window = dock.info(window.id);
    dock.icon_of(window.id);
    lamp(&dock);
    compositor.minimize(window.id, true);
    pause(600);
    let image = dock.screenshot();
    let backdrop = color_of(image.pixel(2, window.y + 100));
    let rows = window.y + 80..window.y + 200;
    let count = rows.len();
    let smooth = rows
        .filter(|&y| {
            (window.x - 20..window.x + window.width / 2)
                .map(|x| image.pixel(x, y))
                .find(|&pixel| !close_to(pixel, backdrop, 12))
                .is_some_and(|edge| !close_to(edge, 0xc0_30_30, 12))
        })
        .count();
    assert!(smooth > count / 2, "the sides of the bend are jagged");
}

#[test]
fn a_bending_window_pours_into_its_picture_as_the_dock_makes_room_for_it() {
    let dock = animated();
    let compositor = dock.session.compositor();
    let (bent_window, window) = dock.open(ALPHA);
    bent_window.paint(0xc0_30_30);
    compositor.resize_window(window.id, 500, 360);
    // Two more apps between its app's icon and where the pictures go, out
    // of its way.
    let _others = [("one", 0), ("two", 140)].map(|(name, x)| {
        let (other_window, other) = dock.open(name);
        compositor.resize_window(other.id, 120, 120);
        compositor.move_window(other.id, x, 40);
        other_window
    });
    dock.settle();
    let app = dock.icon_of(window.id);
    lamp(&dock);
    compositor.minimize(window.id, true);
    // The row right over the dock, which only the window's neck crosses.
    let row = app.y - 14;
    let mut poured = None;
    wait_until("the window pouring into the dock", || {
        let image = dock.screenshot();
        let neck: Vec<i32> = (0..dock.width)
            .filter(|&x| close_to(image.pixel(x, row), 0xc0_30_30, 40))
            .collect();
        let (Some(left), Some(right), Some(place)) =
            (neck.first(), neck.last(), compositor.window(window.id).icon)
        else {
            return false;
        };
        poured = Some((i32::midpoint(*left, *right), place.x + place.width / 2));
        true
    });
    let (neck, place) = poured.expect("the neck");
    let icon = app.x + app.width / 2;
    assert!(
        place > icon + 60,
        "the picture at {place}, the icon at {icon}"
    );
    assert!(
        (neck - place).abs() < 16,
        "pouring in at {neck}, the picture at {place}, the app's icon at {icon}"
    );
}

#[test]
fn a_window_on_another_display_minimizes_to_the_one_dock() {
    let session = Session::builder()
        .outputs(2)
        .config::<groups::Dock>(|dock| dock.favorite_apps = Vec::new())
        .start();
    let compositor = session.compositor();
    let _shell = session.client(session.command(SHELL));
    // Room kept at the bottom; each display has a bar at the top.
    let docked =
        |output: &OutputInfo| output.usable.y + output.usable.height < output.y + output.height;
    wait_until("the dock on the first display", || {
        compositor.outputs().first().is_some_and(docked)
    });
    let outputs = compositor.outputs();
    let (home, away) = (&outputs[0], &outputs[1]);
    assert!(!docked(away), "a dock on the second display");

    let _alpha = Window::open(compositor, ALPHA);
    let window = compositor.wait_window(ALPHA);
    compositor.move_window(window.id, away.x + 20, away.y + 20);
    compositor.settle();
    wait_until("the icon on the dock", || {
        compositor
            .window(window.id)
            .icon
            .is_some_and(|icon| home.x <= icon.x && icon.x < home.x + home.width)
    });
    assert!(!compositor.outputs().iter().skip(1).any(docked));
}

#[test]
fn a_window_of_no_installed_app_shows_the_icon_it_set() {
    let dock = Dock::start();
    let (stray_window, stray) = dock.open("stray");
    stray_window.set_icon(0x30_c0_60);
    dock.move_pointer(dock.width - 1, 0);
    let (x, y) = centre(dock.icon_of(stray.id));
    wait_until("the dock to show the window's own icon", || {
        close_to(dock.screenshot().pixel(x, y - 4), 0x30_c0_60, 8)
    });
}

/// A display with room for the apps' card, nothing pinned.
fn tall() -> SessionBuilder {
    Dock::builder()
        .size(1600, 1200)
        .config::<groups::Dock>(|dock| dock.favorite_apps = Vec::new())
}

const TILES_IN: i32 = 18;
const TILE: (i32, i32) = (92, 100);
const TILES_DOWN: i32 = 1 + 34;

fn card_left(dock: &Dock) -> i32 {
    dock.width / 2 - 340
}

fn apps_shown(dock: &Dock) -> bool {
    close_to(
        dock.screenshot()
            .pixel(card_left(dock) + 6, dock.height / 2),
        CARD,
        6,
    )
}

fn open_apps(dock: &Dock) {
    dock.settle();
    dock.session.compositor().chord(&["Super_L", "a"]);
    wait_until("the apps to show", || apps_shown(dock));
    dock.settle();
}

fn first_tile(dock: &Dock) -> (i32, i32) {
    let image = dock.screenshot();
    let x = card_left(dock) + 6;
    let line = (0..dock.height / 2)
        .rev()
        .find(|&y| !close_to(image.pixel(x, y), CARD, 6))
        .expect("the line under the chips");
    (
        card_left(dock) + TILES_IN + TILE.0 / 2,
        line + TILES_DOWN + TILE.1 / 2,
    )
}

fn show_apps(dock: &Dock) -> (i32, i32) {
    let mut placed = vec!["show-apps"];
    placed.extend(APPLETS);
    dock.change_dock(|dock| dock.applets = list(&placed));
    pause(1000);
    dock.settle();
    let (left, _) = dock.plate_ends();
    let button = (left + 30, dock.dock_centre().1);
    dock.click(button);
    wait_until("the apps to show", || apps_shown(dock));
    dock.settle();
    button
}

#[test]
fn show_apps_on_the_dock_opens_the_apps_and_a_click_there_closes_them() {
    let dock = Dock::start_with(tall());
    let button = show_apps(&dock);
    dock.click(button);
    wait_until("the apps gone", || !apps_shown(&dock));
}

#[test]
fn super_a_opens_the_apps_and_closes_them() {
    let dock = Dock::start_with(tall());
    open_apps(&dock);
    dock.session.compositor().chord(&["Super_L", "a"]);
    wait_until("the apps gone", || !apps_shown(&dock));
}

#[test]
fn a_click_beside_the_card_closes_the_apps() {
    let dock = Dock::start_with(tall());
    open_apps(&dock);
    dock.click((10, dock.usable().y + 10));
    wait_until("the apps gone", || !apps_shown(&dock));
}

fn own_apps_only(session: &Session) -> Command {
    let mut shell = session.command(SHELL);
    shell.env("XDG_DATA_DIRS", session.directory().join("data"));
    shell
}

#[test]
fn an_app_dragged_from_the_apps_to_the_dock_is_pinned() {
    let dock = Dock::start_running(tall(), own_apps_only);
    open_apps(&dock);
    let compositor = dock.session.compositor();
    let (x, y) = dock.dock_centre();
    compositor.hold_dragged(first_tile(&dock), (x + 16, y));
    compositor.move_pointer(x + 18, y);
    dock.settle();
    compositor.release();
    wait_until("Alpha pinned", || {
        dock.dock_settings().favorite_apps == [format!("{ALPHA}.desktop")]
    });
    dock.settle();
    assert!(apps_shown(&dock), "the apps went with the drop");
}

#[test]
fn a_hidden_dock_shows_beside_the_apps_and_starts_what_is_clicked() {
    let dock = Dock::start_with(tall().config::<groups::Dock>(move |dock| {
        dock.favorite_apps = vec![format!("{BETA}.desktop")];
    }));
    let beta = dock.dock_centre();
    dock.change_dock(|dock| dock.visibility = groups::DockVisibility::Autohide);
    wait_until("the dock to give its room back", || {
        dock.usable_bottom() == dock.height
    });
    dock.move_pointer(dock.width / 2, dock.height / 2);
    pause(1000);
    open_apps(&dock);
    dock.click(beta);
    wait_until("Beta started", || dock.launches(BETA) == 1);
    wait_until("the apps gone", || !apps_shown(&dock));
}

#[test]
fn the_dock_stays_as_the_apps_go() {
    let dock = Dock::start_with(Dock::builder().animated(1.0));
    dock.motion(|motion| motion.speed = 0.25);
    let (_alpha, alpha) = dock.open(ALPHA);
    let icon = centre(dock.resting_icon(alpha.id));
    let card = (card_left(&dock) + 6, dock.height / 2);
    let behind = dock.screenshot().pixel(card.0, card.1);
    open_apps(&dock);
    pause(1500);
    let over = dock.screenshot().pixel(icon.0, icon.1);
    dock.session.compositor().key("Escape", KeyAction::Tap);
    let mut frames = 0;
    // Until the card has faded out, not only begun to.
    loop {
        let shot = dock.screenshot();
        let there = shot.pixel(card.0, card.1);
        if there
            .iter()
            .zip(behind)
            .all(|(&now, was)| now.abs_diff(was) <= 6)
        {
            break;
        }
        let now = shot.pixel(icon.0, icon.1);
        assert!(
            now.iter()
                .zip(over)
                .all(|(&now, over)| now.abs_diff(over) <= 12),
            "the icon went from {over:02x?} to {now:02x?} as the apps went"
        );
        frames += 1;
    }
    assert!(frames >= 2, "the apps were gone at once");
}

#[test]
fn the_apps_opened_over_the_overview_close_it_underneath() {
    let dock = Dock::start();
    let compositor = dock.session.compositor();
    dock.settle();
    compositor.key("Super_L", KeyAction::Tap);
    wait_until("the overview open", || compositor.overview_shown());
    dock.settle();
    compositor.chord(&["Super_L", "a"]);
    wait_until("the apps to show", || apps_shown(&dock));
    wait_until("the overview closed", || !compositor.overview_shown());
    dock.settle();
    assert!(apps_shown(&dock), "the apps went with it");
}

fn long_press(dock: &Dock, at: (i32, i32), to: (i32, i32)) {
    let compositor = dock.session.compositor();
    let point = |(x, y): (i32, i32)| (f64::from(x), f64::from(y));
    let (x, y) = point(at);
    compositor.touch(TouchAction::Down { finger: 0, x, y });
    pause(900);
    dock.settle();
    for step in 1..=10 {
        let (x, y) = point((
            at.0 + (to.0 - at.0) * step / 10,
            at.1 + (to.1 - at.1) * step / 10,
        ));
        compositor.touch(TouchAction::Move { finger: 0, x, y });
        pause(16);
    }
    compositor.touch(TouchAction::Up { finger: 0 });
    dock.settle();
}

#[test]
fn a_pinned_app_dragged_off_the_dock_says_it_would_be_removed() {
    let dock = Dock::start();
    let compositor = dock.session.compositor();
    dock.change_dock(|dock| dock.favorite_apps = vec![format!("{ALPHA}.desktop")]);
    let (_alpha, alpha) = dock.open(ALPHA);
    compositor.move_window(alpha.id, 0, 0);
    dock.settle();
    let icon = centre(dock.icon_of(alpha.id));
    // Somewhere across the pill above the dragged icon, "Remove" on it.
    let hint_over = |(x, y): (i32, i32)| {
        let image = compositor.screenshot();
        (x - 30..x + 30).any(|x| close_to(image.pixel(x, y - 50), CARD, 8))
    };
    let off = (dock.width / 2, dock.height / 3);
    compositor.hold_dragged(icon, off);
    wait_until("Remove over the icon dragged off", || hint_over(off));

    // Back over the dock, which stays as wide as the one icon it had, it
    // stays pinned.
    let back = (icon.0 + 20, icon.1);
    for step in 1..=10 {
        compositor.move_pointer(back.0, off.1 + (back.1 - off.1) * step / 10);
        compositor.settle();
    }
    compositor.move_pointer(back.0 + 2, back.1);
    wait_until("Remove gone with the icon back on the dock", || {
        !hint_over(back)
    });
    compositor.release();
    dock.settle();
    assert_eq!(
        dock.dock_settings().favorite_apps,
        [format!("{ALPHA}.desktop")]
    );
}

#[test]
fn a_pinned_app_let_go_off_the_dock_fades_there_rather_than_going_back() {
    let dock = animated();
    dock.motion(|motion| motion.speed = 0.25);
    let compositor = dock.session.compositor();
    dock.change_dock(|dock| dock.favorite_apps = vec![format!("{ALPHA}.desktop")]);
    let (_alpha, alpha) = dock.open(ALPHA);
    compositor.move_window(alpha.id, 0, 0);
    dock.settle();
    let icon = centre(dock.resting_icon(alpha.id));
    let off = (dock.width / 2, dock.height / 3);
    let before = compositor.screenshot();
    // Whether the pill above the dragged icon shows this many tenths of
    // the way back to the dock from where it is let go.
    let shows = |image: &Image, tenths: i32| {
        let x = off.0 + (icon.0 - off.0) * tenths / 10;
        let y = off.1 + (icon.1 - off.1) * tenths / 10 - 50;
        (x - 30..x + 30).any(|x| {
            let (now, then) = (image.pixel(x, y), before.pixel(x, y));
            now.iter()
                .zip(then)
                .any(|(now, then)| now.abs_diff(then) > 8)
        })
    };
    compositor.hold_dragged(icon, off);
    wait_until("Remove over the icon dragged off", || {
        shows(&compositor.screenshot(), 0)
    });
    compositor.release();
    // Going back, it is a third of the way within the second, and half
    // way before it fades.
    let let_go = Instant::now();
    while let_go.elapsed() < Duration::from_secs(2) {
        let image = compositor.screenshot();
        assert!(
            !(3..=5).any(|tenths| shows(&image, tenths)),
            "the icon went back towards the dock"
        );
    }
    dock.settle();
    assert!(!shows(&compositor.screenshot(), 0));
    assert_eq!(dock.dock_settings().favorite_apps, [""; 0]);
}

/// Let go anywhere on the dock past the pinned apps, by the separator or
/// on the near half of the Trash, a pinned icon moves to the end instead
/// of unpinning; on the Trash's far half it unpins.
#[test]
fn a_pinned_icon_let_go_past_the_others_goes_to_their_end() {
    let dock = Dock::start();
    let compositor = dock.session.compositor();
    install(
        &dock.session,
        "org.example.Trash",
        &mark(&dock.session, "trash"),
        "MimeType=x-scheme-handler/trash;\n",
    );
    handle(&dock.session, "x-scheme-handler/trash", "org.example.Trash");
    fs::create_dir_all(dock.session.directory().join("data/Trash/files")).expect("the Trash");
    dock.change_dock(|dock| dock.applets = applets(&["trash"]));
    let both = vec![format!("{ALPHA}.desktop"), format!("{BETA}.desktop")];
    dock.change_dock(|dock| dock.favorite_apps.clone_from(&both));
    let (_alpha, alpha) = dock.open(ALPHA);
    let (_beta, beta) = dock.open(BETA);
    for window in [&alpha, &beta] {
        compositor.move_window(window.id, 0, 0);
    }
    pause(1000);
    dock.settle();
    let favorites = || dock.dock_settings().favorite_apps;
    let last = dock.icon_of(beta.id);
    let (x, y) = centre(last);
    // The middle of the Trash, the green right of the last app.
    let image = dock.screenshot();
    let green = |x: i32| {
        let [red, green, blue] = image.pixel(x, y + 10);
        green > red.saturating_add(40) && green > blue.saturating_add(20)
    };
    let trash_from = (last.x + last.width..dock.width)
        .find(|&x| green(x))
        .expect("the Trash");
    let trash_to = (trash_from..dock.width)
        .find(|&x| !green(x))
        .unwrap_or(dock.width);
    let trash = i32::midpoint(trash_from, trash_to);
    let let_go = |at: i32| {
        dock.settle();
        compositor.hold_dragged(centre(dock.icon_of(alpha.id)), (x, y - 20));
        dock.settle();
        compositor.move_pointer(at, y);
        dock.settle();
        compositor.move_pointer(at + 1, y);
        dock.settle();
        compositor.release();
    };
    for (what, at) in [
        ("by the separator", last.x + last.width + 12),
        ("on the Trash's near half", trash - 18),
    ] {
        let_go(at);
        wait_until(&format!("alpha last, still pinned, {what}"), || {
            favorites() == [format!("{BETA}.desktop"), format!("{ALPHA}.desktop")]
        });
        dock.change_dock(|dock| dock.favorite_apps.clone_from(&both));
        wait_until("alpha first again", || {
            dock.icon_of(alpha.id).x < dock.icon_of(beta.id).x
        });
    }
    let_go(trash + 18);
    wait_until("alpha unpinned", || {
        favorites() == [format!("{BETA}.desktop")]
    });
}

#[test]
fn an_applet_that_is_a_program_hears_a_click_in_the_dock() {
    let (dock, events) = program_in_dock(r#"{"icon": "emblem-ok-symbolic", "tooltip": "Knock"}"#);
    let (_, right) = dock.plate_ends();
    dock.click((right - 30, dock.dock_centre().1));
    wait_until("the click heard", || {
        fs::read_to_string(&events)
            .is_ok_and(|events| events.contains("{\"button\":1,\"event\":\"click\"}"))
    });
}

#[test]
fn an_applet_that_is_a_program_hears_the_wheel_in_the_dock() {
    let (dock, events) = program_in_dock(r#"{"icon": "emblem-ok-symbolic", "tooltip": "Knock"}"#);
    let (_, right) = dock.plate_ends();
    let compositor = dock.session.compositor();
    compositor.move_pointer(right - 30, dock.dock_centre().1);
    compositor.settle();
    compositor.scroll(0.0, 1.0);
    wait_until("the wheel heard", || {
        fs::read_to_string(&events)
            .is_ok_and(|events| events.contains("{\"dx\":0.0,\"dy\":1.0,\"event\":\"scroll\"}"))
    });
}

const MENU_FIRST_ITEM: i32 = 21;
const MENU_ITEM: i32 = 32;
const MENU_LINE: i32 = 9;
const CARD_SWITCH: (i32, i32) = (35, 25);

#[test]
fn a_program_s_menu_opens_its_submenu_in_its_place_and_its_card_tells_what_is_done() {
    let (dock, events) = program_in_dock(
        r#"{"icon": "emblem-ok-symbolic", "menu": [{"label": "More", "submenu": [{"id": "inner", "label": "Inner"}]}, {"separator": true}, {"id": "refresh", "label": "Refresh"}], "card": {"widgets": [{"type": "row", "id": "alerts", "title": "Alerts", "switch": false}]}}"#,
    );
    let heard = |line: &str| fs::read_to_string(&events).is_ok_and(|events| events.contains(line));
    let compositor = dock.session.compositor();
    let (_, right) = dock.plate_ends();
    let applet = (right - 30, dock.dock_centre().1);
    // The card's left, top and right.
    let card = || {
        let image = dock.screenshot();
        let on = |x: i32, y: i32| close_to(image.pixel(x, y), CARD, 8);
        let rows = dock.usable().y..dock.usable_bottom() - 10;
        let top = rows.clone().find(|&y| on(applet.0, y))?;
        let across: Vec<i32> = rows
            .flat_map(|y| (0..dock.width).map(move |x| (x, y)))
            .filter(|&(x, y)| on(x, y))
            .map(|(x, _)| x)
            .collect();
        Some((*across.iter().min()?, top, *across.iter().max()? + 1))
    };
    compositor.right_click(applet.0, applet.1);
    wait_until("the menu", || card().is_some());
    dock.settle();
    let (_, top, _) = card().expect("the menu");
    let menu = dock.screenshot();
    dock.click((applet.0, top + MENU_FIRST_ITEM));
    wait_until("the submenu in its place", || {
        dock.screenshot().pixels != menu.pixels
    });
    dock.settle();
    let (_, top, _) = card().expect("the submenu");
    // Under its title and the line after it.
    dock.click((applet.0, top + MENU_FIRST_ITEM + MENU_ITEM + MENU_LINE));
    wait_until("the item chosen", || {
        heard("{\"event\":\"menu\",\"id\":\"inner\"}")
    });
    wait_until("the menu closed", || card().is_none());
    dock.click(applet);
    wait_until("the card", || heard("{\"event\":\"opened\"}"));
    dock.settle();
    let (_, top, right) = card().expect("the card");
    dock.click((right - CARD_SWITCH.0, top + CARD_SWITCH.1));
    wait_until("the switch turned on", || {
        heard("{\"active\":true,\"event\":\"card\",\"id\":\"alerts\"}")
    });
    dock.click((dock.width / 2, dock.height / 2));
    wait_until("the card closed", || heard("{\"event\":\"closed\"}"));
    let heard = fs::read_to_string(&events).expect("what it heard");
    let closed: Vec<_> = heard.match_indices("{\"event\":\"closed\"}").collect();
    assert_eq!(closed.len(), 1, "only the card's closing is told: {heard}");
    assert!(heard.find("{\"event\":\"opened\"}") < Some(closed[0].0));
}

fn program_in_dock(shown: &str) -> (Dock, PathBuf) {
    let mut folder = PathBuf::new();
    let dock = Dock::start_running(
        Dock::builder()
            .config::<groups::Dock>(|dock| {
                dock.applets = list(&["apps", "separator", "someone/knock"]);
            })
            .config::<groups::Panel>(|panel| {
                panel.enabled_applets = BTreeMap::from([(
                    "someone/knock".to_owned(),
                    groups::EnabledApplet {
                        source: "local".to_owned(),
                        commit: String::new(),
                    },
                )]);
            }),
        |session| {
            folder = session.directory().join("data/meridian/applets/knock");
            fs::create_dir_all(&folder).expect("the applet's folder");
            fs::write(
                folder.join("applet.ini"),
                "[Applet]\nId=someone/knock\nName=Knock\nExec=run\nPlaces=dock;\n",
            )
            .expect("the manifest");
            fs::write(folder.join("shown"), format!("{shown}\n")).expect("what it shows");
            let run = folder.join("run");
            fs::write(
                &run,
                "#!/bin/sh\ncat shown\nwhile read -r line; do echo \"$line\" >> events; done\n",
            )
            .expect("the program");
            fs::set_permissions(&run, fs::Permissions::from_mode(0o755)).expect("it runs");
            session.command(SHELL)
        },
    );
    let events = folder.join("events");
    wait_until("the applet running", || {
        fs::read_to_string(&events).is_ok_and(|events| !events.is_empty())
    });
    (dock, events)
}

const DOCK_NOTIFICATIONS_XML: &str = r#"<node><interface name="org.freedesktop.Notifications">
  <method name="Notify">
    <arg type="s" direction="in"/><arg type="u" direction="in"/><arg type="s" direction="in"/>
    <arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="as" direction="in"/>
    <arg type="a{sv}" direction="in"/><arg type="i" direction="in"/>
    <arg type="u" direction="out"/>
  </method>
  <signal name="ActionInvoked">
    <arg type="u"/><arg type="s"/>
  </signal>
</interface></node>"#;

fn write_dock_applet(dir: &std::path::Path, id: &str, name: &str, shown: &str) -> PathBuf {
    fs::create_dir_all(dir).expect("applet folder");
    fs::write(
        dir.join("applet.ini"),
        format!("[Applet]\nId={id}\nName={name}\nExec=run\nPlaces=dock;\n"),
    )
    .expect("manifest");
    fs::write(dir.join("shown"), format!("{shown}\n")).expect("shown");
    let run = dir.join("run");
    fs::write(
        &run,
        "#!/bin/sh\ncat shown\nwhile read -r line; do echo \"$line\" >> events; done\n",
    )
    .expect("program");
    fs::set_permissions(&run, fs::Permissions::from_mode(0o755)).expect("executable");
    dir.join("events")
}

#[test]
fn opening_a_dock_program_card_from_notification_closes_the_previous_card() {
    let mut alpha_events = PathBuf::new();
    let mut beta_events = PathBuf::new();
    let mut notifications: Option<Service> = None;
    let enabled = || groups::EnabledApplet {
        source: "local".to_owned(),
        commit: String::new(),
    };
    let dock = Dock::start_running(
        Dock::builder()
            .config::<groups::Dock>(|dock| {
                dock.applets = list(&["someone/alpha", "someone/beta"]);
            })
            .config::<groups::Panel>(move |panel| {
                panel.enabled_applets = BTreeMap::from([
                    ("someone/alpha".to_owned(), enabled()),
                    ("someone/beta".to_owned(), enabled()),
                ]);
            }),
        |session| {
            notifications = Some(
                Service::builder("org.freedesktop.Notifications")
                    .object(
                        "/org/freedesktop/Notifications",
                        DOCK_NOTIFICATIONS_XML,
                        |_| Ok(Reply::with(42_u32)),
                    )
                    .start(session.session_bus().address()),
            );
            let root = session.directory().join("data/meridian/applets");
            alpha_events = write_dock_applet(
                &root.join("alpha"),
                "someone/alpha",
                "Alpha",
                r#"{"icon": "emblem-ok-symbolic", "card": {"title": "Alpha", "widgets": []}}"#,
            );
            beta_events = write_dock_applet(
                &root.join("beta"),
                "someone/beta",
                "Beta",
                r#"{"icon": "emblem-default-symbolic", "card": {"title": "Beta", "widgets": []}, "notify": {"id": "wake", "summary": "Beta"}}"#,
            );
            session.command(SHELL)
        },
    );
    let notifications = notifications.expect("notifications service");
    let heard = |path: &PathBuf, line: &str| {
        fs::read_to_string(path).is_ok_and(|events| events.contains(line))
    };
    wait_until("both dock applets running and beta notified", || {
        heard(&alpha_events, "settings")
            && heard(&beta_events, "settings")
            && !notifications.calls_to("Notify").is_empty()
    });
    dock.settle();

    let (left, _right) = dock.plate_ends();
    let alpha_pos = (left + 30, dock.dock_centre().1);
    dock.click(alpha_pos);
    wait_until("Alpha's card to open", || {
        heard(&alpha_events, "{\"event\":\"opened\"}")
    });
    dock.settle();

    notifications.emit(
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
        "ActionInvoked",
        &(42_u32, "default"),
    );
    wait_until("Beta's card to open from notification", || {
        heard(&beta_events, "{\"event\":\"opened\"}")
    });
    dock.settle();
    assert!(
        heard(&alpha_events, "{\"event\":\"closed\"}"),
        "replacing an open dock card with another popup must close the previous card; alpha saw: {:?}",
        fs::read_to_string(&alpha_events)
    );
}

#[test]
fn a_transparent_dock_s_line_is_dark_over_light_and_light_over_dark() {
    let dock = Dock::start_with(
        Dock::builder()
            .config::<groups::Dock>(|dock| dock.style = groups::EdgeStyle::Transparent)
            .config::<groups::Dock>(|dock| dock.applets = list(&["apps", "separator", "trash"])),
    );
    // Between the one pinned app and the trash, along the middle.
    let line = || {
        let image = dock.screenshot();
        let y = dock.dock_centre().1;
        (dock.width / 2 - 4..=dock.width / 2 + 4)
            .map(|x| image.pixel(x, y))
            .collect::<Vec<_>>()
    };
    wait_until("a dark line on the light wallpaper", || {
        line()
            .iter()
            .any(|pixel| pixel.iter().all(|&channel| channel < 0xD0 - 20))
    });
    (dock.session.config())
        .update::<groups::Wallpaper>(|wallpaper| "#000000".clone_into(&mut wallpaper.color))
        .expect("the wallpaper written");
    wait_until("a light line on the black wallpaper", || {
        line()
            .iter()
            .any(|pixel| pixel.iter().all(|&channel| channel > 30))
    });
}

#[test]
fn transfers_applet_hides_when_idle_shows_on_report_and_cleans_up_on_disconnect() {
    let dock = Dock::start_with(Dock::builder().config::<groups::Dock>(|dock| {
        dock.applets = list(&["apps", "separator", "transfers", "trash"]);
    }));
    let before = dock.plate_ends();

    let report = |conn: &zbus::Connection, id: &str, title: &str, progress: f64| -> bool {
        let info: HashMap<&str, zbus::Variant<'_>> = HashMap::from([
            ("title", zbus::Variant::from(title)),
            ("detail", zbus::Variant::from("10 MB of 100 MB")),
            ("progress", zbus::Variant::from(progress)),
            ("can-open", zbus::Variant::from(true)),
        ]);
        zbus::block_on(conn.call_method(
            Some("org.hexmoss.meridian.Shell"),
            "/org/hexmoss/meridian/Transfers",
            Some("org.hexmoss.meridian.Transfers"),
            "Report",
            &(id, info),
        ))
        .expect("Report call")
        .body()
        .deserialize()
        .expect("shown bool")
    };

    let client_a = dock.session.session_bus().connect();
    let client_b = dock.session.session_bus().connect();
    assert!(report(&client_a, "1", "Copying archive.tar.zst", 0.4));

    wait_until("transfers applet joins the dock", || {
        let (left, right) = dock.plate_ends();
        right - left > before.1 - before.0
    });

    // Caller isolation: client_b cannot remove client_a's transfer with the same id.
    zbus::block_on(client_b.call_method(
        Some("org.hexmoss.meridian.Shell"),
        "/org/hexmoss/meridian/Transfers",
        Some("org.hexmoss.meridian.Transfers"),
        "Remove",
        &("1",),
    ))
    .expect("Remove from other client");
    dock.settle();
    let (left, right) = dock.plate_ends();
    assert!(
        right - left > before.1 - before.0,
        "another client must not remove client_a's transfer"
    );

    // Dropping client_a triggers NameOwnerChanged cleanup and hides the applet again.
    drop(client_a);
    wait_until("transfers applet leaves on client disconnect", || {
        dock.plate_ends() == before
    });

    // Removing the transfers applet from dock config causes Report to return shown = false.
    dock.session
        .config()
        .update::<groups::Dock>(|dock| dock.applets = list(&["apps", "separator", "trash"]))
        .expect("dock config updated");
    wait_until("Report returns shown = false when unplaced", || {
        !report(&client_b, "2", "Extracting", 0.5)
    });
}

fn listen_transfer_signals(client: &zbus::Connection) -> Arc<Mutex<Vec<(String, String)>>> {
    use futures_util::StreamExt as _;

    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender("org.hexmoss.meridian.Shell")
        .interface("org.hexmoss.meridian.Transfers")
        .path("/org/hexmoss/meridian/Transfers")
        .build()
        .expect("transfer signal match rule");
    let mut signals = zbus::block_on(zbus::MessageStream::for_match_rule(rule, client, None))
        .expect("transfer signals");
    let heard: Arc<Mutex<Vec<(String, String)>>> = Arc::new(Mutex::new(Vec::new()));
    let hearing = Arc::clone(&heard);
    thread::spawn(move || {
        while let Some(message) = zbus::block_on(signals.next()) {
            let Ok(signal) = message else { break };
            let Some(member) = signal.header().member().map(ToString::to_string) else {
                continue;
            };
            if let Ok((id,)) = signal.body().deserialize::<(String,)>() {
                hearing.lock().expect("heard").push((member, id));
            }
        }
    });
    heard
}

fn report_pausable_transfer(client: &zbus::Connection, id: &str, state: &str) {
    let info: HashMap<&str, zbus::Variant<'_>> = HashMap::from([
        ("title", zbus::Variant::from("Copying archive.tar.zst")),
        ("detail", zbus::Variant::from("45 MB of 100 MB")),
        ("progress", zbus::Variant::from(0.45)),
        ("state", zbus::Variant::from(state)),
        ("pausable", zbus::Variant::from(true)),
        ("cancellable", zbus::Variant::from(true)),
        ("can-open", zbus::Variant::from(false)),
    ]);
    let shown: bool = zbus::block_on(client.call_method(
        Some("org.hexmoss.meridian.Shell"),
        "/org/hexmoss/meridian/Transfers",
        Some("org.hexmoss.meridian.Transfers"),
        "Report",
        &(id, info),
    ))
    .expect("Report call")
    .body()
    .deserialize()
    .expect("shown bool");
    assert!(shown);
}

#[test]
fn transfers_pause_and_resume_round_trip() {
    let dock = Dock::start_with(Dock::builder().config::<groups::Dock>(|dock| {
        dock.applets = list(&["apps", "separator", "transfers"]);
    }));
    let before = dock.plate_ends();
    let client = dock.session.session_bus().connect();
    let heard = listen_transfer_signals(&client);

    report_pausable_transfer(&client, "job-1", "running");
    wait_until("transfers applet joins the dock", || {
        let (left, right) = dock.plate_ends();
        right - left > before.1 - before.0
    });
    dock.settle();

    let (_, right) = dock.plate_ends();
    let applet = (right - 30, dock.dock_centre().1);
    let card_bounds = || {
        let image = dock.screenshot();
        let on = |x: i32, y: i32| close_to(image.pixel(x, y), CARD, 8);
        let rows = dock.usable().y..dock.usable_bottom() - 10;
        let top = rows.clone().find(|&y| on(applet.0, y))?;
        let max_x = rows
            .flat_map(|y| (0..dock.width).map(move |x| (x, y)))
            .filter(|&(x, y)| on(x, y))
            .map(|(x, _)| x)
            .max()?;
        Some((top, max_x + 1))
    };

    dock.click(applet);
    wait_until("transfers card opens", || card_bounds().is_some());
    dock.settle();
    let (top, card_right) = card_bounds().expect("transfers card");
    let pause_resume_btn = (card_right - 68, top + 62);

    dock.click(pause_resume_btn);
    wait_until("Pause signal received", || {
        heard
            .lock()
            .expect("heard")
            .contains(&("Pause".to_owned(), "job-1".to_owned()))
    });

    report_pausable_transfer(&client, "job-1", "paused");
    dock.settle();

    dock.click(pause_resume_btn);
    wait_until("Resume signal received", || {
        heard
            .lock()
            .expect("heard")
            .contains(&("Resume".to_owned(), "job-1".to_owned()))
    });
}

fn dock_tile_bounds(dock: &Dock, pred: impl Fn([u8; 3]) -> bool) -> Option<(i32, i32, i32, i32)> {
    let (left, right) = dock.plate_ends();
    let top = dock.dock_centre().1 - 50;
    let image = dock.screenshot();
    let mut bounds: Option<(i32, i32, i32, i32)> = None;
    for y in top..dock.height {
        for x in left..right {
            if pred(image.pixel(x, y)) {
                bounds = Some(match bounds {
                    Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
                    None => (x, y, x, y),
                });
            }
        }
    }
    bounds
}

#[test]
fn transfers_and_system_monitor_tiles_use_guide_square_squircle_geometry() {
    const TILE: u32 = 0x1c_1c_20;
    let dock = Dock::start_with(Dock::builder().config::<groups::Dock>(|dock| {
        dock.icon_size = 64;
        dock.applets = list(&["system-monitor", "transfers"]);
    }));
    let client = dock.session.session_bus().connect();
    report_pausable_transfer(&client, "job-1", "running");

    let is_accent = |p: [u8; 3]| i32::from(p[2]) > i32::from(p[0]) + 40;
    let is_monitor = |p: [u8; 3]| close_to(p, TILE, 6);

    wait_until("transfers tile drawn", || {
        dock_tile_bounds(&dock, is_accent).is_some()
    });
    dock.settle();

    let mon = dock_tile_bounds(&dock, is_monitor).expect("system monitor tile");
    let tr = dock_tile_bounds(&dock, is_accent).expect("transfers tile");
    let (mon_w, mon_h) = (mon.2 - mon.0 + 1, mon.3 - mon.1 + 1);
    let (tr_w, tr_h) = (tr.2 - tr.0 + 1, tr.3 - tr.1 + 1);
    assert!(
        (mon_w - 52).abs() <= 2 && (mon_h - 52).abs() <= 2,
        "system monitor tile must match 52x52 guide-square at icon_size=64, got {mon_w}x{mon_h}"
    );
    assert!(
        (tr_w - 52).abs() <= 2 && (tr_h - 52).abs() <= 2,
        "transfers tile must match 52x52 guide-square at icon_size=64, got {tr_w}x{tr_h}"
    );
    assert!(
        ((mon.1 + mon.3) - (tr.1 + tr.3)).abs() <= 2,
        "tiles must align vertically: monitor={mon:?} transfers={tr:?}"
    );

    let image = dock.screenshot();
    assert!(!is_monitor(image.pixel(mon.0, mon.1)));
    assert!(is_monitor(image.pixel(mon.0 + 6, mon.1 + 6)));
    assert!(!is_accent(image.pixel(tr.0, tr.1)));
    assert!(is_accent(image.pixel(tr.0 + 6, tr.1 + 6)));
}

fn dock_gpu_memory_stats(socket: &std::path::Path) -> (usize, u64, usize, u64) {
    use std::{
        io::{BufRead as _, BufReader, Write as _},
        os::unix::net::UnixStream,
    };

    let mut stream = UnixStream::connect(socket).expect("connect control socket");
    stream
        .write_all(b"gpu-memory\n")
        .expect("send gpu-memory request");
    let mut line = String::new();
    BufReader::new(stream)
        .read_line(&mut line)
        .expect("read gpu-memory response");
    let json: serde_json::Value = serde_json::from_str(&line).expect("parse gpu-memory json");
    let held = json
        .get("gpu_memory")
        .and_then(|mem| mem.get("held"))
        .and_then(serde_json::Value::as_array)
        .expect("gpu_memory.held array");
    let mut icons = (0_usize, 0_u64);
    let mut group_pics = (0_usize, 0_u64);
    for entry in held {
        let what = entry
            .get("what")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let textures = entry
            .get("textures")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0) as usize;
        let bytes = entry
            .get("bytes")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        if what == "icon" {
            icons.0 += textures;
            icons.1 += bytes;
        } else if what == "group picture" {
            group_pics.0 += textures;
            group_pics.1 += bytes;
        }
    }
    (icons.0, icons.1, group_pics.0, group_pics.1)
}

#[test]
fn hovering_magnified_dock_avoids_icon_churn_and_offscreen_group_bakes() {
    const APPS: [(&str, &str); 5] = [
        ("org.example.One", "folder"),
        ("org.example.Two", "user-trash"),
        ("org.example.Three", "text-x-generic"),
        ("org.example.Four", "audio-x-generic"),
        ("org.example.Five", "video-x-generic"),
    ];
    let favorites: Vec<String> = APPS.iter().map(|(id, _)| format!("{id}.desktop")).collect();
    let dock = Dock::start_installed(
        Dock::builder()
            .animated(1.0)
            .config::<groups::Dock>(move |dock| {
                dock.favorite_apps = favorites;
                dock.magnification = true;
                dock.magnification_scale = 1.75;
                dock.icon_size = 64;
            }),
        &[],
        |session| {
            for (app, icon) in APPS {
                fs::write(
                    session
                        .directory()
                        .join(format!("data/applications/{app}.desktop")),
                    format!(
                        "[Desktop Entry]\nType=Application\nName={app}\nExec=true\nIcon={icon}\n"
                    ),
                )
                .expect("app entry");
            }
            session.command(SHELL)
        },
    );
    let (_win, info) = dock.open(APPS[0].0);
    dock.move_pointer(dock.width - 1, 0);
    let rest = dock.resting_icon(info.id);
    let (left, right) = dock.plate_ends();
    let hover_y = centre(rest).1;
    dock.settle();

    let socket = dock.session.directory().join("runtime/meridian.sock");
    let (icons_before, icon_bytes_before, _, _) = dock_gpu_memory_stats(&socket);
    assert!(
        icons_before >= APPS.len(),
        "expected dock icons loaded at rest, got {icons_before}"
    );
    let mut peak_group_pics = 0_usize;
    let mut peak_icon_height = rest.height;

    let steps = 28;
    for step in 0..=steps {
        let x = left + ((right - left) * step) / steps;
        dock.move_pointer(x, hover_y);
        pause(20);
        let (_, _, gp_count, _) = dock_gpu_memory_stats(&socket);
        peak_group_pics = peak_group_pics.max(gp_count);
        peak_icon_height = peak_icon_height.max(dock.icon_of(info.id).height);
    }
    dock.settle();
    let (icons_after, icon_bytes_after, gp_after, _) = dock_gpu_memory_stats(&socket);
    peak_group_pics = peak_group_pics.max(gp_after);

    assert!(
        f64::from(peak_icon_height) > f64::from(rest.height) * 1.4,
        "expected icon to magnify under pointer, rest={} peak={peak_icon_height}",
        rest.height
    );
    assert_eq!(
        icons_after, icons_before,
        "hovering magnified dock churned icon textures: {icons_before} -> {icons_after} ({icon_bytes_before} -> {icon_bytes_after} B)"
    );
    assert_eq!(
        peak_group_pics, 0,
        "hovering magnified dock allocated {peak_group_pics} offscreen group pictures"
    );
}

fn plate_spans_on_row(img: &Image, y: i32, bg: [u8; 3], min_span: i32) -> Vec<(i32, i32)> {
    let width = img.width.cast_signed();
    let mut spans = Vec::new();
    let mut start = None;
    for x in 0..width {
        let px = img.pixel(x, y);
        let diff = (i32::from(px[0]) - i32::from(bg[0])).abs()
            + (i32::from(px[1]) - i32::from(bg[1])).abs()
            + (i32::from(px[2]) - i32::from(bg[2])).abs();
        match (start, diff > 15) {
            (None, true) => start = Some(x),
            (Some(first), false) => {
                if x - first >= min_span {
                    spans.push((first, x - 1));
                }
                start = None;
            }
            _ => {}
        }
    }
    if let Some(first) = start
        && width - first >= min_span
    {
        spans.push((first, width - 1));
    }
    spans
}

fn start_magnified_dock(style: groups::EdgeStyle) -> Dock {
    const APPS: [&str; 6] = [
        "org.example.One",
        "org.example.Two",
        "org.example.Three",
        "org.example.Four",
        "org.example.Five",
        "org.example.Six",
    ];
    let favorites: Vec<String> = APPS.iter().map(|id| format!("{id}.desktop")).collect();
    Dock::start_installed(
        Dock::builder()
            .size(1600, 900)
            .glass()
            .dark()
            .animated(1.0)
            .config::<groups::Wallpaper>(|wallpaper| {
                wallpaper.placement = groups::Placement::None;
                "#000000".clone_into(&mut wallpaper.color);
            })
            .config::<groups::Dock>(move |dock| {
                dock.style = style;
                dock.visibility = groups::DockVisibility::Always;
                dock.favorite_apps = favorites;
                dock.show_downloads = false;
                dock.magnification = true;
                dock.magnification_scale = 1.75;
                dock.icon_size = 48;
            }),
        &APPS,
        |session| {
            let downloads = session.directory().join("Downloads");
            fs::create_dir_all(&downloads).expect("downloads folder");
            let uri = format!("file://{}", downloads.display());
            session
                .config()
                .update::<groups::Dock>(|dock| dock.folders = vec![uri])
                .expect("write folders");
            session.command(SHELL)
        },
    )
}

fn assert_smooth_magnification_plate(style: groups::EdgeStyle, expected_plates: usize) {
    let dock = start_magnified_dock(style);
    dock.move_pointer(dock.width - 1, 0);
    pause(400);
    dock.settle();

    let y_plate = if style == groups::EdgeStyle::Attached {
        dock.height - 3
    } else {
        dock.height - 11
    };
    let rest_img = dock.screenshot();
    let bg = rest_img.pixel(8, y_plate);
    let rest_spans = plate_spans_on_row(&rest_img, y_plate, bg, 20);
    assert_eq!(
        rest_spans.len(),
        expected_plates,
        "{style:?}: {rest_spans:?}"
    );
    let rest_left = rest_spans.first().expect("first plate").0;
    let rest_right = rest_spans.last().expect("last plate").1;

    let enter_y = dock.height - 24;
    dock.move_pointer(i32::midpoint(rest_left, rest_right), enter_y);
    pause(16);
    let early_spans = plate_spans_on_row(&dock.screenshot(), y_plate, bg, 20);
    assert_eq!(early_spans.len(), expected_plates);
    pause(450);
    let settled_spans = plate_spans_on_row(&dock.screenshot(), y_plate, bg, 20);
    assert_eq!(settled_spans.len(), expected_plates);

    let total_right_growth = (settled_spans.last().expect("settled").1 - rest_right).abs();
    let early_right_growth = (early_spans.last().expect("early").1 - rest_right).abs();
    assert!(
        total_right_growth >= 20,
        "{style:?}: right grew by {total_right_growth}px"
    );
    assert!(
        early_right_growth * 10 < total_right_growth * 8,
        "{style:?}: plate right edge snapped on enter ({early_right_growth}px of {total_right_growth}px)"
    );

    let (sweep_start, sweep_end) = (rest_left + 10, rest_right - 10);
    dock.move_pointer(sweep_start, enter_y);
    pause(350);
    let mut prev = plate_spans_on_row(&dock.screenshot(), y_plate, bg, 20);
    let mut max_step = 0_i32;
    for step in 1..=36 {
        dock.move_pointer(
            sweep_start + ((sweep_end - sweep_start) * step) / 36,
            enter_y,
        );
        pause(12);
        let current = plate_spans_on_row(&dock.screenshot(), y_plate, bg, 20);
        assert_eq!(current.len(), expected_plates, "{style:?}: step {step}");
        let delta = current
            .iter()
            .zip(&prev)
            .map(|(cur, was)| (cur.0 - was.0).abs().max((cur.1 - was.1).abs()))
            .max()
            .unwrap_or(0);
        max_step = max_step.max(delta);
        prev = current;
    }
    assert!(
        max_step <= 32,
        "{style:?}: plate jumped {max_step}px in one step"
    );
}

#[test]
fn magnified_dock_plates_track_smoothly_across_floating_and_attached_styles() {
    assert_smooth_magnification_plate(groups::EdgeStyle::Floating, 2);
    assert_smooth_magnification_plate(groups::EdgeStyle::FloatingBar, 1);
    assert_smooth_magnification_plate(groups::EdgeStyle::Attached, 1);
}
