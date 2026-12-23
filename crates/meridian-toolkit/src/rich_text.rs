//! Selectable mixed-style rich text widget with inline baseline-aligned vector
//! boxes, clickable links with hover feedback, and search match highlights.

mod layout;
mod node;
mod paint;
#[cfg(test)]
mod tests;

use std::{fmt, ops::Range, rc::Rc};

use meridian_canvas::{
    Border, Color, FillRule, NodeData, Paint as CanvasPaint, Path as CanvasPath, PathElement, Rect,
    Rectangle, Stroke,
};
use meridian_style::Style;
use meridian_text::Font;

pub(crate) use node::RichTextNode;
pub(crate) use paint::paint_rich_text;

use crate::{
    IntoView, SearchOptions, Widget, WidgetLayout, WidgetLook,
    code_editor::find_literal_ranges,
    view::{Align, Insets, Kind, Paint, View, empty},
};

const CALLOUT_BAR_WIDTH: f32 = 4.0;
const CALLOUT_RADIUS: f32 = 12.0;
const CALLOUT_TINT_ALPHA: f32 = 0.05;

/// Inline styling attributes for a [`RichRun`] text segment.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RichStyle {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    /// Monospace font with a subtle rounded chip fill behind the text.
    pub code: bool,
    pub color: Option<Color>,
    pub background: Option<Color>,
    pub font_family: Option<String>,
    /// Override font size in logical pixels (scaled by session text scale).
    pub font_size: Option<f32>,
    pub link: Option<String>,
}

/// Drawing surface passed to an inline box paint callback inside [`RichText`].
///
/// Emitted geometry uses [`RichText`]-local logical pixel coordinates; `rect()`
/// gives the laid-out box bounds and `baseline()` gives the text baseline's y
/// coordinate.
pub struct RichDrawContext<'a> {
    pub(super) nodes: &'a mut Vec<NodeData>,
    pub(super) foreground: Color,
    pub(super) scale: f32,
    pub(super) baseline: f32,
    pub(super) rect: Rect,
}

impl RichDrawContext<'_> {
    /// Resolved foreground ink color of the surrounding text (or link accent).
    #[must_use]
    pub const fn foreground(&self) -> Color {
        self.foreground
    }

    /// Surface display scale factor.
    #[must_use]
    pub const fn scale(&self) -> f32 {
        self.scale
    }

    /// Laid-out bounds of the inline box in widget-local logical pixels.
    #[must_use]
    pub const fn rect(&self) -> Rect {
        self.rect
    }

    /// Text baseline y coordinate in widget-local logical pixels (`rect.y + ascent`).
    #[must_use]
    pub const fn baseline(&self) -> f32 {
        self.baseline
    }

    /// Emits a solid axis-aligned rectangle.
    pub fn fill_rect(&mut self, rect: Rect, color: Color) {
        self.fill_rounded_rect(rect, 0.0, color);
    }

    /// Emits a filled rounded rectangle.
    pub fn fill_rounded_rect(&mut self, rect: Rect, radius: f32, color: Color) {
        self.nodes.push(NodeData::Rectangle(Rectangle {
            rect,
            radii: [radius; 4],
            color,
            bottom: None,
            border: None,
        }));
    }

    /// Emits an outlined rounded rectangle.
    pub fn stroke_rect(&mut self, rect: Rect, radius: f32, width: f32, color: Color) {
        self.nodes.push(NodeData::Rectangle(Rectangle {
            rect,
            radii: [radius; 4],
            color: [0.0; 4],
            bottom: None,
            border: Some(Border { width, color }),
        }));
    }

    /// Emits a filled vector path.
    pub fn fill_path(&mut self, elements: Vec<PathElement>, rule: FillRule, color: Color) {
        self.nodes.push(NodeData::Path(CanvasPath {
            elements,
            paint: CanvasPaint::Fill { rule, color },
        }));
    }

    /// Emits a stroked vector path.
    pub fn stroke_path(&mut self, elements: Vec<PathElement>, stroke: Stroke) {
        self.nodes.push(NodeData::Path(CanvasPath {
            elements,
            paint: CanvasPaint::Stroke(stroke),
        }));
    }

    /// Emits an arbitrary canvas [`NodeData`] primitive.
    pub fn push_node(&mut self, node: NodeData) {
        self.nodes.push(node);
    }
}

