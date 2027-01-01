//! org.freedesktop.impl.portal.Screenshot: a picture of the desktop, or the
//! color of one pixel of it, for an app that cannot look for itself.

use meridian_locale::tr;
use std::{
    fs::{self, DirBuilder, OpenOptions, Permissions},
    future::Future,
    io::{self, Write},
    os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _, PermissionsExt as _},
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use meridian_toolkit::{Display, Pixels};
use zbus::OwnedObjectPath;

use crate::{
    compositor::Compositor,
    options,
    portal::{
        self, Bus, ConcurrencyLimit, OBJECT_PATH, Properties, Refusal, Registration, Response,
        Results, Return,
    },
    question::{Extra, Question, Text},
    request::Request,
    shot::{self, ShotError},
    wayland::Wayland,
};

// Bounds concurrent screenshot readbacks and color pickers.
const MAX_SCREENSHOT_REQUESTS: usize = 16;

const NAME: &str = "org.freedesktop.impl.portal.Screenshot";
const INTERFACE: &str = r#"<node>
  <interface name="org.freedesktop.impl.portal.Screenshot">
    <method name="Screenshot">
      <arg type="o" name="handle" direction="in"/>
      <arg type="s" name="app_id" direction="in"/>
      <arg type="s" name="parent_window" direction="in"/>
      <arg type="a{sv}" name="options" direction="in"/>
      <arg type="u" name="response" direction="out"/>
      <arg type="a{sv}" name="results" direction="out"/>
    </method>
    <method name="PickColor">
      <arg type="o" name="handle" direction="in"/>
      <arg type="s" name="app_id" direction="in"/>
      <arg type="s" name="parent_window" direction="in"/>
      <arg type="a{sv}" name="options" direction="in"/>
      <arg type="u" name="response" direction="out"/>
      <arg type="a{sv}" name="results" direction="out"/>
    </method>
    <property name="version" type="u" access="read"/>
  </interface>
</node>"#;

/// Long enough for the compositor to have drawn a frame without the
/// question, which would otherwise be in the picture.
const SETTLE: Duration = Duration::from_millis(80);
/// Bounds the async Wayland sync before screenshot settle so a stalled
/// compositor cannot hang the portal request.
const SETTLE_SYNC_TIMEOUT: Duration = Duration::from_secs(1);
/// How long a picture may take before the compositor is given up on.
const PATIENCE: Duration = Duration::from_secs(10);

pub struct Screenshot {
    _registration: Registration,
}

struct Camera {
    display: Display,
    wayland: Option<Rc<Wayland>>,
}

impl Screenshot {
    pub fn export(bus: &Bus, compositor: &Rc<Compositor>) -> Result<Self, Refusal> {
        let compositor = Rc::clone(compositor);
        let limit = ConcurrencyLimit::new(MAX_SCREENSHOT_REQUESTS);
        let registration = bus.register(
            OBJECT_PATH,
            (NAME, INTERFACE),
            portal::version(2),
            move |call| {
                let guard = match limit.acquire("screenshot") {
                    Ok(guard) => guard,
                    Err(refused) => return call.reply(Err(refused)),
                };
                let method = call.member();
                let asked = call.args::<(OwnedObjectPath, String, String, Properties)>();
                let compositor = Rc::clone(&compositor);
                meridian_loop::spawn(async move {
                    let _guard = guard;
                    let answer = match asked {
                        Ok(asked) => answer(call.bus(), &compositor, &method, asked).await,
                        Err(refused) => Err(refused),
                    };
                    call.reply(answer);
                });
            },
        )?;
        Ok(Self {
            _registration: registration,
        })
    }
}

