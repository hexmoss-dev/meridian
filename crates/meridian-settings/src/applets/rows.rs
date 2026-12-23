use std::rc::Rc;

use meridian_applets::{EVERY_DISPLAY, Lane, Place};
use meridian_config::groups;
use meridian_locale::tr;
use meridian_toolkit::{
    Align, Insets, MenuItem, Paint, ReorderItem, Side, View, Widget, WidgetAccess, WidgetInput,
    WidgetLayout, WidgetLook, column, combo_row, drag_handle, files, icon, label, list_row, menu,
    overlay, picture, row, section, switch_row, toggle_group,
};

use super::{Applets, Message, Owner};
use crate::{
    config,
    rows::row_button,
    window::{Message as Shown, Ui},
};

const GROUPS_SPACING: f32 = 24.0;

impl Applets {
    fn displays(ui: &Ui) -> Vec<(String, String)> {
        std::iter::once((EVERY_DISPLAY.to_owned(), tr!("all-displays")))
            .chain(ui.outputs().iter().map(|output| {
                let description = if output.description.is_empty() {
                    output.name.clone()
                } else {
                    output.description.clone()
                };
                (
                    output.name.clone(),
                    format!("{description} ({})", output.name),
                )
            }))
            .collect()
    }

    pub(super) fn connector(&self, ui: &Ui) -> String {
        Self::displays(ui)
            .into_iter()
            .nth(self.display)
            .map(|(connector, _)| connector)
            .unwrap_or_default()
    }

    pub(super) fn reorder_groups(&self, ui: &Ui) -> Vec<Vec<ReorderItem<String>>> {
        let connector = self.connector(ui);
        let editable = self.owner == Owner::Dock
            || connector.is_empty()
            || Self::has_own_layout(&config::get(), &connector);
        let mut groups: Vec<Vec<ReorderItem<String>>> =
            (0..Lane::ALL.len()).map(|_| Vec::new()).collect();
        for (group, instance) in self.placed(&connector) {
            if let Some(items) = groups.get_mut(group) {
                items.push(if editable {
                    ReorderItem::movable(instance)
                } else {
                    ReorderItem::pinned(instance)
                });
            }
        }
        groups
    }

    /// One reorderable card per lane.
    pub fn lane_cards(&self, ui: &Ui) -> Vec<View<Shown>> {
        let connector = self.connector(ui);
        let editable = self.owner == Owner::Dock
            || connector.is_empty()
            || Self::has_own_layout(&config::get(), &connector);
        let mut by_lane: Vec<Vec<(String, View<Shown>)>> =
            (0..Lane::ALL.len()).map(|_| Vec::new()).collect();
        for (group, instance) in self.placed(&connector) {
            if let Some(rows) = by_lane.get_mut(group) {
                let menu = ui
                    .is_open(&menu_id(&instance))
                    .then(|| self.row_menu(ui, &instance));
                let row = self.row(&instance, editable, menu);
                rows.push((instance, row));
            }
        }
        let owner = self.owner;
        by_lane
            .into_iter()
            .enumerate()
            .map(|(lane, rows)| {
                self.reorder.card(lane, rows, move |e| {
                    Shown::Applets(owner, Message::Reorder(e))
                })
            })
            .collect()
    }

    /// The row dragged, elevated over the window.
    pub fn lifted(&self) -> Option<View<Shown>> {
        self.reorder
            .lifted(|instance| self.row(instance, true, None))
    }

    fn row_menu(&self, ui: &Ui, instance: &str) -> View<Shown> {
        let item = |label: String, message: Message| {
            MenuItem::new(
                label,
                Shown::Both(Rc::from([Shown::Dismiss, self.told(message)])),
            )
        };
        let placed = self.placed(&self.connector(ui));
        let at = placed.iter().position(|(_, kept)| kept == instance);
        let lane = at.map(|at| placed[at].0);
        let in_lane = |range: &[(usize, String)]| {
            lane.is_some_and(|lane| range.iter().any(|(kept, _)| *kept == lane))
        };
        let first = at.is_none_or(|at| lane == Some(0) && !in_lane(&placed[..at]));
        let last =
            at.is_none_or(|at| lane == Some(Lane::ALL.len() - 1) && !in_lane(&placed[at + 1..]));
        let mut sections = Vec::new();
        if self.has_settings(instance) {
            sections.push(vec![item(
                tr!("settings"),
                Message::Settings(instance.to_owned()),
            )]);
        }
        sections.push(vec![
            item(tr!("move-up"), Message::Step(instance.to_owned(), true)).enabled(!first),
            item(tr!("move-down"), Message::Step(instance.to_owned(), false)).enabled(!last),
        ]);
        let lanes = [
            tr!("move-to-start"),
            tr!("move-to-centre"),
            tr!("move-to-end"),
        ];
        sections.push(
            lanes
                .into_iter()
                .enumerate()
                .map(|(index, label)| {
                    item(label, Message::ToLane(instance.to_owned(), index))
                        .enabled(lane != Some(index))
                })
                .collect(),
        );
        let (other, label) = match self.owner {
            Owner::Panel => (Place::Dock, tr!("move-to-dock")),
            Owner::Dock => (Place::Panel, tr!("move-to-panel")),
        };
        if self.fits_in(other, instance) {
            sections.push(vec![item(label, Message::MoveOver(instance.to_owned()))]);
        }
        menu(sections)
    }

