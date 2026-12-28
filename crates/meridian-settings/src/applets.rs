//! The applets on the panel and in the dock: the panel's layout of every
//! display, or of one with a layout of its own, and the dock's layout, in
//! their three lanes; applets added, taken off, and dragged between lanes.

mod editor;
mod rows;
mod sources;

use std::rc::Rc;

use meridian_applets::{
    EVERY_DISPLAY, Lane, Place, Placement,
    program::{Found, Unreadable},
    settings::{self as applet_settings, AppletValue},
};
use meridian_config::{Group, groups};
use meridian_locale::tr;
use meridian_toolkit::{
    Answer, Reorder, ReorderDrop, ReorderEvent, ReorderTarget, Secret, Sender, Timer,
};

pub use self::rows::flat_button;
pub(crate) use self::sources::revoke_applets;
use self::{
    editor::{Open, copy_settings},
    sources::SETTLED,
};
use crate::{
    config,
    window::{Asked, Message as Shown, Reply, Ui},
};

/// Whose applets: the panel's or the dock's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    Panel,
    Dock,
}

impl Owner {
    fn place(self) -> Place {
        match self {
            Self::Panel => Place::Panel,
            Self::Dock => Place::Dock,
        }
    }
}

#[derive(Clone)]
pub enum Message {
    Found(u64, Rc<[Found]>, Rc<[Unreadable]>),
    /// A folder applets are put in changed, and once it settled.
    Changed,
    Settled(u64),
    /// The list of applets to add, for a lane of the panel.
    Pick(Option<Lane>),
    /// An applet picked to add: its kind, and the source of a program.
    Picked(String, Option<String>),
    /// A program enabled: its kind, from a source.
    Enable(String, String),
    Place(String),
    Remove(String),
    /// An instance moved a place up, or down, in its lane, or past its
    /// end into the next.
    Step(String, bool),
    /// An instance moved to the end of a lane of the panel, by its index.
    ToLane(String, usize),
    /// An instance moved from the panel to the dock, or from the dock to
    /// the panel, its settings with it.
    MoveOver(String),
    /// A program's approval taken back, once asked and once answered.
    Revoke(String),
    RevokeNow(String),
    Reset,
    ResetNow,
    Settings(String),
    /// A setting of an instance set.
    Set(String, String, AppletValue),
    Color(String, String),
    Zones(String, String),
    /// A secret setting of an instance to be typed, by its name; the one
    /// typed, to be kept in the keyring; and the one kept to be deleted.
    AskSecret(String, String, String),
    KeepSecret(String, String, Secret),
    ClearSecret(String, String),
    Listed(Rc<[String]>),
    Search(String),
    Close,
    /// The display whose layout is shown, by its place in the list.
    Display(usize),
    OwnLayout(bool),
    Reorder(ReorderEvent<String>),
}

pub struct Applets {
    owner: Owner,
    sender: Sender<Shown>,
    found: Rc<[Found]>,
    unreadable: Rc<[Unreadable]>,
    looks: u64,
    scanning: bool,
    settled: u64,
    settling: Option<Timer>,
    following: Option<meridian_toolkit::Task>,
    shown: bool,
    open: Option<Open>,
    lane: Option<Lane>,
    zones: Option<Rc<[String]>>,
    display: usize,
    reorder: Reorder<String>,
}

impl Applets {
    pub fn new(owner: Owner, sender: &Sender<Shown>) -> Self {
        Self {
            owner,
            sender: sender.clone(),
            found: Rc::from([]),
            unreadable: Rc::from([]),
            looks: 0,
            scanning: false,
            settled: 0,
            settling: None,
            following: None,
            shown: false,
            open: None,
            lane: None,
            zones: None,
            display: 0,
            reorder: Reorder::new(),
        }
    }

    /// Hears that its page shows, or no longer does: the folders are
    /// watched only while it does, and looked in again as it comes back.
    pub fn showing(&mut self, shown: bool) {
        if std::mem::replace(&mut self.shown, shown) == shown {
            return;
        }
        if shown {
            self.look();
            self.watch();
        } else {
            self.following = None;
            self.reorder.cancel();
        }
    }

    fn told(&self, message: Message) -> Shown {
        Shown::Applets(self.owner, message)
    }

    fn has_own_layout(panel: &groups::Panel, connector: &str) -> bool {
        meridian_applets::layouts(panel).contains_key(connector)
    }

    fn layout(panel: &groups::Panel, connector: &str) -> (String, Vec<Placement>) {
        let kept = if Self::has_own_layout(panel, connector) {
            connector.to_owned()
        } else {
            EVERY_DISPLAY.to_owned()
        };
        let placements = meridian_applets::layout(panel, &kept);
        (kept, placements)
    }

