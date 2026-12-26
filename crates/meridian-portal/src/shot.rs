//! The desktop as one picture: each output pictured by the compositor, laid
//! out where the layout has it and copied into pixels at the finest scale
//! any was pictured at, so nothing is thrown away; drawn on the GPU.

use futures_channel::oneshot;
use meridian_toolkit::meridian::OutputPictures;
use meridian_toolkit::{
    Align, Context, Display, Image, Pixels, WidgetLayout, WidgetLook, image, overlay,
    surface::{Component, CopyError, Output, Running, Surface, copy},
};

/// Why the desktop could not be pictured.
#[derive(Debug, thiserror::Error)]
pub enum ShotError {
    #[error("there are no outputs to take a picture of")]
    NoOutputs,
    #[error("the compositor could not picture {0}")]
    Unpictured(String),
    #[error("the desktop could not be copied: {0}")]
    Uncopied(#[from] CopyError),
    #[error("the desktop's copy was dropped")]
    Dropped,
}

/// The desktop's pixels, once the compositor has drawn them.
pub async fn desktop(display: &Display) -> Result<Pixels, ShotError> {
    let outputs = display.outputs();
    if outputs.is_empty() {
        return Err(ShotError::NoOutputs);
    }
    let (told, taken) = oneshot::channel();
    let _app = Running::new(display, |sender| {
        for (at, output) in outputs.iter().enumerate() {
            let sender = sender.clone();
            display.picture_output(&output.name, false, move |image| {
                sender.send(Message::Pictured(at, image));
            });
        }
        Desktop {
            pictures: vec![None; outputs.len()],
            outputs,
            told: Some(told),
        }
    });
    taken.await.unwrap_or(Err(ShotError::Dropped))
}

struct Desktop {
    outputs: Vec<Output>,
    pictures: Vec<Option<Image>>,
    told: Option<oneshot::Sender<Result<Pixels, ShotError>>>,
}

#[derive(Clone)]
enum Message {
    Pictured(usize, Option<Image>),
    Copied(Result<Pixels, CopyError>),
}

impl Desktop {
    fn tell(&mut self, result: Result<Pixels, ShotError>) {
        if let Some(told) = self.told.take() {
            let _ = told.send(result);
        }
    }
}

impl Component for Desktop {
    type Message = Message;

    fn update(&mut self, message: Message) {
        match message {
            Message::Pictured(at, Some(image)) => self.pictures[at] = Some(image),
            Message::Pictured(at, None) => {
                let name = self.outputs[at].name.clone();
                self.tell(Err(ShotError::Unpictured(name)));
            }
            Message::Copied(result) => self.tell(result.map_err(ShotError::from)),
        }
    }

    fn view(&self, _: &Context) -> Vec<Surface<Message>> {
        if self.told.is_none() || self.pictures.iter().any(Option::is_none) {
            return Vec::new();
        }
        let rects: Vec<(i32, i32, i32, i32)> = self
            .outputs
            .iter()
            .map(|output| (output.x, output.y, output.width, output.height))
            .collect();
        let (left, top, size) = desktop_bounds(&rects);
        let scale = self
            .outputs
            .iter()
            .zip(self.pictures.iter().flatten())
            .filter(|(output, _)| output.width > 0)
            .map(|(output, image)| f64::from(image.size().0) / f64::from(output.width))
            .fold(1.0, f64::max);
        let pieces =
            self.outputs
                .iter()
                .zip(self.pictures.iter().flatten())
                .map(|(output, picture)| {
                    image(picture)
                        .min_size(output.width as f32, output.height as f32)
                        .align(Align::Start, Align::Start)
                        .position(
                            output.x.saturating_sub(left) as f32,
                            output.y.saturating_sub(top) as f32,
                        )
                });
        vec![copy(
            "desktop",
            size,
            scale,
            overlay(pieces).background([0.0, 0.0, 0.0, 1.0]),
            Message::Copied,
        )]
    }
}

fn desktop_bounds(outputs: &[(i32, i32, i32, i32)]) -> (i32, i32, (u32, u32)) {
    let left = outputs.iter().map(|&(x, _, _, _)| x).min().unwrap_or(0);
    let top = outputs.iter().map(|&(_, y, _, _)| y).min().unwrap_or(0);
    let right = outputs
        .iter()
        .map(|&(x, _, width, _)| x.saturating_add(width))
        .max()
        .unwrap_or(0);
    let bottom = outputs
        .iter()
        .map(|&(_, y, _, height)| y.saturating_add(height))
        .max()
        .unwrap_or(0);
    let width = u32::try_from(right.saturating_sub(left))
        .unwrap_or(1)
        .max(1);
    let height = u32::try_from(bottom.saturating_sub(top))
        .unwrap_or(1)
        .max(1);
    (left, top, (width, height))
}

#[cfg(test)]
mod tests;