/// Callback that paints a baseline-aligned inline box inside [`RichText`].
pub type RichPaintFn = Rc<dyn Fn(&mut RichDrawContext<'_>, Rect)>;

/// One segment inside a [`RichRun`]: styled text or a baseline-aligned inline
/// vector/drawn box.
#[derive(Clone)]
pub enum RichSegment {
    Text {
        text: String,
        style: RichStyle,
    },
    InlineBox {
        width: f32,
        ascent: f32,
        descent: f32,
        alt_text: String,
        link: Option<String>,
        paint: RichPaintFn,
    },
}

impl fmt::Debug for RichSegment {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text { text, style } => formatter
                .debug_struct("Text")
                .field("text", text)
                .field("style", style)
                .finish(),
            Self::InlineBox {
                width,
                ascent,
                descent,
                alt_text,
                link,
                ..
            } => formatter
                .debug_struct("InlineBox")
                .field("width", width)
                .field("ascent", ascent)
                .field("descent", descent)
                .field("alt_text", alt_text)
                .field("link", link)
                .finish_non_exhaustive(),
        }
    }
}

impl RichSegment {
    /// Whether `self` and `other` have identical text, styling, links, and
    /// inline box geometry, ignoring inline box paint closure identity.
    #[must_use]
    pub fn layout_eq(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Text {
                    text: lt,
                    style: ls,
                },
                Self::Text {
                    text: rt,
                    style: rs,
                },
            ) => lt == rt && ls == rs,
            (
                Self::InlineBox {
                    width: lw,
                    ascent: la,
                    descent: ld,
                    alt_text: lalt,
                    link: llink,
                    ..
                },
                Self::InlineBox {
                    width: rw,
                    ascent: ra,
                    descent: rd,
                    alt_text: ralt,
                    link: rlink,
                    ..
                },
            ) => {
                lw.to_bits() == rw.to_bits()
                    && la.to_bits() == ra.to_bits()
                    && ld.to_bits() == rd.to_bits()
                    && lalt == ralt
                    && llink == rlink
            }
            _ => false,
        }
    }
}

impl PartialEq for RichSegment {
    fn eq(&self, other: &Self) -> bool {
        self.layout_eq(other)
            && match (self, other) {
                (Self::InlineBox { paint: lp, .. }, Self::InlineBox { paint: rp, .. }) => {
                    Rc::ptr_eq(lp, rp)
                }
                _ => true,
            }
    }
}

/// One styled text run or baseline-aligned inline box inside [`RichText`].
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct RichRun {
    segment: RichSegment,
}

