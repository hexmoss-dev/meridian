use std::{
    borrow::Cow,
    ops::Range,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock, PoisonError},
};

use parley::{
    FontContext, FontData, FontFamilyName, FontFeature, FontStyle, FontVariation, FontWeight,
    FontWidth, GenericFamily,
    fontique::{Blob, FamilyInfo, SourceKind},
    setting::Tag,
};
use skrifa::{
    FontRef, MetadataProvider,
    instance::{LocationRef, Size},
    raw::TableProvider,
    string::StringId,
};

use crate::Weight;

const PIXELS_A_POINT: f32 = 96.0 / 72.0;

const INTERFACE_POINTS: f32 = 11.0;

const SANS: &[FontFamilyName<'static>] = &[
    FontFamilyName::Generic(GenericFamily::SansSerif),
    FontFamilyName::Generic(GenericFamily::Emoji),
];

const EMOJI_SANS: &[FontFamilyName<'static>] = &[
    FontFamilyName::Generic(GenericFamily::Emoji),
    FontFamilyName::Generic(GenericFamily::SansSerif),
];

pub(crate) const MONOSPACE: &[FontFamilyName<'static>] = &[
    FontFamilyName::Generic(GenericFamily::Monospace),
    FontFamilyName::Generic(GenericFamily::SansSerif),
    FontFamilyName::Generic(GenericFamily::Emoji),
];

const EMOJI_MONOSPACE: &[FontFamilyName<'static>] = &[
    FontFamilyName::Generic(GenericFamily::Emoji),
    FontFamilyName::Generic(GenericFamily::Monospace),
    FontFamilyName::Generic(GenericFamily::SansSerif),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    Custom,
    Interface,
    Monospace,
}

const TABULAR: FontFeature = FontFeature::new(Tag::new(b"tnum"), 1);

const OVERRIDE_WEIGHT: u8 = 1 << 0;
const OVERRIDE_STYLE: u8 = 1 << 1;
const OVERRIDE_WIDTH: u8 = 1 << 2;

/// Inline typographic style override for a byte range of a text string.
#[derive(Debug, Clone, PartialEq)]
pub struct StyleSpan {
    pub range: Range<usize>,
    pub weight: Option<Weight>,
    pub italic: bool,
    pub monospace: bool,
    pub font_family: Option<String>,
    pub font_size: Option<f32>,
}

impl StyleSpan {
    /// Creates an unstyled span covering UTF-8 byte `range`.
    #[must_use]
    pub const fn new(range: Range<usize>) -> Self {
        Self {
            range,
            weight: None,
            italic: false,
            monospace: false,
            font_family: None,
            font_size: None,
        }
    }
}

/// A font: the interface font, the session's monospace or families a
/// description names, the first that has a glyph drawing it, its style and
/// its size. The constants are the sizes and weights text takes by what it
/// is, and a font goes from one of them to another weight or size:
/// `Font::HEADING.tabular()`, `Font::SMALL.bold()`, `Font::BODY.size(13.0)`.
#[derive(Debug, Clone, PartialEq)]
pub struct Font {
    families: Cow<'static, [FontFamilyName<'static>]>,
    pub(crate) stack: Cow<'static, [FontFamilyName<'static>]>,
    pub(crate) role: Role,
    pub(crate) weight: FontWeight,
    pub(crate) style: FontStyle,
    pub(crate) width: FontWidth,
    pub(crate) size: f32,
    pub(crate) variations: Vec<FontVariation>,
    pub(crate) features: Vec<FontFeature>,
    pub(crate) tabular: bool,
    pub(crate) overrides: u8,
}

impl Font {
    /// Body text, in the interface font.
    pub const BODY: Self = Self {
        families: Cow::Borrowed(&[]),
        stack: Cow::Borrowed(&[]),
        role: Role::Interface,
        weight: FontWeight::NORMAL,
        style: FontStyle::Normal,
        width: FontWidth::NORMAL,
        size: INTERFACE_POINTS * PIXELS_A_POINT,
        variations: Vec::new(),
        features: Vec::new(),
        tabular: false,
        overrides: 0,
    };
    /// A heading, a group's title.
    pub const HEADING: Self = Self::BODY.bold();
    /// A page's or a card's title.
    pub const TITLE: Self = Self::BODY.weight(Weight::EXTRA_BOLD).size(15.0);
    /// A root page's large title.
    pub const LARGE_TITLE: Self = Self::BODY.weight(Weight::EXTRA_BOLD).size(26.0);
    /// What goes smaller over or under what matters more: a caption, a
    /// row's subtitle.
    pub const SMALL: Self = Self::BODY.size(9.0);
    /// Monospace text, at the body's size.
    pub const MONOSPACE: Self = Self {
        families: Cow::Borrowed(&[FontFamilyName::Generic(GenericFamily::Monospace)]),
        stack: Cow::Borrowed(MONOSPACE),
        role: Role::Monospace,
        weight: FontWeight::NORMAL,
        style: FontStyle::Normal,
        width: FontWidth::NORMAL,
        size: INTERFACE_POINTS * PIXELS_A_POINT,
        variations: Vec::new(),
        features: Vec::new(),
        tabular: false,
        overrides: 0,
    };

