use std::{ops::Range, path::PathBuf, rc::Rc};

use meridian_text::Font;

use super::{FrameFit, Kind, Paint, View};
use crate::{
    entry::Secret,
    image::{FrameSink, Image},
};

/// Inline style override for a byte range of a [`crate::Label`].
#[derive(Debug, Clone, PartialEq)]
#[must_use]
#[non_exhaustive]
pub struct TextSpan {
    pub range: Range<usize>,
    pub color: Option<Paint>,
    pub weight: Option<meridian_text::Weight>,
    pub italic: bool,
    pub underline: bool,
    pub monospace: bool,
}

impl TextSpan {
    /// Creates an unstyled span covering UTF-8 byte `range`.
    pub const fn new(range: Range<usize>) -> Self {
        Self {
            range,
            color: None,
            weight: None,
            italic: false,
            underline: false,
            monospace: false,
        }
    }

    /// Sets the text color for this span.
    pub fn color(mut self, paint: impl Into<Paint>) -> Self {
        self.color = Some(paint.into());
        self
    }

    /// Sets the font weight for this span.
    pub const fn weight(mut self, weight: meridian_text::Weight) -> Self {
        self.weight = Some(weight);
        self
    }

    /// Sets [`meridian_text::Weight::BOLD`] on this span.
    pub const fn bold(self) -> Self {
        self.weight(meridian_text::Weight::BOLD)
    }

    /// Renders this span in italics.
    pub const fn italic(mut self) -> Self {
        self.italic = true;
        self
    }

    /// Draws an underline under this span.
    pub const fn underline(mut self) -> Self {
        self.underline = true;
        self
    }

