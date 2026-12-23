//! Who someone is, as a round picture: theirs, or the initials of their
//! name on colors the name picks.

use std::{path::PathBuf, sync::Arc};

use icu_normalizer::ComposingNormalizerBorrowed;
use meridian_style::AVATARS;
use meridian_text::Font;

use crate::{
    Image, IntoView,
    view::{
        Align, Fill, Kind, Length, View, Widget, WidgetLayout, WidgetLook, icon, image, label,
        overlay, picture, picture_bytes,
    },
};

const INITIALS_FONT: Font = Font::HEADING.size(10.0);

enum AvatarSource {
    File(PathBuf),
    Image(Image),
    Bytes(Arc<[u8]>),
}

/// Someone as a round picture, from [`avatar`]: theirs, or the initials
/// of their name on colors the name picks.
#[must_use]
pub struct Avatar<M> {
    circle: View<M>,
    size: f32,
    name: String,
    source: Option<AvatarSource>,
}

/// Someone `size` across: the initials of `name`, or a figure without
/// any, on colors `name` picks.
#[track_caller]
pub fn avatar<M>(name: impl Into<String>, size: impl Into<Length>) -> Avatar<M> {
    let size = size.into().0;
    Avatar {
        circle: overlay(Vec::<View<M>>::new())
            .min_size(size, size)
            .align(Align::Center, Align::Center)
            .radius(meridian_style::control_radius(size))
            .clip()
            .into(),
        size,
        name: name.into(),
        source: None,
    }
}

impl<M> Avatar<M> {
    /// Their picture in the file at `picture` in place of the initials.
    pub fn picture(mut self, picture: impl Into<PathBuf>) -> Self {
        self.source = Some(AvatarSource::File(picture.into()));
        self
    }

    /// Their picture from an already-uploaded in-memory [`Image`] in place of
    /// the initials.
    pub fn image(mut self, image: Image) -> Self {
        self.source = Some(AvatarSource::Image(image));
        self
    }

    /// Their picture from encoded image bytes decoded in memory without
    /// writing a temporary file.
    pub fn picture_bytes(mut self, bytes: impl Into<Arc<[u8]>>) -> Self {
        self.source = Some(AvatarSource::Bytes(bytes.into()));
        self
    }
}

impl<M> From<Avatar<M>> for View<M> {
    fn from(avatar: Avatar<M>) -> Self {
        let Avatar {
            mut circle,
            size,
            name,
            source,
        } = avatar;
        if let Some(source) = source {
            circle.kind = match source {
                AvatarSource::File(path) => picture::<M>(path).kind,
                AvatarSource::Image(held) => image::<M>(&held).kind,
                AvatarSource::Bytes(bytes) => picture_bytes::<M>(bytes).kind,
            };
            return circle;
        }
        let colors = AVATARS[colored(&name)];
        let shown: View<M> = match initials(&name) {
            Some(initials) => label(initials)
                .font(INITIALS_FONT)
                .shrink_to_fit(initials_size(size))
                .into(),
            None => icon("avatar-default-symbolic", (size / 2.0).floor()).into(),
        };
        circle.kind = Kind::Overlay(vec![shown.align(Align::Center, Align::Center)]);
        circle
            .background(Fill::Gradient {
                top: colors.top,
                bottom: colors.bottom,
            })
            .foreground(colors.ink)
    }
}

impl<M> IntoView<M> for Avatar<M> {}

impl<M> Widget for Avatar<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            circle: change(self.circle),
            ..self
        }
    }
}

fn colored(name: &str) -> usize {
    let hash = name.bytes().fold(5381u32, |hash, byte| {
        hash.wrapping_mul(33)
            .wrapping_add_signed(i32::from(byte.cast_signed()))
    });
    hash as usize % AVATARS.len()
}

fn initials(name: &str) -> Option<String> {
    let upper = name.to_uppercase();
    let trimmed = upper.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\x0B' | '\x0C' | '\r'));
    let composed = ComposingNormalizerBorrowed::new_nfc().normalize(trimmed);
    let first = composed.chars().next()?;
    let last = composed
        .rfind(' ')
        .and_then(|space| composed[space + 1..].chars().next());
    Some(last.map_or_else(|| first.to_string(), |last| format!("{first}{last}")))
}

fn initials_size(size: f32) -> f32 {
    size / std::f32::consts::SQRT_2 - (size * 0.4 - 5.0).max(0.0)
}

#[cfg(test)]
#[expect(
    clippy::allow_attributes,
    reason = "float_cmp in tests differs across clippy versions"
)]
#[allow(clippy::float_cmp, reason = "sizes are compared as they were given")]
mod tests;
