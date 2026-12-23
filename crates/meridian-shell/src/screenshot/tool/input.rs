use std::{
    rc::Rc,
    time::{Duration, Instant},
};

use meridian_toolkit::{Cursor, Display as Connection, Keystroke, Keysym, Phase, Sender, Touch};

use super::{
    super::{
        Keep, Screenshots,
        marks::{Brush, Mark},
    },
    Area, Chosen, Message, Mode, Tool,
};

const MIN_DRAG: f64 = 4.0;
const HANDLE_REACH: f64 = 10.0;
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

#[derive(Clone, Copy)]
pub(super) enum Drag {
    New { display: usize, from: (f64, f64) },
    Move { start: Area },
    Resize { handle: (i8, i8), start: Area },
    Paint,
}

pub(super) struct Pressed {
    display: usize,
    from: (f64, f64),
    far: bool,
}

pub(super) struct Writing {
    pub(super) display: usize,
    pub(super) at: (f64, f64),
    pub(super) text: String,
}

impl Tool {
    pub(super) fn update(
        &mut self,
        message: Message,
        screenshots: Option<&Rc<Screenshots>>,
        connection: &Connection,
        sender: &Sender<Message>,
    ) -> Option<Message> {
        match message {
            Message::Touched(index, touch) => {
                return self.touched(index, touch, screenshots, sender);
            }
            Message::Pointed(index, Some((x, y))) => {
                let _ = self.hover(index, (f64::from(x), f64::from(y)));
            }
            Message::Key(keystroke) => return self.key(&keystroke),
            Message::Video(video) => self.switch_video(video),
            Message::Mode(mode) => self.switch_to(mode, screenshots),
            Message::ShowPointer => {
                self.pointer = !self.pointer;
                if screenshots.is_some() {
                    Screenshots::show_pointer(self.pointer);
                }
            }
            Message::SystemSound => {
                self.system_sound = !self.system_sound;
                if screenshots.is_some() {
                    Screenshots::keep_recording_sound(self.system_sound, self.microphone);
                }
            }
            Message::Microphone => {
                self.microphone = !self.microphone;
                if screenshots.is_some() {
                    Screenshots::keep_recording_sound(self.system_sound, self.microphone);
                }
            }
            Message::Brush(brush) => self.pick(brush, self.brush != Some(brush)),
            Message::Color(color) => self.color = color,
            Message::Size(size) => self.size = size,
            Message::Undo => self.undo(),
            Message::Redo => self.redo(),
            Message::Typed(text) => {
                if let Some(writing) = &mut self.writing {
                    writing.text = text;
                }
            }
            Message::Write => self.write(),
            Message::StopWriting => self.writing = None,
            Message::WindowPictured(asked, pictured) => {
                return self.window_pictured(asked, pictured, connection);
            }
            _ => {}
        }
        None
    }

    fn key(&mut self, keystroke: &Keystroke) -> Option<Message> {
        if !keystroke.pressed {
            return None;
        }
        let modifiers = keystroke.modifiers;
        let control = modifiers.control;
        let key = keystroke.keysym;
        let enter = key == Keysym::Return || key == Keysym::KP_Enter;
        let is = |lower: Keysym, upper: Keysym| key == lower || key == upper;
        if self.video {
            return match (control, key) {
                (false, Keysym::Escape) => Some(Message::Close),
                (false, _) if enter => Some(Message::Take(Keep::Both)),
                _ => None,
            };
        }
        if key == Keysym::Escape && !control {
            return match self.brush {
                Some(brush) => {
                    self.pick(brush, false);
                    None
                }
                None => Some(Message::Close),
            };
        }
        if enter && !control {
            return Some(Message::Take(Keep::Both));
        }
        if control {
            if is(Keysym::c, Keysym::C) {
                return Some(Message::Take(Keep::Copy));
            }
            if is(Keysym::s, Keysym::S) {
                return Some(Message::Take(Keep::Save));
            }
            if is(Keysym::z, Keysym::Z) && modifiers.shift || is(Keysym::y, Keysym::Y) {
                self.redo();
            } else if is(Keysym::z, Keysym::Z) {
                self.undo();
            }
            return None;
        }
        let brush = [
            (Keysym::p, Brush::Pen),
            (Keysym::h, Brush::Highlighter),
            (Keysym::a, Brush::Arrow),
            (Keysym::b, Brush::Box),
            (Keysym::t, Brush::Text),
            (Keysym::r, Brush::Redact),
            (Keysym::n, Brush::Step),
        ]
        .into_iter()
        .find(|(lower, _)| key == *lower)
        .map(|(_, brush)| brush);
        if let Some(brush) = brush {
            self.pick(brush, true);
        }
        None
    }

    fn pick(&mut self, brush: Brush, picked: bool) {
        if picked {
            self.brush = Some(brush);
        } else if self.brush == Some(brush) {
            self.brush = None;
        }
    }