    /// The font a description in the session's settings names, as
    /// "Cantarell Bold 11": families, style words, a size in points (or
    /// pixels, ending in "px"), then axes as "@wght=650,wdth=90" and
    /// OpenType features as "#tnum=1,zero". What it leaves out is the
    /// regular face at 10 points.
    pub fn from_description(description: &str) -> Self {
        parse_description(description).0
    }

    /// The same font in `families`, a list as "Cantarell, sans-serif", as a
    /// font chosen in the session's settings is shown; none named leaves the
    /// typesetter its own.
    #[must_use]
    pub fn family(mut self, families: &str) -> Self {
        let (families, stack) = parse_family_stack(families);
        self.families = Cow::Owned(families);
        self.stack = Cow::Owned(stack);
        self.role = Role::Custom;
        self
    }

    /// The same font at `points`.
    #[must_use]
    pub const fn size(mut self, points: f32) -> Self {
        self.size = points * PIXELS_A_POINT;
        self
    }

    /// The same font at `pixels` logical pixels.
    #[must_use]
    pub const fn pixel_size(mut self, pixels: f32) -> Self {
        self.size = pixels;
        self
    }

    /// The same font at `weight`.
    #[must_use]
    pub const fn weight(mut self, weight: Weight) -> Self {
        self.weight = weight;
        self.overrides |= OVERRIDE_WEIGHT;
        self
    }

    /// The same font in bold.
    #[must_use]
    pub const fn bold(self) -> Self {
        self.weight(Weight::BOLD)
    }

    /// The same font slanted, in its italic.
    #[must_use]
    pub const fn italic(mut self) -> Self {
        self.style = FontStyle::Italic;
        self.overrides |= OVERRIDE_STYLE;
        self
    }

    /// The same font with every digit as wide, for figures that change in
    /// place, as a clock's or a counter's.
    #[must_use]
    pub const fn tabular(mut self) -> Self {
        self.tabular = true;
        self
    }

    pub(crate) fn features(&self) -> Cow<'_, [FontFeature]> {
        if !self.tabular {
            return Cow::Borrowed(&self.features);
        }
        if self.features.is_empty() {
            return Cow::Borrowed(&[TABULAR]);
        }
        let mut merged = self.features.clone();
        if let Some(existing) = merged.iter_mut().find(|item| item.tag == TABULAR.tag) {
            *existing = TABULAR;
        } else {
            merged.push(TABULAR);
        }
        Cow::Owned(merged)
    }

    /// What a description names, as it is written: its families, its style
    /// words, and its size as written, if it has one, as "11" or "14px".
    pub fn parts(description: &str) -> (String, Vec<String>, Option<String>) {
        let mut words: Vec<&str> = description
            .split_whitespace()
            .filter(|word| !word.starts_with('@') && !word.starts_with('#'))
            .collect();
        let size = words
            .last()
            .filter(|word| size(word).is_some())
            .map(|word| (*word).to_owned());
        if size.is_some() {
            words.pop();
        }
        let mut styles = Vec::new();
        let mut font = Self::from_description("");
        while let Some(word) = words.last()
            && font.style_word(word)
        {
            styles.insert(0, (*word).to_owned());
            words.pop();
        }
        (words.join(" "), styles, size)
    }

    /// Its size in logical pixels, before the session sets it larger.
    pub fn pixels(&self) -> f32 {
        self.size
    }

    fn style_word(&mut self, word: &str) -> bool {
        let lower = word.to_ascii_lowercase();
        if let Some(weight) = parse_numeric_weight(&lower) {
            self.weight = weight;
            return true;
        }
        if let Some(style) = parse_angled_style(&lower) {
            self.style = style;
            return true;
        }
        let word = lower.replace('-', "");
        if let Some(weight) = parse_weight(&word) {
            self.weight = weight;
            return true;
        }
        if let Some(width) = parse_width(&word) {
            self.width = width;
            return true;
        }
        if let Some(style) = parse_style(&word) {
            self.style = style;
            return true;
        }
        is_ignored_style_word(&word)
    }
}

