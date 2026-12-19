//! Browsing the apps on the card: a single-row horizontally scrollable strip
//! of category filter chips under the field, then one dense flat app grid.
//! Clicking a chip filters the grid to that category; clicking it again or
//! All shows every installed app. Arrow keys move a highlight across the
//! grid, Enter starts the app, secondary press or long touch opens its menu,
//! and dragging a tile onto the dock pins it there.

use meridian_desktop::DesktopEntry;
use meridian_locale::tr;
use meridian_toolkit::{
    Align, Axis, Font, Insets, Keysym, MenuItem, Side, View, Widget, WidgetAccess, WidgetInput,
    WidgetLayout, WidgetLook, column, label, lazy_grid, menu, overlay, row, scroll,
    surface::WidgetMaterial,
};

use super::{Card, Message, sections::Section};
use crate::apps;

pub(super) const TILE_WIDTH: f32 = 92.0;
const TILE_HEIGHT: f32 = 100.0;
pub(crate) const TILE_ICON: f32 = 56.0;
const TILE_INSET: f32 = 4.0;
const TILE_RADIUS: f32 = 14.0;
const TILE_PADDING: f32 = 6.0;
const NAME_SPACING: f32 = 6.0;
const NAME_FONT: Font = Font::SMALL;
const SANDBOX_MARK_SIZE: f32 = 14.0;
pub(super) const COLUMNS: usize = 7;
pub(super) const SIDES: f32 = 18.0;
const TOP: f32 = 12.0;
const BOTTOM: f32 = 12.0;
const CHIP: f32 = 30.0;
const CHIP_SIDES: f32 = 12.0;
const CHIP_FONT: Font = Font::SMALL;
const CHIP_SPACING: f32 = 6.0;
const CHIPS_PADDING: Insets = Insets {
    top: 2.0,
    right: SIDES,
    bottom: 12.0,
    left: SIDES,
};
const MENU_GAP: f32 = 4.0;

pub(super) type Chosen = usize;

impl Card {
    pub(super) fn shown_apps(&self) -> Vec<&DesktopEntry> {
        self.browse_apps
            .iter()
            .filter(|(section, _)| self.chip.is_none_or(|chip| chip == *section))
            .map(|(_, app)| app)
            .collect()
    }

    pub(super) fn choose_chip(&mut self, chip: Option<Section>) {
        self.chip = if self.chip == chip { None } else { chip };
        self.tile = None;
        self.tile_menu = None;
    }

    pub(super) fn step(&mut self, key: Keysym) {
        let count = self.shown_apps().len();
        if let Some(index) = stepped(count, self.columns(), self.tile, key) {
            self.tile = Some(index);
            self.sight += 1;
        }
    }

    pub(super) fn chosen_app(&self) -> Option<DesktopEntry> {
        let index = self.tile?;
        self.shown_apps().get(index).copied().cloned()
    }

    pub(super) fn columns(&self) -> usize {
        self.frame().columns
    }

    pub(super) fn chips(&self) -> View<Message> {
        let chip = |title: String, chosen: bool, pressed: Option<Section>| {
            let title = label(title)
                .font(CHIP_FONT)
                .align(Align::Center, Align::Center)
                .margin(Insets {
                    left: CHIP_SIDES,
                    right: CHIP_SIDES,
                    ..Insets::default()
                });
            let chip = overlay![title]
                .min_size(0.0, CHIP)
                .radius(meridian_toolkit::style::control_radius(CHIP))
                .focusable(false)
                .on_press(Message::Chip(pressed));
            if chosen {
                chip.chosen(true)
            } else {
                chip.control(true)
            }
        };
        let chips = std::iter::once(chip(tr!("all"), self.chip.is_none(), None)).chain(
            self.sections.iter().map(|&section| {
                chip(
                    tr!(section.title()),
                    self.chip == Some(section),
                    Some(section),
                )
            }),
        );
        scroll(
            Axis::Across,
            row(chips).spacing(CHIP_SPACING).margin(CHIPS_PADDING),
        )
        .hide_scrollbar()
        .max_content_size(f32::INFINITY)
        .into()
    }

    pub(super) fn grid_view(&self, columns: usize, width: f32) -> View<Message> {
        let apps: std::rc::Rc<[DesktopEntry]> = self
            .shown_apps()
            .into_iter()
            .cloned()
            .collect::<Vec<_>>()
            .into();
        let chosen = self.tile;
        let menu = self.tile_menu.clone();
        let pinned = crate::apps::pinned();
        let built = std::rc::Rc::clone(&apps);
        let mut grid = lazy_grid(columns, apps.len(), (width, TILE_HEIGHT), move |at| {
            let app = &built[at];
            let open = menu.as_deref() == Some(app.id());
            let pinned = pinned.iter().any(|pinned| pinned == app.id());
            tile(
                app,
                chosen == Some(at),
                width,
                open.then(|| tile_menu(app, pinned)),
            )
        });
        if let Some(index) = chosen {
            grid = grid.scroll_into_view(index, index, self.sight);
        }
        let across = columns as f32 * width;
        // Keyed by active chip so switching categories resets scroll to the top.
        scroll(
            Axis::Down,
            grid.min_size(across, 0.0)
                .max_width(across)
                .align(Align::Center, Align::Start)
                .margin(Insets {
                    top: TOP,
                    left: SIDES,
                    right: SIDES,
                    bottom: BOTTOM,
                }),
        )
        .max_content_size(f32::INFINITY)
        .key(("grid", self.chip))
        .into()
    }
}