    fn touched(
        &mut self,
        index: usize,
        touch: Touch,
        screenshots: Option<&Rc<Screenshots>>,
        sender: &Sender<Message>,
    ) -> Option<Message> {
        let at = (f64::from(touch.x), f64::from(touch.y));
        match touch.phase {
            Phase::Down => {
                self.pressed = Some(Pressed {
                    display: index,
                    from: at,
                    far: false,
                });
                self.press(index, at);
            }
            Phase::Moved => {
                let pressed = self.pressed.as_mut()?;
                let (dx, dy) = (at.0 - pressed.from.0, at.1 - pressed.from.1);
                pressed.far |= dx.hypot(dy) >= MIN_DRAG;
                let (display, from) = (pressed.display, pressed.from);
                self.dragged(display, from, (dx, dy));
            }
            Phase::Up => {
                let pressed = self.pressed.take()?;
                self.let_go();
                if !pressed.far {
                    return self.clicked(pressed.display, pressed.from, screenshots, sender);
                }
            }
            Phase::Canceled => {
                self.pressed = None;
                self.drag = None;
                self.drawing = None;
            }
        }
        None
    }

    fn press(&mut self, index: usize, at: (f64, f64)) {
        let chosen = self
            .chosen
            .as_ref()
            .filter(|chosen| chosen.display == index);
        let inside = chosen.is_some_and(|chosen| chosen.covers(index, at));
        let handle = chosen
            .filter(|_| self.mode == Mode::Selection)
            .and_then(|chosen| handle_at(&chosen.area, at).map(|handle| (handle, chosen.area)));
        self.drag = if let Some((handle, start)) = handle {
            Some(Drag::Resize { handle, start })
        } else if inside && let Some(brush) = self.brush {
            self.drawing = Mark::begin(brush, point_of(at), self.color(), self.size);
            self.drawing.is_some().then_some(Drag::Paint)
        } else if self.mode == Mode::Selection && inside {
            chosen.map(|chosen| Drag::Move { start: chosen.area })
        } else if self.mode == Mode::Selection && self.marks.is_empty() {
            Some(Drag::New {
                display: index,
                from: at,
            })
        } else {
            None
        };
    }

    fn dragged(&mut self, index: usize, from: (f64, f64), (dx, dy): (f64, f64)) {
        let (width, height) = self.displays[index].size();
        let min_side = self.min_selection_side(index);
        let area = match self.drag {
            Some(Drag::New { display, from }) if dx.hypot(dy) >= MIN_DRAG => {
                let to = (
                    (from.0 + dx).clamp(0.0, width),
                    (from.1 + dy).clamp(0.0, height),
                );
                let dragged = Area::between(from, to);
                self.chosen = (dragged.width >= 1.0 && dragged.height >= 1.0)
                    .then(|| Chosen::new(display, dragged));
                None
            }
            Some(Drag::Move { start }) => Some(Area {
                x: (start.x + dx).clamp(0.0, width - start.width),
                y: (start.y + dy).clamp(0.0, height - start.height),
                ..start
            }),
            Some(Drag::Resize { handle, start }) => {
                Some(resized(start, handle, (dx, dy), (width, height), min_side))
            }
            Some(Drag::Paint) => {
                if let Some(mark) = self.drawing.as_mut() {
                    mark.extend(point_of((from.0 + dx, from.1 + dy)));
                }
                None
            }
            _ => None,
        };
        if let (Some(area), Some(chosen)) = (area, self.chosen.as_mut()) {
            chosen.area = area;
        }
    }

    fn let_go(&mut self) {
        let drag = self.drag.take();
        if matches!(drag, Some(Drag::Paint))
            && let Some(mark) = self.drawing.take()
        {
            self.marks.push(mark);
            self.undone.clear();
        }
        if let Some(chosen) = &self.chosen {
            self.keyboard = chosen.display;
        }
    }

    fn clicked(
        &mut self,
        index: usize,
        at: (f64, f64),
        screenshots: Option<&Rc<Screenshots>>,
        sender: &Sender<Message>,
    ) -> Option<Message> {
        let now = Instant::now();
        let double = self.clicked.take().is_some_and(|(display, near, when)| {
            display == index
                && now.duration_since(when) <= DOUBLE_CLICK
                && (near.0 - at.0).hypot(near.1 - at.1) < MIN_DRAG
        });
        if !double {
            self.clicked = Some((index, at, now));
        }
        let inside = self
            .chosen
            .as_ref()
            .is_some_and(|chosen| chosen.covers(index, at));
        if double && inside {
            return Some(Message::Take(Keep::Both));
        }
        if double {
            return None;
        }
        match self.brush {
            Some(Brush::Text) if inside => {
                self.writing = Some(Writing {
                    display: index,
                    at,
                    text: String::new(),
                });
                return None;
            }
            Some(Brush::Step) if inside => {
                let number = self.marks.iter().filter(|mark| mark.is_step()).count() + 1;
                self.add(Mark::step(point_of(at), number, self.color(), self.size));
                return None;
            }
            Some(_) if inside => return None,
            _ => {}
        }
        if !self.marks.is_empty() {
            return None;
        }
        match self.mode {
            Mode::Selection if !inside => self.chosen = None,
            Mode::Selection => {}
            Mode::Window => self.choose_window(index, at, screenshots, sender),
            Mode::Screen => {
                self.chosen = Some(Chosen::new(index, self.displays[index].whole()));
                self.keyboard = index;
            }
        }
        None
    }