impl std::fmt::Display for Font {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let families: Vec<String> = self
            .families
            .iter()
            .map(|family| match family {
                FontFamilyName::Named(name) => name.to_string(),
                FontFamilyName::Generic(generic) => generic.to_string(),
            })
            .collect();
        let points = (self.size / PIXELS_A_POINT * 100.0).round() / 100.0;
        let mut words = vec![families.join(", ")];
        if let Some(width) = format_width(self.width) {
            words.push(width.to_owned());
        }
        if let Some(weight) = format_weight(self.weight) {
            words.push(weight);
        }
        if let Some(style) = format_style(self.style) {
            words.push(style);
        }
        words.push(points.to_string());
        if !self.variations.is_empty() {
            let axes: Vec<String> = self
                .variations
                .iter()
                .map(|axis| format!("{}={}", axis.tag, axis.value))
                .collect();
            words.push(format!("@{}", axes.join(",")));
        }
        let features = self.features();
        if !features.is_empty() {
            let settings: Vec<String> = features
                .iter()
                .map(|setting| format!("{}={}", setting.tag, setting.value))
                .collect();
            words.push(format!("#{}", settings.join(",")));
        }
        words.retain(|word| !word.is_empty());
        formatter.write_str(&words.join(" "))
    }
}

fn format_weight(weight: FontWeight) -> Option<String> {
    let value = weight.value();
    let named = match value {
        100.0 => Some("Thin"),
        200.0 => Some("ExtraLight"),
        300.0 => Some("Light"),
        350.0 => Some("SemiLight"),
        380.0 => Some("Book"),
        400.0 => return None,
        500.0 => Some("Medium"),
        600.0 => Some("SemiBold"),
        700.0 => Some("Bold"),
        800.0 => Some("ExtraBold"),
        900.0 => Some("Black"),
        950.0 => Some("ExtraBlack"),
        _ => None,
    };
    Some(named.map_or_else(|| format!("Weight={value}"), str::to_owned))
}

fn format_width(width: FontWidth) -> Option<&'static str> {
    if width == FontWidth::ULTRA_CONDENSED {
        Some("UltraCondensed")
    } else if width == FontWidth::EXTRA_CONDENSED {
        Some("ExtraCondensed")
    } else if width == FontWidth::CONDENSED {
        Some("Condensed")
    } else if width == FontWidth::SEMI_CONDENSED {
        Some("SemiCondensed")
    } else if width == FontWidth::SEMI_EXPANDED {
        Some("SemiExpanded")
    } else if width == FontWidth::EXPANDED {
        Some("Expanded")
    } else if width == FontWidth::EXTRA_EXPANDED {
        Some("ExtraExpanded")
    } else if width == FontWidth::ULTRA_EXPANDED {
        Some("UltraExpanded")
    } else {
        None
    }
}

fn format_style(style: FontStyle) -> Option<String> {
    match style {
        FontStyle::Normal => None,
        FontStyle::Italic => Some("Italic".to_owned()),
        FontStyle::Oblique(None) => Some("Oblique".to_owned()),
        FontStyle::Oblique(Some(angle)) => Some(format!("Oblique={angle}")),
    }
}

fn parse_numeric_weight(word: &str) -> Option<FontWeight> {
    let value: f32 = word.strip_prefix("weight=")?.parse().ok()?;
    (value.is_finite() && (1.0..=1000.0).contains(&value)).then(|| FontWeight::new(value))
}

fn parse_angled_style(word: &str) -> Option<FontStyle> {
    let value: f32 = word.strip_prefix("oblique=")?.parse().ok()?;
    (value.is_finite() && (-90.0..=90.0).contains(&value))
        .then_some(FontStyle::Oblique(Some(value)))
}

fn parse_weight(word: &str) -> Option<FontWeight> {
    match word {
        "thin" => Some(FontWeight::THIN),
        "ultralight" | "extralight" => Some(FontWeight::EXTRA_LIGHT),
        "light" => Some(FontWeight::LIGHT),
        "semilight" | "demilight" => Some(FontWeight::SEMI_LIGHT),
        "book" => Some(FontWeight::new(380.0)),
        "regular" => Some(FontWeight::NORMAL),
        "medium" => Some(FontWeight::MEDIUM),
        "semibold" | "demibold" => Some(FontWeight::SEMI_BOLD),
        "bold" => Some(FontWeight::BOLD),
        "ultrabold" | "extrabold" => Some(FontWeight::EXTRA_BOLD),
        "heavy" | "black" => Some(FontWeight::BLACK),
        "ultrablack" | "extrablack" => Some(FontWeight::EXTRA_BLACK),
        _ => None,
    }
}