impl RichRun {
    /// Creates an unstyled text run.
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            segment: RichSegment::Text {
                text: text.into(),
                style: RichStyle::default(),
            },
        }
    }

    /// Creates a baseline-aligned inline drawn box that flows and wraps with
    /// surrounding text.
    ///
    /// `ascent` is the height above the text baseline and `descent` is the
    /// depth below it; `alt_text` is included in plain-text flattening, search
    /// matching, selection copying, and assistive descriptions.
    pub fn inline_box(
        width: f32,
        ascent: f32,
        descent: f32,
        alt_text: impl Into<String>,
        paint: impl Fn(&mut RichDrawContext<'_>, Rect) + 'static,
    ) -> Self {
        Self {
            segment: RichSegment::InlineBox {
                width,
                ascent,
                descent,
                alt_text: alt_text.into(),
                link: None,
                paint: Rc::new(paint),
            },
        }
    }

    /// Creates a run from a [`RichSegment`].
    pub const fn from_segment(segment: RichSegment) -> Self {
        Self { segment }
    }

    /// Returns the underlying [`RichSegment`].
    #[must_use]
    pub const fn segment(&self) -> &RichSegment {
        &self.segment
    }

    /// Returns the plain text contributed by this run (`text` or `alt_text`).
    #[must_use]
    pub fn text_content(&self) -> &str {
        match &self.segment {
            RichSegment::Text { text, .. } => text,
            RichSegment::InlineBox { alt_text, .. } => alt_text,
        }
    }

    /// Applies bold font weight to a text run.
    pub fn bold(mut self) -> Self {
        if let RichSegment::Text { style, .. } = &mut self.segment {
            style.bold = true;
        }
        self
    }

    /// Applies italic slant to a text run.
    pub fn italic(mut self) -> Self {
        if let RichSegment::Text { style, .. } = &mut self.segment {
            style.italic = true;
        }
        self
    }

    /// Draws an underline beneath a text run.
    pub fn underline(mut self) -> Self {
        if let RichSegment::Text { style, .. } = &mut self.segment {
            style.underline = true;
        }
        self
    }

    /// Draws a strikethrough line across a text run.
    pub fn strikethrough(mut self) -> Self {
        if let RichSegment::Text { style, .. } = &mut self.segment {
            style.strikethrough = true;
        }
        self
    }

    /// Renders a text run in monospace with a subtle rounded chip fill.
    pub fn code(mut self) -> Self {
        if let RichSegment::Text { style, .. } = &mut self.segment {
            style.code = true;
        }
        self
    }

    /// Overrides the text color of a text run.
    pub fn color(mut self, color: Color) -> Self {
        if let RichSegment::Text { style, .. } = &mut self.segment {
            style.color = Some(color);
        }
        self
    }

    /// Sets an explicit background fill behind a text run.
    pub fn background(mut self, color: Color) -> Self {
        if let RichSegment::Text { style, .. } = &mut self.segment {
            style.background = Some(color);
        }
        self
    }

    /// Overrides the font size in logical pixels (scaled by session text scale).
    pub fn size(mut self, pixels: f32) -> Self {
        if let RichSegment::Text { style, .. } = &mut self.segment {
            style.font_size = Some(pixels);
        }
        self
    }

    /// Overrides the font family name (or comma-separated stack) for a text run.
    pub fn font_family(mut self, family: impl Into<String>) -> Self {
        if let RichSegment::Text { style, .. } = &mut self.segment {
            style.font_family = Some(family.into());
        }
        self
    }

    /// Attaches a clickable link target `href` to a text run or inline box.
    pub fn link(mut self, href: impl Into<String>) -> Self {
        let href = Some(href.into());
        match &mut self.segment {
            RichSegment::Text { style, .. } => style.link = href,
            RichSegment::InlineBox { link, .. } => *link = href,
        }
        self
    }

    /// Replaces the [`RichStyle`] of a text run.
    pub fn style(mut self, next: RichStyle) -> Self {
        if let RichSegment::Text { style, .. } = &mut self.segment {
            *style = next;
        }
        self
    }
}

/// Fluent builder for assembling [`RichRun`] sequences into a [`RichText`].
#[derive(Debug, Clone, Default)]
#[must_use]
pub struct RichTextBuilder {
    runs: Vec<RichRun>,
}

impl RichTextBuilder {
    /// Creates an empty builder.
    pub const fn new() -> Self {
        Self { runs: Vec::new() }
    }

    /// Appends a [`RichRun`].
    pub fn push(mut self, run: RichRun) -> Self {
        self.runs.push(run);
        self
    }

    /// Appends an unstyled text run.
    pub fn text(self, text: impl Into<String>) -> Self {
        self.push(RichRun::text(text))
    }

    /// Appends a text run with `style`.
    pub fn styled(self, text: impl Into<String>, style: RichStyle) -> Self {
        self.push(RichRun::text(text).style(style))
    }

