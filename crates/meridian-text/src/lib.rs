//! Text shaped and laid out with the session's fonts into runs of glyphs,
//! each run one face at one size, for a renderer to draw.

mod cache;
mod editable;
mod elide;
mod emoji;
mod font;
mod outline;
mod set;
mod wrap;

use std::{borrow::Cow, collections::HashMap, path::PathBuf};

use parley::{
    Alignment, AlignmentOptions, FontContext, FontFamily, FontFeatures, FontStyle, FontVariations,
    InlineBox, InlineBoxKind, Layout, LayoutContext, OverflowWrap, RangedBuilder, StyleProperty,
    VerticalAlign,
};

pub use editable::Editable;
pub use font::{
    Font, FontFamilyInfo, StyleSpan, families, monospace_font_families, register_font_file,
    registered_font_files, system_font_families,
};
pub use outline::outline_segments;
pub use parley::{FontData, FontWeight as Weight, fontique::Blob};
pub use set::{Glyph, InlineBoxSpec, PlacedInlineBox, Run, Set, Spot};
pub use wrap::{Breaks, Justify};

use cache::SetCache;
use font::SessionFonts;
use set::Kept;

/// Sets text in the session's fonts, found through its font
/// configuration, falling back to whichever has a character the font asked
/// for lacks.
pub struct Typesetter {
    fonts: FontContext,
    layouts: LayoutContext<()>,
    sources: HashMap<u64, Option<(PathBuf, u32)>>,
    session: SessionFonts,
    sets: SetCache,
}

impl std::fmt::Debug for Typesetter {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Typesetter").finish_non_exhaustive()
    }
}

impl Default for Typesetter {
    fn default() -> Self {
        let mut fonts = FontContext::new();
        font::register_all_into(&mut fonts);
        Self {
            fonts,
            layouts: LayoutContext::new(),
            sources: HashMap::new(),
            session: SessionFonts::default(),
            sets: SetCache::default(),
        }
    }
}

impl Typesetter {
    /// Sets text in the interface font in `interface`, a description as
    /// "Cantarell 12", and all text `scale` times as large, as the session
    /// asks: whether that changed what text is set in. With no family named
    /// the interface font is the session's sans-serif.
    pub fn follow_session(&mut self, interface: &str, scale: f64) -> bool {
        let session = self.session.with_interface(interface, scale);
        if session == self.session {
            return false;
        }
        self.session = session;
        self.sets.clear();
        true
    }

    /// Sets [`Font::MONOSPACE`] and monospace inline spans in `monospace`,
    /// returning whether that changed what text is set in.
    pub fn follow_monospace(&mut self, monospace: &str) -> bool {
        let session = self.session.with_monospace(monospace);
        if session == self.session {
            return false;
        }
        self.session = session;
        self.sets.clear();
        true
    }

    /// Sets the session's interface and monospace fonts and global text
    /// `scale`, returning whether anything changed.
    pub fn follow_session_fonts(&mut self, interface: &str, monospace: &str, scale: f64) -> bool {
        let session = SessionFonts::from_descriptions(interface, monospace, scale);
        if session == self.session {
            return false;
        }
        self.session = session;
        self.sets.clear();
        true
    }

    /// `text` set in `font` with inline `spans`, wrapped to `width` when
    /// given one.
    pub fn set_styled(
        &mut self,
        text: &str,
        font: &Font,
        width: Option<f32>,
        spans: &[StyleSpan],
    ) -> Set {
        let laid =
            self.lay_out_styled(text, font, width, Breaks::Anywhere, Alignment::Start, spans);
        let mut set = Set::default();
        set.add(&laid, Kept::Whole, 0);
        set
    }

