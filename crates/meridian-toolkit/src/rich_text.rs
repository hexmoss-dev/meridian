//! Selectable mixed-style rich text widget with inline baseline-aligned vector
//! boxes, clickable links with hover feedback, and search match highlights.

mod layout;
mod paint;
#[cfg(test)]
mod tests;

use std::{fmt, ops::Range, rc::Rc};

use meridian_canvas::{
    Border, Color, FillRule, NodeData, Paint as CanvasPaint, Path as CanvasPath, PathElement, Rect,
    Rectangle, Stroke,
};
use meridian_style::Style;
use meridian_text::{Breaks, Font, Justify, Set, Typesetter};

pub(crate) use paint::paint_rich_text;

use layout::{
    PreparedDoc, SpotIndex, layout_equal, merged_spot_boxes, select_word_range, spot_byte_at,
};

use crate::{
    IntoView, SearchOptions, Widget, WidgetLayout, WidgetLook,
    code_editor::find_literal_ranges,
    layout::{
        LabelKey,
        text::{next_word_boundary, prev_word_boundary},
    },
    tree::Place,
    view::{Align, Axis, Insets, Keystroke, Kind, Paint, View, empty},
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

pub(crate) struct RichTextNode<M> {
    pub(crate) spec: RichTextSpec<M>,
    pub(crate) doc: PreparedDoc,
    pub(crate) whole: Option<Set>,
    pub(crate) whole_spots: SpotIndex,
    pub(crate) fitted: Option<(f32, Set)>,
    pub(crate) fitted_spots: SpotIndex,
    pub(crate) selection: Option<(usize, usize)>,
    pub(crate) hovered_link: Option<usize>,
    pub(crate) hovered_href: Option<String>,
}

impl<M> RichTextNode<M> {
    pub(crate) fn new(spec: RichTextSpec<M>) -> Self {
        let doc = PreparedDoc::from_runs(&spec.runs);
        Self {
            spec,
            doc,
            whole: None,
            whole_spots: SpotIndex::default(),
            fitted: None,
            fitted_spots: SpotIndex::default(),
            selection: None,
            hovered_link: None,
            hovered_href: None,
        }
    }

    pub(crate) fn update_spec(&mut self, next: RichTextSpec<M>) -> (bool, bool) {
        let runs_changed = self.spec.runs.len() != next.runs.len()
            || self
                .spec
                .runs
                .iter()
                .zip(&next.runs)
                .any(|(left, right)| !left.segment().layout_eq(right.segment()));
        let layout_changed = (runs_changed && !layout_equal(&self.spec.runs, &next.runs))
            || self.spec.font != next.font
            || self.spec.wrap != next.wrap
            || self.spec.centred != next.centred;
        let drawn_changed = layout_changed
            || runs_changed
            || self.spec.color != next.color
            || self.spec.selectable != next.selectable
            || self.spec.highlights != next.highlights
            || self.spec.active_highlight != next.active_highlight
            || self.spec.accent_color.map(f32::to_bits) != next.accent_color.map(f32::to_bits);
        self.spec = next;
        if layout_changed {
            self.doc = PreparedDoc::from_runs(&self.spec.runs);
            self.whole = None;
            self.fitted = None;
            self.selection = None;
            self.hovered_link = None;
        } else if drawn_changed {
            if runs_changed {
                self.doc = PreparedDoc::from_runs(&self.spec.runs);
            }
            if !self.spec.selectable {
                self.selection = None;
            }
            if self
                .hovered_link
                .is_some_and(|idx| idx >= self.doc.links.len())
            {
                self.hovered_link = None;
            }
        }
        (layout_changed, drawn_changed)
    }

    pub(crate) fn retypeset(&mut self) {
        self.whole = None;
        self.fitted = None;
    }

    pub(crate) fn plain_text(&self) -> &str {
        &self.doc.plain_text
    }

    pub(crate) fn has_links(&self) -> bool {
        !self.doc.links.is_empty()
    }

    pub(crate) fn has_link_handler(&self) -> bool {
        self.spec.on_link.is_some() && !self.doc.links.is_empty()
    }

    fn whole(&mut self, typesetter: &mut Typesetter) -> &Set {
        let Self {
            spec,
            doc,
            whole,
            whole_spots,
            ..
        } = self;
        whole.get_or_insert_with(|| {
            let set = typesetter.set_rich(
                &doc.shaped_text,
                &spec.font,
                None,
                Breaks::Anywhere,
                Justify::Start,
                &doc.style_spans,
                &doc.inline_boxes,
            );
            *whole_spots = SpotIndex::from_spots(&set.spots);
            set
        })
    }

    pub(crate) fn measure(
        &mut self,
        axis: Axis,
        for_size: Option<f32>,
        typesetter: &mut Typesetter,
    ) -> (f32, f32) {
        match axis {
            Axis::Down => {
                let height = match for_size {
                    Some(width) if self.spec.wrap => {
                        self.fit(width, typesetter);
                        self.shown().map_or(0.0, |set| set.height)
                    }
                    _ => self.whole(typesetter).height,
                };
                (height.ceil(), height.ceil())
            }
            Axis::Across => {
                let natural = self.whole(typesetter).width.ceil();
                let least = if self.spec.wrap {
                    typesetter
                        .narrowest_rich(
                            &self.doc.shaped_text,
                            &self.spec.font,
                            Breaks::Anywhere,
                            &self.doc.style_spans,
                            &self.doc.inline_boxes,
                        )
                        .ceil()
                        .min(natural)
                } else {
                    natural
                };
                (least, natural.max(least))
            }
        }
    }

    pub(crate) fn fit(&mut self, width: f32, typesetter: &mut Typesetter) {
        let natural = self.whole(typesetter).width.ceil();
        let fits_whole = width >= natural
            && (!self.spec.wrap || (!self.spec.centred && !self.doc.shaped_text.contains('\n')));
        if !self.spec.wrap || fits_whole {
            self.fitted = None;
        } else if self
            .fitted
            .as_ref()
            .is_none_or(|(fitted, _)| fitted.to_bits() != width.to_bits())
        {
            let justify = if self.spec.centred {
                Justify::Centre
            } else {
                Justify::Start
            };
            let set = typesetter.set_rich(
                &self.doc.shaped_text,
                &self.spec.font,
                Some(width),
                Breaks::Anywhere,
                justify,
                &self.doc.style_spans,
                &self.doc.inline_boxes,
            );
            self.fitted_spots = SpotIndex::from_spots(&set.spots);
            self.fitted = Some((width, set));
        }
    }

    pub(crate) fn shown(&self) -> Option<&Set> {
        self.fitted
            .as_ref()
            .map(|(_, set)| set)
            .or(self.whole.as_ref())
    }

    pub(crate) fn shown_spots(&self) -> Option<(&Set, &SpotIndex)> {
        if let Some((_, set)) = &self.fitted {
            Some((set, &self.fitted_spots))
        } else {
            self.whole.as_ref().map(|set| (set, &self.whole_spots))
        }
    }

    pub(crate) fn origin(
        &self,
        width: f32,
        height: f32,
        aligned: [Align; 2],
    ) -> Option<(f32, f32)> {
        let set = self.shown()?;
        let room_x = (width - set.width).max(0.0);
        let x = if self.spec.centred && self.fitted.is_none() {
            (room_x / 2.0).floor()
        } else {
            match aligned[0] {
                Align::Start | Align::Fill | Align::Baseline => 0.0,
                Align::End => room_x.floor(),
                Align::Center => (room_x / 2.0).floor(),
                Align::Fraction(share) => (room_x * share.clamp(0.0, 1.0)).floor(),
            }
        };
        let room_y = (height - set.height).max(0.0);
        let y = vertical_origin(aligned[1], room_y);
        Some((x, y))
    }

    pub(crate) fn baseline(
        &mut self,
        width: Option<f32>,
        height: f32,
        aligned: [Align; 2],
        typesetter: &mut Typesetter,
    ) -> Option<f32> {
        let set = match width {
            Some(width) => {
                self.fit(width, typesetter);
                self.shown()?
            }
            None => self.whole(typesetter),
        };
        let baseline = set.baseline?;
        let room_y = (height - set.height).max(0.0);
        Some(vertical_origin(aligned[1], room_y) + baseline)
    }

    pub(crate) fn link_at(&self, (x, y): (f32, f32)) -> Option<usize> {
        let spot = self.shown()?.spots.iter().find(|spot| {
            !spot.text.is_empty()
                && (spot.left..spot.right).contains(&x)
                && (spot.top..spot.bottom).contains(&y)
        })?;
        self.doc.links.iter().position(|link| {
            link.shaped.start <= spot.text.start && spot.text.end <= link.shaped.end
        })
    }

    pub(crate) fn link_href_at(&self, local: (f32, f32)) -> Option<&str> {
        let idx = self.link_at(local)?;
        self.doc.links.get(idx).map(|entry| entry.href.as_str())
    }

    pub(crate) fn update_hover(
        &mut self,
        local: Option<(f32, f32)>,
        place: Place,
        aligned: [Align; 2],
    ) -> (bool, Option<M>) {
        let next_idx = local.and_then(|(x, y)| {
            let (ox, oy) = self.origin(place.width, place.height, aligned)?;
            self.link_at((x - ox, y - oy))
        });
        let visual_changed = self.hovered_link != next_idx;
        self.hovered_link = next_idx;
        let next_href = next_idx
            .and_then(|idx| self.doc.links.get(idx))
            .map(|entry| entry.href.clone());
        let msg = if self.hovered_href == next_href {
            None
        } else {
            self.hovered_href.clone_from(&next_href);
            self.spec.on_hover_link.as_ref().map(|cb| cb(next_href))
        };
        (visual_changed, msg)
    }

    pub(crate) fn byte_at(&self, point: (f32, f32)) -> usize {
        self.shown().map_or(0, |set| {
            spot_byte_at(set, self.doc.shaped_text.len(), point)
        })
    }

    pub(crate) fn point(&mut self, local: (f32, f32), extend: bool) {
        let at = self.byte_at(local);
        let anchor = if extend {
            self.selection.map_or(at, |(anchor, _)| anchor)
        } else {
            at
        };
        self.selection = Some((anchor, at));
    }

    pub(crate) fn set_selection(&mut self, anchor: usize, caret: usize) {
        let len = self.doc.shaped_text.len();
        let anchor = self.doc.shaped_text.floor_char_boundary(anchor.min(len));
        let caret = self.doc.shaped_text.floor_char_boundary(caret.min(len));
        self.selection = Some((anchor, caret));
    }

    pub(crate) fn word_span_at(&self, local: (f32, f32)) -> (usize, usize) {
        let at = self.byte_at(local);
        select_word_range(&self.doc.shaped_text, at).unwrap_or((at, at))
    }

    pub(crate) fn line_span_at(&self, local: (f32, f32)) -> (usize, usize) {
        let at = self.byte_at(local);
        crate::layout::text::line_span(&self.doc.shaped_text, at)
    }

    pub(crate) fn select_word(&mut self) -> (usize, usize) {
        let at = self
            .selection
            .map_or(0, |(_, caret)| caret.min(self.doc.shaped_text.len()));
        if let Some(range) = select_word_range(&self.doc.shaped_text, at) {
            self.selection = Some(range);
            return range;
        }
        (at, at)
    }

    pub(crate) fn select_line(&mut self) -> (usize, usize) {
        let at = self
            .selection
            .map_or(0, |(_, caret)| caret.min(self.doc.shaped_text.len()));
        if self.doc.shaped_text.is_empty() {
            self.selection = None;
            return (0, 0);
        }
        let range = crate::layout::text::line_span(&self.doc.shaped_text, at);
        self.selection = Some(range);
        range
    }

    pub(crate) fn clear_selection(&mut self) -> bool {
        self.selection.take().is_some_and(|(a, b)| a != b)
    }

    pub(crate) fn select_all(&mut self) {
        let len = self.doc.shaped_text.len();
        self.selection = (len > 0).then_some((0, len));
    }

    pub(crate) fn selected_range(&self) -> Option<Range<usize>> {
        let (anchor, caret) = self.selection?;
        let len = self.doc.shaped_text.len();
        let (start, end) = (anchor.min(caret).min(len), anchor.max(caret).min(len));
        (start < end).then_some(start..end)
    }

    pub(crate) fn selected_text(&self) -> Option<String> {
        let range = self.selected_range()?;
        Some(self.doc.extract_plain(&self.spec.runs, range))
    }

    pub(crate) fn caret_point_at(&self, byte: usize) -> Option<(f32, f32, f32)> {
        crate::layout::text::spot_caret_point(self.shown()?, byte)
    }

    pub(crate) fn selection_boxes(&self) -> Vec<[f32; 4]> {
        let (Some(range), Some((set, spot_index))) = (self.selected_range(), self.shown_spots())
        else {
            return Vec::new();
        };
        merged_spot_boxes(&set.spots, spot_index, &[range])
    }

    pub(crate) fn key(&mut self, keystroke: &Keystroke) -> LabelKey {
        if !keystroke.pressed {
            return LabelKey::Passed;
        }
        let mods = &keystroke.modifiers;
        let ctrl = mods.control && !mods.alt && !mods.logo;
        let sym = keystroke.latin_keysym.unwrap_or(keystroke.keysym);
        if ctrl && matches!(sym, crate::Keysym::c | crate::Keysym::C) {
            return self
                .selected_text()
                .map_or(LabelKey::Passed, LabelKey::Copy);
        }
        if ctrl && matches!(sym, crate::Keysym::a | crate::Keysym::A) {
            self.select_all();
            return LabelKey::Changed;
        }
        if keystroke.keysym == crate::Keysym::Escape && self.selected_range().is_some() {
            self.selection = None;
            return LabelKey::Changed;
        }
        if mods.shift && !mods.alt && !mods.logo {
            return self.shift_extend(keystroke.keysym, mods.control);
        }
        LabelKey::Passed
    }

    fn shift_extend(&mut self, keysym: crate::Keysym, by_word: bool) -> LabelKey {
        let text = self.doc.shaped_text.as_str();
        let (anchor, caret) = self.selection.unwrap_or((0, 0));
        let caret = text.floor_char_boundary(caret.min(text.len()));
        let next = match keysym {
            crate::Keysym::Left | crate::Keysym::KP_Left if by_word => {
                prev_word_boundary(text, caret)
            }
            crate::Keysym::Right | crate::Keysym::KP_Right if by_word => {
                next_word_boundary(text, caret)
            }
            crate::Keysym::Left | crate::Keysym::KP_Left => text[..caret]
                .char_indices()
                .next_back()
                .map_or(0, |(idx, _)| idx),
            crate::Keysym::Right | crate::Keysym::KP_Right => text[caret..]
                .chars()
                .next()
                .map_or(text.len(), |ch| caret + ch.len_utf8()),
            crate::Keysym::Home | crate::Keysym::KP_Home => 0,
            crate::Keysym::End | crate::Keysym::KP_End => text.len(),
            _ => return LabelKey::Passed,
        };
        self.selection = Some((anchor, next));
        LabelKey::Changed
    }
}

fn vertical_origin(align: Align, room_y: f32) -> f32 {
    match align {
        Align::Start | Align::Fill | Align::Baseline => 0.0,
        Align::End => room_y.floor(),
        Align::Center => (room_y / 2.0).floor(),
        Align::Fraction(share) => (room_y * share.clamp(0.0, 1.0)).floor(),
    }
}