fn parse_width(word: &str) -> Option<FontWidth> {
    match word {
        "ultracondensed" => Some(FontWidth::ULTRA_CONDENSED),
        "extracondensed" => Some(FontWidth::EXTRA_CONDENSED),
        "condensed" => Some(FontWidth::CONDENSED),
        "semicondensed" => Some(FontWidth::SEMI_CONDENSED),
        "semiexpanded" => Some(FontWidth::SEMI_EXPANDED),
        "expanded" => Some(FontWidth::EXPANDED),
        "extraexpanded" => Some(FontWidth::EXTRA_EXPANDED),
        "ultraexpanded" => Some(FontWidth::ULTRA_EXPANDED),
        _ => None,
    }
}

fn parse_style(word: &str) -> Option<FontStyle> {
    match word {
        "roman" => Some(FontStyle::Normal),
        "italic" => Some(FontStyle::Italic),
        "oblique" => Some(FontStyle::Oblique(None)),
        _ => None,
    }
}

// Words for small capitals and for which way text is turned are taken but
// change nothing drawn here.
fn is_ignored_style_word(word: &str) -> bool {
    matches!(
        word,
        "normal"
            | "smallcaps"
            | "allsmallcaps"
            | "petitecaps"
            | "allpetitecaps"
            | "unicase"
            | "titlecaps"
            | "notrotated"
            | "south"
            | "upsidedown"
            | "north"
            | "rotatedleft"
            | "east"
            | "rotatedright"
            | "west"
    )
}

fn size(word: &str) -> Option<f32> {
    let (number, scale) = match word.strip_suffix("px") {
        Some(pixels) => (pixels, 1.0),
        None => (word, PIXELS_A_POINT),
    };
    let size: f32 = number.parse().ok()?;
    (size.is_finite() && size > 0.0).then_some(size * scale)
}

fn variation(axis: &str) -> Option<FontVariation> {
    let (tag, value) = axis.split_once('=')?;
    let tag: [u8; 4] = tag.as_bytes().try_into().ok()?;
    let value: f32 = value.parse().ok()?;
    value
        .is_finite()
        .then(|| FontVariation::new(Tag::new(&tag), value))
}

fn feature(setting: &str) -> Option<FontFeature> {
    let (tag, value) = setting.split_once('=').unwrap_or((setting, "1"));
    let tag: [u8; 4] = tag.as_bytes().try_into().ok()?;
    Some(FontFeature::new(Tag::new(&tag), value.parse().ok()?))
}

pub(crate) fn family_stack(families: &str) -> Vec<FontFamilyName<'static>> {
    parse_family_stack(families).1
}

fn parse_family_stack(
    families: &str,
) -> (Vec<FontFamilyName<'static>>, Vec<FontFamilyName<'static>>) {
    let families: Vec<_> = families
        .split(',')
        .map(str::trim)
        .filter(|family| !family.is_empty())
        .map(family)
        .collect();
    // Sans-serif goes before the emoji, which have digits and spaces of
    // their own: a family not installed would otherwise have those
    // drawn as emoji.
    let emoji = FontFamilyName::Generic(GenericFamily::Emoji);
    let sans = FontFamilyName::Generic(GenericFamily::SansSerif);
    let mut stack = families.clone();
    if !stack.is_empty() && !stack.contains(&emoji) {
        if !stack.contains(&sans) {
            stack.push(sans);
        }
        stack.push(emoji);
    }
    (families, stack)
}

fn family(name: &str) -> FontFamilyName<'static> {
    let generic = match name.to_ascii_lowercase().as_str() {
        "sans" | "sans-serif" => Some(GenericFamily::SansSerif),
        "serif" => Some(GenericFamily::Serif),
        "monospace" | "mono" => Some(GenericFamily::Monospace),
        "system-ui" => Some(GenericFamily::SystemUi),
        "cursive" => Some(GenericFamily::Cursive),
        "fantasy" => Some(GenericFamily::Fantasy),
        "emoji" => Some(GenericFamily::Emoji),
        _ => None,
    };
    generic.map_or_else(
        || FontFamilyName::Named(Cow::Owned(name.to_owned())),
        FontFamilyName::Generic,
    )
}