    /// Sets `text` in `font` with inline typographic `spans` and baseline-aligned
    /// `inline_boxes` (each pointing to a `U+FFFC` placeholder in `text`),
    /// wrapped to `width` when given one.
    #[expect(
        clippy::too_many_arguments,
        reason = "rich layout takes text, base font, wrap width, wrap rules, style spans, and inline boxes"
    )]
    pub fn set_rich(
        &mut self,
        text: &str,
        font: &Font,
        width: Option<f32>,
        breaks: Breaks,
        justify: Justify,
        spans: &[StyleSpan],
        inline_boxes: &[InlineBoxSpec],
    ) -> Set {
        let alignment = match justify {
            Justify::Start => Alignment::Start,
            Justify::Centre => Alignment::Center,
        };
        let laid = self.lay_out_rich(text, font, width, breaks, alignment, spans, inline_boxes);
        let mut set = Set::default();
        set.add_with_boxes(&laid, Kept::Whole, 0, inline_boxes);
        set
    }

    /// Narrowest width `text` with `spans` and `inline_boxes` wraps into under
    /// `breaks` without overflowing a word or an inline box.
    pub fn narrowest_rich(
        &mut self,
        text: &str,
        font: &Font,
        breaks: Breaks,
        spans: &[StyleSpan],
        inline_boxes: &[InlineBoxSpec],
    ) -> f32 {
        let min_text = self
            .lay_out_rich(
                text,
                font,
                None,
                breaks,
                Alignment::Start,
                spans,
                inline_boxes,
            )
            .calculate_content_widths()
            .min;
        let max_box = inline_boxes
            .iter()
            .map(|spec| spec.width.max(0.0))
            .fold(0.0_f32, f32::max);
        min_text.max(max_box)
    }

    /// Whether `font`, or the fonts falling back for it, have glyphs for
    /// all of `text`.
    pub fn draws(&mut self, text: &str, font: &Font) -> bool {
        let mut set = Set::default();
        set.add(&self.lay_out(text, font, None), Kept::Whole, 0);
        let mut glyphs = set.runs.iter().flat_map(|run| &run.glyphs).peekable();
        glyphs.peek().is_some() && glyphs.all(|glyph| glyph.id != 0)
    }

    /// The file a run's font was read from and its index there, for what
    /// names fonts by file: found through the family its name table
    /// gives, as the bytes the typesetter holds of it. None for a font not
    /// from a file.
    pub fn source(&mut self, font: &FontData) -> Option<(PathBuf, u32)> {
        let id = font.data.id();
        if let Some(source) = self.sources.get(&id) {
            return source.clone();
        }
        let source = font::find_source(&mut self.fonts, font);
        self.sources.insert(id, source.clone());
        source
    }

    pub(crate) fn lay_out(&mut self, line: &str, font: &Font, width: Option<f32>) -> Layout<()> {
        self.lay_out_breaking(line, font, width, Breaks::Anywhere, Alignment::Start)
    }

    pub(crate) fn lay_out_breaking(
        &mut self,
        line: &str,
        font: &Font,
        width: Option<f32>,
        breaks: Breaks,
        alignment: Alignment,
    ) -> Layout<()> {
        let mut layout = if let Some(cached) = self.sets.layout(line, font, breaks) {
            cached
        } else {
            let shaped = self.shape_rich(line, font, breaks, &[], &[]);
            self.sets.insert_layout(line, font, breaks, shaped.clone());
            shaped
        };
        layout.set_alignment(alignment, AlignmentOptions::default());
        layout.break_all_lines(width);
        layout
    }

    pub(crate) fn lay_out_styled(
        &mut self,
        line: &str,
        font: &Font,
        width: Option<f32>,
        breaks: Breaks,
        alignment: Alignment,
        spans: &[StyleSpan],
    ) -> Layout<()> {
        if spans.is_empty() {
            return self.lay_out_breaking(line, font, width, breaks, alignment);
        }
        self.lay_out_rich(line, font, width, breaks, alignment, spans, &[])
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "internal parley layout setup receives base font, wrapping options, spans, and inline boxes"
    )]
    pub(crate) fn lay_out_rich(
        &mut self,
        line: &str,
        font: &Font,
        width: Option<f32>,
        breaks: Breaks,
        alignment: Alignment,
        spans: &[StyleSpan],
        inline_boxes: &[InlineBoxSpec],
    ) -> Layout<()> {
        let mut layout = self.shape_rich(line, font, breaks, spans, inline_boxes);
        layout.set_alignment(alignment, AlignmentOptions::default());
        layout.break_all_lines(width);
        layout
    }

    fn shape_rich(
        &mut self,
        line: &str,
        font: &Font,
        breaks: Breaks,
        spans: &[StyleSpan],
        inline_boxes: &[InlineBoxSpec],
    ) -> Layout<()> {
        let resolved = self.session.resolve(font);
        let presentation = emoji::presentation(line);
        let has_family_span = spans
            .iter()
            .any(|span| span.monospace || span.font_family.is_some());
        let emoji_stack = match &presentation {
            emoji::Presentation::None => None,
            emoji::Presentation::Whole | emoji::Presentation::Ranges(_) => {
                Some(self.session.emoji_stack_for(font))
            }
        };
        let default_stack = match (&presentation, emoji_stack.as_deref()) {
            (emoji::Presentation::Whole, Some(emoji_stack)) if !has_family_span => emoji_stack,
            _ => resolved.stack,
        };
        let mut builder = self
            .layouts
            .ranged_builder(&mut self.fonts, line, 1.0, true);
        push_default_font_styles(&mut builder, default_stack, &resolved, breaks);
        push_style_spans(
            &mut builder,
            line,
            spans,
            self.session.monospace_stack(),
            self.session.scale(),
        );
        push_inline_boxes(&mut builder, line, inline_boxes);
        apply_emoji_presentation(
            &mut builder,
            line.len(),
            presentation,
            emoji_stack.as_deref(),
            has_family_span,
        );
        builder.build(line)
    }
}

