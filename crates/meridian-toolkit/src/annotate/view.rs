use meridian_canvas::Color;
use meridian_text::Font;

use super::{Brush, ICON_SIZE, Mark, REDACT_BLOCK, arrow_segments_points, between, contrast_ink};
use crate::{
    Align, Image, Paint, Segment, Trace, View, WidgetLayout, WidgetLook, empty, image_part, label,
    overlay, path,
};

const GREY: Color = [0.5, 0.5, 0.5, 1.0];

/// Underlying image and its placement `[x, y, width, height]` in the same
/// coordinate space as the marks drawn over it.
pub struct Beneath<'a> {
    pub picture: &'a Image,
    pub place: [f32; 4],
}

#[derive(Clone, Copy)]
struct Projection {
    origin: (f32, f32),
    scale: (f32, f32),
    view_size: (f32, f32),
}

impl Projection {
    fn new(origin: (f32, f32), extent: (f32, f32), view_size: (f32, f32)) -> Self {
        Self {
            origin,
            scale: (
                view_size.0 / extent.0.max(1.0),
                view_size.1 / extent.1.max(1.0),
            ),
            view_size,
        }
    }

    fn point(self, (x, y): (f32, f32)) -> (f32, f32) {
        (
            (x - self.origin.0) * self.scale.0,
            (y - self.origin.1) * self.scale.1,
        )
    }

    fn uniform_scale(self) -> f32 {
        self.scale.0.min(self.scale.1)
    }

    fn stroke(self, width: f32, color: Color) -> Trace {
        Trace::Line(width * self.uniform_scale(), Paint::Color(color))
    }
}

impl Mark {
    /// Renders this mark over `beneath` into a view covering `room` starting at
    /// `origin` in mark coordinates (1:1 scale).
    pub fn view<M>(
        &self,
        beneath: Option<&Beneath<'_>>,
        origin: (f32, f32),
        room: (f32, f32),
    ) -> View<M> {
        self.view_scaled(beneath, origin, room, room)
    }

    /// Renders this mark over `beneath`, projecting mark-space rectangle
    /// `(origin, extent)` into a logical view of `view_size`.
    pub fn view_scaled<M>(
        &self,
        beneath: Option<&Beneath<'_>>,
        origin: (f32, f32),
        extent: (f32, f32),
        view_size: (f32, f32),
    ) -> View<M> {
        let proj = Projection::new(origin, extent, view_size);
        match self {
            Self::Line {
                points,
                color,
                width,
            } => line_view(points, *color, *width, proj),
            Self::Arrow {
                from,
                to,
                color,
                width,
            } => arrow_view(*from, *to, *color, *width, proj),
            Self::Box {
                from,
                to,
                color,
                width,
            } => box_view(*from, *to, *color, *width, proj),
            Self::Text {
                at: from,
                text,
                color,
                size,
            } => {
                let (x, y) = proj.point(*from);
                placed(
                    label(text.clone())
                        .font(Font::HEADING.pixel_size((*size * proj.uniform_scale()).max(1.0)))
                        .color(*color),
                    x,
                    y,
                )
            }
            Self::Redact { from, to, block } => blocks(between(*from, *to), *block, beneath, proj),
            Self::Step {
                at: middle,
                number,
                color,
                radius,
            } => step_view(*middle, *number, *color, *radius, proj),
        }
    }
}

fn line_view<M>(points: &[(f32, f32)], color: Color, width: f32, proj: Projection) -> View<M> {
    let mut segments: Vec<Segment> = Vec::with_capacity(points.len() + 1);
    for (index, &point) in points.iter().enumerate() {
        let (x, y) = proj.point(point);
        segments.push(if index == 0 {
            Segment::Move(x, y)
        } else {
            Segment::Line(x, y)
        });
    }
    if let [only] = points {
        let (x, y) = proj.point(*only);
        segments.push(Segment::Line(x, y));
    }
    path(shares(segments, proj.view_size), proj.stroke(width, color)).into()
}

fn arrow_view<M>(
    from: (f32, f32),
    to: (f32, f32),
    color: Color,
    width: f32,
    proj: Projection,
) -> View<M> {
    let mut segments = Vec::with_capacity(6);
    for (start, end) in arrow_segments_points(from, to, width) {
        let (x0, y0) = proj.point(start);
        let (x1, y1) = proj.point(end);
        segments.push(Segment::Move(x0, y0));
        segments.push(Segment::Line(x1, y1));
    }
    path(shares(segments, proj.view_size), proj.stroke(width, color)).into()
}

fn box_view<M>(
    from: (f32, f32),
    to: (f32, f32),
    color: Color,
    width: f32,
    proj: Projection,
) -> View<M> {
    let [x, y, across, down] = between(proj.point(from), proj.point(to));
    let segments = vec![
        Segment::Move(x, y),
        Segment::Line(x + across, y),
        Segment::Line(x + across, y + down),
        Segment::Line(x, y + down),
        Segment::Close,
    ];
    path(shares(segments, proj.view_size), proj.stroke(width, color)).into()
}

fn step_view<M>(
    middle: (f32, f32),
    number: usize,
    color: Color,
    radius: f32,
    proj: Projection,
) -> View<M> {
    let (x, y) = proj.point(middle);
    let scaled_radius = (radius * proj.uniform_scale()).max(1.0);
    placed(
        crate::overlay![
            label(number.to_string())
                .font(Font::HEADING.pixel_size(scaled_radius))
                .color(contrast_ink(color))
                .align(Align::Center, Align::Center)
        ]
        .min_size(scaled_radius * 2.0, scaled_radius * 2.0)
        .radius(scaled_radius)
        .background(color),
        x - scaled_radius,
        y - scaled_radius,
    )
}