fn emoji_first(stack: &[FontFamilyName<'static>]) -> Vec<FontFamilyName<'static>> {
    let emoji = FontFamilyName::Generic(GenericFamily::Emoji);
    let mut out = Vec::with_capacity(stack.len() + 1);
    out.push(emoji.clone());
    out.extend(stack.iter().filter(|&family| *family != emoji).cloned());
    out
}

fn parse_description(description: &str) -> (Font, bool) {
    let mut font = Font {
        role: Role::Custom,
        size: 10.0 * PIXELS_A_POINT,
        ..Font::BODY
    };
    let mut words: Vec<&str> = description.split_whitespace().collect();
    while let Some(word) = words.last() {
        if let Some(axes) = word.strip_prefix('@') {
            font.variations
                .extend(axes.split(',').filter_map(variation));
        } else if let Some(features) = word.strip_prefix('#') {
            font.features
                .extend(features.split(',').filter_map(feature));
        } else {
            break;
        }
        words.pop();
    }
    let has_size = if let Some(size) = words.last().and_then(|word| size(word)) {
        font.size = size;
        words.pop();
        true
    } else {
        false
    };
    while let Some(word) = words.last()
        && font.style_word(word)
    {
        words.pop();
    }
    (font.family(&words.join(" ")), has_size)
}

#[derive(Debug, Clone, PartialEq)]
struct SessionFace {
    stack: Cow<'static, [FontFamilyName<'static>]>,
    emoji_stack: Cow<'static, [FontFamilyName<'static>]>,
    ratio: f32,
    weight: FontWeight,
    style: FontStyle,
    width: FontWidth,
    variations: Vec<FontVariation>,
    features: Vec<FontFeature>,
}

impl SessionFace {
    fn from_description(
        description: &str,
        default_stack: &'static [FontFamilyName<'static>],
        default_emoji: &'static [FontFamilyName<'static>],
        fallback_generic: Option<GenericFamily>,
    ) -> Self {
        let (chosen, has_size) = parse_description(description);
        let (stack, emoji_stack) = if chosen.families.is_empty() {
            (Cow::Borrowed(default_stack), Cow::Borrowed(default_emoji))
        } else {
            let mut stack = chosen.stack.into_owned();
            if let Some(generic) = fallback_generic {
                let fallback = FontFamilyName::Generic(generic);
                if !stack.contains(&fallback) {
                    let sans = FontFamilyName::Generic(GenericFamily::SansSerif);
                    let at = stack
                        .iter()
                        .position(|item| *item == sans)
                        .unwrap_or(stack.len());
                    stack.insert(at, fallback);
                }
            }
            let emoji_stack = Cow::Owned(emoji_first(&stack));
            (Cow::Owned(stack), emoji_stack)
        };
        let ratio = if has_size || !chosen.families.is_empty() {
            chosen.size / Font::BODY.size
        } else {
            1.0
        };
        Self {
            stack,
            emoji_stack,
            ratio,
            weight: chosen.weight,
            style: chosen.style,
            width: chosen.width,
            variations: chosen.variations,
            features: chosen.features,
        }
    }

    fn merge_variations<'a>(&'a self, font: &'a Font) -> Cow<'a, [FontVariation]> {
        if self.variations.is_empty() {
            return Cow::Borrowed(&font.variations);
        }
        let overrides = font.overrides & (OVERRIDE_WEIGHT | OVERRIDE_STYLE | OVERRIDE_WIDTH);
        if font.variations.is_empty() && overrides == 0 {
            return Cow::Borrowed(&self.variations);
        }
        let wght = Tag::new(b"wght");
        let ital = Tag::new(b"ital");
        let slnt = Tag::new(b"slnt");
        let wdth = Tag::new(b"wdth");
        let mut merged: Vec<FontVariation> = self
            .variations
            .iter()
            .copied()
            .filter(|axis| {
                !((overrides & OVERRIDE_WEIGHT != 0 && axis.tag == wght)
                    || (overrides & OVERRIDE_STYLE != 0 && (axis.tag == ital || axis.tag == slnt))
                    || (overrides & OVERRIDE_WIDTH != 0 && axis.tag == wdth))
            })
            .collect();
        for &axis in &font.variations {
            if let Some(existing) = merged.iter_mut().find(|item| item.tag == axis.tag) {
                *existing = axis;
            } else {
                merged.push(axis);
            }
        }
        Cow::Owned(merged)
    }

    fn merge_features<'a>(&'a self, font: &'a Font) -> Cow<'a, [FontFeature]> {
        if self.features.is_empty() {
            return font.features();
        }
        if font.features.is_empty() && !font.tabular {
            return Cow::Borrowed(&self.features);
        }
        let mut merged = self.features.clone();
        for &setting in &font.features {
            if let Some(existing) = merged.iter_mut().find(|item| item.tag == setting.tag) {
                *existing = setting;
            } else {
                merged.push(setting);
            }
        }
        if font.tabular {
            if let Some(existing) = merged.iter_mut().find(|item| item.tag == TABULAR.tag) {
                *existing = TABULAR;
            } else {
                merged.push(TABULAR);
            }
        }
        Cow::Owned(merged)
    }
}