fn push_default_font_styles(
    builder: &mut RangedBuilder<'_, ()>,
    default_stack: &[parley::FontFamilyName<'static>],
    resolved: &font::ResolvedFont<'_>,
    breaks: Breaks,
) {
    builder.push_default(StyleProperty::FontFamily(FontFamily::List(Cow::Borrowed(
        default_stack,
    ))));
    builder.push_default(StyleProperty::FontSize(resolved.size));
    builder.push_default(StyleProperty::FontWeight(resolved.weight));
    builder.push_default(StyleProperty::FontStyle(resolved.style));
    builder.push_default(StyleProperty::FontWidth(resolved.width));
    builder.push_default(StyleProperty::FontVariations(FontVariations::List(
        Cow::Borrowed(&resolved.variations),
    )));
    builder.push_default(StyleProperty::FontFeatures(FontFeatures::List(
        Cow::Borrowed(&resolved.features),
    )));
    builder.push_default(StyleProperty::OverflowWrap(match breaks {
        Breaks::Anywhere => OverflowWrap::Anywhere,
        Breaks::BetweenWords => OverflowWrap::Normal,
    }));
}

fn apply_emoji_presentation(
    builder: &mut RangedBuilder<'_, ()>,
    len: usize,
    presentation: emoji::Presentation,
    emoji_stack: Option<&[parley::FontFamilyName<'static>]>,
    has_family_span: bool,
) {
    match (presentation, emoji_stack) {
        (emoji::Presentation::Whole, Some(emoji_stack)) if has_family_span => {
            builder.push(
                StyleProperty::FontFamily(FontFamily::List(Cow::Borrowed(emoji_stack))),
                0..len,
            );
        }
        (emoji::Presentation::Ranges(ranges), Some(emoji_stack)) => {
            for range in ranges {
                builder.push(
                    StyleProperty::FontFamily(FontFamily::List(Cow::Borrowed(emoji_stack))),
                    range,
                );
            }
        }
        _ => {}
    }
}

fn push_style_spans(
    builder: &mut RangedBuilder<'_, ()>,
    line: &str,
    spans: &[StyleSpan],
    monospace: &[parley::FontFamilyName<'static>],
    scale: f32,
) {
    for span in spans {
        let start = line.floor_char_boundary(span.range.start.min(line.len()));
        let end = line.ceil_char_boundary(span.range.end.min(line.len()));
        if start >= end {
            continue;
        }
        if let Some(weight) = span.weight {
            builder.push(StyleProperty::FontWeight(weight), start..end);
        }
        if span.italic {
            builder.push(StyleProperty::FontStyle(FontStyle::Italic), start..end);
        }
        if let Some(family_name) = &span.font_family {
            let stack = font::family_stack(family_name);
            if !stack.is_empty() {
                builder.push(
                    StyleProperty::FontFamily(FontFamily::List(Cow::Owned(stack))),
                    start..end,
                );
            }
        } else if span.monospace {
            builder.push(
                StyleProperty::FontFamily(FontFamily::List(Cow::Borrowed(monospace))),
                start..end,
            );
        }
        if let Some(size) = span.font_size
            && size.is_finite()
            && size > 0.0
        {
            builder.push(StyleProperty::FontSize(size * scale), start..end);
        }
    }
}

fn push_inline_boxes(
    builder: &mut RangedBuilder<'_, ()>,
    line: &str,
    inline_boxes: &[InlineBoxSpec],
) {
    if inline_boxes.is_empty() {
        return;
    }
    let mut valid: Vec<InlineBoxSpec> = inline_boxes
        .iter()
        .copied()
        .filter(|spec| {
            line.is_char_boundary(spec.index)
                && line[spec.index..].starts_with('\u{FFFC}')
                && spec.width.is_finite()
                && spec.ascent.is_finite()
                && spec.descent.is_finite()
        })
        .collect();
    valid.sort_by_key(|spec| spec.index);
    valid.dedup_by_key(|spec| spec.index);
    for spec in valid {
        let ascent = spec.ascent.max(0.0);
        let descent = spec.descent.max(0.0);
        builder.push_inline_box(InlineBox {
            id: spec.id,
            kind: InlineBoxKind::InFlow,
            index: spec.index,
            width: spec.width.max(0.0),
            height: ascent + descent,
            baseline: Some(ascent),
            vertical_align: VerticalAlign::BASELINE,
        });
    }
}

#[cfg(test)]
mod tests;