async fn answer(
    bus: &Bus,
    compositor: &Compositor,
    method: &str,
    (handle, app_id, parent_window, options): (OwnedObjectPath, String, String, Properties),
) -> Result<Return, Refusal> {
    let (response, results) = match method {
        "Screenshot" => {
            let display = compositor
                .ensure_display()
                .await
                .ok_or_else(|| portal::failed("there is no display to take a picture of"))?;
            let camera = Camera {
                display,
                wayland: compositor.wayland_if_connected(),
            };
            let mut request = Request::export(bus, handle.as_str())?;
            request
                .unless_closed(camera.screenshot(&app_id, &parent_window, &options))
                .await
        }
        "PickColor" => {
            let mut request = Request::export(bus, handle.as_str())?;
            request.unless_closed(pick_color()).await
        }
        _ => return Err(portal::unknown_method(method)),
    }
    .unwrap_or_else(nothing);
    Ok(portal::response(response, results))
}

fn nothing() -> (Response, Results) {
    (Response::Other, Results::new())
}

impl Camera {
    async fn screenshot(
        &self,
        app_id: &str,
        parent_window: &str,
        options: &Properties,
    ) -> (Response, Results) {
        let mut results = Results::new();
        // The frontend says the permission is settled once the user has
        // answered this question before, but says so for an interactive
        // request too without having asked anyone: that one is ours to ask.
        let settled = options::flag(options, "permission_store_checked", false)
            && !options::flag(options, "interactive", false);
        if !settled {
            let who = crate::question::app_name(app_id).await;
            let text = Text {
                title: tr!("screenshot"),
                subtitle: tr!("take-a-screenshot"),
                body: tr!("app-wants-a-picture-of-the", app = &who),
                deny_label: tr!("cancel"),
                grant_label: tr!("take-screenshot"),
                icon: "camera-photo-symbolic".to_owned(),
                modal: options::flag(options, "modal", true),
            };
            let mut question = Question::new(&text, Vec::new(), Extra::Nothing, parent_window);
            if !question.answer().await.granted {
                return (Response::Cancelled, results);
            }
            drop(question);
            self.settle().await;
        }
        match self.take().await {
            Ok(pixels) => match save(pixels).await {
                Ok(uri) => {
                    results.insert("uri".to_owned(), portal::owned(uri));
                    (Response::Success, results)
                }
                Err(error) => {
                    tracing::warn!("cannot save the screenshot: {error}");
                    (Response::Other, results)
                }
            },
            Err(error) => {
                tracing::warn!("cannot take a screenshot: {error}");
                (Response::Other, results)
            }
        }
    }

    async fn take(&self) -> Result<Pixels, ScreenshotError> {
        meridian_loop::within(PATIENCE, shot::desktop(&self.display))
            .await
            .ok_or(ScreenshotError::TooLong)?
            .map_err(ScreenshotError::Shot)
    }

    async fn settle(&self) {
        let wayland = self.wayland.clone();
        settle_with(
            || self.display.flush(),
            async move {
                if let Some(wayland) = wayland {
                    wayland.roundtrip().await;
                }
            },
            SETTLE_SYNC_TIMEOUT,
            SETTLE,
        )
        .await;
    }
}

async fn settle_with(
    flush: impl FnOnce(),
    sync: impl Future<Output = ()>,
    sync_timeout: Duration,
    settle: Duration,
) {
    meridian_loop::yield_now().await;
    flush();
    let _ = meridian_loop::within(sync_timeout, sync).await;
    meridian_loop::sleep(settle).await;
}

#[derive(Debug, thiserror::Error)]
enum ScreenshotError {
    #[error(transparent)]
    Shot(ShotError),
    #[error("the compositor took too long to copy the screen")]
    TooLong,
}

const TEMP_ATTEMPTS: u32 = 16;

fn write_screenshot_in(directory: &Path, png: &[u8], stamp: &str) -> io::Result<PathBuf> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)?;
    fs::set_permissions(directory, Permissions::from_mode(0o700))?;
    let part = write_part_file(directory, png)?;
    match persist_unique(&part, directory, stamp) {
        Ok(path) => Ok(path),
        Err(error) => {
            let _ = fs::remove_file(&part);
            Err(error)
        }
    }
}