    fn fits_in(&self, place: Place, instance: &str) -> bool {
        let kind = meridian_applets::kind(instance);
        let Some(offered) = self
            .offered(place)
            .into_iter()
            .find(|offered| offered.id == kind)
        else {
            return false;
        };
        let there = match place {
            Place::Panel => meridian_applets::layouts(&config::get())
                .values()
                .flatten()
                .any(|placement| placement.kind() == kind),
            Place::Dock => meridian_applets::dock_applets(&config::get())
                .iter()
                .any(|placed| meridian_applets::kind(placed) == kind),
        };
        !(offered.once && there)
    }

    fn has_settings(&self, instance: &str) -> bool {
        self.offered_as(meridian_applets::kind(instance))
            .is_some_and(|offered| {
                !offered.settings.is_empty()
                    || ["window", "show-apps", "apps", "minimized"].contains(&offered.id.as_str())
            })
    }

    fn row(&self, instance: &str, editable: bool, menu: Option<View<Shown>>) -> View<Shown> {
        let kind = meridian_applets::kind(instance);
        let offered = self.offered_as(kind);
        let title = offered
            .as_ref()
            .map_or_else(|| kind.to_owned(), |offered| offered.name.clone());
        let subtitle = offered
            .as_ref()
            .map_or_else(|| tr!("not-found"), |offered| offered.description.clone());
        let mut prefixes: Vec<View<_>> = vec![drag_handle()];
        if let Some(offered) = &offered {
            prefixes.push(applet_icon(&offered.icon));
        }
        let mut more = row_button(
            "view-more-symbolic",
            &tr!("menu"),
            Shown::Open(menu_id(instance)),
        );
        if let Some(menu) = menu {
            more = more
                .popover(Side::Bottom, menu)
                .on_popover_dismissed(Shown::Dismiss);
        }
        let remove = row_button(
            "list-remove-symbolic",
            &tr!("remove"),
            self.told(Message::Remove(instance.to_owned())),
        );
        let row = list_row(title)
            .subtitle(subtitle)
            .prefixes(prefixes)
            .suffix(more)
            .suffix(remove);
        let row = if editable {
            row.shortcut(
                "<Alt>Up",
                self.told(Message::Step(instance.to_owned(), true)),
            )
            .shortcut(
                "<Alt>Down",
                self.told(Message::Step(instance.to_owned(), false)),
            )
        } else {
            row.enabled(false)
        };
        row.key(instance.to_owned()).into()
    }

    /// The groups of applets stacked together.
    pub fn area(groups: Vec<View<Shown>>) -> View<Shown> {
        column(groups)
            .spacing(GROUPS_SPACING)
            .key("applets-area")
            .into()
    }

    /// The display row and whether it has applets of its own, while there
    /// is more than one display.
    pub fn display_group(&self, ui: &Ui) -> Option<View<Shown>> {
        let displays = Self::displays(ui);
        if displays.len() <= 2 {
            return None;
        }
        let labels: Vec<String> = displays.iter().map(|(_, label)| label.clone()).collect();
        let owner = self.owner;
        let mut rows = vec![View::from(
            combo_row(
                tr!("display"),
                &labels,
                self.display.min(labels.len() - 1),
                move |at| Shown::Applets(owner, Message::Display(at)),
            )
            .key("display"),
        )];
        let connector = self.connector(ui);
        if !connector.is_empty() {
            let own = Self::has_own_layout(&config::get(), &connector);
            rows.push(
                switch_row(
                    tr!("applets-of-its-own"),
                    own,
                    self.told(Message::OwnLayout(!own)),
                )
                .subtitle(tr!("otherwise-it-has-those-of-every"))
                .key("own")
                .into(),
            );
        }
        Some(section("").rows(rows).key("applets-display").into())
    }

    /// The button resetting the applets to those out of the box.
    pub fn reset_button(&self) -> View<Shown> {
        flat_button(
            None,
            Some(tr!("reset-to-defaults")),
            "",
            self.told(Message::Reset),
        )
        .key("reset")
    }

