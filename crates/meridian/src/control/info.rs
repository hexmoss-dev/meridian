use std::os::unix::net::UnixStream;

use rustix::event::{PollFd, PollFlags, Timespec};
use serde::{Deserialize, Serialize};

use super::Response;
use crate::window::WindowId;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sandbox {
    pub engine: Option<String>,
    pub app_id: Option<String>,
    pub instance_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    pub id: WindowId,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Place {
    pub fn center(&self) -> (i32, i32) {
        (self.x + self.width / 2, self.y + self.height / 2)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowInfo {
    pub id: WindowId,
    pub app_id: String,
    pub title: String,
    /// What the app calls the window, which stays as its title changes.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tag: String,
    pub pid: i32,
    pub focused: bool,
    pub minimized: bool,
    pub maximized: bool,
    pub fullscreen: bool,
    /// What it says it shows: none, photo, video or game.
    #[serde(default)]
    pub content: String,
    pub above: bool,
    pub sticky: bool,
    /// Asked to be raised without input from the user.
    #[serde(default)]
    pub attention: bool,
    pub modal: bool,
    /// 0 for a window with no parent.
    pub parent: u32,
    pub workspace: u32,
    /// Who vouches for a sandboxed client, and what it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<Sandbox>,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    /// Where a dock shows its icon.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<Rect>,
}

impl WindowInfo {
    pub fn frame(&self) -> Rect {
        Rect {
            x: self.x,
            y: self.y,
            width: self.width,
            height: self.height,
        }
    }

    pub fn center(&self) -> (i32, i32) {
        (self.x + self.width / 2, self.y + self.height / 2)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutputInfo {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub scale: f64,
    pub powered: bool,
    pub primary: bool,
    pub usable: Rect,
    /// Whether its refresh rate follows what is drawn.
    pub adaptive_sync: bool,
    /// Whether it shows high dynamic range.
    pub hdr: bool,
    /// Whether it shows 10 bits a color channel.
    #[serde(default)]
    pub ten_bit: bool,
    /// Whether it shows frames as soon as they are drawn.
    pub tearing: bool,
    /// Whether the pointer is on it.
    #[serde(default)]
    pub pointer: bool,
    /// Where the pointer is on it, from its top left, while it is.
    #[serde(default)]
    pub pointer_at: Option<(i32, i32)>,
    /// How warm it is shown, in kelvin: 6500 as it is, lower for night
    /// light.
    #[serde(default)]
    pub warmth: u32,
    /// Whether an app set its gamma ramps, shown in place of night light.
    #[serde(default)]
    pub app_gamma: bool,
    /// Configured refresh rate in millihertz, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh: Option<i32>,
    /// Active refresh rate in millihertz, reflecting any seamless cap or
    /// step-down.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_refresh: Option<i32>,
    /// Verified lower refresh rates in millihertz switchable without a modeset.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub seamless_modes: Vec<i32>,
}

/// How the focused app is prioritized for one resource.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Prioritized {
    /// Whether the system lets it be.
    pub supported: bool,
    /// Whether the settings ask for it.
    pub on: bool,
    /// The systemd unit prioritized, none before an app in one is focused.
    pub unit: Option<String>,
    /// The app ID of the window focused in that unit.
    pub app: Option<String>,
}

/// The workspaces of one display.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceInfo {
    pub output: String,
    pub count: usize,
    /// How many of `count` are streamed displays, at the end of the row.
    #[serde(default)]
    pub streams: usize,
    /// Counted from 1.
    pub active: usize,
    /// Whether the pointer is on its display, which workspace requests go
    /// to unless told.
    pub pointer: bool,
}

/// A shortcut: its keys, `Super+Shift+Tab`, and what it does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShortcutInfo {
    pub keys: String,
    /// As `meridian action` names it, or `command` and its command, or
    /// `app` for one an app holds through the portal.
    pub action: String,
}

/// A window rule, what it does, and the windows it matches.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuleInfo {
    pub app_id: String,
    pub title: String,
    pub tag: String,
    /// What it does to the windows it matches, a word or two each.
    pub does: Vec<String>,
    pub windows: Vec<WindowId>,
}

/// An input device, and what it is: keyboard, pointer, touchpad, touch,
/// tablet, tablet-pad or switch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub name: String,
    pub kinds: Vec<String>,
}

