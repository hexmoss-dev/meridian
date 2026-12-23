use std::time::Duration;

use meridian_media::subtitles::Subtitles;
use meridian_text::Font;

use super::VideoError;
use crate::{
    View,
    error::ArcError,
    view::{Align, Insets, Paint, Widget, WidgetLayout, WidgetLook, label},
};

/// Maximum subtitle tracks kept by one [`super::VideoPlayer`].
const MAX_SUBTITLE_TRACKS: usize = 64;

const SUBTITLE_SCRIM: [f32; 4] = [0.0, 0.0, 0.0, 0.78];
const SUBTITLE_TEXT: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
const SUBTITLE_RADIUS: f32 = 8.0;
const SUBTITLE_BOTTOM_CLEARANCE: f32 = 68.0;

/// Metadata for a loaded subtitle track on a [`super::VideoPlayer`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct SubtitleTrackInfo {
    pub index: usize,
    pub label: String,
    pub language: Option<String>,
}

struct StoredTrack {
    label: String,
    language: Option<String>,
    subtitles: Subtitles,
}

#[derive(Default)]
pub(super) struct SubtitleBank {
    tracks: Vec<StoredTrack>,
    active: Option<usize>,
}

impl SubtitleBank {
    pub(super) fn add_parsed(
        &mut self,
        text: &str,
        label: String,
        language: Option<String>,
    ) -> Result<usize, VideoError> {
        let subtitles =
            Subtitles::parse(text).map_err(|err| VideoError::Media(ArcError::new(err)))?;
        Ok(self.add_subtitles(subtitles, label, language))
    }

    pub(super) fn add_subtitles(
        &mut self,
        subtitles: Subtitles,
        label: String,
        language: Option<String>,
    ) -> usize {
        if self.tracks.len() >= MAX_SUBTITLE_TRACKS {
            self.tracks.pop();
        }
        let index = self.tracks.len();
        self.tracks.push(StoredTrack {
            label,
            language,
            subtitles,
        });
        if self.active.is_none() {
            self.active = Some(index);
        }
        index
    }

    pub(super) fn select(&mut self, index: Option<usize>) -> bool {
        let next = index.filter(|&idx| idx < self.tracks.len());
        if self.active == next {
            return false;
        }
        self.active = next;
        true
    }

    pub(super) fn active(&self) -> Option<usize> {
        self.active
    }

    pub(super) fn tracks(&self) -> Vec<SubtitleTrackInfo> {
        self.tracks
            .iter()
            .enumerate()
            .map(|(index, track)| SubtitleTrackInfo {
                index,
                label: track.label.clone(),
                language: track.language.clone(),
            })
            .collect()
    }

    pub(super) fn lines_at(&self, position: Duration) -> Vec<String> {
        let Some(track) = self.active.and_then(|idx| self.tracks.get(idx)) else {
            return Vec::new();
        };
        track
            .subtitles
            .cues_at(position)
            .into_iter()
            .flat_map(|cue| cue.lines.iter().cloned())
            .collect()
    }
}

/// Legible dark scrim pill displaying active timed subtitle lines over the
/// bottom of the video stage, positioned above the transport controls bar.
#[track_caller]
pub(super) fn subtitle_overlay<M>(lines: &[String]) -> Option<View<M>> {
    if lines.is_empty() {
        return None;
    }
    let text = lines.join("\n");
    let caption = label(text)
        .font(Font::BODY)
        .color(Paint::Color(SUBTITLE_TEXT))
        .wrap()
        .align(Align::Center, Align::Center)
        .margin(Insets::xy(12.0, 6.0))
        .key("subtitle-text");
    let pill = crate::overlay![caption]
        .background(Paint::Color(SUBTITLE_SCRIM))
        .radius(SUBTITLE_RADIUS)
        .align(Align::Center, Align::End)
        .margin(Insets {
            top: 0.0,
            right: 24.0,
            bottom: SUBTITLE_BOTTOM_CLEARANCE,
            left: 24.0,
        })
        .key("subtitles");
    Some(pill.into())
}

#[cfg(test)]
mod tests;