    /// The button adding an applet to `lane`, or to the dock.
    pub fn add_button(&self, lane: Option<Lane>) -> View<Shown> {
        flat_button(
            Some("list-add-symbolic"),
            None,
            &tr!("add-applet"),
            self.told(Message::Pick(lane)),
        )
        .key(("add", lane.map(Lane::index)))
    }
}

fn menu_id(instance: &str) -> String {
    format!("applet-menu:{instance}")
}

pub(super) fn applet_icon<M>(name: &str) -> View<M> {
    const SIZE: f32 = 16.0;
    if name.starts_with('/') {
        picture(name).min_size(SIZE, SIZE)
    } else {
        icon(name, SIZE).into()
    }
}

/// A flat button with an icon, words, or both, `tooltip` saying what it
/// does unless empty.
pub fn flat_button(
    icon_name: Option<&str>,
    text: Option<String>,
    tooltip: &str,
    pressed: Shown,
) -> View<Shown> {
    let mut content: Vec<View<_>> = Vec::new();
    if let Some(name) = icon_name {
        content.push(icon(name, 16.0).align(Align::Center, Align::Center).into());
    }
    if let Some(text) = text {
        content.push(
            label(text)
                .font(meridian_toolkit::Font::HEADING)
                .align(Align::Center, Align::Center)
                .into(),
        );
    }
    let sides = if content.len() == 1 && icon_name.is_some() {
        9.0
    } else {
        10.0
    };
    let metrics = meridian_toolkit::density_metrics();
    let button = overlay![row(content).spacing(6.0).margin(Insets {
        left: sides,
        right: sides,
        ..Insets::default()
    })]
    .min_size(metrics.regular_button, metrics.regular_button)
    .radius(metrics.regular_button_radius)
    .hover_background(Paint::Foreground(0.07))
    .pressed_background(Paint::Foreground(0.16))
    .on_press(pressed)
    .align(Align::Center, Align::Center);
    if tooltip.is_empty() {
        button.into()
    } else {
        button.tooltip(tooltip).into()
    }
}

/// A row choosing the icon of Show Apps: one of a few, the distribution's
/// logo, or an image.
pub(super) fn launcher_icon_row() -> View<Shown> {
    let mut presets = vec![
        ("meridian".to_owned(), "Meridian".to_owned()),
        ("view-app-grid-symbolic".to_owned(), tr!("grid")),
        ("view-grid-symbolic".to_owned(), tr!("squares")),
        ("open-menu-symbolic".to_owned(), tr!("menu")),
    ];
    if let Some(logo) = meridian_desktop::system::os_info("LOGO") {
        let distribution =
            meridian_desktop::system::os_info("NAME").unwrap_or_else(|| tr!("distribution"));
        presets.push((logo, tr!("distribution-logo", distribution = &distribution)));
    }
    let shown = config::get::<groups::Dock>().launcher_icon;
    let chosen = presets.iter().position(|(name, _)| *name == shown);
    let toggles = presets.into_iter().map(|(name, tooltip)| {
        meridian_toolkit::Toggle::custom(
            icon(name.clone(), 16.0),
            config::changing::<groups::Dock>(move |dock| dock.launcher_icon.clone_from(&name)),
        )
        .tooltip(tooltip)
    });
    // The button shows the image chosen, while it is the one in the dock.
    let image = chosen
        .is_none()
        .then(|| meridian_desktop::exec::path_of_uri(&shown))
        .flatten()
        .map_or_else(
            || icon("image-x-generic-symbolic", 16.0).into(),
            |path| meridian_toolkit::picture(path).min_size(16.0, 16.0),
        );
    let choose = Shown::Choose(Rc::new(move || {
        meridian_loop::spawn(async move {
            let chosen = files::open(files::Asked::new(tr!("choose-an-image")).filter(
                tr!("images"),
                [
                    "*.png", "*.jpg", "*.jpeg", "*.svg", "*.webp", "*.gif", "*.bmp",
                ],
            ))
            .await;
            match chosen {
                Ok(paths) => {
                    if let Some(path) = paths.first() {
                        let uri = meridian_desktop::exec::uri_of_path(path);
                        config::change::<groups::Dock>(|dock| dock.launcher_icon = uri);
                    }
                }
                Err(error) => tracing::warn!("no image chosen: {error}"),
            }
        });
    }));
    let metrics = meridian_toolkit::density_metrics();
    let choose = overlay![image.align(Align::Center, Align::Center)]
        .min_size(metrics.regular_button, metrics.regular_button)
        .radius(metrics.regular_button_radius)
        .hover_background(Paint::Foreground(0.07))
        .pressed_background(Paint::Foreground(0.16))
        .tooltip(tr!("choose-image"))
        .on_press(choose)
        .align(Align::Center, Align::Center)
        .key("choose");
    list_row(tr!("icon"))
        .suffix(toggle_group(toggles, chosen).key("icons"))
        .suffix(choose)
        .key("launcher-icon")
        .into()
}
