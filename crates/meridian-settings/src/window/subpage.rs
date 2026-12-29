//! Reusable 2-level subpage stack (`Sidebar -> Landing Page -> 1 Subpage`).

use meridian_locale::tr;
use meridian_toolkit::{View, Widget, empty_state};

use super::{
    Message, Settings,
    catalog::{Entry, unavailable_copy},
};

/// Rendered content and header metadata for a level-2 subpage.
pub struct SubpageView {
    pub title: String,
    pub subtitle: Option<String>,
    pub content: View<Message>,
}

impl SubpageView {
    pub fn new(title: impl Into<String>, content: impl Into<View<Message>>) -> Self {
        Self {
            title: title.into(),
            subtitle: None,
            content: content.into(),
        }
    }

    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        let subtitle = subtitle.into();
        self.subtitle = (!subtitle.is_empty()).then_some(subtitle);
        self
    }
}

/// Strictly bounded 2-level subpage stack for the active Settings page.
///
/// Depth is at most 1 pushed subpage above the landing page (`None` = landing,
/// `Some(id)` = level-2 subpage). Pushing while another subpage is active
/// replaces it so navigation never nests past 2 levels.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SubpageStack {
    active: Option<String>,
}

impl SubpageStack {
    pub fn active(&self) -> Option<&str> {
        self.active.as_deref()
    }

    #[cfg(test)]
    pub fn depth(&self) -> usize {
        usize::from(self.active.is_some())
    }

    /// Pushes a level-2 subpage. Returns whether the active subpage changed.
    pub fn push(&mut self, id: impl Into<String>) -> bool {
        let id = id.into();
        if self.active.as_deref() == Some(id.as_str()) {
            return false;
        }
        self.active = Some(id);
        true
    }

    /// Pops back to the landing page. Returns whether a subpage was popped.
    pub fn pop(&mut self) -> bool {
        self.active.take().is_some()
    }

    /// Resets to the landing page when switching sidebar items.
    pub fn reset(&mut self) -> bool {
        self.active.take().is_some()
    }
}

pub(super) fn unavailable_subpage_title(subpage_id: &str) -> Option<String> {
    match subpage_id {
        "streaming" => Some(tr!("streaming")),
        _ => None,
    }
}

impl Settings {
    pub(super) fn unavailable_page(
        &self,
        entry: &Entry,
        title: &str,
    ) -> Option<meridian_toolkit::Page<Message>> {
        if self.component_available(entry.name) {
            return None;
        }
        let (heading, description) = meridian_pages::page(entry.name)
            .map(meridian_pages::Page::needs)
            .and_then(unavailable_copy)?;
        Some(
            meridian_toolkit::Page::new(
                empty_state(entry.icon, heading)
                    .description(description)
                    .key(("unavailable", entry.name)),
            )
            .title(title.to_owned())
            .key((entry.name, "")),
        )
    }

    pub(super) fn subpage_view(
        &self,
        entry: &Entry,
        page_title: &str,
        sub_id: &str,
    ) -> Option<meridian_toolkit::Page<Message>> {
        if !self.subpage_available(entry.name, sub_id)
            && let Some((heading, description)) = meridian_pages::page(entry.name)
                .map(|page| page.subpage_needs(sub_id))
                .and_then(unavailable_copy)
        {
            let sub_title =
                unavailable_subpage_title(sub_id).unwrap_or_else(|| page_title.to_owned());
            return Some(
                meridian_toolkit::Page::new(
                    empty_state(entry.icon, heading)
                        .description(description)
                        .key(("unavailable", entry.name, sub_id)),
                )
                .title(sub_title)
                .back(Message::PopSubpage)
                .key((entry.name, sub_id)),
            );
        }
        let subpage = self.pages[self.shown]
            .as_deref()?
            .subpage(&self.ui, sub_id)?;
        Some(
            meridian_toolkit::Page::scrolled(subpage.content.key((entry.name, sub_id)))
                .title(subpage.title)
                .when_some(subpage.subtitle, meridian_toolkit::Page::subtitle)
                .back(Message::PopSubpage)
                .key((entry.name, sub_id)),
        )
    }
}
