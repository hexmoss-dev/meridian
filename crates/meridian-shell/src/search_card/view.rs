use std::rc::Rc;

use meridian_config::groups;
use meridian_locale::tr;
use meridian_toolkit::{
    Align, Axis, Font, Insets, Keysym, MenuItem, Paint, Spring, View, Widget, WidgetInput,
    WidgetLayout, WidgetLook, WidgetMotion, column, empty, entry, icon, label, lazy_grid, menu,
    menu_at, overlay, row, scroll, stack,
    style::{CONTINUOUS, Style, Tier},
    surface::WidgetMaterial,
};

use super::{Card, Message, browse, results::Hit};
use crate::{apps, config, edge::Edge};

pub(super) const WIDTH: f32 = browse::COLUMNS as f32 * browse::TILE_WIDTH + 2.0 * browse::SIDES;
const TALL: f32 = 0.75;
const MARGIN: f32 = 24.0;
/// Of the card: how round it is; of its field, how tall, how far from its
/// sides, the gap after its symbol, and its font.
const RADIUS: f32 = 18.5;
pub(super) const FIELD: f32 = 54.0;
const FIELD_SIDES: f32 = 20.0;
const FIELD_SPACING: f32 = 14.0;
const FIELD_FONT: Font = Font::BODY.size(14.3);
const FIELD_SYMBOL: f32 = 16.0;
const FIELD_SYMBOL_OPACITY: f32 = 0.7;
const LINE: f32 = 0.1;
pub(super) const ROWS_PADDING: f32 = 8.0;
/// Of a row: how tall, and how far its content is from its sides. Its
/// corners bend over as far as the card's less the padding.
pub(super) const ROW: f32 = 44.0;
const ROW_SIDES: f32 = 12.0;
const ROW_SPACING: f32 = 12.0;
/// How tall the list gets before it scrolls: eight rows and the room
/// around them.
const LIST_HEIGHT: f32 = 8.0 * ROW + 2.0 * ROWS_PADDING;
const ICON: f32 = 28.0;
const SYMBOL: f32 = 18.0;
/// The mark of an app that runs sandboxed, right after its name.
const SANDBOX_MARK: &str = "package-x-generic-symbolic";
const SANDBOX_MARK_SIZE: f32 = 12.0;
const SANDBOX_MARK_SPACING: f32 = 6.0;
const KIND_FONT: Font = Font::BODY.size(9.17);
const KIND_OPACITY: f32 = 0.7;
const NONE_OPACITY: f32 = 0.6;

pub(super) struct Frame {
    width: f32,
    pub(super) top: f32,
    pub(super) height: f32,
    left: f32,
    right: f32,
    pub(super) columns: usize,
    pub(super) tile: f32,
}

impl Card {
    fn field(&self) -> View<Message> {
        field_view(&self.text, self.browsing && !self.finding())
    }

    fn parts(&self, width: f32, grows_to: Option<f32>, style: &Style) -> Vec<View<Message>> {
        let mut parts = vec![self.field()];
        if self.listed {
            let results = self
                .results(width, grows_to, style)
                .clip()
                .collapse_transition()
                .animate(Spring::SWIFT)
                .key("search-results");
            // Emptied, or before the card is drawn, the rows fold away
            // into the field, as the card closes over them.
            let results = if self.drawn && self.finding() {
                results
            } else {
                results.visible_height(0.0)
            };
            if grows_to.is_some() {
                parts.push(results);
            } else {
                parts.insert(0, results);
            }
        }
        parts
    }

    fn card(&self, frame: &Frame, style: &Style) -> View<Message> {
        let inside = if self.browsing {
            self.browse_card(frame, style)
        } else {
            column(self.parts(frame.width, Some(LIST_HEIGHT), style)).into()
        };
        card_frame(frame.width, inside, style)
    }

    fn browse_card(&self, frame: &Frame, style: &Style) -> View<Message> {
        let line = empty()
            .min_size(0.0, 1.0)
            .background(Paint::Foreground(LINE));
        let browse_body: View<Message> = column![self.chips(), line, self.grid_view(frame, style),]
            .key("browse")
            .into();
        let results_body: View<Message> = if self.finding() || self.listed {
            self.results(frame.width, Some(f32::INFINITY), style)
        } else {
            empty()
        }
        .key("results");
        let active = if self.finding() { "results" } else { "browse" };
        let body = stack(active, [browse_body, results_body])
            .crossfade(Spring::QUICK)
            .expand();
        column![self.field(), body]
            .min_size(frame.width, frame.height)
            .max_width(frame.width)
            .max_height(frame.height)
            .into()
    }

