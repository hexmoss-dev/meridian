//! How windows open and answer the pointer, whether frame rates show,
//! whether CPU and VRAM are prioritized for the focused app, whether Num Lock
//! is on as the session starts, and where and how the shell saves screenshots
//! and recordings.

use std::collections::HashMap;

use meridian_locale::tr;
use meridian_toolkit::{Sender, View, Widget, WidgetInput, list_row, sections, switch_row};
use serde::Deserialize;
use zbus::{proxy::MethodFlags, zvariant::OwnedValue};

use meridian_config::groups;
use meridian_files::user;

use crate::{
    autostart, config,
    rows::{group, row_button},
    window::{Message as Shown, Page, Preload, Ui},
};
use meridian_toolkit::files::{self, Asked};

const DESKTOP_ICONS_PROGRAM: &str = "spiral-desktop";
const DESKTOP_ICONS_ENTRY: &str = "org.hexmoss.Spiral.Desktop.desktop";
const DESKTOP_ICONS_APP_ID: &str = "org.hexmoss.Spiral.Desktop";
const DESKTOP_ICONS_FALLBACK: &str = "\
[Desktop Entry]
Type=Application
Name=Desktop Icons
Comment=Show the files of the desktop folder on the wallpaper
Exec=spiral-desktop
TryExec=spiral-desktop
Icon=org.hexmoss.Spiral
Terminal=false
OnlyShowIn=meridian;
";

/// A folder the shell saves to, and where it saves when none is chosen:
/// a folder in one of the user's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Folder {
    Screenshots,
    Recordings,
}

impl Folder {
    fn key(self) -> &'static str {
        match self {
            Self::Screenshots => "screenshot-folder",
            Self::Recordings => "recording-folder",
        }
    }

    fn field(self) -> fn(&mut groups::Screenshots) -> &mut String {
        match self {
            Self::Screenshots => |screenshots| &mut screenshots.folder,
            Self::Recordings => |screenshots| &mut screenshots.recording_folder,
        }
    }

    fn within(self) -> (user::Folder, &'static str) {
        match self {
            Self::Screenshots => (user::Folder::Pictures, "Screenshots"),
            Self::Recordings => (user::Folder::Videos, "Screencasts"),
        }
    }
}

#[derive(Clone)]
pub enum Message {
    Choose(Folder),
    DesktopIcons(bool),
    DesktopIconsState {
        available: bool,
        enabled: bool,
    },
    Supported {
        cpu: bool,
        vram: bool,
    },
    Ready {
        cpu: bool,
        vram: bool,
        desktop_icons_available: bool,
        desktop_icons_on: bool,
    },
}

struct Behaviour {
    sender: Sender<Shown>,
    desktop_icons_available: bool,
    desktop_icons_on: bool,
    cpu: bool,
    vram: bool,
    refresh_on_show: bool,
}

pub(crate) async fn query_priority() -> Option<(bool, bool)> {
    match meridian_control::ask_json::<Answer>(&["priority"]).await {
        Ok(answer) => Some((
            answer.priority.cpu.supported,
            answer.priority.vram.supported,
        )),
        Err(error) => {
            tracing::warn!("whether apps can be prioritized is not known: {error}");
            None
        }
    }
}

pub(crate) fn read_desktop_icons() -> (bool, bool) {
    let available = meridian_desktop::entry::find_program(DESKTOP_ICONS_PROGRAM).is_some();
    let enabled = if available {
        autostart::is_enabled(DESKTOP_ICONS_ENTRY)
    } else {
        false
    };
    (available, enabled)
}