    pub(super) fn hover(&mut self, index: usize, at: (f64, f64)) -> bool {
        let display = &self.displays[index];
        let hovered = match self.mode {
            Mode::Window => display
                .window_at(at.0, at.1)
                .map(|window| (index, window.area)),
            Mode::Screen => Some((index, display.whole())),
            Mode::Selection => None,
        };
        let mut changed = self.hovered != hovered;
        self.hovered = hovered;
        if self.drag.is_none() {
            let cursor = self.cursor_at(index, at);
            if self.cursors[index] != cursor {
                self.cursors[index] = cursor;
                changed = true;
            }
        }
        changed
    }

    fn write(&mut self) {
        let Some(writing) = self.writing.take() else {
            return;
        };
        let text = writing.text.trim();
        if !text.is_empty() {
            self.add(Mark::text(
                point_of(writing.at),
                text,
                self.color(),
                self.size,
            ));
        }
    }

    fn add(&mut self, mark: Mark) {
        self.marks.push(mark);
        self.undone.clear();
    }

    fn undo(&mut self) {
        if let Some(mark) = self.marks.pop() {
            self.undone.push(mark);
        }
    }

    fn redo(&mut self) {
        if let Some(mark) = self.undone.pop() {
            self.marks.push(mark);
        }
    }

    fn cursor_at(&self, index: usize, at: (f64, f64)) -> Cursor {
        let chosen = self
            .chosen
            .as_ref()
            .filter(|chosen| chosen.display == index);
        let inside = chosen.is_some_and(|chosen| chosen.covers(index, at));
        if let (Mode::Selection, Some(chosen)) = (self.mode, chosen)
            && let Some(handle) = handle_at(&chosen.area, at)
        {
            return match handle {
                (-1, -1) => Cursor::NorthWestResize,
                (0, -1) => Cursor::NorthResize,
                (1, -1) => Cursor::NorthEastResize,
                (1, 0) => Cursor::EastResize,
                (1, 1) => Cursor::SouthEastResize,
                (0, 1) => Cursor::SouthResize,
                (-1, 1) => Cursor::SouthWestResize,
                _ => Cursor::WestResize,
            };
        }
        match (self.mode, inside, self.brush) {
            (_, true, Some(Brush::Text)) => Cursor::Text,
            (Mode::Selection, true, None) => Cursor::Move,
            (_, true, Some(_)) | (Mode::Selection, false, _) => Cursor::Crosshair,
            _ => Cursor::Default,
        }
    }
}

pub(super) fn handle_points(area: &Area) -> [((i8, i8), (f64, f64)); 8] {
    let (left, top) = (area.x, area.y);
    let (right, bottom) = (area.x + area.width, area.y + area.height);
    let (middle, center) = (area.y + area.height / 2.0, area.x + area.width / 2.0);
    [
        ((-1, -1), (left, top)),
        ((0, -1), (center, top)),
        ((1, -1), (right, top)),
        ((1, 0), (right, middle)),
        ((1, 1), (right, bottom)),
        ((0, 1), (center, bottom)),
        ((-1, 1), (left, bottom)),
        ((-1, 0), (left, middle)),
    ]
}

fn handle_at(area: &Area, (x, y): (f64, f64)) -> Option<(i8, i8)> {
    handle_points(area)
        .into_iter()
        .find(|(_, (handle_x, handle_y))| (x - handle_x).hypot(y - handle_y) <= HANDLE_REACH)
        .map(|(handle, _)| handle)
}

fn resized(
    start: Area,
    (sideways, upways): (i8, i8),
    (dx, dy): (f64, f64),
    (width, height): (f64, f64),
    min_side: f64,
) -> Area {
    let min_w = min_side.min(width);
    let min_h = min_side.min(height);
    let (mut left, mut top) = (start.x, start.y);
    let (mut right, mut bottom) = (start.x + start.width, start.y + start.height);
    match sideways {
        -1 => left = (left + dx).clamp(0.0, width),
        1 => right = (right + dx).clamp(0.0, width),
        _ => {}
    }
    match upways {
        -1 => top = (top + dy).clamp(0.0, height),
        1 => bottom = (bottom + dy).clamp(0.0, height),
        _ => {}
    }
    let area = Area::between((left, top), (right, bottom));
    let clamped_w = area.width.max(min_w);
    let clamped_h = area.height.max(min_h);
    Area {
        x: area.x.min((width - clamped_w).max(0.0)),
        y: area.y.min((height - clamped_h).max(0.0)),
        width: clamped_w,
        height: clamped_h,
        ..area
    }
}

fn point_of(at: (f64, f64)) -> (f32, f32) {
    (at.0 as f32, at.1 as f32)
}