    /// Renders this span in the monospace font family.
    pub const fn monospace(mut self) -> Self {
        self.monospace = true;
        self
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Label {
    pub(crate) text: String,
    pub(crate) font: Font,
    pub(crate) color: Option<Paint>,
    pub(crate) ellipsize: bool,
    pub(crate) in_middle: bool,
    pub(crate) wrap: bool,
    pub(crate) centred: bool,
    pub(crate) lines: Option<usize>,
    pub(crate) whole_words: bool,
    pub(crate) fitting: Option<f32>,
    pub(crate) widest: Option<f32>,
    pub(crate) links: Vec<Range<usize>>,
    pub(crate) spans: Vec<TextSpan>,
    pub(crate) selectable: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Icon {
    pub(crate) names: Vec<String>,
    pub(crate) size: f32,
    pub(crate) color: Option<Paint>,
}

/// A segment of a vector path. Coordinates are normalized shares of the
/// view's width and height (`0.0..=1.0`) for [`crate::path`], or logical
/// pixels for [`crate::pixel_path`].
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum Segment {
    Move(f32, f32),
    Line(f32, f32),
    /// Quadratic Bezier curve through control point `(cx, cy)` to `(x, y)`.
    Quad(f32, f32, f32, f32),
    /// Cubic Bezier curve through control points `(c1x, c1y)` and `(c2x, c2y)` to `(x, y)`.
    Cubic(f32, f32, f32, f32, f32, f32),
    Close,
}

/// How a path is drawn: filled, or along it, as a line this wide with
/// round ends and joins (customizable via [`crate::Path`] builders).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Trace {
    Fill(Paint),
    Line(f32, Paint),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Path {
    pub(crate) segments: Vec<Segment>,
    pub(crate) trace: Trace,
    pub(crate) pixels: bool,
    pub(crate) fill_rule: meridian_canvas::FillRule,
    pub(crate) cap: meridian_canvas::Cap,
    pub(crate) join: meridian_canvas::Join,
    pub(crate) miter_limit: f32,
    pub(crate) dashes: Vec<f32>,
    pub(crate) dash_offset: f32,
}

#[derive(Debug, Clone)]
pub(crate) enum Pictured {
    File {
        path: PathBuf,
        fitted: bool,
        measured: Option<(u32, u32)>,
    },
    /// Off-thread bounded-concurrency thumbnail scaled within `max_side`.
    Thumbnail { path: PathBuf, max_side: u32 },
    Bytes {
        bytes: std::sync::Arc<[u8]>,
        fitted: bool,
        intrinsic: Option<(u32, u32)>,
    },
    Held {
        image: Image,
        part: Option<(f32, f32, f32, f32)>,
        blocks: u8,
        fitted: bool,
        tinted: bool,
    },
    Live {
        sink: FrameSink,
        fit: FrameFit,
        transform: meridian_canvas::Transform,
        measured: Option<(u32, u32)>,
    },
}

impl Pictured {
    // Applies `first` (buffer orientation) before `then` (view display transform).
    pub(crate) const fn compose_transform(
        first: meridian_canvas::Transform,
        then: meridian_canvas::Transform,
    ) -> meridian_canvas::Transform {
        use meridian_canvas::Transform;

        let first_wire = first.wire();
        let then_wire = then.wire();
        let first_flipped = first_wire >= 4;
        let then_flipped = then_wire >= 4;
        let first_rot = first_wire & 3;
        let then_rot = then_wire & 3;
        let rot = if first_flipped {
            (first_rot + 4 - then_rot) & 3
        } else {
            (first_rot + then_rot) & 3
        };
        match (first_flipped ^ then_flipped, rot) {
            (false, 0) => Transform::Normal,
            (false, 1) => Transform::_90,
            (false, 2) => Transform::_180,
            (false, 3) => Transform::_270,
            (true, 0) => Transform::Flipped,
            (true, 1) => Transform::Flipped90,
            (true, 2) => Transform::Flipped180,
            _ => Transform::Flipped270,
        }
    }

    pub(crate) const fn oriented_size(
        size: Option<(u32, u32)>,
        transform: meridian_canvas::Transform,
    ) -> Option<(u32, u32)> {
        match size {
            Some((w, h)) if transform.swaps_axes() => Some((h, w)),
            other => other,
        }
    }

    pub(crate) fn intrinsic_size(&self) -> Option<(u32, u32)> {
        match self {
            Self::Bytes { intrinsic, .. } => *intrinsic,
            Self::Held { image, part, .. } => Some(part.map_or_else(
                || image.size(),
                |(_, _, w, h)| (w.max(0.0).round() as u32, h.max(0.0).round() as u32),
            )),
            Self::Live {
                sink, transform, ..
            } => Self::oriented_size(
                sink.size(),
                Self::compose_transform(sink.transform(), *transform),
            ),
            Self::File { measured, .. } => *measured,
            Self::Thumbnail { .. } => None,
        }
    }
}

impl PartialEq for Pictured {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::File {
                    path: a,
                    fitted: fa,
                    ..
                },
                Self::File {
                    path: b,
                    fitted: fb,
                    ..
                },
            ) => a == b && fa == fb,
            (
                Self::Thumbnail {
                    path: a,
                    max_side: sa,
                },
                Self::Thumbnail {
                    path: b,
                    max_side: sb,
                },
            ) => a == b && sa == sb,
            (
                Self::Bytes {
                    bytes: a,
                    fitted: fa,
                    ..
                },
                Self::Bytes {
                    bytes: b,
                    fitted: fb,
                    ..
                },
            ) => fa == fb && (std::sync::Arc::ptr_eq(a, b) || a == b),
            (
                Self::Held {
                    image: a,
                    part: pa,
                    blocks: ba,
                    fitted: fa,
                    tinted: ta,
                },
                Self::Held {
                    image: b,
                    part: pb,
                    blocks: bb,
                    fitted: fb,
                    tinted: tb,
                },
            ) => a == b && pa == pb && ba == bb && fa == fb && ta == tb,
            (
                Self::Live {
                    sink: a,
                    fit: fa,
                    transform: ta,
                    ..
                },
                Self::Live {
                    sink: b,
                    fit: fb,
                    transform: tb,
                    ..
                },
            ) => a == b && fa == fb && ta == tb,
            _ => false,
        }
    }
}

pub(crate) struct Entry {
    pub(crate) text: Secret,
    pub(crate) secret: bool,
    pub(crate) revealed: bool,
    pub(crate) owned_reveal: bool,
    pub(crate) read_only: bool,
    pub(crate) natural_width: bool,
    pub(crate) placeholder: String,
    pub(crate) digits: bool,
    pub(crate) font: Font,
    pub(crate) color: Option<Paint>,
    pub(crate) centred: bool,
    pub(crate) lines: bool,
    pub(crate) submit_on_enter: bool,
    pub(crate) kept: bool,
    pub(crate) completion: String,
    pub(crate) focus_selects: Option<Range<usize>>,
    pub(crate) line_numbers: bool,
    pub(crate) highlights: Vec<Range<usize>>,
    pub(crate) active_highlight: Option<usize>,
    pub(crate) spans: Vec<TextSpan>,
}

impl<M> View<M> {
    pub(crate) fn revealed(mut self, revealed: bool) -> Self {
        if let Kind::Entry(entry) = &mut self.kind {
            entry.revealed = revealed;
        }
        self
    }

    pub(crate) fn multiline(mut self) -> Self {
        if let Kind::Entry(entry) = &mut self.kind {
            entry.lines = true;
        }
        self
    }