pub(crate) struct ResolvedFont<'a> {
    pub(crate) stack: &'a [FontFamilyName<'static>],
    pub(crate) size: f32,
    pub(crate) weight: FontWeight,
    pub(crate) style: FontStyle,
    pub(crate) width: FontWidth,
    pub(crate) variations: Cow<'a, [FontVariation]>,
    pub(crate) features: Cow<'a, [FontFeature]>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SessionFonts {
    interface: SessionFace,
    monospace: SessionFace,
    scale: f32,
}

impl Default for SessionFonts {
    fn default() -> Self {
        Self {
            interface: SessionFace {
                stack: Cow::Borrowed(SANS),
                emoji_stack: Cow::Borrowed(EMOJI_SANS),
                ratio: 1.0,
                weight: FontWeight::NORMAL,
                style: FontStyle::Normal,
                width: FontWidth::NORMAL,
                variations: Vec::new(),
                features: Vec::new(),
            },
            monospace: SessionFace {
                stack: Cow::Borrowed(MONOSPACE),
                emoji_stack: Cow::Borrowed(EMOJI_MONOSPACE),
                ratio: 1.0,
                weight: FontWeight::NORMAL,
                style: FontStyle::Normal,
                width: FontWidth::NORMAL,
                variations: Vec::new(),
                features: Vec::new(),
            },
            scale: 1.0,
        }
    }
}

impl SessionFonts {
    #[cfg(test)]
    pub(crate) fn from_interface(interface: &str, scale: f64) -> Self {
        Self::from_descriptions(interface, "", scale)
    }

    pub(crate) fn from_descriptions(interface: &str, monospace: &str, scale: f64) -> Self {
        let scale = if scale.is_finite() && scale > 0.0 {
            scale as f32
        } else {
            1.0
        };
        Self {
            interface: SessionFace::from_description(interface, SANS, EMOJI_SANS, None),
            monospace: SessionFace::from_description(
                monospace,
                MONOSPACE,
                EMOJI_MONOSPACE,
                Some(GenericFamily::Monospace),
            ),
            scale,
        }
    }

    pub(crate) fn with_interface(&self, interface: &str, scale: f64) -> Self {
        let scale = if scale.is_finite() && scale > 0.0 {
            scale as f32
        } else {
            1.0
        };
        Self {
            interface: SessionFace::from_description(interface, SANS, EMOJI_SANS, None),
            monospace: self.monospace.clone(),
            scale,
        }
    }

    pub(crate) fn with_monospace(&self, monospace: &str) -> Self {
        Self {
            interface: self.interface.clone(),
            monospace: SessionFace::from_description(
                monospace,
                MONOSPACE,
                EMOJI_MONOSPACE,
                Some(GenericFamily::Monospace),
            ),
            scale: self.scale,
        }
    }

    pub(crate) fn monospace_stack(&self) -> &[FontFamilyName<'static>] {
        &self.monospace.stack
    }

    pub(crate) const fn scale(&self) -> f32 {
        self.scale
    }

    pub(crate) fn resolve<'a>(&'a self, font: &'a Font) -> ResolvedFont<'a> {
        let face = match font.role {
            Role::Interface => Some(&self.interface),
            Role::Monospace => Some(&self.monospace),
            Role::Custom => None,
        };
        if let Some(face) = face {
            ResolvedFont {
                stack: &face.stack,
                size: font.size * face.ratio * self.scale,
                weight: if font.overrides & OVERRIDE_WEIGHT != 0 {
                    font.weight
                } else {
                    face.weight
                },
                style: if font.overrides & OVERRIDE_STYLE != 0 {
                    font.style
                } else {
                    face.style
                },
                width: if font.overrides & OVERRIDE_WIDTH != 0 {
                    font.width
                } else {
                    face.width
                },
                variations: face.merge_variations(font),
                features: face.merge_features(font),
            }
        } else {
            ResolvedFont {
                stack: &font.stack,
                size: font.size * self.scale,
                weight: font.weight,
                style: font.style,
                width: font.width,
                variations: Cow::Borrowed(&font.variations),
                features: font.features(),
            }
        }
    }