/// The menu of `app`'s tile, `pinned` to the dock or not.
fn tile_menu(app: &DesktopEntry, pinned: bool) -> View<Message> {
    let id = app.id().to_owned();
    let mut last = Vec::new();
    if apps::page_shown_by(app).is_some() {
        last.push(MenuItem::new(
            tr!("app-details"),
            Message::Details(id.clone()),
        ));
    }
    let chosen = id.clone();
    let sections = apps::app_menu_items(
        app,
        vec![MenuItem::new(tr!("open"), Message::Start(id))],
        Some(pinned),
        last,
        move |choice| Message::TileChose(chosen.clone(), choice),
    );
    menu(sections).on_key(|keystroke| {
        (keystroke.pressed && keystroke.keysym == Keysym::Escape).then_some(Message::TileMenuClosed)
    })
}

fn tile(
    app: &DesktopEntry,
    chosen: bool,
    width: f32,
    menu: Option<View<Message>>,
) -> View<Message> {
    let icon = apps::marked(app, apps::app_icon(app, TILE_ICON), SANDBOX_MARK_SIZE);
    let name = label(app.name())
        .font(NAME_FONT)
        .ellipsize()
        .max_text_width(width - 2.0 * (TILE_INSET + TILE_PADDING))
        .align(Align::Center, Align::Start);
    let face = column![icon.align(Align::Center, Align::Start), name]
        .spacing(NAME_SPACING)
        .margin(Insets::all(TILE_PADDING));
    let id = app.id().to_owned();
    let (pressed, held) = (id.clone(), id.clone());
    let preview = app.clone();
    let mut button = overlay![face.align(Align::Center, Align::Center)]
        .min_size(width - 2.0 * TILE_INSET, TILE_HEIGHT - 2.0 * TILE_INSET)
        .radius(TILE_RADIUS)
        .icon_control(chosen)
        // The arrows choose among the tiles, and the field keeps the focus.
        .focusable(false)
        .tooltip(app.name())
        .on_press(Message::Start(id.clone()))
        .on_secondary_press(move |_, _| Message::TileMenu(pressed.clone()))
        .on_touch_long_press(Message::TileMenu(held))
        .draggable(id, move |_| apps::app_icon(&preview, TILE_ICON));
    if let Some(menu) = menu {
        button = button
            .popover(Side::Bottom, menu)
            .popover_offset(0.0, MENU_GAP)
            .on_popover_dismissed(Message::TileMenuClosed);
    }
    overlay![button.align(Align::Center, Align::Center)]
        .min_size(width, TILE_HEIGHT)
        .into()
}

fn stepped(count: usize, columns: usize, at: Option<usize>, key: Keysym) -> Option<usize> {
    if count == 0 {
        return None;
    }
    let columns = columns.max(1);
    let Some(index) = at.filter(|&index| index < count) else {
        return Some(0);
    };
    let last = count - 1;
    match key {
        Keysym::Left => index.checked_sub(1),
        Keysym::Right => (index < last).then_some(index + 1),
        Keysym::Up => (index >= columns).then(|| index - columns),
        Keysym::Down => (index / columns < last / columns).then(|| (index + columns).min(last)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use meridian_toolkit::Keysym;

    use super::stepped;

    fn step(at: usize, key: Keysym) -> Option<usize> {
        stepped(10, 7, Some(at), key)
    }

    #[test]
    fn the_first_arrow_goes_onto_the_first_app() {
        assert_eq!(stepped(10, 7, None, Keysym::Down), Some(0));
        assert_eq!(stepped(0, 7, None, Keysym::Right), None);
    }

    #[test]
    fn left_and_right_step_across_the_flat_grid() {
        assert_eq!(step(0, Keysym::Left), None);
        assert_eq!(step(6, Keysym::Right), Some(7));
        assert_eq!(step(7, Keysym::Left), Some(6));
        assert_eq!(step(9, Keysym::Right), None);
    }

    #[test]
    fn up_and_down_step_by_row_and_clamp_the_last_row() {
        assert_eq!(step(1, Keysym::Down), Some(8));
        assert_eq!(step(5, Keysym::Down), Some(9));
        assert_eq!(step(8, Keysym::Down), None);
        assert_eq!(step(8, Keysym::Up), Some(1));
        assert_eq!(step(2, Keysym::Up), None);
    }
}