    fn placed(&self, connector: &str) -> Vec<(usize, String)> {
        match self.owner {
            Owner::Panel => Self::layout(&config::get(), connector)
                .1
                .into_iter()
                .map(|placement| (placement.lane.index(), placement.instance))
                .collect(),
            Owner::Dock => meridian_applets::dock_layout(&config::get())
                .into_iter()
                .map(|placement| (placement.lane.index(), placement.instance))
                .collect(),
        }
    }

    fn keep(&self, connector: &str, placed: Vec<(usize, String)>) {
        match self.owner {
            Owner::Panel => {
                let placements: Vec<Placement> = placed
                    .into_iter()
                    .map(|(group, instance)| Placement::new(Lane::ALL[group], &instance))
                    .collect();
                let connector = connector.to_owned();
                config::change::<groups::Panel>(move |panel| {
                    let (kept, _) = Self::layout(panel, &connector);
                    meridian_applets::set_layout(panel, &kept, &placements);
                    panel.status_applets_placed = true;
                });
            }
            Owner::Dock => {
                let placements: Vec<Placement> = placed
                    .into_iter()
                    .map(|(group, instance)| Placement::new(Lane::ALL[group], &instance))
                    .collect();
                let applets = meridian_applets::dock_layout_to(&placements);
                config::change::<groups::Dock>(|dock| dock.applets = applets);
            }
        }
    }

    fn change(&self, ui: &Ui, change: impl FnOnce(&mut Vec<(usize, String)>)) {
        let connector = self.connector(ui);
        let mut placed = self.placed(&connector);
        change(&mut placed);
        self.keep(&connector, placed);
    }

    fn keep_own_layout(&self, ui: &Ui, own: bool) {
        let connector = self.connector(ui);
        if connector.is_empty() || own == Self::has_own_layout(&config::get(), &connector) {
            return;
        }
        config::change::<groups::Panel>(move |panel| {
            let mut layouts = meridian_applets::layouts(panel);
            if own {
                let every = layouts.get(EVERY_DISPLAY).cloned().unwrap_or_default();
                layouts.insert(connector, every);
            } else {
                layouts.remove(&connector);
            }
            panel.layouts = meridian_applets::layouts_to(&layouts);
        });
        Self::disable_unplaced();
    }

    fn reset(&self, ui: &Ui) {
        match self.owner {
            Owner::Panel => {
                let connector = self.connector(ui);
                config::change::<groups::Panel>(move |panel| {
                    let (kept, _) = Self::layout(panel, &connector);
                    let others = panel.layouts.keys().any(|display| display != EVERY_DISPLAY);
                    // With no display laid out on its own, the panel goes
                    // back to following this device's layout.
                    if kept == EVERY_DISPLAY && !others {
                        panel.layouts =
                            groups::Panel::default_on(meridian_device::current()).layouts;
                        panel.status_applets_placed = false;
                    } else {
                        meridian_applets::set_layout(
                            panel,
                            &kept,
                            &meridian_applets::default_layout(),
                        );
                        panel.status_applets_placed = true;
                    }
                });
            }
            Owner::Dock => {
                let applets = groups::Dock::default_on(meridian_device::current()).applets;
                config::change::<groups::Dock>(|dock| dock.applets = applets);
            }
        }
    }

    fn forget_unplaced(instance: &str) {
        let (mut panel, dock) = (
            config::get::<groups::Panel>(),
            config::get::<groups::Dock>(),
        );
        if meridian_applets::placed_anywhere(&panel, &dock, |placed| placed == instance) {
            return;
        }
        let kept_secrets = applet_settings::remove(&mut panel, instance);
        let removed = instance.to_owned();
        config::change::<groups::Panel>(move |panel| {
            if !meridian_applets::placed_anywhere(panel, &dock, |placed| placed == removed) {
                applet_settings::remove(panel, &removed);
            }
        });
        applet_settings::forget_storage(instance, kept_secrets);
    }

