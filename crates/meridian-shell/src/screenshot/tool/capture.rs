use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

use meridian_toolkit::{
    Context, Display as Connection, Image, Pixels, Sender, WidgetLayout, WidgetLook, image_part,
    meridian::OutputPictures,
    overlay,
    surface::{Component, CopyError, Output, Surface, copy},
};

use super::{
    super::{
        Keep, Screenshots, ShotError,
        marks::{Beneath, Mark},
        recording::Source,
    },
    Frozen, Message, Mode, Tool, narrow,
};

/// The longest side of the picture a notification of a recording shows.
const THUMBNAIL: f64 = 360.0;

struct Copying {
    id: u64,
    picture: Image,
    place: [f64; 4],
    cut: [f64; 4],
    marks: Vec<Mark>,
    scale: f64,
    then: Then,
}

#[derive(Clone)]
pub(in super::super) enum Then {
    Keep(Keep),
    Record(Source),
}

#[derive(Clone, Copy)]
enum PointerAction {
    Keep(Keep),
    RecordDisplay,
}

impl PointerAction {
    fn into_then(self, connector: String) -> Then {
        match self {
            Self::Keep(keep) => Then::Keep(keep),
            Self::RecordDisplay => Then::Record(Source::Display {
                connector,
                area: None,
            }),
        }
    }

    fn failure_message(self) -> Option<Message> {
        match self {
            Self::Keep(_) => None,
            Self::RecordDisplay => Some(Message::RecordFailed),
        }
    }
}

pub(in super::super) struct Shots {
    screenshots: Weak<Screenshots>,
    connection: Connection,
    sender: Sender<Message>,
    tool: Option<Tool>,
    opening: bool,
    starting_record: bool,
    cancel_record: bool,
    copying: Vec<Copying>,
    next_copy: u64,
}

impl Shots {
    pub(in super::super) fn new(
        screenshots: Weak<Screenshots>,
        connection: &Connection,
        sender: Sender<Message>,
    ) -> Self {
        Self {
            screenshots,
            connection: connection.clone(),
            sender,
            tool: None,
            opening: false,
            starting_record: false,
            cancel_record: false,
            copying: Vec::new(),
            next_copy: 0,
        }
    }

    fn copy(
        &mut self,
        picture: Image,
        (place, cut): ([f64; 4], [f64; 4]),
        marks: Vec<Mark>,
        scale: f64,
        then: Then,
    ) {
        let id = self.next_copy;
        self.next_copy += 1;
        self.copying.push(Copying {
            id,
            picture,
            place,
            cut,
            marks,
            scale,
            then,
        });
    }

    fn copy_whole(&mut self, picture: Image, then: Then) {
        let (width, height) = picture.size();
        let whole = [0.0, 0.0, f64::from(width), f64::from(height)];
        let scale = match then {
            Then::Keep(_) => 1.0,
            Then::Record(_) => thumbnail_scale(whole),
        };
        self.copy(picture, (whole, whole), Vec::new(), scale, then);
    }

    fn open(&mut self, connector: Option<String>, video: bool) {
        if self.tool.is_some() || self.opening {
            return;
        }
        self.opening = true;
        let (sender, connection) = (self.sender.clone(), self.connection.clone());
        meridian_loop::spawn(async move {
            let connector = match connector {
                Some(connector) => Ok(connector),
                None => crate::session::pointer_output().await,
            };
            match connector {
                Ok(connector) => freeze(&connection, connector, video, &sender),
                Err(error) => {
                    tracing::warn!("no screenshot: {error}");
                    sender.send(Message::OpenFailed);
                }
            }
        });
    }

    fn opened(&mut self, connector: &str, video: bool, frozen: Vec<(Output, Frozen)>) {
        self.opening = false;
        let Some(screenshots) = self.screenshots.upgrade() else {
            return;
        };
        if frozen.is_empty() {
            tracing::warn!("no screenshot: {}", ShotError::Unpictured);
            return;
        }
        self.tool = Some(Tool::new(&screenshots, connector, video, frozen));
    }