    /// Appends a baseline-aligned inline box.
    pub fn inline_box(
        self,
        width: f32,
        ascent: f32,
        descent: f32,
        alt_text: impl Into<String>,
        paint: impl Fn(&mut RichDrawContext<'_>, Rect) + 'static,
    ) -> Self {
        self.push(RichRun::inline_box(width, ascent, descent, alt_text, paint))
    }

    /// Appends multiple [`RichRun`] items.
    pub fn extend(mut self, runs: impl IntoIterator<Item = RichRun>) -> Self {
        self.runs.extend(runs);
        self
    }

    /// Consumes the builder and returns the accumulated runs.
    #[must_use]
    pub fn into_runs(self) -> Vec<RichRun> {
        self.runs
    }

    /// Consumes the builder and creates a [`RichText`] widget.
    #[track_caller]
    pub fn build<M>(self) -> RichText<M> {
        rich_text(self.runs)
    }
}

/// Flattens `runs` into plain UTF-8 text, substituting each inline box's
/// `alt_text` in order.
#[must_use]
pub fn plain_text(runs: &[RichRun]) -> String {
    let cap = runs.iter().map(|run| run.text_content().len()).sum();
    let mut out = String::with_capacity(cap);
    for run in runs {
        out.push_str(run.text_content());
    }
    out
}

/// Finds all non-overlapping UTF-8 byte ranges in [`plain_text`] output for
/// `runs` matching `query`.
#[must_use]
pub fn find_matches(runs: &[RichRun], query: &str, case_sensitive: bool) -> Vec<Range<usize>> {
    let text = plain_text(runs);
    find_literal_ranges(
        &text,
        query,
        SearchOptions::new().case_sensitive(case_sensitive),
    )
}

/// Rounded tinted quote or callout block with an optional 4 px left accent bar.
///
/// Pass `None` for a plain tinted blockquote container, or `Some(paint)` for
/// a callout tinted with an accent bar clipped cleanly to the rounded edge.
#[track_caller]
pub fn callout_box<M>(accent: Option<Paint>, content: impl IntoView<M>) -> View<M> {
    let body = crate::col![content]
        .padding(Insets::xy(14, 10))
        .align(Align::Fill, Align::Start)
        .expand_width();
    let container: View<M> = match accent {
        Some(bar_paint) => crate::row![
            empty()
                .min_size(CALLOUT_BAR_WIDTH, 0.0)
                .align(Align::Start, Align::Fill)
                .background(bar_paint),
            body,
        ]
        .into(),
        None => body.into(),
    };
    container
        .background(Paint::Foreground(CALLOUT_TINT_ALPHA))
        .radius(CALLOUT_RADIUS)
        .clip()
}

pub(crate) struct RichTextSpec<M> {
    pub(crate) runs: Vec<RichRun>,
    pub(crate) font: Font,
    pub(crate) color: Option<Paint>,
    pub(crate) wrap: bool,
    pub(crate) centred: bool,
    pub(crate) selectable: bool,
    pub(crate) highlights: Vec<Range<usize>>,
    pub(crate) active_highlight: Option<usize>,
    pub(crate) accent_color: Color,
    pub(crate) on_link: Option<Rc<dyn Fn(String) -> M>>,
    pub(crate) on_hover_link: Option<Rc<dyn Fn(Option<String>) -> M>>,
}

impl<M> RichTextSpec<M> {
    pub(crate) fn in_style(&mut self, style: &Style) {
        self.color = self.color.map(|paint| paint.in_style(style));
        self.accent_color = style.accent.color;
    }