pub fn page(sender: &Sender<Shown>, preload: &Preload) -> Box<dyn Page> {
    let priority = preload.priority();
    let desktop_icons = preload.desktop_icons();
    let need_priority = priority.is_none() && !preload.control_pending();
    let need_icons = desktop_icons.is_none() && !preload.local_fs_pending();
    if need_priority || need_icons {
        let told = sender.clone();
        meridian_loop::spawn(async move {
            let (priority_read, icons_read) = futures_util::future::join(
                async {
                    if need_priority {
                        query_priority().await
                    } else {
                        None
                    }
                },
                async {
                    if need_icons {
                        meridian_loop::off_thread(read_desktop_icons).await.ok()
                    } else {
                        None
                    }
                },
            )
            .await;
            if let (Some((cpu, vram)), Some((desktop_icons_available, desktop_icons_on))) =
                (priority_read, icons_read)
            {
                told.send(Shown::Behaviour(Message::Ready {
                    cpu,
                    vram,
                    desktop_icons_available,
                    desktop_icons_on,
                }));
            } else {
                if let Some((cpu, vram)) = priority_read {
                    told.send(Shown::Behaviour(Message::Supported { cpu, vram }));
                }
                if let Some((available, enabled)) = icons_read {
                    told.send(Shown::Behaviour(Message::DesktopIconsState {
                        available,
                        enabled,
                    }));
                }
            }
        });
    }
    let (cpu, vram) = priority.unwrap_or((false, false));
    let (desktop_icons_available, desktop_icons_on) = desktop_icons.unwrap_or((false, false));
    Box::new(Behaviour {
        sender: sender.clone(),
        desktop_icons_available,
        desktop_icons_on,
        cpu,
        vram,
        refresh_on_show: desktop_icons.is_some(),
    })
}

#[derive(Deserialize)]
struct Answer {
    priority: Priority,
}

#[derive(Deserialize)]
struct Priority {
    cpu: Prioritized,
    vram: Prioritized,
}

#[derive(Deserialize)]
struct Prioritized {
    supported: bool,
}

impl Page for Behaviour {
    fn showing(&mut self, shown: bool) {
        if !shown {
            self.refresh_on_show = true;
            return;
        }
        if !self.refresh_on_show {
            return;
        }
        self.refresh_on_show = false;
        let told = self.sender.clone();
        meridian_loop::spawn(async move {
            if let Ok((available, enabled)) = meridian_loop::off_thread(read_desktop_icons).await {
                told.send(Shown::Behaviour(Message::DesktopIconsState {
                    available,
                    enabled,
                }));
            }
        });
    }

    fn update(&mut self, _: &Ui, message: &Shown) {
        let Shown::Behaviour(message) = message else {
            return;
        };
        match *message {
            Message::Choose(folder) => choose_folder(folder),
            Message::DesktopIcons(on) => {
                self.desktop_icons_on = on;
                let told = self.sender.clone();
                meridian_loop::spawn(async move {
                    if let Ok((available, enabled)) = meridian_loop::off_thread(move || {
                        autostart::set_entry_enabled(
                            DESKTOP_ICONS_ENTRY,
                            on,
                            DESKTOP_ICONS_FALLBACK,
                        );
                        read_desktop_icons()
                    })
                    .await
                    {
                        told.send(Shown::Behaviour(Message::DesktopIconsState {
                            available,
                            enabled,
                        }));
                    }
                });
                apply_desktop_icons(on);
            }
            Message::DesktopIconsState { available, enabled } => {
                self.desktop_icons_available = available;
                self.desktop_icons_on = enabled;
            }
            Message::Supported { cpu, vram } => {
                self.cpu = cpu;
                self.vram = vram;
            }
            Message::Ready {
                cpu,
                vram,
                desktop_icons_available,
                desktop_icons_on,
            } => {
                self.cpu = cpu;
                self.vram = vram;
                self.desktop_icons_available = desktop_icons_available;
                self.desktop_icons_on = desktop_icons_on;
            }
        }
    }

    fn view(&self, _: &Ui) -> View<Shown> {
        let mut groups = vec![
            windows_section(),
            screenshots_section(),
            recordings_section(),
            self.performance_section(),
        ];
        if self.desktop_icons_available {
            groups.push(self.desktop_section());
        }
        groups.push(keyboard_section());
        sections(groups).into()
    }
}

fn windows_switch(
    field: fn(&mut groups::Windows) -> &mut bool,
    key: &'static str,
    title: String,
    subtitle: String,
) -> View<Shown> {
    config::switch::<groups::Windows>(field, key, title, subtitle)
}

fn windows_section() -> View<Shown> {
    group(
        tr!("windows"),
        "",
        [
            windows_switch(
                |windows| &mut windows.cascade_windows,
                "cascade-windows",
                tr!("cascade-new-windows"),
                tr!("cascade-new-windows-subtitle"),
            ),
            windows_switch(
                |windows| &mut windows.resize_with_right_button,
                "resize-with-right-button",
                tr!("resize-with-right-button"),
                tr!("resize-with-right-button-subtitle"),
            ),
            windows_switch(
                |windows| &mut windows.swallow_terminals,
                "swallow-terminals",
                tr!("open-in-the-terminals-place"),
                tr!("open-in-the-terminals-place-subtitle"),
            ),
        ],
    )
    .key("windows")
}

