//! The tool over every display frozen: what is chosen of them, the bar to
//! choose the kind of shot or recording with, and the bar to paint on what
//! is chosen with, beside it, for a shot; and the shots it and the keys
//! take, drawn off screen into pixels.

mod capture;
mod input;
mod overlay;

use std::{cell::Cell, rc::Rc, time::Instant};

use meridian_config::groups;
use meridian_toolkit::{
    Cursor, Display as Connection, Image, Keystroke, Pixels, Sender, Touch,
    canvas::Color,
    surface::{CopyError, Output},
};

pub(super) use self::capture::{Shots, Then};
use self::{
    input::{Drag, Pressed, Writing},
    overlay::BAR_GAP,
};
use super::{
    Keep, Screenshots, Written, bars,
    marks::{Brush, Mark, Size},
    recording::Source,
};
use crate::config;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Selection,
    Window,
    Screen,
}

impl Mode {
    pub(super) const ALL: [Self; 3] = [Self::Selection, Self::Window, Self::Screen];

    pub(super) fn named(name: &str) -> Self {
        match name {
            "window" => Self::Window,
            "screen" => Self::Screen,
            _ => Self::Selection,
        }
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Selection => "selection",
            Self::Window => "window",
            Self::Screen => "screen",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Area {
    pub(super) x: f64,
    pub(super) y: f64,
    pub(super) width: f64,
    pub(super) height: f64,
    radius: f64,
}

impl Area {
    pub(super) fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
            radius: 0.0,
        }
    }

    fn between((x, y): (f64, f64), (to_x, to_y): (f64, f64)) -> Self {
        Self::new(x.min(to_x), y.min(to_y), (x - to_x).abs(), (y - to_y).abs())
    }

    fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.width && y < self.y + self.height
    }

    fn rect(&self) -> [f64; 4] {
        [self.x, self.y, self.width, self.height]
    }

    fn within(self, width: f64, height: f64) -> Self {
        let x = self.x.clamp(0.0, (width - 1.0).max(0.0));
        let y = self.y.clamp(0.0, (height - 1.0).max(0.0));
        Self {
            x,
            y,
            width: self.width.clamp(1.0, width - x),
            height: self.height.clamp(1.0, height - y),
            ..self
        }
    }
}

#[derive(Clone)]
pub(super) struct Frozen {
    pub(super) bare: Image,
    pub(super) pointed: Image,
}

impl Frozen {
    fn picture(&self, pointer: bool) -> &Image {
        if pointer { &self.pointed } else { &self.bare }
    }
}

struct OnDisplay {
    area: Area,
    frame: (i32, i32, i32, i32),
    identifier: Option<String>,
}

struct Display {
    output: Output,
    frozen: Frozen,
    windows: Vec<OnDisplay>,
    room: (i32, i32),
}

impl Display {
    fn size(&self) -> (f64, f64) {
        (f64::from(self.output.width), f64::from(self.output.height))
    }

    fn whole(&self) -> Area {
        let (width, height) = self.size();
        Area::new(0.0, 0.0, width, height)
    }

    fn window_at(&self, x: f64, y: f64) -> Option<&OnDisplay> {
        self.windows
            .iter()
            .find(|window| window.area.contains(x, y))
    }

    fn scale(&self) -> f64 {
        let (width, _) = self.frozen.bare.size();
        f64::from(width) / self.size().0.max(1.0)
    }
}

struct Alone {
    picture: Image,
    place: Area,
    written: Written,
}

struct Chosen {
    display: usize,
    area: Area,
    alone: Option<Alone>,
    identifier: Option<String>,
    frame: (i32, i32, i32, i32),
}

impl Chosen {
    fn new(display: usize, area: Area) -> Self {
        Self {
            display,
            area,
            alone: None,
            identifier: None,
            frame: (0, 0, 0, 0),
        }
    }