    pub(crate) fn map_messages<N: 'static>(self, told: &Rc<dyn Fn(M) -> N>) -> RichTextSpec<N>
    where
        M: 'static,
    {
        let on_link = self.on_link.map(|cb| {
            let told = Rc::clone(told);
            let mapped: Rc<dyn Fn(String) -> N> = Rc::new(move |href| told(cb(href)));
            mapped
        });
        let on_hover_link = self.on_hover_link.map(|cb| {
            let told = Rc::clone(told);
            let mapped: Rc<dyn Fn(Option<String>) -> N> = Rc::new(move |href| told(cb(href)));
            mapped
        });
        RichTextSpec {
            runs: self.runs,
            font: self.font,
            color: self.color,
            wrap: self.wrap,
            centred: self.centred,
            selectable: self.selectable,
            highlights: self.highlights,
            active_highlight: self.active_highlight,
            accent_color: self.accent_color,
            on_link,
            on_hover_link,
        }
    }
}

/// Selectable mixed-style rich text widget supporting inline baseline-aligned
/// vector boxes, clickable links, hover previews, and search highlights.
#[must_use]
pub struct RichText<M>(View<M>);

/// Creates a selectable, wrapping [`RichText`] widget from `runs`.
#[track_caller]
pub fn rich_text<M>(runs: impl IntoIterator<Item = RichRun>) -> RichText<M> {
    RichText::new(runs)
}

impl<M> RichText<M> {
    /// Creates a selectable, wrapping [`RichText`] widget from `runs`.
    #[track_caller]
    pub fn new(runs: impl IntoIterator<Item = RichRun>) -> Self {
        let spec = RichTextSpec {
            runs: runs.into_iter().collect(),
            font: Font::BODY,
            color: None,
            wrap: true,
            centred: false,
            selectable: true,
            highlights: Vec::new(),
            active_highlight: None,
            accent_color: [0.2, 0.5, 0.9, 1.0],
            on_link: None,
            on_hover_link: None,
        };
        Self(crate::view::view_of(Kind::RichText(Box::new(spec))).no_focus_ring())
    }

    fn spec_mut(&mut self) -> &mut RichTextSpec<M> {
        let Kind::RichText(spec) = &mut self.0.kind else {
            unreachable!("RichText always wraps Kind::RichText");
        };
        spec
    }

    /// Sets the base [`Font`] inherited by runs without explicit overrides.
    pub fn font(mut self, font: Font) -> Self {
        self.spec_mut().font = font;
        self
    }

    /// Sets the base text [`Paint`] color.
    pub fn color(mut self, paint: impl Into<Paint>) -> Self {
        self.spec_mut().color = Some(paint.into());
        self
    }

    /// Controls whether lines wrap to the allocated width (default `true`).
    pub fn wrap(mut self, wrap: bool) -> Self {
        self.spec_mut().wrap = wrap;
        self
    }

    /// Centers wrapped lines within the widget's width.
    pub fn centred(mut self) -> Self {
        self.spec_mut().centred = true;
        self
    }

    /// Controls pointer/keyboard text selection and `Ctrl+C` copy (default `true`).
    pub fn selectable(mut self, selectable: bool) -> Self {
        self.spec_mut().selectable = selectable;
        self
    }

    /// Emits a message when a linked run is clicked without dragging a selection.
    pub fn on_link(mut self, handler: impl Fn(String) -> M + 'static) -> Self {
        self.spec_mut().on_link = Some(Rc::new(handler));
        self
    }

    /// Emits `Some(href)` when the pointer enters a linked run and `None` when
    /// it leaves.
    pub fn on_hover_link(mut self, handler: impl Fn(Option<String>) -> M + 'static) -> Self {
        self.spec_mut().on_hover_link = Some(Rc::new(handler));
        self
    }

    /// Highlights UTF-8 byte `ranges` into [`plain_text`], painting `active`
    /// with a distinct accent fill.
    pub fn highlights(mut self, ranges: Vec<Range<usize>>, active: Option<usize>) -> Self {
        let spec = self.spec_mut();
        spec.highlights = ranges;
        spec.active_highlight = active;
        self
    }
}

impl<M> From<RichText<M>> for View<M> {
    fn from(rich: RichText<M>) -> Self {
        rich.0
    }
}

impl<M> IntoView<M> for RichText<M> {}

impl<M> Widget for RichText<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self(change(self.0))
    }
}