fn screenshots_section() -> View<Shown> {
    group(
        tr!("screenshots"),
        "",
        [
            folder_row(Folder::Screenshots, &tr!("save-to-the-pictures-folder")),
            config::choices::<groups::Screenshots, _>(
                |screenshots| &mut screenshots.compression,
                "screenshot-compression",
                tr!("compression"),
                tr!("fast-saves-at-once-in-larger"),
                vec![
                    (groups::Compression::Fast, tr!("fast")),
                    (groups::Compression::Small, tr!("small-files")),
                ],
            ),
        ],
    )
    .key("screenshots")
}

fn recordings_section() -> View<Shown> {
    group(
        tr!("screen-recordings"),
        "",
        [
            folder_row(Folder::Recordings, &tr!("save-to-the-videos-folder")),
            config::choices::<groups::Screenshots, _>(
                |screenshots| &mut screenshots.recording_quality,
                "recording-quality",
                tr!("quality"),
                tr!("high-keeps-fine-detail-in-larger"),
                vec![
                    (groups::RecordingQuality::Standard, tr!("standard")),
                    (groups::RecordingQuality::High, tr!("high")),
                ],
            ),
        ],
    )
    .key("recordings")
}

fn keyboard_section() -> View<Shown> {
    group(
        tr!("keyboard"),
        "",
        [config::switch::<groups::DeviceSettings>(
            |device| &mut device.num_lock_at_start,
            "num-lock-at-start",
            tr!("num-lock-on-at-start"),
            tr!("num-lock-on-at-start-subtitle"),
        )],
    )
    .key("keyboard")
}

impl Behaviour {
    fn performance_section(&self) -> View<Shown> {
        let speed = |field, key, title: String, subtitle: String| {
            config::switch::<groups::Performance>(field, key, title, subtitle)
        };
        let mut performance = vec![speed(
            |performance| &mut performance.overlay,
            "performance-overlay",
            tr!("performance-overlay"),
            tr!("performance-overlay-subtitle"),
        )];
        if self.cpu {
            performance.push(speed(
                |performance| &mut performance.cpu_for_focused_app,
                "cpu-for-focused-app",
                tr!("prioritize-cpu-for-the-focused-app"),
                tr!("prioritize-cpu-for-the-focused-app-subtitle"),
            ));
        }
        if self.vram {
            performance.push(speed(
                |performance| &mut performance.vram_for_focused_app,
                "vram-for-focused-app",
                tr!("prioritize-vram-for-the-focused-app"),
                tr!("prioritize-vram-for-the-focused-app-subtitle"),
            ));
        }
        group(tr!("performance"), "", performance).key("performance")
    }

    fn desktop_section(&self) -> View<Shown> {
        let icons = self.desktop_icons_on;
        let overview_icons = config::switch::<groups::Windows>(
            |windows| &mut windows.overview_shows_desktop_icons,
            "overview-shows-desktop-icons",
            tr!("icons-in-the-overview"),
            tr!("the-desktops-icons-stay-on-the-workspaces"),
        );
        let overview_icons = overview_icons.enabled(icons);
        group(
            tr!("desktop"),
            "",
            [
                switch_row(
                    tr!("icons-on-the-desktop"),
                    icons,
                    Shown::Behaviour(Message::DesktopIcons(!icons)),
                )
                .subtitle(tr!("the-files-of-the-desktop-folder-and"))
                .key("desktop-icons")
                .into(),
                overview_icons,
            ],
        )
        .key("desktop")
    }
}

fn apply_desktop_icons(on: bool) {
    meridian_loop::spawn(async move {
        if on {
            if let Err(error) =
                meridian_control::ask_json::<serde_json::Value>(&["spawn", "spiral-desktop"]).await
            {
                tracing::warn!("cannot start {DESKTOP_ICONS_PROGRAM}: {error}");
            }
            return;
        }
        let Ok(bus) = meridian_loop::bus::session().await else {
            return;
        };
        let path = meridian_desktop::launch::object_path(DESKTOP_ICONS_APP_ID);
        let Ok(proxy) = zbus::proxy::Builder::<zbus::Proxy<'_>>::new(&bus)
            .destination(DESKTOP_ICONS_APP_ID)
            .and_then(|builder| builder.path(path))
            .and_then(|builder| builder.interface("org.freedesktop.Application"))
            .map(|builder| builder.cache_properties(zbus::proxy::CacheProperties::No))
        else {
            return;
        };
        let Ok(proxy) = proxy.build().await else {
            return;
        };
        let arguments = (
            "quit",
            Vec::<OwnedValue>::new(),
            HashMap::<String, OwnedValue>::new(),
        );
        let _ = proxy
            .call_with_flags::<_, _, ()>(
                "ActivateAction",
                MethodFlags::NoAutoStart.into(),
                &arguments,
            )
            .await;
    });
}

