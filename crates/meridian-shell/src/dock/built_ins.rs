//! The applets that come with the shell and show more than an icon in the
//! dock: the System Monitor's graphs in an icon's place, and Now Playing's
//! pill, there only while something plays; each with its card.

use meridian_locale::tr;
use std::collections::HashMap;

use meridian_config::groups;
use meridian_toolkit::{View, WidgetLayout, empty, style::Style};

use super::{
    APPLET_KEY, Message, Row,
    items::{Item, Kind},
};
use crate::{
    config,
    now_playing::{self, Look, Playback, Size},
    program::applet_card,
    system_monitor::{self, Choice},
    transfers::{self, TransferKey},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BuiltIn {
    Monitor,
    NowPlaying,
    Transfers,
}

impl BuiltIn {
    pub(super) fn of(instance: &str) -> Option<Self> {
        match meridian_applets::kind(instance) {
            "system-monitor" => Some(Self::Monitor),
            "now-playing" => Some(Self::NowPlaying),
            transfers::APPLET_ID => Some(Self::Transfers),
            _ => None,
        }
    }
}

fn instance_of(key: &str) -> &str {
    key.strip_prefix(APPLET_KEY).unwrap_or(key)
}

impl Row {
    pub(super) fn follow_built_ins(&mut self, placed: &[String]) {
        let panel = config::get::<groups::Panel>();
        let of = |built_in| {
            placed
                .iter()
                .filter(move |instance| BuiltIn::of(instance) == Some(built_in))
        };
        self.monitors = of(BuiltIn::Monitor)
            .map(|instance| (instance.clone(), Choice::for_instance(&panel, instance)))
            .collect::<HashMap<_, _>>();
        self.looks = of(BuiltIn::NowPlaying)
            .map(|instance| (instance.clone(), Look::for_instance(&panel, instance)))
            .collect();
        if self.monitors.is_empty() {
            self.readings = None;
        } else if self.readings.is_none() {
            let sender = self.sender.clone();
            self.readings = Some(
                self.shell
                    .monitor
                    .follow(move || sender.send(Message::Readings)),
            );
        }
        if self.looks.is_empty() {
            self.playback = None;
        } else {
            let (shell, sender, outputs) = (&self.shell, &self.sender, &self.outputs);
            self.playback
                .get_or_insert_with(|| {
                    Playback::new(&shell.media, &shell.display, sender, Message::NowPlaying)
                })
                .set_outputs(outputs);
        }
        let has_transfers = of(BuiltIn::Transfers).next().is_some();
        if !has_transfers {
            if let Some(id) = self.transfers_following.take() {
                self.shell.transfers.unfollow(id);
            }
        } else if self.transfers_following.is_none() {
            let sender = self.sender.clone();
            let id = self
                .shell
                .transfers
                .follow(move || sender.send(Message::Transfers));
            self.transfers_following = Some(id);
        }
    }

    pub(super) fn shows_built_in(&self, instance: &str) -> bool {
        match BuiltIn::of(instance) {
            Some(BuiltIn::Monitor) => true,
            Some(BuiltIn::NowPlaying) => self
                .playback
                .as_ref()
                .zip(self.looks.get(instance))
                .is_some_and(|(playback, look)| playback.shows(*look)),
            Some(BuiltIn::Transfers) => !self.shell.transfers.is_empty(),
            None => false,
        }
    }

    pub(super) fn applet_shown(&self, item: &Item, size: f32) -> View<Message> {
        let instance = instance_of(&item.key);
        if let Some(choice) = self.monitors.get(instance) {
            return system_monitor::tile(choice, &self.shell.monitor.history(), size);
        }
        if BuiltIn::of(instance) == Some(BuiltIn::Transfers) {
            return transfers::tile(&self.shell.transfers.summary(), size);
        }
        match (&self.playback, self.looks.get(instance)) {
            (Some(playback), Some(look)) => {
                let key = item.key.clone();
                playback
                    .pill(*look, Size::Dock, size)
                    .on_sized(move |width, _| Message::AppletSized(key.clone(), width))
            }
            _ => empty().min_size(size, size),
        }
    }

    pub(super) fn applet_sized(&mut self, key: &str, width: f32) {
        if let Some(item) = self.row.iter_mut().find(|item| item.key == key) {
            item.wide = Some(width);
        }
    }

    pub(super) fn applet_name(&self, key: &str) -> String {
        let instance = instance_of(key);
        if self.looks.contains_key(instance) {
            return tr!("now-playing");
        }
        if BuiltIn::of(instance) == Some(BuiltIn::Transfers) {
            return transfers::tooltip(&self.shell.transfers.summary());
        }
        self.monitors
            .get(instance)
            .map(|choice| system_monitor::tile_name(choice, &self.shell.monitor.history()))
            .unwrap_or_default()
    }

    pub(super) fn readings_came(&mut self) {
        let names: Vec<(usize, String)> = self
            .row
            .iter()
            .enumerate()
            .filter(|(_, item)| item.kind == Kind::Applet)
            .map(|(at, item)| (at, self.applet_name(&item.key)))
            .collect();
        for (at, name) in names {
            self.row[at].name = name;
        }
    }

    pub(super) fn now_playing(&mut self, event: now_playing::Event) {
        let Some(playback) = self.playback.as_mut() else {
            return;
        };
        let shown = |playback: &Playback<Message>, looks: &HashMap<String, Look>| {
            looks
                .values()
                .map(|look| playback.shows(*look))
                .collect::<Vec<_>>()
        };
        let before = shown(playback, &self.looks);
        playback.update(event);
        if self.menu.as_deref().is_some_and(|key| {
            let instance = instance_of(key);
            self.looks.contains_key(instance) && !self.shows_built_in(instance)
        }) {
            self.menu_closed();
        }
        if self
            .playback
            .as_ref()
            .is_some_and(|playback| shown(playback, &self.looks) != before)
        {
            self.refresh();
        }
    }

    pub(super) fn play_pause(&mut self, key: &str) {
        if self.looks.contains_key(instance_of(key)) {
            self.now_playing(now_playing::Event::Act(now_playing::Action::PlayPause));
        }
    }

    pub(super) fn card_shown(&mut self, key: &str, open: bool) {
        if !self.looks.contains_key(instance_of(key)) {
            return;
        }
        if let Some(playback) = self.playback.as_mut() {
            if open {
                playback.opened();
            } else {
                playback.closed();
            }
        }
    }

    pub(super) fn transfers_changed(&mut self) {
        let empty = self.shell.transfers.is_empty();
        if empty
            && self
                .menu
                .as_deref()
                .is_some_and(|key| BuiltIn::of(instance_of(key)) == Some(BuiltIn::Transfers))
        {
            self.menu_closed();
        }
        let shown = self.row.iter().any(|item| {
            item.kind == Kind::Applet
                && BuiltIn::of(instance_of(&item.key)) == Some(BuiltIn::Transfers)
        });
        if shown == empty {
            self.refresh();
        } else {
            self.readings_came();
        }
    }

    pub(super) fn pause_transfer(&mut self, key: &TransferKey) {
        self.shell.transfers.pause(key);
    }

    pub(super) fn resume_transfer(&mut self, key: &TransferKey) {
        self.shell.transfers.resume(key);
    }

    pub(super) fn cancel_transfer(&mut self, key: &TransferKey) {
        self.shell.transfers.cancel(key);
    }

    pub(super) fn open_transfer(&mut self, key: &TransferKey) {
        self.menu_closed();
        let app_id = self.shell.transfers.app_id(key);
        let token = self
            .shell
            .display
            .activation_token(app_id.as_deref())
            .unwrap_or_default();
        self.shell.transfers.open(key, &token);
    }

    pub(super) fn applet_card(&self, style: &Style, item: &Item) -> Option<View<Message>> {
        let instance = instance_of(&item.key);
        let card = if self.monitors.contains_key(instance) {
            system_monitor::card(style, &self.shell.monitor.history())
        } else if self.looks.contains_key(instance) {
            self.playback.as_ref()?.card()
        } else if BuiltIn::of(instance) == Some(BuiltIn::Transfers) {
            let entries = self.shell.transfers.entries();
            if entries.is_empty() {
                return None;
            }
            transfers::card(
                &entries,
                Message::PauseTransfer,
                Message::ResumeTransfer,
                Message::CancelTransfer,
                Message::OpenTransfer,
            )
        } else {
            return None;
        };
        Some(applet_card(card))
    }
}