    pub(crate) fn emoji_stack_for<'a>(
        &'a self,
        font: &'a Font,
    ) -> Cow<'a, [FontFamilyName<'static>]> {
        match font.role {
            Role::Interface => return Cow::Borrowed(&self.interface.emoji_stack),
            Role::Monospace => return Cow::Borrowed(&self.monospace.emoji_stack),
            Role::Custom => {}
        }
        if font.stack.first() == Some(&FontFamilyName::Generic(GenericFamily::Emoji)) {
            return Cow::Borrowed(&font.stack);
        }
        Cow::Owned(emoji_first(&font.stack))
    }
}

static REGISTERED: Mutex<Vec<(PathBuf, Blob<u8>)>> = Mutex::new(Vec::new());
static SYSTEM_FAMILIES: OnceLock<Vec<FontFamilyInfo>> = OnceLock::new();

/// Metadata for an installed font family discovered from the system catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontFamilyInfo {
    /// Family name as reported by the system font catalog.
    pub name: String,
    /// Whether the family's default face is fixed-width (monospace).
    pub monospace: bool,
}

/// Has every typesetter made from now on in this process set text in the
/// fonts of the file at `path`, ahead of installed fonts of their families:
/// how tests set text in a font of their own, the same on every machine.
///
/// # Errors
/// When the file cannot be read.
pub fn register_font_file(path: &Path) -> std::io::Result<()> {
    let mut registered = REGISTERED.lock().unwrap_or_else(PoisonError::into_inner);
    if !registered.iter().any(|(file, _)| file == path) {
        let data = std::fs::read(path)?;
        registered.push((path.to_owned(), Blob::from(data)));
    }
    Ok(())
}

/// The font files registered with [`register_font_file`].
pub fn registered_font_files() -> Vec<PathBuf> {
    REGISTERED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .map(|(file, _)| file.clone())
        .collect()
}

/// Installed font families discovered from the system catalog, deduplicated and
/// sorted case-insensitively.
///
/// The system catalog scan is cached after the first call so repeated queries
/// avoid re-reading font files. Safe to call in headless or minimal
/// environments (returns an empty list when no fonts are installed).
pub fn system_font_families() -> Vec<FontFamilyInfo> {
    let cached = SYSTEM_FAMILIES.get_or_init(scan_system_families);
    let extra = registered_family_infos();
    if extra.is_empty() {
        return cached.clone();
    }
    normalize_font_families(cached.iter().cloned().chain(extra))
}

/// Monospace font family names from the system catalog, deduplicated and sorted
/// case-insensitively.
pub fn monospace_font_families() -> Vec<String> {
    system_font_families()
        .into_iter()
        .filter(|family| family.monospace)
        .map(|family| family.name)
        .collect()
}

/// The names of the font families the session has, in order, each once.
pub fn families() -> Vec<String> {
    system_font_families()
        .into_iter()
        .map(|family| family.name)
        .collect()
}

fn scan_system_families() -> Vec<FontFamilyInfo> {
    let mut fonts = FontContext::new();
    let family_ids: Vec<_> = fonts.collection.family_ids().collect();
    let entries = family_ids.into_iter().filter_map(|id| {
        let family = fonts.collection.family(id)?;
        let name = family.name().to_owned();
        if name.trim().is_empty() {
            return None;
        }
        let monospace = is_family_monospace(&family);
        Some(FontFamilyInfo { name, monospace })
    });
    normalize_font_families(entries)
}

fn registered_family_infos() -> Vec<FontFamilyInfo> {
    let blobs: Vec<Blob<u8>> = REGISTERED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .map(|(_, blob)| blob.clone())
        .collect();
    let mut entries = Vec::new();
    for blob in blobs {
        let mut index = 0_u32;
        while let Ok(face) = FontRef::from_index(blob.data(), index) {
            if let Some(name) = face_family_name(&face) {
                entries.push(FontFamilyInfo {
                    name,
                    monospace: is_face_monospace(&face),
                });
            }
            index += 1;
        }
    }
    entries
}

fn face_family_name(face: &FontRef<'_>) -> Option<String> {
    [StringId::TYPOGRAPHIC_FAMILY_NAME, StringId::FAMILY_NAME]
        .into_iter()
        .find_map(|id| {
            face.localized_strings(id)
                .english_or_first()
                .map(|string| string.chars().collect::<String>())
                .filter(|name| !name.trim().is_empty())
        })
}

