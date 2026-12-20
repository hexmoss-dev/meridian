//! Text shaped and laid out with the session's fonts into runs of glyphs,
//! each run one face at one size, for a renderer to draw.

mod cache;
mod editable;
mod elide;
mod emoji;
mod font;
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
mod tests {
    use super::*;
    use crate::font::sans;

    #[test]
    fn text_is_drawn_where_fonts_have_glyphs_for_all_of_it() {
        let mut typesetter = Typesetter::default();
        assert!(typesetter.draws("a", &sans()));
        assert!(
            typesetter.draws("\u{2744}\u{fe0f}", &sans()),
            "a snowflake in its emoji presentation"
        );
        assert!(
            typesetter.draws("\u{1FAEB}", &Font::from_description("Noto Sans 11")),
            "an emoji newer than the typesetter, after a face of text"
        );
        assert!(!typesetter.draws("a\u{10FFFD}", &sans()), "private use");
    }

    #[test]
    fn emoji_presentation_sequences_prefer_emoji_font() {
        let mut typesetter = Typesetter::default();
        let font = sans();
        let is_color = |run: &Run| {
            skrifa::FontRef::from_index(run.font.data.as_ref(), run.font.index).is_ok_and(|face| {
                use skrifa::raw::TableProvider;
                face.colr().is_ok() || face.cbdt().is_ok() || face.sbix().is_ok()
            })
        };
        let emoji_present = typesetter.set("\u{1F600}", &font, None);
        if !emoji_present.runs.iter().any(is_color) {
            return;
        }
        for sample in [
            "\u{2764}\u{fe0f}",
            "\u{2600}\u{fe0f}",
            "\u{26a0}\u{fe0f}",
            "\u{2b1c}",
        ] {
            let set = typesetter.set(sample, &font, None);
            assert!(
                set.runs.iter().any(is_color),
                "{sample:?} should pick a color emoji font, got {:?}",
                set.runs
                    .iter()
                    .map(|run| typesetter.source(&run.font))
                    .collect::<Vec<_>>()
            );
        }
        let text_heart = typesetter.set("\u{2764}\u{fe0e}", &font, None);
        assert!(
            text_heart.runs.iter().all(|run| !is_color(run)),
            "VS15 text presentation should stay on the text font"
        );
        let digits = typesetter.set("12345 # *", &font, None);
        assert!(
            digits.runs.iter().all(|run| !is_color(run)),
            "plain ASCII digits and symbols must stay on the text font"
        );
    }

    #[test]
    fn typesetter_set_caches_invalidates_on_session_change_and_matches_ellipsis() {
        let mut typesetter = Typesetter::default();
        let sample = "Hello \u{1F600}";
        let first = typesetter.set(sample, &Font::BODY, None);
        assert!(typesetter.sets.get(sample, &Font::BODY).is_some());
        let cached = typesetter.set(sample, &Font::BODY, None);
        let fresh = Typesetter::default().set(sample, &Font::BODY, None);

        assert!((cached.width - fresh.width).abs() < f32::EPSILON);
        assert!((cached.height - fresh.height).abs() < f32::EPSILON);
        assert_eq!(cached.runs.len(), fresh.runs.len());
        for (a, b) in cached.runs.iter().zip(&fresh.runs) {
            assert_eq!(a.glyphs, b.glyphs);
        }

        let ellipsis = typesetter.ellipsis(&Font::BODY);
        let uncached_ellipsis = typesetter
            .lay_out(elide::ELLIPSIS, &Font::BODY, None)
            .width();
        assert!((ellipsis - uncached_ellipsis).abs() < f32::EPSILON);
        assert!(typesetter.sets.get(elide::ELLIPSIS, &Font::BODY).is_some());

        assert!(typesetter.follow_session("Sans 11", 1.5));
        assert!(typesetter.sets.get(sample, &Font::BODY).is_none());
        let scaled = typesetter.set(sample, &Font::BODY, None);
        assert!(scaled.width > first.width);

        assert!(typesetter.follow_session("Serif 11", 1.5));
        assert!(typesetter.sets.get(sample, &Font::BODY).is_none());
    }