    fn covers(&self, display: usize, (x, y): (f64, f64)) -> bool {
        self.display == display
            && self
                .alone
                .as_ref()
                .map_or(self.area, |alone| alone.place)
                .contains(x, y)
    }
}

pub(super) struct Tool {
    main: usize,
    displays: Vec<Display>,
    pub(super) mode: Mode,
    pub(super) video: bool,
    pub(super) pointer: bool,
    pub(super) system_sound: bool,
    pub(super) microphone: bool,
    chosen: Option<Chosen>,
    hovered: Option<(usize, Area)>,
    cursors: Vec<Cursor>,
    keyboard: usize,
    drag: Option<Drag>,
    pressed: Option<Pressed>,
    clicked: Option<(usize, (f64, f64), Instant)>,
    pub(super) brush: Option<Brush>,
    pub(super) color: usize,
    pub(super) size: Size,
    marks: Vec<Mark>,
    undone: Vec<Mark>,
    drawing: Option<Mark>,
    writing: Option<Writing>,
    /// Counts the windows asked to be pictured alone, so that only the
    /// last one asked for is shown.
    asked: u32,
    take_when_pictured: Option<Keep>,
    recording: Cell<bool>,
}

#[derive(Clone)]
pub(super) enum Message {
    Open {
        connector: Option<String>,
        video: bool,
    },
    Opened {
        connector: String,
        video: bool,
        frozen: Vec<(Output, Frozen)>,
    },
    OpenFailed,
    Shoot {
        window: bool,
    },
    RecordScreen,
    RecordFailed,
    Pictured(Option<Image>, Then),
    Copied(u64, Result<Pixels, CopyError>),
    WindowPictured(u32, Option<(Written, Pixels, [i32; 4])>),
    Touched(usize, Touch),
    Pointed(usize, Option<(f32, f32)>),
    Key(Keystroke),
    Video(bool),
    Mode(Mode),
    ShowPointer,
    SystemSound,
    Microphone,
    Close,
    Brush(Brush),
    Color(usize),
    Size(Size),
    Undo,
    Redo,
    Take(Keep),
    Typed(String),
    Write,
    StopWriting,
}

fn narrow(value: f64) -> f32 {
    value as f32
}

// meridian-recorder rejects areas smaller than 2x2 physical pixels.
const MIN_VIDEO_PIXELS: f64 = 2.0;

#[derive(Clone, Copy)]
struct CaptureChoice {
    area: Area,
    scale: f64,
    has_alone: bool,
    has_identifier: bool,
}

fn can_capture(video: bool, mode: Mode, recording: bool, chosen: Option<CaptureChoice>) -> bool {
    let Some(chosen) = chosen else {
        return false;
    };
    if !video {
        return mode != Mode::Window || chosen.has_alone;
    }
    if recording {
        return false;
    }
    match mode {
        Mode::Window => chosen.has_identifier,
        Mode::Selection | Mode::Screen => {
            chosen.area.width * chosen.scale >= MIN_VIDEO_PIXELS
                && chosen.area.height * chosen.scale >= MIN_VIDEO_PIXELS
        }
    }
}

impl Tool {
    fn new(
        screenshots: &Screenshots,
        connector: &str,
        video: bool,
        frozen: Vec<(Output, Frozen)>,
    ) -> Self {
        let mut displays: Vec<Display> = frozen
            .into_iter()
            .map(|(output, frozen)| {
                let top = screenshots.bar_height(&output.name);
                let bottom = screenshots.dock_top(&output).unwrap_or(output.height);
                Display {
                    windows: windows_on(screenshots, &output),
                    room: (top, bottom),
                    output,
                    frozen,
                }
            })
            .collect();
        let main = displays
            .iter()
            .position(|display| display.output.name == connector)
            .unwrap_or(0);
        displays[main].room.0 += BAR_GAP + bars::TOOL_BAR_HEIGHT;
        let cursors = vec![Cursor::Default; displays.len()];
        let mut tool = Self {
            main,
            displays,
            mode: screenshots.mode(),
            video,
            pointer: Screenshots::shows_pointer(),
            system_sound: config::get::<groups::Screenshots>().recording_system_sound,
            microphone: config::get::<groups::Screenshots>().recording_microphone,
            chosen: None,
            hovered: None,
            cursors,
            keyboard: main,
            drag: None,
            pressed: None,
            clicked: None,
            brush: None,
            color: 0,
            size: Size::Medium,
            marks: Vec::new(),
            undone: Vec::new(),
            drawing: None,
            writing: None,
            asked: 0,
            take_when_pictured: None,
            recording: Cell::new(screenshots.recording_active()),
        };
        if tool.mode == Mode::Selection {
            tool.restore_selection(main, screenshots);
        }
        tool
    }

