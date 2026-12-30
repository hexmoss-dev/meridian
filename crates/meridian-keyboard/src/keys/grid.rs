use meridian_toolkit::{
    View, Widget, WidgetInput, WidgetLayout, grid, overlay, row, style::Style, surface::Output,
};

use super::{Built, Grid, Keys, Message, Placed, place, press};
use crate::{
    kept::{Mode, Side},
    layout::{self, Action, Extras, Key},
    seat::Purpose,
};

impl Keys {
    pub(super) fn show_page(&mut self) -> bool {
        self.rebuild_page(true)
    }

    pub(super) fn show_page_keeping_presses(&mut self) {
        let _ = self.rebuild_page(false);
    }

    fn rebuild_page(&mut self, clear_presses: bool) -> bool {
        let (group, layouts, short) = self.group();
        let field = self.seat.field();
        let kept = self.kept.extras();
        let extras = Extras {
            keys: kept.keys || field.active && field.purpose == Purpose::Terminal,
            ..kept
        };
        let split = self.mode == Mode::Split;
        let key = (
            self.seat.keymap_generation(),
            group,
            layouts,
            short.clone(),
            self.page,
            extras,
            split,
        );
        self.extras = extras;
        if self.page_key.as_ref() == Some(&key) {
            return false;
        }
        let letters = self.seat.letters(group);
        let rows = layout::page(self.page, &letters, layouts, self.extras);
        let built = (rows, short, split);
        let changed = self.built.as_ref() != Some(&built);
        if changed {
            self.build(&built, clear_presses);
            self.built = Some(built);
        }
        self.page_key = Some(key);
        changed
    }

    fn build(&mut self, (rows, _, split): &Built, clear_presses: bool) {
        self.glide.cancel();
        let new_grid = build_grid(rows, *split, self.grid.size);
        let old_grid = std::mem::replace(&mut self.grid, new_grid);
        if clear_presses {
            self.let_go_of_presses();
        } else {
            self.remap_presses(&old_grid);
        }
        self.letter_keys = None;
    }

    pub(super) fn grid_view(&self, style: &Style) -> View<Message> {
        let (_, _, short) = self.group();
        let upper = self.upper();
        let down = self.held_down();
        let cells = self.grid.keys.iter().enumerate().map(|(index, placed)| {
            let pressed = self.presses.iter().any(|press| {
                (press.pressed && press.key == Some(index)) || press.chord_target == Some(index)
            });
            let mut key = self
                .key_view(style, &placed.key, &short, upper, &down, pressed)
                .key(index)
                .cell(
                    placed.column as usize,
                    placed.row as usize,
                    placed.span as usize,
                    1,
                );
            if let Some(offered) = self.offered.as_ref().filter(|offered| offered.key == index) {
                key = press::offering(key, offered);
            }
            key
        });
        let keys = grid(cells)
            .grid_homogeneous(true, true)
            .expand()
            .key("keys");
        overlay![keys, ..self.trail(style)]
            .expand()
            .on_placed(Message::GridPlaced)
            .on_touch(|touch| Some(Message::Finger(touch)))
            .into()
    }

    pub(super) fn body(&self, style: &Style, display: &Output, row_height: f32) -> View<Message> {
        let rows = self.extras.rows() as f32;
        let height = row_height * rows;
        let (width, expand) = match self.mode {
            Mode::Floating => (self.floating_now(display).2 as f32, true),
            Mode::Centred => (self.centred_now(display) as f32, true),
            Mode::OneHanded => (place::one_handed_width(display) as f32, false),
            Mode::Docked | Mode::Split => (0.0, true),
        };
        let pages = self
            .pages(style, row_height)
            .min_height(height)
            .max_height(height);
        let pages = if width > 0.0 {
            pages.fixed_width(width)
        } else {
            pages
        };
        let pages = if expand {
            pages.expand_width()
        } else {
            pages.no_expand()
        };
        let keys = if self.mode == Mode::OneHanded {
            let side = self.side_view();
            match self.one_handed_side {
                Side::Right => row![side, pages],
                Side::Left => row![pages, side],
            }
        } else {
            row![pages]
        };
        if self.resizing {
            overlay![keys, self.frame_view(style)].into()
        } else {
            overlay![keys].into()
        }
    }
}

pub(super) fn build_grid(rows: &[Vec<Key>], split: bool, size: (f32, f32)) -> Grid {
    let widest = rows.iter().map(|row| layout::width(row)).max().unwrap_or(0);
    let middle = widest / 2;
    let gap = if split { widest / 2 } else { 0 };
    let mut keys = Vec::new();
    for (y, row) in (0..).zip(rows) {
        let mut x = (widest - layout::width(row)) / 2;
        for key in row {
            let end = x + key.width;
            // Split, a key across the middle goes to the half most of
            // it is in, but for the space bar, which both halves have.
            let pieces = if gap == 0 || end <= middle {
                vec![(x, key.width)]
            } else if key.action == Action::Space && x < middle {
                vec![(x, middle - x), (middle + gap, end - middle)]
            } else if x + key.width / 2 < middle {
                vec![(x, key.width)]
            } else {
                vec![(x + gap, key.width)]
            };
            for (column, span) in pieces {
                keys.push(Placed {
                    key: key.clone(),
                    column,
                    span,
                    row: y,
                });
            }
            x = end;
        }
    }
    Grid {
        keys,
        columns: widest + gap,
        rows: u32::try_from(rows.len()).unwrap_or(0),
        size,
    }
}