    #[test]
    fn set_rich_places_inline_box_on_text_baseline_and_emits_spot() {
        let mut typesetter = Typesetter::default();
        let text = "a \u{FFFC} b";
        let box_index = "a ".len();
        let spec = InlineBoxSpec {
            id: 7,
            index: box_index,
            width: 32.0,
            ascent: 14.0,
            descent: 6.0,
        };
        let set = typesetter.set_rich(
            text,
            &Font::BODY,
            None,
            Breaks::Anywhere,
            Justify::Start,
            &[],
            &[spec],
        );
        assert_eq!(set.inline_boxes.len(), 1);
        let placed = set.inline_boxes[0];
        assert_eq!(placed.id, 7);
        assert_eq!(placed.index, box_index);
        assert!((placed.width - 32.0).abs() < 0.01);
        assert!((placed.height - 20.0).abs() < 0.01);
        assert!((placed.baseline - 14.0).abs() < 0.01);
        assert!(placed.x > 0.0, "inline box should sit after leading text");

        let glyph_baseline = set
            .runs
            .iter()
            .flat_map(|run| &run.glyphs)
            .next()
            .expect("at least one glyph")
            .y;
        assert!(
            ((placed.y + placed.baseline) - glyph_baseline).abs() < 1.5,
            "inline box baseline ({}) should align with text baseline ({glyph_baseline})",
            placed.y + placed.baseline
        );
        assert!(
            set.spots.iter().any(|spot| {
                spot.text == (box_index..(box_index + '\u{FFFC}'.len_utf8()))
                    && (spot.left - placed.x).abs() < 0.01
                    && (spot.right - (placed.x + 32.0)).abs() < 0.01
            }),
            "inline box must emit a matching cluster spot"
        );
    }

    #[test]
    fn set_rich_wraps_inline_boxes_and_applies_font_size_and_strikethrough() {
        let mut typesetter = Typesetter::default();
        let text = "hello \u{FFFC} world";
        let box_index = "hello ".len();
        let spec = InlineBoxSpec {
            id: 1,
            index: box_index,
            width: 60.0,
            ascent: 12.0,
            descent: 4.0,
        };
        let narrow =
            typesetter.narrowest_rich(text, &Font::BODY, Breaks::BetweenWords, &[], &[spec]);
        assert!(
            narrow >= 60.0,
            "narrowest_rich must be at least inline box width, got {narrow}"
        );

        let wrapped = typesetter.set_rich(
            text,
            &Font::BODY,
            Some(70.0),
            Breaks::Anywhere,
            Justify::Start,
            &[],
            &[spec],
        );
        let unwrapped = typesetter.set_rich(
            text,
            &Font::BODY,
            None,
            Breaks::Anywhere,
            Justify::Start,
            &[],
            &[spec],
        );
        assert!(wrapped.height > unwrapped.height);
        assert_eq!(wrapped.inline_boxes.len(), 1);

        let styled = typesetter.set_rich(
            "small BIG",
            &Font::BODY,
            None,
            Breaks::Anywhere,
            Justify::Start,
            &[StyleSpan {
                range: 6..9,
                weight: Some(Weight::BOLD),
                italic: false,
                monospace: false,
                font_family: Some(String::from("serif")),
                font_size: Some(28.0),
            }],
            &[],
        );
        let max_size = styled.runs.iter().map(|r| r.size).fold(0.0_f32, f32::max);
        assert!(
            (max_size - 28.0).abs() < 0.1,
            "expected 28px run, got {max_size}"
        );
        for spot in &styled.spots {
            assert!(spot.strikethrough_size > 0.0);
            assert!(
                spot.strikethrough > spot.top && spot.strikethrough < spot.bottom,
                "strikethrough {} must sit inside line {}..{}",
                spot.strikethrough,
                spot.top,
                spot.bottom
            );
        }
    }