    fn color(&self) -> Color {
        super::marks::COLORS[self.color].1
    }

    fn choose_window(
        &mut self,
        index: usize,
        at: (f64, f64),
        screenshots: Option<&Rc<Screenshots>>,
        sender: &Sender<Message>,
    ) {
        let display = &self.displays[index];
        let Some(window) = display.window_at(at.0, at.1) else {
            return;
        };
        if let Some(alone) = self.chosen.take().and_then(|chosen| chosen.alone) {
            alone.written.discard();
        }
        self.chosen = Some(Chosen {
            identifier: window.identifier.clone(),
            frame: window.frame,
            ..Chosen::new(index, window.area)
        });
        self.asked += 1;
        self.take_when_pictured = None;
        self.keyboard = index;
        // A recording shows the window as it is, with no picture of it
        // alone to wait for.
        if self.video || screenshots.is_none() {
            return;
        }
        let point = (
            display.output.x + at.0.round() as i32,
            display.output.y + at.1.round() as i32,
        );
        let (asked, sender) = (self.asked, sender.clone());
        let pictured = Screenshots::picture_window(point);
        meridian_loop::spawn(async move {
            let pictured = pictured
                .await
                .inspect_err(|error| tracing::warn!("no picture of the window: {error}"))
                .ok();
            sender.send(Message::WindowPictured(asked, pictured));
        });
    }

    fn window_pictured(
        &mut self,
        asked: u32,
        pictured: Option<(Written, Pixels, [i32; 4])>,
        connection: &Connection,
    ) -> Option<Message> {
        let (written, pixels, inside) = pictured?;
        let current = self.asked == asked;
        let Some(chosen) = self.chosen.as_mut().filter(|_| current) else {
            written.discard();
            return None;
        };
        let Some(picture) =
            connection.image_from_pixels(pixels.width, pixels.height, pixels.stride, &pixels.bytes)
        else {
            written.discard();
            return None;
        };
        let display = &self.displays[chosen.display];
        chosen.alone = Some(Alone {
            place: placed_alone(
                picture.size(),
                inside,
                chosen.frame,
                (display.output.x, display.output.y),
            ),
            picture,
            written,
        });
        self.take_when_pictured.take().map(Message::Take)
    }

    pub(super) fn set_recording(&self, recording: bool) {
        self.recording.set(recording);
    }

    pub(super) fn min_selection_side(&self, index: usize) -> f64 {
        if self.video {
            (MIN_VIDEO_PIXELS / self.displays[index].scale()).max(1.0)
        } else {
            1.0
        }
    }

    pub(super) fn capturable(&self) -> bool {
        let chosen = self.chosen.as_ref().map(|chosen| CaptureChoice {
            area: chosen.area,
            scale: self.displays[chosen.display].scale(),
            has_alone: chosen.alone.is_some(),
            has_identifier: chosen.identifier.is_some(),
        });
        can_capture(self.video, self.mode, self.recording.get(), chosen)
    }

    pub(super) fn undoable(&self) -> bool {
        !self.marks.is_empty()
    }

    pub(super) fn redoable(&self) -> bool {
        !self.undone.is_empty()
    }