fn write_part_file(directory: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    static NEXT_PART: AtomicU64 = AtomicU64::new(0);
    let pid = std::process::id();
    let mut attempt = 0_u32;
    let (part, mut file) = loop {
        let seq = NEXT_PART.fetch_add(1, Ordering::Relaxed);
        let candidate = directory.join(format!(".screenshot-{pid}-{seq}.part"));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&candidate)
        {
            Ok(file) => break (candidate, file),
            Err(error)
                if error.kind() == io::ErrorKind::AlreadyExists && attempt < TEMP_ATTEMPTS =>
            {
                attempt += 1;
            }
            Err(error) => return Err(error),
        }
    };
    if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(&part);
        return Err(error);
    }
    Ok(part)
}

fn persist_unique(part: &Path, directory: &Path, stamp: &str) -> io::Result<PathBuf> {
    for number in 1_u32.. {
        let name = if number == 1 {
            format!("screenshot-{stamp}.png")
        } else {
            format!("screenshot-{stamp}-{number}.png")
        };
        let path = directory.join(name);
        match rustix::fs::renameat_with(
            rustix::fs::CWD,
            part,
            rustix::fs::CWD,
            &path,
            rustix::fs::RenameFlags::NOREPLACE,
        ) {
            Ok(()) => return Ok(path),
            Err(
                rustix::io::Errno::INVAL | rustix::io::Errno::NOSYS | rustix::io::Errno::OPNOTSUPP,
            ) if !path.exists() => {
                fs::rename(part, &path)?;
                return Ok(path);
            }
            Err(
                rustix::io::Errno::EXIST
                | rustix::io::Errno::INVAL
                | rustix::io::Errno::NOSYS
                | rustix::io::Errno::OPNOTSUPP,
            ) => {}
            Err(error) => return Err(error.into()),
        }
    }
    unreachable!("a screenshot name is found before u32::MAX")
}

async fn save(pixels: Pixels) -> io::Result<String> {
    let directory = meridian_dirs::cache_home().join("meridian");
    let stamp = jiff::ZonedDateTime::now()
        .strftime("%Y%m%d-%H%M%S-%6f")
        .to_string();
    let path = meridian_loop::off_thread(move || {
        let png = pixels.png(false).map_err(io::Error::other)?;
        write_screenshot_in(&directory, &png, &stamp)
    })
    .await
    .map_err(|_| io::Error::other("screenshot write panicked"))??;
    Ok(meridian_desktop::exec::uri_of_path(&path))
}

#[derive(Debug, thiserror::Error)]
enum PickError {
    #[error(transparent)]
    Ask(#[from] meridian_control::AskError),
    #[error("the answer has no color: {0}")]
    Unexpected(String),
}

async fn pick_color() -> (Response, Results) {
    let mut results = Results::new();
    match picked_color().await {
        Ok(Some(color)) => {
            results.insert("color".to_owned(), portal::owned(color));
            (Response::Success, results)
        }
        Ok(None) => (Response::Cancelled, results),
        Err(error) => {
            tracing::warn!("cannot pick a color: {error}");
            (Response::Other, results)
        }
    }
}

async fn picked_color() -> Result<Option<(f64, f64, f64)>, PickError> {
    let answer: serde_json::Value = meridian_control::ask_json(&["color"]).await?;
    if answer["ok"] != true {
        return Ok(None);
    }
    answer["color"]
        .as_str()
        .and_then(color_of)
        .map(Some)
        .ok_or_else(|| PickError::Unexpected(answer.to_string()))
}

fn color_of(hex: &str) -> Option<(f64, f64, f64)> {
    let hex = hex.strip_prefix('#').filter(|hex| hex.len() == 6)?;
    let channel = |at: usize| {
        u8::from_str_radix(hex.get(at..at + 2)?, 16)
            .ok()
            .map(|value| f64::from(value) / 255.0)
    };
    Some((channel(0)?, channel(2)?, channel(4)?))
}

#[cfg(test)]
mod tests;