    /// Where the card goes on the display it is on: as wide as seven tiles
    /// where the display is as wide, and browsing three quarters as tall,
    /// centered in the room between the bar and the dock. Opened as Search
    /// its top is where it would be browsing, so that the field is in one
    /// place whichever way it opened.
    pub(super) fn frame(&self) -> Frame {
        let (width, height) = self.display().map_or((WIDTH, WIDTH), |output| {
            (output.width as f32, output.height as f32)
        });
        let (left, right, below) = match self.dock {
            Some((Edge::Left, depth)) => (depth, 0.0, 0.0),
            Some((Edge::Right, depth)) => (0.0, depth, 0.0),
            Some((_, depth)) => (0.0, 0.0, depth),
            None => (0.0, 0.0, 0.0),
        };
        let above = config::get::<groups::Panel>().height as f32;
        let across = (width - left - right - 2.0 * MARGIN).max(0.0);
        let card = WIDTH.min(across).max(0.0);
        let room = (height - above - below - 2.0 * MARGIN).max(FIELD);
        let tall = (card * TALL).round().clamp(FIELD, room);
        let columns = ((card - 2.0 * browse::SIDES) / browse::TILE_WIDTH)
            .floor()
            .clamp(1.0, browse::COLUMNS as f32);
        Frame {
            width: card,
            top: (above + MARGIN + (room - tall) / 2.0).floor(),
            height: tall,
            left,
            right,
            columns: columns as usize,
            tile: ((card - 2.0 * browse::SIDES) / columns).floor(),
        }
    }

    pub(super) fn placed_card(&self, style: &Style) -> View<Message> {
        let frame = self.frame();
        let spring = crate::motion::search_card_spring(self.browsing);
        let pose = if self.browsing {
            crate::motion::launcher_card_pose(style.motion_style)
        } else {
            crate::motion::card_pose(style.motion_style, crate::motion::SurfaceAnchor::Top)
        };
        let card = self
            .card(&frame, style)
            .absorbs_presses()
            .align(Align::Center, Align::Start)
            .margin(Insets {
                top: frame.top,
                left: frame.left,
                right: frame.right,
                ..Insets::default()
            });
        crate::motion::apply_fade_pose(card, pose, spring)
    }

    fn results(&self, width: f32, grows_to: Option<f32>, style: &Style) -> View<Message> {
        let list: View<Message> = if self.hits.is_empty() {
            label(tr!("nothing-found"))
                .opacity(NONE_OPACITY)
                .min_size(0.0, ROW)
                .align(Align::Center, Align::Center)
                .into()
        } else {
            let (hits, selected, radius) =
                (Rc::clone(&self.hits), self.selected, row_radius(style));
            lazy_grid(
                1,
                hits.len(),
                (width - 2.0 * ROWS_PADDING, ROW),
                move |at| hit_row(&hits[at], at, at == selected, radius),
            )
            .scroll_into_view(selected, selected, self.sight)
            .into()
        };
        let list = scroll(Axis::Down, overlay![list.margin(Insets::all(ROWS_PADDING))]);
        let line = empty()
            .min_size(0.0, 1.0)
            .background(Paint::Foreground(LINE));
        match grows_to {
            Some(most) => column![line, list.max_content_size(most)].into(),
            None => column![list.max_content_size(f32::INFINITY), line].into(),
        }
    }

    pub(super) fn menu(&self, style: &Style) -> Option<View<Message>> {
        let (at, x, y) = self.menu?;
        let app = self.hits.get(at).and_then(Hit::app)?;
        let pinned = Some(apps::pinned().iter().any(|id| id == app.id()));
        let sections = apps::app_menu_items(
            app,
            vec![MenuItem::new(tr!("open"), Message::Chose(at))],
            pinned,
            Vec::new(),
            move |choice| Message::AppChose(at, choice),
        );
        let downward = self
            .display()
            .is_none_or(|output| y * 2.0 <= output.height as f32);
        let anchor = if downward {
            crate::motion::SurfaceAnchor::Top
        } else {
            crate::motion::SurfaceAnchor::Bottom
        };
        let card = crate::motion::apply_card_pose(
            menu(sections),
            style.motion_style,
            anchor,
            Spring::SWIFT,
        );
        Some(menu_at((x, y), downward, card, Message::MenuClosed))
    }
}