    pub(crate) fn submit_on_enter(mut self) -> Self {
        if let Kind::Entry(entry) = &mut self.kind {
            entry.submit_on_enter = true;
        }
        self
    }

    pub(crate) fn read_only(mut self) -> Self {
        if let Kind::Entry(entry) = &mut self.kind {
            entry.read_only = true;
        }
        self
    }

    pub(crate) fn line_numbers(mut self) -> Self {
        if let Kind::Entry(entry) = &mut self.kind {
            entry.line_numbers = true;
        }
        self
    }

    pub(crate) fn highlights(mut self, ranges: Vec<Range<usize>>, active: Option<usize>) -> Self {
        if let Kind::Entry(entry) = &mut self.kind {
            entry.highlights = ranges;
            entry.active_highlight = active;
        }
        self
    }

    pub(crate) fn spans(mut self, spans: Vec<TextSpan>) -> Self {
        match &mut self.kind {
            Kind::Label(label) => label.spans = spans,
            Kind::Entry(entry) => entry.spans = spans,
            _ => {}
        }
        self
    }

    /// A text field asking for digits, which input methods are told, so
    /// that on-screen keys show a number pad.
    pub(crate) fn digits(mut self) -> Self {
        if let Kind::Entry(entry) = &mut self.kind {
            entry.digits = true;
        }
        self
    }

    pub(crate) fn placeholder(mut self, text: impl Into<String>) -> Self {
        if let Kind::Entry(entry) = &mut self.kind {
            entry.placeholder = text.into();
        }
        self
    }

    pub(crate) fn completion(mut self, suffix: impl Into<String>) -> Self {
        if let Kind::Entry(entry) = &mut self.kind {
            entry.completion = suffix.into();
        }
        self
    }

    pub(crate) fn focus_selects(mut self, range: Range<usize>) -> Self {
        if let Kind::Entry(entry) = &mut self.kind {
            entry.focus_selects = Some(range);
        }
        self
    }

    pub(crate) fn font(mut self, font: Font) -> Self {
        match &mut self.kind {
            Kind::Label(label) => label.font = font,
            Kind::Entry(entry) => entry.font = font,
            _ => {}
        }
        self
    }

    pub(crate) fn links(
        mut self,
        ranges: Vec<Range<usize>>,
        pressed: impl Fn(usize) -> M + 'static,
    ) -> Self {
        if let Kind::Label(label) = &mut self.kind {
            label.links = ranges;
            self.handlers_mut().link = Some(Rc::new(pressed));
        }
        self
    }

    pub(crate) fn color(mut self, paint: impl Into<Paint>) -> Self {
        let paint = Some(paint.into());
        match &mut self.kind {
            Kind::Label(label) => label.color = paint,
            Kind::Icon(icon) => icon.color = paint,
            Kind::Entry(entry) => entry.color = paint,
            _ => {}
        }
        self
    }

    /// A label cut short with an ellipsis when it has less room than it
    /// needs, so that it can be given less.
    pub(crate) fn ellipsize(mut self) -> Self {
        if let Kind::Label(label) = &mut self.kind {
            label.ellipsize = true;
        }
        self
    }

    pub(crate) fn ellipsize_in_middle(mut self) -> Self {
        if let Kind::Label(label) = &mut self.kind {
            label.ellipsize = true;
            label.in_middle = true;
        }
        self
    }

    pub(crate) fn wrap(mut self) -> Self {
        match &mut self.kind {
            Kind::Label(label) => label.wrap = true,
            Kind::Entry(entry) => entry.lines = true,
            _ => {}
        }
        self
    }

    pub(crate) fn centred(mut self) -> Self {
        match &mut self.kind {
            Kind::Label(label) => {
                label.wrap = true;
                label.centred = true;
            }
            Kind::Entry(entry) => entry.centred = true,
            _ => {}
        }
        self
    }

    pub(crate) fn fitting(mut self, largest: f32) -> Self {
        if let Kind::Label(label) = &mut self.kind {
            label.fitting = Some(largest);
        }
        self
    }

    pub(crate) fn at_most(mut self, width: f32) -> Self {
        if let Kind::Label(label) = &mut self.kind {
            label.widest = Some(width);
        }
        self
    }

    pub(crate) fn whole_words(mut self) -> Self {
        if let Kind::Label(label) = &mut self.kind {
            label.wrap = true;
            label.whole_words = true;
        }
        self
    }

    pub(crate) fn lines(mut self, most: usize) -> Self {
        if let Kind::Label(label) = &mut self.kind {
            label.wrap = true;
            label.lines = Some(most.max(1));
        }
        self
    }
}