    fn restore_selection(&mut self, index: usize, screenshots: &Screenshots) {
        let display = &self.displays[index];
        let kept = screenshots.selections().remove(&display.output.name);
        if let Some((x, y, width, height)) = kept {
            let (display_width, display_height) = display.size();
            let area = Area::new(
                f64::from(x),
                f64::from(y),
                f64::from(width),
                f64::from(height),
            )
            .within(display_width, display_height);
            self.chosen = Some(Chosen::new(index, area));
        }
    }

    fn keep_selection(&self, screenshots: &Screenshots) {
        let Some(chosen) = self
            .chosen
            .as_ref()
            .filter(|_| self.mode == Mode::Selection)
        else {
            return;
        };
        let area = chosen.area;
        let mut selections = screenshots.selections();
        selections.insert(
            self.displays[chosen.display].output.name.clone(),
            (
                area.x.round() as i32,
                area.y.round() as i32,
                area.width.round() as i32,
                area.height.round() as i32,
            ),
        );
        screenshots.keep_selections(&selections);
    }

    fn switch_video(&mut self, video: bool) {
        if self.video == video {
            return;
        }
        self.video = video;
        if let Some(alone) = self.chosen.as_mut().and_then(|chosen| chosen.alone.take()) {
            alone.written.discard();
        }
        self.take_when_pictured = None;
        self.clear_marks();
        self.brush = None;
    }

    fn switch_to(&mut self, mode: Mode, screenshots: Option<&Rc<Screenshots>>) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        let display = self.chosen.take().map(|chosen| {
            if let Some(alone) = chosen.alone {
                alone.written.discard();
            }
            chosen.display
        });
        self.hovered = None;
        self.take_when_pictured = None;
        self.clear_marks();
        let Some(screenshots) = screenshots else {
            return;
        };
        screenshots.keep_mode(mode);
        if mode == Mode::Selection {
            self.restore_selection(display.unwrap_or(0), screenshots);
        }
    }

    fn clear_marks(&mut self) {
        self.marks.clear();
        self.undone.clear();
        self.drawing = None;
    }

    fn recorded(&self) -> Option<(Source, Image, [f64; 4])> {
        let chosen = self.chosen.as_ref()?;
        let display = &self.displays[chosen.display];
        let scale = display.scale();
        let area = chosen.area;
        let pixels = [area.x, area.y, area.width, area.height].map(|value| value * scale);
        let source = match (&chosen.identifier, self.mode) {
            (Some(identifier), Mode::Window) => Source::Window(identifier.clone()),
            (None, Mode::Window) => return None,
            (_, Mode::Screen) => Source::Display {
                connector: display.output.name.clone(),
                area: None,
            },
            _ => Source::Display {
                connector: display.output.name.clone(),
                area: Some(pixels.map(|value| value.round() as i32)),
            },
        };
        Some((source, display.frozen.pointed.clone(), pixels))
    }
}

fn windows_on(screenshots: &Screenshots, output: &Output) -> Vec<OnDisplay> {
    let mut windows: Vec<_> = screenshots
        .windows()
        .into_iter()
        .filter(|window| !window.minimized)
        .filter_map(|window| {
            let frame = window
                .frame
                .filter(|frame| frame.width > 0 && frame.height > 0)?;
            Some((window.last_active, frame, window.corners, window.identifier))
        })
        .collect();
    windows.sort_by_key(|(last_active, ..)| std::cmp::Reverse(*last_active));
    windows
        .into_iter()
        .filter_map(|(_, frame, corners, identifier)| {
            let left = frame.x.max(output.x);
            let top = frame.y.max(output.y);
            let right = (frame.x + frame.width).min(output.x + output.width);
            let bottom = (frame.y + frame.height).min(output.y + output.height);
            (right > left && bottom > top).then(|| OnDisplay {
                area: Area {
                    radius: f64::from(corners),
                    ..Area::new(
                        f64::from(left - output.x),
                        f64::from(top - output.y),
                        f64::from(right - left),
                        f64::from(bottom - top),
                    )
                },
                frame: (frame.x, frame.y, frame.width, frame.height),
                identifier,
            })
        })
        .collect()
}

