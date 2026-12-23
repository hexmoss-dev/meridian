mod catalog;
mod description;

use std::{borrow::Cow, ops::Range};

use parley::{
    FontFamilyName, FontFeature, FontStyle, FontVariation, FontWeight, FontWidth, GenericFamily,
    setting::Tag,
};

#[cfg(test)]
use parley::FontContext;

use crate::Weight;

pub use self::catalog::{
    FontFamilyInfo, families, monospace_font_families, register_font_file, registered_font_files,
    system_font_families,
};
pub(crate) use self::catalog::{find_source, register_all_into};
#[cfg(test)]
use self::catalog::{is_family_monospace, normalize_font_families};
pub(crate) use self::description::family_stack;
use self::description::{emoji_first, parse_description, parse_family_stack};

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

    /// Its size in logical pixels, before the session sets it larger.
    pub fn pixels(&self) -> f32 {
        self.size
    }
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

#[cfg(test)]
pub(crate) fn sans() -> Font {
    Font::from_description("Sans 11")
}

#[cfg(test)]
mod tests;
