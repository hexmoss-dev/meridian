//! Browsing the apps on the card: a single-row horizontally scrollable strip
//! of category filter chips under the field, then one dense flat app grid.
//! Clicking a chip filters the grid to that category; clicking it again or
//! All shows every installed app. Arrow keys move a highlight across the
//! grid, Enter starts the app, secondary press or long touch opens its menu,
//! and dragging a tile onto the dock pins it there.

use meridian_desktop::DesktopEntry;
use meridian_locale::tr;
use meridian_toolkit::{
    Align, Axis, Font, Insets, Keysym, MenuItem, Side, Spring, View, Widget, WidgetAccess,
    WidgetInput, WidgetLayout, WidgetLook, WidgetMotion, column, label, lazy_grid, menu, overlay,
    row, scroll, style::Style, surface::WidgetMaterial,
};

use super::{Card, Message, sections::Section, view};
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
const CHIPS_HEIGHT: f32 = CHIP + CHIPS_PADDING.top + CHIPS_PADDING.bottom + 1.0;
const MENU_CLEARANCE: f32 = 220.0;
// Caps staggered arrival rows so tall launcher grids settle promptly.
const MAX_ARRIVAL_ROWS: usize = 4;

pub(super) type Chosen = usize;

#[derive(Default)]
pub(super) struct GridArrival {
    seq: u64,
    active: Option<u64>,
    scroll: f32,
}

impl GridArrival {
    pub(super) fn arm(&mut self) {
        self.seq = self.seq.wrapping_add(1);
        self.active = Some(self.seq);
        self.scroll = 0.0;
    }

    pub(super) fn active(&self) -> Option<u64> {
        self.active
    }

    pub(super) fn scroll(&self) -> f32 {
        self.scroll
    }

    pub(super) fn on_drawn(&mut self) {
        self.active = None;
    }

    pub(super) fn on_scrolled(&mut self, offset: f32) {
        self.scroll = offset;
        if offset > 0.5 {
            self.active = None;
        }
    }

    pub(super) fn on_settled(&mut self, seq: u64) {
        if self.active == Some(seq) {
            self.active = None;
        }
    }

    pub(super) fn disarm(&mut self) {
        self.active = None;
    }

    pub(super) fn clear(&mut self) {
        self.active = None;
        self.scroll = 0.0;
    }
}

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
        self.arm_grid_arrival();
    }

    pub(super) fn step(&mut self, key: Keysym) {
        let count = self.shown_apps().len();
        if let Some(index) = stepped(count, self.columns(), self.tile, key) {
            self.tile = Some(index);
            self.sight += 1;
            self.grid_arrival.disarm();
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

    pub(super) fn grid_view(&self, frame: &view::Frame, style: &Style) -> View<Message> {
        let apps: std::rc::Rc<[DesktopEntry]> = self
            .shown_apps()
            .into_iter()
            .cloned()
            .collect::<Vec<_>>()
            .into();
        let columns = frame.columns;
        let width = frame.tile;
        let chosen = self.tile;
        let menu = self.tile_menu.clone();
        let pinned = crate::apps::pinned();
        let built = std::rc::Rc::clone(&apps);
        let motion_style = style.motion_style;
        let arrival = self.grid_arrival.active();
        let count = apps.len();
        let animate_limit = visible_grid_tile_limit(frame.height, columns);
        let grid_top = frame.top + view::FIELD + CHIPS_HEIGHT + TOP;
        let scroll_offset = self.grid_arrival.scroll();
        let output_height = self.display().map(|output| output.height as f32);
        let mut grid = lazy_grid(columns, count, (width, TILE_HEIGHT), move |at| {
            let app = &built[at];
            let open = menu.as_deref() == Some(app.id());
            let pinned = pinned.iter().any(|pinned| pinned == app.id());
            let entrance = arrival.filter(|_| at < animate_limit).map(|seq| {
                (
                    crate::motion::launcher_tile_pose(motion_style, at, count, columns),
                    seq,
                    at == 0,
                )
            });
            let menu = open.then(|| {
                let downward =
                    tile_menu_downward(grid_top, at / columns.max(1), scroll_offset, output_height);
                tile_menu(app, pinned, motion_style, downward)
            });
            tile(app, chosen == Some(at), width, menu, entrance)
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
        .on_scrolled(Message::GridScrolled)
        .max_content_size(f32::INFINITY)
        .key(("grid", self.chip))
        .into()
    }
}

pub(super) fn visible_grid_tile_limit(frame_height: f32, columns: usize) -> usize {
    let available = (frame_height - view::FIELD - CHIPS_HEIGHT - TOP).max(TILE_HEIGHT);
    let rows = (available / TILE_HEIGHT)
        .ceil()
        .clamp(1.0, MAX_ARRIVAL_ROWS as f32) as usize;
    columns.saturating_mul(rows)
}

pub(super) fn tile_menu_downward(
    grid_top: f32,
    row: usize,
    scroll_offset: f32,
    output_height: Option<f32>,
) -> bool {
    let Some(output_height) = output_height else {
        return true;
    };
    let tile_bottom = grid_top + (row + 1) as f32 * TILE_HEIGHT - scroll_offset;
    tile_bottom + MENU_CLEARANCE <= output_height
}

/// The menu of `app`'s tile, `pinned` to the dock or not.
fn tile_menu(
    app: &DesktopEntry,
    pinned: bool,
    motion_style: meridian_motion::MotionStyle,
    downward: bool,
) -> (Side, View<Message>) {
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
    let card = menu(sections).on_key(|keystroke| {
        (keystroke.pressed && keystroke.keysym == Keysym::Escape).then_some(Message::TileMenuClosed)
    });
    let (side, anchor) = if downward {
        (Side::Bottom, crate::motion::SurfaceAnchor::Top)
    } else {
        (Side::Top, crate::motion::SurfaceAnchor::Bottom)
    };
    let card = crate::motion::apply_card_pose(card, motion_style, anchor, Spring::SWIFT);
    (side, card)
}

fn tile(
    app: &DesktopEntry,
    chosen: bool,
    width: f32,
    menu: Option<(Side, View<Message>)>,
    entrance: Option<(crate::motion::CardPose, u64, bool)>,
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
    if let Some((side, menu)) = menu {
        let gap_y = if side == Side::Bottom {
            MENU_GAP
        } else {
            -MENU_GAP
        };
        button = button
            .popover(side, menu)
            .popover_offset(0.0, gap_y)
            .on_popover_dismissed(Message::TileMenuClosed);
    }
    let mut wrapper: View<Message> = overlay![button.align(Align::Center, Align::Center)]
        .min_size(width, TILE_HEIGHT)
        .into();
    if let Some((pose, arrival, track_settle)) = entrance {
        wrapper = crate::motion::apply_arrival_pose(wrapper, pose, Spring::SMOOTH, arrival);
        if track_settle {
            wrapper = wrapper.on_settled(Message::GridSettled(arrival));
        }
    }
    wrapper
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
mod tests;