fn placed_alone(
    (picture_width, picture_height): (u32, u32),
    inside: [i32; 4],
    (x, y, width, _): (i32, i32, i32, i32),
    origin: (i32, i32),
) -> Area {
    let scale = f64::from(inside[2]) / f64::from(width.max(1));
    let scale = if scale > 0.0 { scale } else { 1.0 };
    Area::new(
        f64::from(x - origin.0) - f64::from(inside[0]) / scale,
        f64::from(y - origin.1) - f64::from(inside[1]) / scale,
        f64::from(picture_width) / scale,
        f64::from(picture_height) / scale,
    )
}

#[cfg(test)]
mod tests {
    use meridian_toolkit::{
        Context, overlay,
        style::{Choices, Scheme, Style, Tier},
        surface::{Component, Surface, WindowOptions, window},
        testing::Driver,
    };

    use super::{Area, CaptureChoice, Message, Mode, can_capture, overlay::size_label};

    struct SizeBadgeProbe {
        choices: Choices,
        area: Area,
        scale: f64,
    }

    impl Component for SizeBadgeProbe {
        type Message = Message;

        fn choices(&self, _: Choices) -> Choices {
            self.choices
        }

        fn update(&mut self, _: Message) {}

        fn view(&self, _cx: &Context) -> Vec<Surface<Message>> {
            vec![window(
                "shot",
                WindowOptions::new(),
                overlay![size_label(&self.area, self.scale)],
            )]
        }
    }

    #[test]
    fn size_label_uses_bar_glass_and_opaque_fallback_across_schemes() {
        let area = Area::new(40.0, 60.0, 320.0, 240.0);
        for scheme in [Scheme::Light, Scheme::Dark] {
            for glass in [true, false] {
                let choices = Choices {
                    scheme,
                    glass,
                    ..Choices::default()
                };
                let style = Style::new(choices);
                let driver = Driver::with_size(600.0, 400.0, |_| SizeBadgeProbe {
                    choices,
                    area,
                    scale: 2.0,
                });
                assert!(driver.shows("640 × 480"));
                let drawn = driver
                    .drawn_background_of_key("size-label")
                    .expect("size-label background drawn");
                if glass {
                    assert_eq!(drawn.color, style.glass(Tier::Bar).fill);
                    assert_eq!(drawn.border, None);
                } else {
                    assert_eq!(drawn.color, style.overlay.background);
                    let border = drawn.border.expect("opaque bar border");
                    assert_eq!(border.color, style.overlay.rim);
                }
            }
        }
    }

    #[test]
    fn video_capturable_requires_two_physical_pixels_identifier_and_idle_recorder() {
        let choice = |width, height, scale, has_identifier| {
            Some(CaptureChoice {
                area: Area::new(0.0, 0.0, width, height),
                scale,
                has_alone: false,
                has_identifier,
            })
        };
        assert!(!can_capture(
            true,
            Mode::Selection,
            false,
            choice(80.0, 0.0, 1.0, false)
        ));
        assert!(!can_capture(
            true,
            Mode::Selection,
            false,
            choice(80.0, 1.0, 1.0, false)
        ));
        assert!(can_capture(
            true,
            Mode::Selection,
            false,
            choice(1.0, 1.0, 2.0, false)
        ));
        assert!(!can_capture(
            true,
            Mode::Selection,
            true,
            choice(120.0, 80.0, 1.0, false)
        ));
        assert!(!can_capture(
            true,
            Mode::Window,
            false,
            choice(300.0, 200.0, 1.0, false)
        ));
        assert!(can_capture(
            true,
            Mode::Window,
            false,
            choice(300.0, 200.0, 1.0, true)
        ));
    }
}