fn corner_divisor(style: &Style) -> f32 {
    if style.simple_corners {
        1.0
    } else {
        CONTINUOUS
    }
}

fn card_radius(style: &Style) -> f32 {
    let max_outer = (FIELD / 2.0) / corner_divisor(style);
    (RADIUS * style.corner_scale).min(max_outer)
}

pub(super) fn row_radius(style: &Style) -> f32 {
    (card_radius(style) - ROWS_PADDING / corner_divisor(style)).max(0.0)
}

pub(super) fn field_view(text: &str, stepping: bool) -> View<Message> {
    let parts: Vec<View<Message>> = vec![
        icon("system-search-symbolic", FIELD_SYMBOL)
            .opacity(FIELD_SYMBOL_OPACITY)
            .align(Align::Center, Align::Center)
            .into(),
        entry(text)
            .font(FIELD_FONT)
            .placeholder(tr!("search"))
            .no_focus_ring()
            .autofocus()
            .on_input(|text| Message::Typed(text.clone()))
            .on_key(move |keystroke| {
                if !keystroke.pressed {
                    return None;
                }
                let back_tab = keystroke.keysym == Keysym::ISO_Left_Tab
                    || (keystroke.keysym == Keysym::Tab && keystroke.modifiers.shift);
                match keystroke.keysym {
                    Keysym::Escape => Some(Message::Close),
                    _ if back_tab && stepping => Some(Message::Step(Keysym::Left)),
                    Keysym::Tab if stepping => Some(Message::Step(Keysym::Right)),
                    _ if back_tab => Some(Message::Move(-1)),
                    key @ (Keysym::Left | Keysym::Right | Keysym::Up | Keysym::Down)
                        if stepping =>
                    {
                        Some(Message::Step(key))
                    }
                    Keysym::Down | Keysym::Tab => Some(Message::Move(1)),
                    Keysym::Up => Some(Message::Move(-1)),
                    Keysym::Return | Keysym::KP_Enter => Some(Message::Choose),
                    _ => None,
                }
            })
            .expand_width()
            .align(Align::Fill, Align::Center)
            .into(),
    ];
    row(parts)
        .spacing(FIELD_SPACING)
        .min_size(0.0, FIELD)
        .margin(Insets {
            left: FIELD_SIDES,
            right: FIELD_SIDES,
            ..Insets::default()
        })
        .into()
}

pub(super) fn card_frame<M: 'static>(width: f32, inside: View<M>, style: &Style) -> View<M> {
    let radius = card_radius(style);
    // Cut to the card inside it, which would cut off its own shadow.
    let inside = inside.exact_radius(radius).clip().animate(Spring::SWIFT);
    overlay![inside]
        .min_size(width, 0.0)
        .exact_radius(radius)
        .part(Tier::Card)
        .animate(Spring::SWIFT)
        .key("search-card")
        .into()
}

pub(super) fn hit_row(hit: &Hit, at: usize, chosen: bool, radius: f32) -> View<Message> {
    let size = if hit.symbolic() { SYMBOL } else { ICON };
    let mut named: Vec<View<_>> = vec![
        label(hit.title.clone())
            .ellipsize()
            .align(Align::Start, Align::Center)
            .into(),
    ];
    if hit.app().is_some_and(apps::sandboxed) {
        named.push(
            icon(SANDBOX_MARK, SANDBOX_MARK_SIZE)
                .opacity(KIND_OPACITY)
                .align(Align::Center, Align::Center)
                .into(),
        );
    }
    let content = row![
        overlay![hit.icon.view(size).align(Align::Center, Align::Center)].min_size(ICON, 0.0),
        row(named).spacing(SANDBOX_MARK_SPACING).expand_width(),
        label(tr!(hit.kind))
            .font(KIND_FONT)
            .opacity(KIND_OPACITY)
            .align(Align::End, Align::Center),
    ]
    .spacing(ROW_SPACING)
    .margin(Insets {
        left: ROW_SIDES,
        right: ROW_SIDES,
        ..Insets::default()
    });
    let row = overlay![content]
        .exact_radius(radius)
        .list_item(chosen)
        .on_press(Message::Chose(at));
    if hit.app().is_some() {
        row.on_secondary_press(move |x, y| Message::Menu(at, x, y))
            .into()
    } else {
        row.into()
    }
}
