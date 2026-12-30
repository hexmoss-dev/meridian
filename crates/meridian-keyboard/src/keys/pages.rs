use std::rc::Rc;

use meridian_toolkit::{Haptic, Spring, View, Widget, stack, style::Style};

use super::{Keys, Message, Shown, look};
use crate::{
    clipboard::ClipboardPage,
    emoji::{EmojiGroup, EmojiPage},
    layout::{Action, Key, Page},
};

impl Keys {
    pub(super) fn turn_to(&mut self, shown: Shown) {
        let restricted = self.restricted();
        let Some(next) = self
            .clipboard_gate
            .toggle_page(&mut self.shown, shown, restricted)
        else {
            return;
        };
        self.let_go_of_presses();
        match next {
            Shown::Emoji => {
                let keep_recents = !self.restricted();
                let sender = self.sender.clone();
                self.emoji
                    .get_or_insert_with(|| EmojiPage::new(sender))
                    .show(keep_recents);
            }
            Shown::Clipboard => {
                let sender = self.sender.clone();
                self.clipboard
                    .get_or_insert_with(|| ClipboardPage::new(sender))
                    .show();
            }
            Shown::Keys => {}
        }
    }

    pub(super) fn update_pages(&mut self, message: Message) -> Result<bool, Message> {
        match message {
            Message::Emoji(emoji) => Ok(self.pick_emoji(&emoji)),
            Message::EmojiGroup(start) => Ok(self.scroll_emoji_group(start)),
            Message::EmojiLoaded(groups, recent) => Ok(self.load_emoji(groups, recent)),
            Message::EmojiRecent(recent) => Ok(self.update_emoji_recent(recent)),
            Message::Paste(text) => Ok(self.paste_entry(&text)),
            Message::Entries(entries) => Ok(self.set_clipboard_entries(entries)),
            Message::ClipboardChanged => {
                self.refresh_clipboard();
                Ok(false)
            }
            Message::ClearClipboard => Ok(self.clear_clipboard()),
            other => Err(other),
        }
    }

    pub(super) fn pages(&self, style: &Style, row_height: f32) -> View<Message> {
        let (_, _, short) = self.group();
        let letters = || look::working_key(&Key::new(Action::Page(Page::Letters), 0), &short);
        let backspace = || look::working_key(&Key::new(Action::Backspace, 0), &short);
        let active = match self.shown {
            Shown::Keys => self.grid_view(style).key(Shown::Keys),
            Shown::Emoji => self.emoji.as_ref().map_or_else(
                || self.grid_view(style).key(Shown::Keys),
                |page| {
                    page.view(row_height, letters(), backspace())
                        .key(Shown::Emoji)
                },
            ),
            Shown::Clipboard => self.clipboard.as_ref().map_or_else(
                || self.grid_view(style).key(Shown::Keys),
                |page| {
                    page.view(row_height, letters(), backspace())
                        .key(Shown::Clipboard)
                },
            ),
        };
        stack(self.shown, [active]).crossfade(Spring::QUICK).into()
    }

    fn pick_emoji(&mut self, emoji: &str) -> bool {
        let before_shift = self.shift;
        let had_strip = self.strip.is_some();
        self.type_text(emoji);
        let mut changed = self.shift != before_shift || had_strip != self.strip.is_some();
        if !self.restricted() {
            self.recent_writer.keep(emoji);
            if let Some(page) = &mut self.emoji {
                changed |= page.pick(emoji) && self.shown == Shown::Emoji;
            }
        }
        changed
    }

    fn scroll_emoji_group(&mut self, start: usize) -> bool {
        let Some(page) = &mut self.emoji else {
            return false;
        };
        page.scroll_to(start);
        self.shown == Shown::Emoji
    }

    fn load_emoji(&mut self, groups: Rc<Vec<EmojiGroup>>, recent: Vec<String>) -> bool {
        let Some(page) = &mut self.emoji else {
            return false;
        };
        page.set_loaded(groups, recent);
        self.shown == Shown::Emoji
    }

    fn update_emoji_recent(&mut self, recent: Vec<String>) -> bool {
        self.emoji
            .as_mut()
            .is_some_and(|page| page.set_recent(recent) && self.shown == Shown::Emoji)
    }

    fn paste_entry(&mut self, text: &str) -> bool {
        if !self.clipboard_enabled() {
            return false;
        }
        self.feedback(Haptic::Key, meridian_services::audio::KEY_PRESS);
        let before_shift = self.shift;
        let had_strip = self.strip.is_some();
        self.type_text(text);
        self.shift != before_shift || had_strip != self.strip.is_some()
    }

    fn clear_clipboard(&mut self) -> bool {
        if !self.clipboard_enabled() {
            return false;
        }
        crate::clipboard::clear_history();
        let cleared = self.clipboard.as_mut().is_some_and(|page| {
            let had = !page.entries.is_empty();
            page.entries.clear();
            had
        });
        cleared && self.shown == Shown::Clipboard
    }

    fn set_clipboard_entries(&mut self, entries: Vec<String>) -> bool {
        if !self.clipboard_enabled() {
            return false;
        }
        let Some(page) = &mut self.clipboard else {
            return false;
        };
        page.entries = entries;
        self.shown == Shown::Clipboard
    }

    fn refresh_clipboard(&self) {
        if !self.clipboard_enabled() || self.shown != Shown::Clipboard {
            return;
        }
        if let Some(page) = &self.clipboard {
            page.show();
        }
    }
}