fn is_family_monospace(family: &FamilyInfo) -> bool {
    let Some(font_info) = family.default_font().or_else(|| family.fonts().first()) else {
        return false;
    };
    let Some(blob) = font_info.load(None) else {
        return false;
    };
    FontRef::from_index(blob.data(), font_info.index()).is_ok_and(|face| is_face_monospace(&face))
}

fn is_face_monospace(face: &FontRef<'_>) -> bool {
    if face.post().is_ok_and(|post| post.is_fixed_pitch() != 0) {
        return true;
    }
    if face.os2().is_ok_and(|os2| {
        let panose = os2.panose_10();
        (panose[0] == 2 || panose[0] == 3) && panose[3] == 9
    }) {
        return true;
    }
    has_uniform_ascii_advances(face)
}

fn has_uniform_ascii_advances(face: &FontRef<'_>) -> bool {
    const SAMPLES: [char; 5] = ['i', 'l', 'm', 'W', '0'];
    let charmap = face.charmap();
    let metrics = face.glyph_metrics(Size::unscaled(), LocationRef::default());
    let mut expected: Option<f32> = None;
    for ch in SAMPLES {
        let Some(gid) = charmap.map(ch) else {
            return false;
        };
        let Some(advance) = metrics.advance_width(gid) else {
            return false;
        };
        if advance <= 0.0 {
            return false;
        }
        match expected {
            Some(first) if (advance - first).abs() > 0.5 => return false,
            None => expected = Some(advance),
            _ => {}
        }
    }
    expected.is_some()
}

fn normalize_font_families(
    entries: impl IntoIterator<Item = FontFamilyInfo>,
) -> Vec<FontFamilyInfo> {
    let mut normalized: Vec<(String, FontFamilyInfo)> = entries
        .into_iter()
        .filter_map(|mut entry| {
            let trimmed = entry.name.trim();
            if trimmed.is_empty() {
                return None;
            }
            if trimmed.len() != entry.name.len() {
                entry.name = trimmed.to_owned();
            }
            let sort_key = entry.name.to_lowercase();
            Some((sort_key, entry))
        })
        .collect();
    normalized.sort_by(|(a_key, a), (b_key, b)| a_key.cmp(b_key).then_with(|| a.name.cmp(&b.name)));
    let mut deduped: Vec<FontFamilyInfo> = Vec::with_capacity(normalized.len());
    let mut last_key: Option<String> = None;
    for (key, entry) in normalized {
        if last_key.as_deref() == Some(key.as_str()) {
            if let Some(prev) = deduped.last_mut() {
                prev.monospace |= entry.monospace;
            }
            continue;
        }
        last_key = Some(key);
        deduped.push(entry);
    }
    deduped
}

pub(crate) fn register_all_into(fonts: &mut FontContext) {
    for (_, data) in REGISTERED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
    {
        fonts.collection.register_fonts(data.clone(), None);
    }
}

pub(crate) fn find_source(fonts: &mut FontContext, font: &FontData) -> Option<(PathBuf, u32)> {
    if let Some((path, _)) = REGISTERED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .find(|(_, data)| data.id() == font.data.id())
    {
        return Some((path.clone(), font.index));
    }
    let face = FontRef::from_index(font.data.data(), font.index).ok()?;
    let names: Vec<String> = [StringId::TYPOGRAPHIC_FAMILY_NAME, StringId::FAMILY_NAME]
        .into_iter()
        .filter_map(|id| face.localized_strings(id).english_or_first())
        .map(|name| name.chars().collect())
        .collect();
    let mut sized = Vec::new();
    for name in names {
        let Some(family) = fonts.collection.family_by_name(&name) else {
            continue;
        };
        for info in family.fonts() {
            let SourceKind::Path(path) = info.source().kind() else {
                continue;
            };
            if info.index() != font.index {
                continue;
            }
            // Held by the cache since it was laid out with, as the same
            // bytes.
            if fonts
                .source_cache
                .get(info.source())
                .is_some_and(|data| data.id() == font.data.id())
            {
                return Some((path.to_path_buf(), font.index));
            }
            if file_size(path) == Some(font.data.len() as u64) {
                sized.push(path.to_path_buf());
            }
        }
    }
    // Fallback when the cache evicted the bytes: match the unique family file
    // with the same size.
    sized.dedup();
    match sized.as_slice() {
        [path] => Some((path.clone(), font.index)),
        _ => None,
    }
}

fn file_size(path: &Path) -> Option<u64> {
    std::fs::metadata(path).ok().map(|metadata| metadata.len())
}

#[cfg(test)]
pub(crate) fn sans() -> Font {
    Font::from_description("Sans 11")
}

#[cfg(test)]
mod tests;