    /// Moves `instance` from the panel to the end of the dock, or from
    /// the dock to the end of the panel every display without a layout of
    /// its own shows. Placed nowhere else, it goes on as it is; otherwise
    /// it goes over as another instance, its settings and secrets copied.
    fn move_over(&self, ui: &Ui, instance: &str) {
        self.change(ui, |placed| placed.retain(|(_, kept)| kept != instance));
        let kind = meridian_applets::kind(instance);
        let mut anywhere = meridian_applets::instances_anywhere(&config::get(), &config::get());
        let moved = if anywhere.iter().any(|placed| placed == instance) {
            let named = meridian_applets::new_instance(kind, anywhere.iter().map(String::as_str));
            anywhere.push(named.clone());
            copy_settings(&self.sender, instance, &named);
            named
        } else {
            instance.to_owned()
        };
        match self.owner {
            Owner::Panel => {
                let mut placements = meridian_applets::dock_layout(&config::get());
                placements.push(Placement::new(Lane::Center, &moved));
                let applets = meridian_applets::dock_layout_to(&placements);
                config::change::<groups::Dock>(|dock| dock.applets = applets);
            }
            Owner::Dock => config::change::<groups::Panel>(move |panel| {
                let mut placements = meridian_applets::layout(panel, EVERY_DISPLAY);
                placements.push(Placement::new(Lane::End, &moved));
                meridian_applets::set_layout(panel, EVERY_DISPLAY, &placements);
            }),
        }
    }

    fn place(&self, ui: &Ui, kind: &str) {
        let lane = self.lane.map_or(0, Lane::index);
        let anywhere = meridian_applets::instances_anywhere(&config::get(), &config::get());
        self.change(ui, |placed| {
            // Named as no instance on any display or in the dock is, whose
            // settings it would share.
            let instance = meridian_applets::new_instance(
                kind,
                placed
                    .iter()
                    .map(|(_, instance)| instance.as_str())
                    .chain(anywhere.iter().map(String::as_str)),
            );
            let at = placed
                .iter()
                .rposition(|(group, _)| *group == lane)
                .map_or(placed.len(), |last| last + 1);
            placed.insert(at, (lane, instance));
        });
    }

    fn move_to(&self, ui: &Ui, instance: String, group: usize, at: usize) {
        self.change(ui, |placed| {
            move_placed(placed, instance, group, at);
        });
    }

    fn has_visible_dialog(&self) -> bool {
        match &self.open {
            Some(Open::Settings(instance)) => {
                self.offered_as(meridian_applets::kind(instance)).is_some()
            }
            Some(_) => true,
            None => false,
        }
    }

    pub fn update(&mut self, ui: &Ui, message: &Shown) {
        let message = match message {
            Shown::Applets(owner, message) if *owner == self.owner => message,
            Shown::Escape if self.has_visible_dialog() => &Message::Close,
            _ => return,
        };
        if cancels_reorder(message) {
            self.reorder.cancel();
        }
        match message {
            Message::Found(look, found, unreadable) => {
                if *look == self.looks {
                    self.scanning = false;
                    self.found = Rc::clone(found);
                    self.unreadable = Rc::clone(unreadable);
                    if matches!(
                        &self.open,
                        Some(Open::Settings(instance))
                            if self.offered_as(meridian_applets::kind(instance)).is_none()
                    ) {
                        self.open = None;
                    }
                }
            }
            Message::Changed => {
                self.settled += 1;
                self.settling = Some(
                    self.sender
                        .after(SETTLED, self.told(Message::Settled(self.settled))),
                );
            }
            Message::Settled(settled) => {
                if *settled == self.settled {
                    self.settling = None;
                    self.look();
                    if self.shown {
                        self.watch();
                    }
                }
            }
            Message::Pick(lane) => {
                self.lane = *lane;
                self.open = Some(Open::Picker);
                self.look();
            }
            Message::Picked(kind, source) => {
                self.open = None;
                self.picked(ui, kind, source.as_deref());
            }
            Message::Enable(kind, source) => self.enable(kind, source),
            Message::Place(kind) => self.place(ui, kind),
            Message::Remove(instance) => {
                self.change(ui, |placed| placed.retain(|(_, kept)| kept != instance));
                Self::forget_unplaced(instance);
                Self::disable_unplaced();
            }
            Message::Step(instance, up) => {
                let groups = Lane::ALL.len();
                self.change(ui, |placed| step(placed, groups, instance, *up));
            }
            Message::ToLane(instance, lane) => self.move_to_lane(ui, instance, *lane),
            Message::MoveOver(instance) => self.move_over(ui, instance),
            Message::Revoke(id) => self.confirm_revoke(id),
            Message::RevokeNow(id) => Self::revoke_now(id),
            Message::Reset => self.confirm_reset(),
            Message::ResetNow => {
                self.reset(ui);
                Self::disable_unplaced();
            }
            Message::Settings(instance) => {
                if self.scanning || self.offered_as(meridian_applets::kind(instance)).is_some() {
                    self.open = Some(Open::Settings(instance.clone()));
                }
            }
            Message::AskSecret(instance, key, name) => self.ask_secret(instance, key, name),
            Message::KeepSecret(instance, key, secret) => {
                self.keep_secret(instance, key, Some(secret.clone()));
            }
            Message::ClearSecret(instance, key) => self.keep_secret(instance, key, None),
            Message::Set(instance, key, value) => self.apply_setting(instance, key, value),
            Message::Color(instance, key) => {
                self.open = Some(Open::Color {
                    instance: instance.clone(),
                    key: key.clone(),
                });
            }
            Message::Zones(instance, key) => self.open_zones(instance, key),
            Message::Listed(zones) => self.zones = Some(Rc::clone(zones)),
            Message::Search(text) => {
                if let Some(Open::Zones { search, .. }) = &mut self.open {
                    search.clone_from(text);
                }
            }
            Message::Close => self.close_dialog(),
            Message::Display(at) => self.display = *at,
            Message::OwnLayout(own) => self.keep_own_layout(ui, *own),
            Message::Reorder(event) => self.apply_reorder(ui, event),
        }
    }

