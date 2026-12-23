use std::borrow::Cow;

use parley::{
    FontFamilyName, FontFeature, FontStyle, FontVariation, FontWeight, FontWidth, GenericFamily,
    setting::Tag,
};

use super::{Font, PIXELS_A_POINT, Role};

impl Font {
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

    pub(super) fn style_word(&mut self, word: &str) -> bool {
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

pub(super) fn parse_family_stack(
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

pub(super) fn emoji_first(stack: &[FontFamilyName<'static>]) -> Vec<FontFamilyName<'static>> {
    let emoji = FontFamilyName::Generic(GenericFamily::Emoji);
    let mut out = Vec::with_capacity(stack.len() + 1);
    out.push(emoji.clone());
    out.extend(stack.iter().filter(|&family| *family != emoji).cloned());
    out
}

pub(super) fn parse_description(description: &str) -> (Font, bool) {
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