/// Positions `view` with its top-left corner at `(x, y)` inside an overlay.
pub fn placed<M>(view: impl Into<View<M>>, x: f32, y: f32) -> View<M> {
    view.into().align(Align::Start, Align::Start).position(x, y)
}

/// Renders a 16 × 16 vector icon for `brush` in `color`.
pub fn brush_icon<M>(brush: Brush, color: Color) -> View<M> {
    let mark = match brush {
        Brush::Pen => Mark::Line {
            points: vec![(2.0, 13.0), (6.0, 6.0), (10.0, 10.0), (14.0, 3.0)],
            color,
            width: 1.5,
        },
        Brush::Highlighter => Mark::Line {
            points: vec![(3.0, 8.0), (13.0, 8.0)],
            color: [color[0], color[1], color[2], color[3] * 0.6],
            width: 6.0,
        },
        Brush::Arrow => Mark::Arrow {
            from: (3.0, 13.0),
            to: (13.0, 3.0),
            color,
            width: 1.5,
        },
        Brush::Box => Mark::Box {
            from: (2.5, 3.5),
            to: (13.5, 12.5),
            color,
            width: 1.5,
        },
        Brush::Text => {
            return crate::overlay![
                label("A")
                    .font(Font::HEADING.pixel_size(14.0))
                    .color(color)
                    .align(Align::Center, Align::Center)
            ]
            .min_size(ICON_SIZE, ICON_SIZE)
            .into();
        }
        Brush::Redact => {
            return overlay(
                [
                    (2.0, 2.0, 1.0),
                    (8.0, 2.0, 0.45),
                    (2.0, 8.0, 0.45),
                    (8.0, 8.0, 1.0),
                ]
                .map(|(x, y, shade)| {
                    placed(
                        empty().min_size(6.0, 6.0).background([
                            color[0],
                            color[1],
                            color[2],
                            color[3] * shade,
                        ]),
                        x,
                        y,
                    )
                }),
            )
            .min_size(ICON_SIZE, ICON_SIZE)
            .into();
        }
        Brush::Step => Mark::Step {
            at: (8.0, 8.0),
            number: 1,
            color,
            radius: 7.5,
        },
    };
    crate::overlay![mark.view(None, (0.0, 0.0), (ICON_SIZE, ICON_SIZE))]
        .min_size(ICON_SIZE, ICON_SIZE)
        .into()
}

/// Renders a 16 × 16 vector icon for the crop tool in `color`.
pub fn crop_icon<M>(color: Color) -> View<M> {
    let segments = shares(
        vec![
            Segment::Move(4.5, 1.5),
            Segment::Line(4.5, 11.5),
            Segment::Line(14.5, 11.5),
            Segment::Move(1.5, 4.5),
            Segment::Line(11.5, 4.5),
            Segment::Line(11.5, 14.5),
        ],
        (ICON_SIZE, ICON_SIZE),
    );
    crate::overlay![path(segments, Trace::Line(1.5, Paint::Color(color)))]
        .min_size(ICON_SIZE, ICON_SIZE)
        .into()
}

fn shares(segments: Vec<Segment>, (width, height): (f32, f32)) -> Vec<Segment> {
    let (width, height) = (width.max(1.0), height.max(1.0));
    segments
        .into_iter()
        .map(|segment| match segment {
            Segment::Move(x, y) => Segment::Move(x / width, y / height),
            Segment::Line(x, y) => Segment::Line(x / width, y / height),
            Segment::Quad(cx, cy, x, y) => {
                Segment::Quad(cx / width, cy / height, x / width, y / height)
            }
            Segment::Cubic(c1x, c1y, c2x, c2y, x, y) => Segment::Cubic(
                c1x / width,
                c1y / height,
                c2x / width,
                c2y / height,
                x / width,
                y / height,
            ),
            other => other,
        })
        .collect()
}

fn blocks<M>(
    area: [f32; 4],
    block: u8,
    beneath: Option<&Beneath<'_>>,
    proj: Projection,
) -> View<M> {
    let [x, y, width, height] = area;
    let (sx, sy) = proj.scale;
    let Some(beneath) = beneath else {
        let (px, py) = proj.point((x, y));
        return placed(
            empty().min_size(width * sx, height * sy).background(GREY),
            px,
            py,
        );
    };
    let [left, top, across, down] = beneath.place;
    let (right, bottom) = ((x + width).min(left + across), (y + height).min(top + down));
    let (x, y) = (x.max(left), y.max(top));
    if right <= x || bottom <= y {
        return empty();
    }
    let (pixels_across, _) = beneath.picture.size();
    let image_scale = pixels_across as f32 / across.max(1.0);
    let part = (
        (x - left) * image_scale,
        (y - top) * image_scale,
        (right - x) * image_scale,
        (bottom - y) * image_scale,
    );
    let block_px = (f32::from(block.max(1)) * proj.uniform_scale())
        .round()
        .clamp(1.0, 255.0) as u8;
    let effective_block = if (sx - 1.0).abs() <= f32::EPSILON && block == REDACT_BLOCK {
        REDACT_BLOCK
    } else {
        block_px
    };
    let (px, py) = proj.point((x, y));
    placed(
        image_part(beneath.picture, part, effective_block)
            .min_size((right - x) * sx, (bottom - y) * sy),
        px,
        py,
    )
}