fn folder_row(folder: Folder, reset: &str) -> View<Shown> {
    let field = folder.field();
    let chosen = field(&mut config::get()).clone();
    let reset = (!chosen.is_empty()).then(|| {
        row_button(
            "edit-undo-symbolic",
            reset,
            config::changing::<groups::Screenshots>(move |screenshots| field(screenshots).clear()),
        )
    });
    list_row(tr!("save-folder"))
        .subtitle(shown_folder(&chosen, folder))
        .suffixes(reset)
        .on_press(Shown::Behaviour(Message::Choose(folder)))
        .key(folder.key())
        .into()
}

fn choose_folder(folder: Folder) {
    meridian_loop::spawn(async move {
        let chosen = files::open(Asked::new(tr!("choose-a-folder")).folder(true)).await;
        match chosen {
            Ok(chosen) => {
                if let Some(path) = chosen.first() {
                    let path = path.to_string_lossy().into_owned();
                    let field = folder.field();
                    config::change::<groups::Screenshots>(move |screenshots| {
                        *field(screenshots) = path;
                    });
                }
            }
            Err(error) => tracing::warn!("no folder was chosen: {error}"),
        }
    });
}

fn shown_folder(chosen: &str, folder: Folder) -> String {
    let path = if chosen.is_empty() {
        let (within, named) = folder.within();
        user::folder(within)
            .unwrap_or_else(meridian_dirs::home)
            .join(named)
    } else {
        chosen.into()
    };
    match path.strip_prefix(meridian_dirs::home()) {
        Ok(inside) => format!("~/{}", inside.display()),
        Err(_) => path.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use meridian_toolkit::{App, Body, Context, Page as ToolkitPage, testing::AppDriver};

    use super::*;
    use crate::window::PreloadMessage;

    struct BehaviourHarness {
        page: Box<dyn Page>,
        ui: Ui,
        refreshes: usize,
    }

    impl App for BehaviourHarness {
        type Message = Shown;

        fn update(&mut self, message: Self::Message) {
            if let Shown::Show(ref name) = message {
                self.page.showing(name == "behaviour");
                return;
            }
            if matches!(message, Shown::Behaviour(Message::DesktopIconsState { .. })) {
                self.refreshes += 1;
                return;
            }
            self.page.update(&self.ui, &message);
        }

        fn body(&self, _cx: &Context) -> Body<Self::Message> {
            Body::page(ToolkitPage::new(self.page.view(&self.ui)))
        }
    }

    #[test]
    fn a_folder_in_home_is_shown_from_it() {
        let chosen = meridian_dirs::home().join("Clips");
        assert_eq!(
            shown_folder(&chosen.display().to_string(), Folder::Recordings),
            "~/Clips"
        );
        assert_eq!(shown_folder("/srv/clips", Folder::Recordings), "/srv/clips");
    }

    #[test]
    fn first_show_after_preload_refreshes_desktop_icons_silently() {
        let mut preload = Preload::for_test();
        preload.apply_test(&PreloadMessage::DesktopIcons(true, true));
        let mut app = AppDriver::new(|sender| BehaviourHarness {
            page: page(&sender, &preload),
            ui: Ui::default(),
            refreshes: 0,
        });
        assert!(app.shows("Icons on the Desktop"));

        app.send(Shown::Show("behaviour".to_owned()));
        assert!(app.shows("Icons on the Desktop"));
        app.run_until("silent desktop icons refresh", |driver| {
            driver.with(|h| h.refreshes == 1)
        });

        app.send(Shown::Show("other".to_owned()));
        app.send(Shown::Show("behaviour".to_owned()));
        app.run_until("re-show desktop icons refresh", |driver| {
            driver.with(|h| h.refreshes == 2)
        });
    }
}