    fn shoot(&self, window: bool) {
        if self.tool.is_some() || self.opening {
            return;
        }
        let Some(screenshots) = self.screenshots.upgrade() else {
            return;
        };
        if window {
            screenshots.shoot_window();
            return;
        }
        let pointer = Screenshots::shows_pointer();
        self.picture_pointer_output(pointer, PointerAction::Keep(Keep::Both));
    }

    fn record_screen(&mut self) {
        let Some(screenshots) = self.screenshots.upgrade() else {
            return;
        };
        if self.starting_record {
            self.cancel_record = true;
            return;
        }
        if screenshots.recording_active() {
            screenshots.stop_recording();
            return;
        }
        if self.tool.is_some() || self.opening {
            return;
        }
        self.starting_record = true;
        self.cancel_record = false;
        self.picture_pointer_output(true, PointerAction::RecordDisplay);
    }

    fn picture_pointer_output(&self, pointer: bool, action: PointerAction) {
        let (sender, connection) = (self.sender.clone(), self.connection.clone());
        meridian_loop::spawn(async move {
            let connector = match crate::session::pointer_output().await {
                Ok(connector) => connector,
                Err(error) => {
                    tracing::warn!("no picture of the display: {error}");
                    if let Some(message) = action.failure_message() {
                        sender.send(message);
                    }
                    return;
                }
            };
            let then = action.into_then(connector.clone());
            connection.picture_output(&connector, pointer, move |picture| {
                sender.send(Message::Pictured(picture, then));
            });
        });
    }

    fn pictured(&mut self, picture: Option<Image>, then: Then) {
        if matches!(then, Then::Record(_)) && self.cancel_record {
            self.starting_record = false;
            self.cancel_record = false;
            return;
        }
        match (picture, then) {
            (Some(picture), then) => self.copy_whole(picture, then),
            (None, Then::Keep(_)) => tracing::warn!("no screenshot: {}", ShotError::NoPictures),
            (None, Then::Record(source)) => {
                self.starting_record = false;
                if let Some(screenshots) = self.screenshots.upgrade() {
                    screenshots.record(source, None);
                }
            }
        }
    }

    fn copied(&mut self, id: u64, pixels: Result<Pixels, CopyError>) {
        let Some(at) = self.copying.iter().position(|copying| copying.id == id) else {
            return;
        };
        let copying = self.copying.remove(at);
        let Some(screenshots) = self.screenshots.upgrade() else {
            return;
        };
        match (pixels, copying.then) {
            (Ok(pixels), Then::Keep(keep)) => screenshots.keep(pixels, keep),
            (Err(error), Then::Keep(_)) => tracing::warn!("the screenshot was not drawn: {error}"),
            (pixels, Then::Record(source)) => {
                self.starting_record = false;
                if std::mem::take(&mut self.cancel_record) {
                    return;
                }
                let thumbnail = pixels
                    .inspect_err(|error| tracing::warn!("no picture of the recording: {error}"))
                    .ok()
                    .and_then(|pixels| super::super::thumbnail(&pixels));
                screenshots.record(source, thumbnail);
            }
        }
    }

    fn close(&mut self) {
        let Some(mut tool) = self.tool.take() else {
            return;
        };
        if let Some(screenshots) = self.screenshots.upgrade() {
            tool.keep_selection(&screenshots);
        }
        if let Some(alone) = tool.chosen.take().and_then(|chosen| chosen.alone) {
            alone.written.discard();
        }
    }

