use meridian_canvas::{Image, ImageId, NodeData, Rect, Transform};

use super::super::{Drawing, look::covered};
use crate::{
    tree::Place,
    view::{self, Look, Pictured},
};

struct PictureFrame {
    image: ImageId,
    source: Rect,
    rect: Rect,
    blocks: u8,
    transform: Transform,
    tinted: bool,
}

fn fitted_source(size: (u32, u32), place: Place) -> (Rect, Rect) {
    let source = Rect {
        x: 0.0,
        y: 0.0,
        width: size.0 as f32,
        height: size.1 as f32,
    };
    (source, fitted(source, place))
}

fn framed_picture(
    image: ImageId,
    size: (u32, u32),
    fit_whole: bool,
    place: Place,
    whole: Rect,
) -> Option<PictureFrame> {
    if size.0 == 0 || size.1 == 0 {
        return None;
    }
    let (source, rect) = if fit_whole {
        fitted_source(size, place)
    } else {
        (covered(size, place), whole)
    };
    Some(PictureFrame {
        image,
        source,
        rect,
        blocks: 0,
        transform: Transform::Normal,
        tinted: false,
    })
}

fn held_picture(
    image: &crate::image::Image,
    part: Option<(f32, f32, f32, f32)>,
    blocks: u8,
    fit_whole: bool,
    tinted: bool,
    place: Place,
    whole: Rect,
) -> Option<PictureFrame> {
    let size = image.size();
    if fit_whole && part.is_none() {
        return (size.0 > 0 && size.1 > 0).then(|| {
            let (source, rect) = fitted_source(size, place);
            PictureFrame {
                image: image.id(),
                source,
                rect,
                blocks,
                transform: Transform::Normal,
                tinted,
            }
        });
    }
    Some(PictureFrame {
        image: image.id(),
        source: part.map_or_else(
            || covered(size, place),
            |(x, y, width, height)| Rect {
                x,
                y,
                width,
                height,
            },
        ),
        rect: whole,
        blocks,
        transform: Transform::Normal,
        tinted,
    })
}

impl Drawing<'_> {
    pub(super) fn picture(
        &mut self,
        pictured: &Pictured,
        look: &Look,
        place: Place,
    ) -> Vec<NodeData> {
        if place.width <= 0.0 || place.height <= 0.0 {
            return Vec::new();
        }
        let whole = Rect {
            x: 0.0,
            y: 0.0,
            width: place.width,
            height: place.height,
        };
        let room = (place.width * self.scale, place.height * self.scale);
        self.resolve_picture(pictured, place, whole, room)
            .map(|frame| {
                NodeData::Image(Image {
                    rect: frame.rect,
                    image: frame.image,
                    source: Some(frame.source),
                    radii: look.drawn_radii(frame.rect.width, frame.rect.height),
                    blocks: frame.blocks,
                    transform: frame.transform,
                    tint: frame.tinted.then_some(self.foreground),
                })
            })
            .into_iter()
            .collect()
    }

    fn resolve_picture(
        &mut self,
        pictured: &Pictured,
        place: Place,
        whole: Rect,
        room: (f32, f32),
    ) -> Option<PictureFrame> {
        match pictured {
            Pictured::File { path, fitted, .. } => self
                .pictures
                .picture(path, room, !*fitted)
                .and_then(|(image, size)| framed_picture(image, size, *fitted, place, whole)),
            Pictured::Thumbnail { path, max_side } => self
                .pictures
                .thumbnail(path, *max_side)
                .and_then(|(image, size)| framed_picture(image, size, false, place, whole)),
            Pictured::Bytes { bytes, fitted, .. } => self
                .pictures
                .picture_bytes(bytes, room, !*fitted)
                .and_then(|(image, size)| framed_picture(image, size, *fitted, place, whole)),
            Pictured::Live {
                sink,
                fit,
                transform,
                ..
            } => {
                if let Some(surface) = &self.surface {
                    sink.attach_surface(surface);
                }
                let transform = Pictured::compose_transform(sink.transform(), *transform);
                sink.current()
                    .filter(|&(_, (w, h))| w > 0 && h > 0)
                    .map(|(image, size)| {
                        let (source, rect) =
                            live_placement(size, place, room, self.scale, *fit, transform);
                        PictureFrame {
                            image,
                            source,
                            rect,
                            blocks: 0,
                            transform,
                            tinted: false,
                        }
                    })
            }
            Pictured::Held {
                image,
                part,
                blocks,
                fitted: fit_whole,
                tinted,
            } => held_picture(image, *part, *blocks, *fit_whole, *tinted, place, whole),
        }
    }
}

pub(super) fn live_placement(
    size: (u32, u32),
    place: Place,
    room: (f32, f32),
    scale: f32,
    fit: view::FrameFit,
    transform: Transform,
) -> (Rect, Rect) {
    let whole = Rect {
        x: 0.0,
        y: 0.0,
        width: place.width,
        height: place.height,
    };
    let (disp_w, disp_h) = if transform.swaps_axes() {
        (size.1 as f32, size.0 as f32)
    } else {
        (size.0 as f32, size.1 as f32)
    };
    match fit {
        view::FrameFit::Cover => {
            let target = if transform.swaps_axes() {
                Place {
                    width: place.height,
                    height: place.width,
                    ..place
                }
            } else {
                place
            };
            (covered(size, target), whole)
        }
        view::FrameFit::Contain => {
            let source = Rect {
                x: 0.0,
                y: 0.0,
                width: size.0 as f32,
                height: size.1 as f32,
            };
            let displayed = Rect {
                x: 0.0,
                y: 0.0,
                width: disp_w,
                height: disp_h,
            };
            (source, fitted(displayed, place))
        }
        view::FrameFit::Exact => {
            let dst_w = room.0.min(disp_w).max(0.0);
            let dst_h = room.1.min(disp_h).max(0.0);
            let (src_w, src_h) = if transform.swaps_axes() {
                (dst_h, dst_w)
            } else {
                (dst_w, dst_h)
            };
            (
                Rect {
                    x: 0.0,
                    y: 0.0,
                    width: src_w,
                    height: src_h,
                },
                Rect {
                    x: 0.0,
                    y: 0.0,
                    width: dst_w / scale,
                    height: dst_h / scale,
                },
            )
        }
    }
}

fn fitted(source: Rect, place: Place) -> Rect {
    let scale = (place.width / source.width).min(place.height / source.height);
    let (width, height) = (
        (source.width * scale).round(),
        (source.height * scale).round(),
    );
    Rect {
        x: ((place.width - width) / 2.0).round(),
        y: ((place.height - height) / 2.0).round(),
        width,
        height,
    }
}