/// A layer surface, where it is in the layout.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerInfo {
    pub namespace: String,
    /// background, bottom, top or overlay.
    pub layer: String,
    pub output: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    /// none, exclusive or on-demand.
    pub keyboard: String,
}

/// An 8-bit RGBA picture, top row first.
#[derive(Clone, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl std::fmt::Debug for Image {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Image({}x{})", self.width, self.height)
    }
}

impl Image {
    /// The color at a point, without alpha.
    ///
    /// # Panics
    /// When the point is outside the picture.
    pub fn pixel(&self, x: i32, y: i32) -> [u8; 3] {
        let inside = "the point is inside the picture";
        let (x, y) = (
            u32::try_from(x).expect(inside),
            u32::try_from(y).expect(inside),
        );
        assert!(
            x < self.width && y < self.height,
            "({x}, {y}) is outside {self:?}"
        );
        let start = ((y * self.width + x) * 4) as usize;
        [
            self.pixels[start],
            self.pixels[start + 1],
            self.pixels[start + 2],
        ]
    }

    /// # Errors
    /// When the file cannot be written.
    pub fn write_png(&self, path: &std::path::Path) -> anyhow::Result<()> {
        self.write_png_compressed(path, png::Compression::Fast)
    }

    /// Smaller than [`Self::write_png`] writes it, and slower.
    ///
    /// # Errors
    /// When the file cannot be written.
    pub fn write_small_png(&self, path: &std::path::Path) -> anyhow::Result<()> {
        self.write_png_compressed(path, png::Compression::Balanced)
    }

    fn write_png_compressed(
        &self,
        path: &std::path::Path,
        compression: png::Compression,
    ) -> anyhow::Result<()> {
        let folder = match path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            _ => std::path::Path::new("."),
        };
        // What is on the screen is the user's alone; writing into a private
        // temporary file and persisting atomically avoids following symlinks
        // or leaving partial PNGs behind.
        let mut temp = tempfile::NamedTempFile::new_in(folder)?;
        {
            let writer = std::io::BufWriter::new(temp.as_file_mut());
            let mut encoder = png::Encoder::new(writer, self.width, self.height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.set_compression(compression);
            let mut png_writer = encoder.write_header()?;
            png_writer.write_image_data(&self.pixels)?;
            png_writer.finish()?;
        }
        temp.persist(path)?;
        Ok(())
    }
}

pub(crate) struct Reply {
    send: Box<dyn FnOnce(Response)>,
    /// The connection the request came on, which may hang up before it
    /// is answered.
    asker: Option<UnixStream>,
}

impl Reply {
    pub fn new(send: impl FnOnce(Response) + 'static) -> Self {
        Self {
            send: Box::new(send),
            asker: None,
        }
    }

    /// The same, for a request that came on `asker`.
    pub fn on(asker: UnixStream, send: impl FnOnce(Response) + 'static) -> Self {
        Self {
            asker: Some(asker),
            ..Self::new(send)
        }
    }

    pub fn send(self, response: Response) {
        (self.send)(response);
    }

    /// Whether the connection the request came on hung up, with no one
    /// left to answer. One that only stopped writing still waits.
    pub fn abandoned(&self) -> bool {
        self.asker.as_ref().is_some_and(|asker| {
            let mut fds = [PollFd::new(asker, PollFlags::empty())];
            rustix::event::poll(&mut fds, Some(&Timespec::default())).is_ok()
                && fds[0].revents().contains(PollFlags::HUP)
        })
    }
}

impl std::fmt::Debug for Reply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Reply")
    }
}

#[cfg(test)]
mod tests;