    fn move_to_lane(&self, ui: &Ui, instance: &str, lane: usize) {
        self.change(ui, |placed| {
            if let Some(at) = placed.iter().position(|(_, kept)| kept == instance) {
                let (_, moved) = placed.remove(at);
                let end = placed
                    .iter()
                    .rposition(|(group, _)| *group <= lane)
                    .map_or(0, |last| last + 1);
                placed.insert(end, (lane, moved));
            }
        });
    }

    fn confirm_reset(&self) {
        self.sender.send(Shown::Ask(Rc::new(Asked::new(
            tr!("reset-the-applets"),
            tr!("the-default-applets-go-back-in"),
            vec![
                Reply::close(tr!("cancel")),
                Reply::new(
                    tr!("reset"),
                    Answer::Destructive,
                    self.told(Message::ResetNow),
                ),
            ],
        ))));
    }

    fn apply_reorder(&mut self, ui: &Ui, event: &ReorderEvent<String>) {
        let groups = self.reorder_groups(ui);
        if let Some(ReorderDrop {
            item: instance,
            target: ReorderTarget::Slot { group, index: at },
            ..
        }) = self.reorder.update(event, &groups)
        {
            self.move_to(ui, instance, group, at);
        }
    }
}

fn cancels_reorder(message: &Message) -> bool {
    matches!(
        message,
        Message::Place(_)
            | Message::Remove(_)
            | Message::Step(..)
            | Message::ToLane(..)
            | Message::MoveOver(_)
            | Message::ResetNow
            | Message::Display(_)
            | Message::OwnLayout(_)
    )
}

fn move_placed(placed: &mut Vec<(usize, String)>, instance: String, group: usize, at: usize) {
    if !placed.iter().any(|(_, kept)| *kept == instance) {
        return;
    }
    placed.retain(|(_, kept)| *kept != instance);
    let mut seen = 0;
    let to = placed
        .iter()
        .position(|(kept, _)| {
            if *kept == group {
                seen += 1;
                seen > at
            } else {
                false
            }
        })
        .or_else(|| {
            placed
                .iter()
                .rposition(|(kept, _)| *kept == group)
                .map(|last| last + 1)
        })
        .unwrap_or_else(|| {
            placed
                .iter()
                .position(|(kept, _)| *kept > group)
                .unwrap_or(placed.len())
        });
    placed.insert(to, (group, instance));
}

fn step(placed: &mut Vec<(usize, String)>, groups: usize, instance: &str, up: bool) {
    let Some(at) = placed.iter().position(|(_, kept)| kept == instance) else {
        return;
    };
    let group = placed[at].0;
    let beside = if up {
        placed[..at].iter().rposition(|(kept, _)| *kept == group)
    } else {
        placed[at + 1..]
            .iter()
            .position(|(kept, _)| *kept == group)
            .map(|after| at + 1 + after)
    };
    if let Some(beside) = beside {
        placed.swap(at, beside);
        return;
    }
    let next = if up {
        group.checked_sub(1)
    } else {
        Some(group + 1).filter(|next| *next < groups)
    };
    let Some(next) = next else {
        return;
    };
    let (_, moved) = placed.remove(at);
    // Kept in the order of the groups.
    let into = if up {
        placed
            .iter()
            .rposition(|(kept, _)| *kept <= next)
            .map_or(0, |last| last + 1)
    } else {
        placed
            .iter()
            .position(|(kept, _)| *kept >= next)
            .unwrap_or(placed.len())
    };
    placed.insert(into, (next, moved));
}

#[cfg(test)]
mod tests;