    fn take(&mut self, keep: Keep) {
        let Some(screenshots) = self.screenshots.upgrade() else {
            return;
        };
        let Some(tool) = self.tool.as_mut() else {
            return;
        };
        let Some(chosen) = tool.chosen.as_ref() else {
            return;
        };
        tool.set_recording(screenshots.recording_active() || self.starting_record);
        if tool.video {
            if !tool.capturable() {
                return;
            }
            let Some((source, picture, cut)) = tool.recorded() else {
                return;
            };
            self.starting_record = true;
            self.cancel_record = false;
            self.close();
            let (width, height) = picture.size();
            let place = [0.0, 0.0, f64::from(width), f64::from(height)];
            let scale = thumbnail_scale(cut);
            self.copy(
                picture,
                (place, cut),
                Vec::new(),
                scale,
                Then::Record(source),
            );
            return;
        }
        if tool.mode == Mode::Window && chosen.alone.is_none() {
            tool.take_when_pictured = Some(keep);
            return;
        }
        let (index, area) = (chosen.display, chosen.area);
        let marks = std::mem::take(&mut tool.marks);
        let alone = tool.chosen.as_mut().and_then(|chosen| chosen.alone.take());
        let display = &tool.displays[index];
        let (picture, place, cut, scale) = match &alone {
            Some(alone) => {
                let (width, _) = alone.picture.size();
                let place = alone.place.rect();
                (
                    alone.picture.clone(),
                    place,
                    place,
                    f64::from(width) / place[2].max(1.0),
                )
            }
            None => (
                display.frozen.picture(tool.pointer).clone(),
                display.whole().rect(),
                area.rect(),
                display.scale(),
            ),
        };
        self.close();
        match alone {
            Some(alone) if marks.is_empty() => screenshots.keep_written(alone.written, keep),
            alone => {
                if let Some(alone) = alone {
                    alone.written.discard();
                }
                self.copy(picture, (place, cut), marks, scale, Then::Keep(keep));
            }
        }
    }

    fn copies(&self) -> impl Iterator<Item = Surface<Message>> + '_ {
        self.copying.iter().map(|copying| {
            let [x, y, width, height] = copying.cut;
            let [left, top, across, _] = copying.place;
            let (pixels_across, _) = copying.picture.size();
            let to_pixels = f64::from(pixels_across) / across.max(1.0);
            let part = [x - left, y - top, width, height].map(|side| (side * to_pixels) as f32);
            let size = [width, height].map(|side| side.round().max(1.0) as u32);
            let place = copying.place.map(narrow);
            let beneath = Beneath {
                picture: &copying.picture,
                place,
            };
            let origin = (narrow(x), narrow(y));
            let mut drawn = vec![
                image_part(&copying.picture, (part[0], part[1], part[2], part[3]), 0)
                    .min_size(narrow(width), narrow(height)),
            ];
            drawn.extend(
                copying
                    .marks
                    .iter()
                    .map(|mark| mark.view(Some(&beneath), origin, (narrow(width), narrow(height)))),
            );
            let id = copying.id;
            copy(
                ("copy", id),
                (size[0], size[1]),
                copying.scale,
                overlay(drawn).clip(),
                move |pixels| Message::Copied(id, pixels),
            )
        })
    }
}

impl Component for Shots {
    type Message = Message;

    fn update_changed(&mut self, message: Message) -> bool {
        match message {
            Message::OpenFailed => {
                self.opening = false;
                return false;
            }
            Message::Pointed(_, None) => return false,
            Message::Pointed(index, Some((x, y))) => {
                return self
                    .tool
                    .as_mut()
                    .is_some_and(|tool| tool.hover(index, (f64::from(x), f64::from(y))));
            }
            Message::Key(ref keystroke) if !keystroke.pressed || self.tool.is_none() => {
                return false;
            }
            Message::Close if self.tool.is_none() => return false,
            other => {
                if self.tool.is_none()
                    && !matches!(
                        other,
                        Message::Open { .. }
                            | Message::Opened { .. }
                            | Message::Shoot { .. }
                            | Message::RecordScreen
                            | Message::RecordFailed
                            | Message::Pictured(..)
                            | Message::Copied(..)
                            | Message::Take(_)
                    )
                {
                    return false;
                }
                self.update(other);
            }
        }
        true
    }