    #[test]
    fn set_rich_skips_malformed_inline_box_specs_without_panicking() {
        let mut typesetter = Typesetter::default();
        let text = "abc \u{FFFC} def";
        let valid_idx = "abc ".len();
        let specs = [
            InlineBoxSpec {
                id: 1,
                index: 0,
                width: 10.0,
                ascent: 8.0,
                descent: 2.0,
            },
            InlineBoxSpec {
                id: 2,
                index: 999,
                width: 10.0,
                ascent: 8.0,
                descent: 2.0,
            },
            InlineBoxSpec {
                id: 3,
                index: valid_idx,
                width: f32::NAN,
                ascent: 8.0,
                descent: 2.0,
            },
            InlineBoxSpec {
                id: 4,
                index: valid_idx,
                width: 20.0,
                ascent: 10.0,
                descent: 4.0,
            },
            InlineBoxSpec {
                id: 5,
                index: valid_idx,
                width: 30.0,
                ascent: 10.0,
                descent: 4.0,
            },
        ];
        let set = typesetter.set_rich(
            text,
            &Font::BODY,
            None,
            Breaks::Anywhere,
            Justify::Start,
            &[],
            &specs,
        );
        assert_eq!(set.inline_boxes.len(), 1);
        assert_eq!(set.inline_boxes[0].id, 4);
    }

    #[test]
    fn set_exposes_first_line_baseline_for_single_multiline_and_wrapped() {
        let mut typesetter = Typesetter::default();
        assert_eq!(Set::default().baseline, None);

        let heading = typesetter.set("Documents", &Font::HEADING, None);
        let heading_base = heading.baseline.expect("heading baseline");
        let heading_glyph_y = heading.runs[0].glyphs[0].y;
        assert!((heading_base - heading_glyph_y).abs() < 0.01);
        assert!(heading_base > 0.0 && heading_base < heading.height);

        let small = typesetter.set("3 items", &Font::SMALL, None);
        let small_base = small.baseline.expect("small baseline");
        assert!((small_base - small.runs[0].glyphs[0].y).abs() < 0.01);
        assert!(heading_base > small_base);

        let single = typesetter.set("First line", &Font::BODY, None);
        let single_base = single.baseline.expect("single baseline");
        let multiline = typesetter.set("First line\nSecond line", &Font::BODY, None);
        assert!((multiline.baseline.expect("multiline baseline") - single_base).abs() < 0.01);

        let wrapped = typesetter.wrapped(
            "one two three four five six",
            &Font::BODY,
            40.0,
            None,
            (Justify::Start, Breaks::BetweenWords),
        );
        assert!(wrapped.height > single.height);
        assert!((wrapped.baseline.expect("wrapped baseline") - single_base).abs() < 0.01);

        let elided = typesetter.set(
            "A very long title that gets cut",
            &Font::HEADING,
            Some(40.0),
        );
        assert!((elided.baseline.expect("elided baseline") - heading_base).abs() < 0.01);
    }

    #[test]
    fn editable_empty_and_scaled_sets_expose_first_line_baseline() {
        let mut typesetter = Typesetter::default();
        let single_base = typesetter
            .set("First line", &Font::BODY, None)
            .baseline
            .expect("single baseline");

        let empty = typesetter.set("", &Font::BODY, None);
        assert!(
            empty
                .baseline
                .is_some_and(|b| (b - single_base).abs() < 0.01)
        );

        let editable = typesetter.editable("Hello", &Font::BODY);
        assert!((editable.baseline().expect("editable baseline") - single_base).abs() < 0.01);

        let empty_editable = typesetter.editable("", &Font::BODY);
        assert!(
            empty_editable
                .baseline()
                .is_some_and(|b| (b - single_base).abs() < 0.01)
        );

        let unscaled = typesetter
            .set("Documents", &Font::HEADING, None)
            .baseline
            .expect("unscaled baseline");
        typesetter.follow_session("", 1.5);
        let scaled = typesetter
            .set("Documents", &Font::HEADING, None)
            .baseline
            .expect("scaled baseline");
        assert!(scaled > unscaled * 1.2);
    }
}