    fn update(&mut self, message: Message) {
        match message {
            Message::Open { connector, video } => self.open(connector, video),
            Message::Opened {
                connector,
                video,
                frozen,
            } => self.opened(&connector, video, frozen),
            Message::OpenFailed => self.opening = false,
            Message::Shoot { window } => self.shoot(window),
            Message::RecordScreen => self.record_screen(),
            Message::RecordFailed => {
                self.starting_record = false;
                self.cancel_record = false;
            }
            Message::Pictured(picture, then) => self.pictured(picture, then),
            Message::Copied(id, pixels) => self.copied(id, pixels),
            Message::Close => self.close(),
            Message::Take(keep) => self.take(keep),
            message => {
                let Some(tool) = self.tool.as_mut() else {
                    return;
                };
                let screenshots = self.screenshots.upgrade();
                match tool.update(
                    message,
                    screenshots.as_ref(),
                    &self.connection,
                    &self.sender,
                ) {
                    Some(Message::Close) => self.close(),
                    Some(Message::Take(keep)) => self.take(keep),
                    _ => {}
                }
            }
        }
    }

    fn view(&self, cx: &Context) -> Vec<Surface<Message>> {
        let style = cx.style();
        let recording = self
            .screenshots
            .upgrade()
            .is_some_and(|screenshots| screenshots.recording_active())
            || self.starting_record;
        let mut surfaces: Vec<Surface<Message>> = self
            .tool
            .as_ref()
            .map(|tool| {
                tool.set_recording(recording);
                tool.surfaces(style)
            })
            .unwrap_or_default();
        surfaces.extend(self.copies());
        surfaces
    }
}

type Pictures = Vec<(Output, [Option<Option<Image>>; 2])>;

fn freeze(connection: &Connection, connector: String, video: bool, sender: &Sender<Message>) {
    let outputs = connection.outputs();
    if outputs.is_empty() {
        sender.send(Message::OpenFailed);
        return;
    }
    let pictures: Rc<RefCell<Pictures>> = Rc::new(RefCell::new(
        outputs
            .iter()
            .map(|output| (output.clone(), [None, None]))
            .collect(),
    ));
    let connector = Rc::new(connector);
    for (index, output) in outputs.iter().enumerate() {
        for (shown, pointer) in [false, true].into_iter().enumerate() {
            let (pictures, sender, connector) =
                (Rc::clone(&pictures), sender.clone(), Rc::clone(&connector));
            connection.picture_output(&output.name, pointer, move |picture| {
                let all = {
                    let mut pictures = pictures.borrow_mut();
                    pictures[index].1[shown] = Some(picture);
                    pictures
                        .iter()
                        .all(|(_, both)| both.iter().all(Option::is_some))
                };
                if !all {
                    return;
                }
                let frozen = pictures
                    .take()
                    .into_iter()
                    .filter_map(|(output, [bare, pointed])| {
                        if let (Some(Some(bare)), Some(Some(pointed))) = (bare, pointed) {
                            Some((output, Frozen { bare, pointed }))
                        } else {
                            tracing::warn!("{} not pictured", output.name);
                            None
                        }
                    })
                    .collect();
                sender.send(Message::Opened {
                    connector: (*connector).clone(),
                    video,
                    frozen,
                });
            });
        }
    }
}

fn thumbnail_scale(cut: [f64; 4]) -> f64 {
    (THUMBNAIL / cut[2].max(cut[3]).max(1.0)).min(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointer_output_failure_only_emits_record_failed_for_recordings() {
        assert!(PointerAction::Keep(Keep::Both).failure_message().is_none());
        assert!(PointerAction::Keep(Keep::Copy).failure_message().is_none());
        assert!(PointerAction::Keep(Keep::Save).failure_message().is_none());
        assert!(matches!(
            PointerAction::RecordDisplay.failure_message(),
            Some(Message::RecordFailed)
        ));
        assert!(matches!(
            PointerAction::RecordDisplay.into_then("DP-1".to_owned()),
            Then::Record(Source::Display {
                connector,
                area: None,
            }) if connector == "DP-1"
        ));
        assert!(matches!(
            PointerAction::Keep(Keep::Both).into_then("DP-1".to_owned()),
            Then::Keep(Keep::Both)
        ));
    }
}
