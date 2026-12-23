//! Presses on the keys, read on the grid for fingers and the pointer alike:
//! multi-touch rollover commits the prior non-modifier key immediately as a
//! second finger lands while keeping modifiers and page chords active; sliding
//! from Shift or `?123` to a target key enters a single chorded character;
//! Spacebar horizontal swipes move the cursor after an axis-locked deadzone;
//! Backspace swipes left for whole words without pre-deleting a character;
//! long presses open wrapped two-row accent cards with immediate hit-testing.

use std::time::Duration;

use meridian_toolkit::{
    Align, Finger, Haptic, Insets, Phase, Placed as PopoverPlaced, Side, Timer, Touch, View,
    WidgetInput, WidgetLayout, WidgetLook, column, label, overlay, row,
    style::{Style, Tier, alpha},
    surface::{Output, WidgetMaterial},
};
use meridian_typing::{Key as Pressed, Modifiers, Named};

use super::{
    Grid, Keys, Message, Shift, Shown, holds, look,
    toolbar::{TOOLBAR_BELOW, TOOLBAR_HEIGHT},
};
use crate::layout::{Action, Control, Key, Page};

const LONG_PRESS: Duration = Duration::from_millis(400);
const NEAR: f32 = 8.0;
const GLIDE_MIN_STEP: f32 = 0.5;
const HORIZONTAL_SLOP: f32 = 18.0;
const VERTICAL_SLOP: f32 = 12.0;
const SPACE_SWIPE_DEADZONE: f32 = 26.0;
const SPACE_AXIS_RATIO: f32 = 1.8;
const BACKSPACE_AXIS_RATIO: f32 = 1.5;
const ACCENT: (f32, f32) = (44.0, 52.0);
const ACCENT_MARGIN: f32 = 3.0;
const CARD_PADDING: f32 = 4.0;
const ACCENTS_PER_ROW: usize = 6;

/// A finger, or the pointer's button, down on the keys.
pub struct Press {
    /// Numbered so that a long press told late finds it, or none.
    id: u64,
    finger: Finger,
    pub(super) key: Option<usize>,
    from: (f32, f32),
    moved: i32,
    pub(super) done: bool,
    pub(super) pressed: bool,
    pub(super) held: Option<Timer>,
    pub(super) gliding: bool,
    pub(super) path: Vec<(f32, f32)>,
    offering: bool,
    sliding_cursor: bool,
    slide_anchor_x: f32,
    chord_page: Option<Page>,
    chord_used: bool,
    pub(super) chord_target: Option<usize>,
    slide_shift: bool,
}

/// The accents a letter held offers, over it.
pub struct Offered {
    pub(super) key: usize,
    choices: Vec<String>,
    picked: Option<usize>,
    first: Option<usize>,
    pub(super) placed: Option<PopoverPlaced>,
}

impl Keys {
    pub(super) fn finger(&mut self, touch: Touch) -> bool {
        if touch.width > 0.0 && touch.height > 0.0 {
            self.grid.size = (touch.width, touch.height);
        }
        let at = (touch.x, touch.y);
        match touch.phase {
            Phase::Down => {
                self.begin(touch.finger, at);
                true
            }
            Phase::Moved => self.moved(touch.finger, at),
            Phase::Up => self.end(touch.finger, false),
            Phase::Canceled => self.end(touch.finger, true),
        }
    }

    fn begin(&mut self, finger: Finger, at: (f32, f32)) {
        if self.put_accents_away() {
            return;
        }
        let glides: Vec<Press> = self.presses.extract_if(.., |press| press.gliding).collect();
        for glide in &glides {
            self.end_glide(glide);
        }
        self.roll_existing_presses();

        let key = self.key_at(at);
        if let Some(placed) = key.and_then(|index| self.grid.keys.get(index)) {
            let sound = crate::sound::for_action(&placed.key.action);
            self.feedback(Haptic::Key, sound);
        }
        let id = self.pressed;
        self.pressed += 1;
        let mut press = Press {
            id,
            finger,
            key,
            from: at,
            moved: 0,
            done: false,
            pressed: key.is_some(),
            held: None,
            gliding: false,
            path: vec![at],
            offering: false,
            sliding_cursor: false,
            slide_anchor_x: at.0,
            chord_page: None,
            chord_used: false,
            chord_target: None,
            slide_shift: false,
        };
        if let Some(index) = key {
            self.setup_press_key(&mut press, index, id);
        }
        self.presses.push(press);
    }

    fn roll_existing_presses(&mut self) {
        let mut rolled = Vec::new();
        for press in &mut self.presses {
            if press.chord_page.is_some() {
                press.chord_used = true;
                continue;
            }
            if press.done || press.offering || press.sliding_cursor || self.grid.holds(press.key) {
                continue;
            }
            press.done = true;
            press.held = None;
            if let Some(key) = press.key {
                rolled.push((key, press.moved));
            }
        }
        for (key, moved) in rolled {
            self.let_go_of_key(key);
            let action = self
                .grid
                .keys
                .get(key)
                .map(|placed| placed.key.action.clone());
            if action.as_ref().is_some_and(is_repeatable_action) {
                self.stop_repeat();
            }
            if action == Some(Action::Backspace) {
                self.backspace_once();
            } else {
                self.type_key(key, moved);
            }
        }
    }

    fn setup_press_key(&mut self, press: &mut Press, index: usize, id: u64) {
        let Some(placed) = self.grid.keys.get(index).map(|placed| &placed.key) else {
            return;
        };
        let offers = !placed.offers().is_empty();
        let action = placed.action.clone();
        match action {
            Action::Backspace => self.start_repeat(Action::Backspace),
            Action::Control(control) if is_repeatable_control(control) => {
                self.start_repeat(Action::Control(control));
            }
            Action::Shift => press.slide_shift = true,
            Action::Page(target) if is_chordable_page(self.page, target) => {
                press.chord_page = Some(self.page);
                press.done = true;
                press.key = None;
                press.pressed = false;
                self.page = target;
                self.show_page_keeping_presses();
            }
            Action::Text { .. } => {
                self.previewed = Some(index);
                if offers {
                    press.held = Some(self.sender.after(LONG_PRESS, Message::Held(id)));
                }
            }
            _ => {
                if offers {
                    press.held = Some(self.sender.after(LONG_PRESS, Message::Held(id)));
                }
            }
        }
    }

    fn moved(&mut self, finger: Finger, at: (f32, f32)) -> bool {
        let Some(idx) = self.presses.iter().position(|press| press.finger == finger) else {
            return false;
        };
        if self.presses[idx].offering {
            let from = self.presses[idx].from;
            return self.slide_over_accents(from, at);
        }
        if self.presses[idx].gliding {
            if glide_path_moved(&self.presses[idx].path, at) {
                self.presses[idx].path.push(at);
                return true;
            }
            return false;
        }
        if self.presses[idx].chord_page.is_some() || self.presses[idx].slide_shift {
            return self.slide_chord(idx, at);
        }
        let Some(key) = self.presses[idx].key else {
            return false;
        };
        let (dx, dy) = (
            at.0 - self.presses[idx].from.0,
            at.1 - self.presses[idx].from.1,
        );
        if dx.hypot(dy) > NEAR {
            self.presses[idx].held = None;
        }
        let done = self.presses[idx].done;
        let single_finger = self.presses.len() == 1;
        let Some(action) = self
            .grid
            .keys
            .get(key)
            .map(|placed| placed.key.action.clone())
        else {
            return false;
        };
        match action {
            Action::Space if !done => self.slide_cursor(idx, at.0, dx, dy),
            Action::Backspace => self.delete_words(idx, key, dx, dy),
            Action::Text { .. }
                if single_finger && !done && self.glides_from(key, at, dx.hypot(dy)) =>
            {
                self.begin_glide(at);
                true
            }
            _ => false,
        }
    }

    fn slide_chord(&mut self, idx: usize, at: (f32, f32)) -> bool {
        if self.presses[idx].slide_shift && self.presses[idx].done {
            return false;
        }
        let from = self.presses[idx].from;
        let moved_enough = (at.0 - from.0).hypot(at.1 - from.1) > NEAR;
        let origin_key = self.presses[idx].key;
        let target = moved_enough
            .then(|| self.key_at(at))
            .flatten()
            .filter(|&k| {
                Some(k) != origin_key
                    && self.grid.keys.get(k).is_some_and(|placed| {
                        !matches!(placed.key.action, Action::Shift | Action::Page(_))
                    })
            });
        let changed = self.presses[idx].chord_target != target;
        self.presses[idx].chord_target = target;
        if changed {
            self.previewed = target.filter(|&k| {
                self.grid
                    .keys
                    .get(k)
                    .is_some_and(|placed| matches!(placed.key.action, Action::Text { .. }))
            });
        }
        changed
    }

    fn slide_cursor(&mut self, idx: usize, x: f32, dx: f32, dy: f32) -> bool {
        let step_px = self.space_step_px();
        let (mut anchor_x, sliding) = {
            let press = &self.presses[idx];
            (press.slide_anchor_x, press.sliding_cursor)
        };
        let delta = if sliding {
            space_cursor_delta(&mut anchor_x, x, step_px)
        } else {
            if !activates_space_swipe(dx, dy) {
                return false;
            }
            anchor_x = x;
            self.presses[idx].sliding_cursor = true;
            if dx >= 0.0 { 1 } else { -1 }
        };
        self.presses[idx].slide_anchor_x = anchor_x;
        if delta == 0 {
            return false;
        }
        let named = if delta > 0 { Named::Right } else { Named::Left };
        for _ in 0..delta.abs() {
            self.seat.press(Pressed::Named(named), Modifiers::NONE);
            self.feedback(Haptic::Key, meridian_services::audio::KEY_PRESS);
        }
        self.presses[idx].moved += delta;
        let had_glided = self.strip.as_ref().is_some_and(super::strip::Strip::glided);
        self.typed_other();
        had_glided
    }

    fn space_step_px(&self) -> f32 {
        let letter_width = self.grid.size.0 / self.grid.columns.max(1) as f32 * 4.0;
        (letter_width * 0.45).clamp(16.0, 28.0)
    }

    fn delete_words(&mut self, idx: usize, key: usize, dx: f32, dy: f32) -> bool {
        let Some(width) = self.key_width(key) else {
            return false;
        };
        let words = backspace_word_count(dx, dy, width);
        if words <= self.presses[idx].moved {
            return false;
        }
        self.stop_repeat();
        self.presses[idx].done = true;
        while self.presses[idx].moved < words {
            self.seat
                .press(Pressed::Named(Named::BackSpace), Modifiers::CONTROL);
            self.feedback(Haptic::Key, meridian_services::audio::KEY_ACTION);
            self.presses[idx].moved += 1;
        }
        let had_glided = self.strip.as_ref().is_some_and(super::strip::Strip::glided);
        self.typed_other();
        had_glided
    }

    fn end(&mut self, finger: Finger, cancelled: bool) -> bool {
        let Some(at) = self.presses.iter().position(|press| press.finger == finger) else {
            return false;
        };
        let press = self.presses.remove(at);
        if press.gliding {
            if !cancelled {
                self.end_glide(&press);
            }
            return true;
        }
        if press.offering {
            if cancelled {
                self.put_accents_away();
            } else {
                self.type_picked_accent();
            }
            return true;
        }
        if let Some(origin) = press.chord_page {
            self.finish_page_chord(origin, press.chord_target, press.chord_used, cancelled);
            return true;
        }
        if press.slide_shift
            && let Some(target) = press.chord_target
        {
            if self.previewed == Some(target) {
                self.previewed = None;
            }
            if !cancelled && !press.done {
                self.shift = Shift::Once;
                self.type_key(target, 0);
            }
            return true;
        }
        self.finish_regular_press(&press, cancelled);
        true
    }

    fn finish_page_chord(
        &mut self,
        origin: Page,
        target: Option<usize>,
        used: bool,
        cancelled: bool,
    ) {
        self.previewed = None;
        if !cancelled && let Some(index) = target {
            self.type_key(index, 0);
        }
        if target.is_some() || used || cancelled {
            self.page = origin;
            self.show_page_keeping_presses();
        }
    }

    fn finish_regular_press(&mut self, press: &Press, cancelled: bool) {
        let Some(key) = press.key else {
            return;
        };
        self.let_go_of_key(key);
        let action = self
            .grid
            .keys
            .get(key)
            .map(|placed| placed.key.action.clone());
        if action.as_ref().is_some_and(is_repeatable_action) {
            self.stop_repeat();
        }
        if cancelled || press.done || press.sliding_cursor {
            return;
        }
        if action == Some(Action::Backspace) {
            self.backspace_once();
        } else {
            self.type_key(key, press.moved);
        }
    }

    pub(super) fn mark_repeating_done(&mut self, action: &Action) {
        for press in &mut self.presses {
            if let Some(key) = press.key
                && self
                    .grid
                    .keys
                    .get(key)
                    .is_some_and(|placed| &placed.key.action == action)
            {
                press.done = true;
            }
        }
    }

    pub(super) fn held_down(&self) -> Vec<Action> {
        self.presses
            .iter()
            .filter_map(|press| self.grid.keys.get(press.key?))
            .map(|placed| placed.key.action.clone())
            .filter(holds)
            .collect()
    }

    pub(super) fn use_held_down(&mut self) {
        for press in &mut self.presses {
            if self.grid.holds(press.key) {
                press.done = true;
                if let Some(target) = press.chord_target.take()
                    && self.previewed == Some(target)
                {
                    self.previewed = None;
                }
            }
        }
    }

    pub(super) fn remap_presses(&mut self, old_grid: &Grid) {
        remap_press_list(&mut self.presses, old_grid, &self.grid);
        self.previewed = None;
        self.put_accents_away();
    }

    pub(super) fn type_key(&mut self, key: usize, moved: i32) {
        let Some(action) = self
            .grid
            .keys
            .get(key)
            .map(|placed| placed.key.action.clone())
        else {
            return;
        };
        if action == Action::Space && moved != 0 {
            return;
        }
        self.act(&action);
    }

    pub(super) fn let_go_of_presses(&mut self) {
        self.stop_repeat();
        self.presses.clear();
        self.put_accents_away();
        self.previewed = None;
    }

    pub(super) fn key_place(&self, index: usize) -> Option<(f32, f32, f32, f32)> {
        self.grid.key_place(index)
    }

    pub(super) fn key_at(&self, at: (f32, f32)) -> Option<usize> {
        hit_test_grid(&self.grid, at)
    }

    pub(super) fn let_go_of_key(&mut self, key: usize) {
        for press in &mut self.presses {
            if press.key == Some(key) {
                press.pressed = false;
            }
        }
        if self.previewed == Some(key) {
            self.previewed = None;
        }
    }

    pub(super) fn held_long(&mut self, id: u64) -> bool {
        let Some(press) = self
            .presses
            .iter_mut()
            .find(|press| press.id == id && !press.done)
        else {
            return false;
        };
        press.held = None;
        press.done = true;
        press.offering = true;
        let Some(key) = press.key else {
            return false;
        };
        self.let_go_of_key(key);
        self.feedback(Haptic::Press, meridian_services::audio::KEY_PRESS);
        let Some(placed) = self.grid.keys.get(key).map(|placed| &placed.key) else {
            return false;
        };
        let upper = self.upper();
        let choices = placed
            .offers()
            .into_iter()
            .map(|accent| {
                if upper {
                    accent.to_uppercase()
                } else {
                    accent.to_owned()
                }
            })
            .collect();
        let first = placed.digit.is_some().then_some(0);
        self.offered = Some(Offered {
            key,
            choices,
            picked: first,
            first,
            placed: None,
        });
        true
    }

    fn slide_over_accents(&mut self, from: (f32, f32), at: (f32, f32)) -> bool {
        let slid = (at.0 - from.0).hypot(at.1 - from.1) > NEAR;
        let picked = if slid {
            self.accent_at(at)
        } else {
            self.offered.as_ref().and_then(|offered| offered.first)
        };
        let Some(offered) = &mut self.offered else {
            return false;
        };
        let changed = offered.picked != picked;
        offered.picked = picked;
        changed
    }

    fn accent_at(&self, at: (f32, f32)) -> Option<usize> {
        let offered = self.offered.as_ref()?;
        let (key_x, key_y, key_w, _) = self.key_place(offered.key)?;
        let (cols, rows) = accent_grid(offered.choices.len());
        let origin = if let Some(placed) = offered.placed {
            (key_x + placed.x, key_y + placed.y)
        } else {
            let (card_w, card_h) = accent_card_size(cols, rows);
            let left =
                (key_x + (key_w - card_w) / 2.0).clamp(0.0, (self.grid.size.0 - card_w).max(0.0));
            let top = key_y - card_h - 4.0;
            (left, top)
        };
        accent_choice_at(offered.choices.len(), origin, at)
    }

    fn type_picked_accent(&mut self) {
        if let Some(picked) = self.offered.as_ref().and_then(|offered| offered.picked) {
            self.type_accent(picked);
        }
    }

    pub(super) fn type_accent(&mut self, index: usize) {
        let Some(text) = self
            .offered
            .take()
            .and_then(|offered| offered.choices.into_iter().nth(index))
        else {
            return;
        };
        self.type_text(&text);
    }

    pub(super) fn put_accents_away(&mut self) -> bool {
        self.offered.take().is_some()
    }

    /// In-surface magnified key preview positioned directly above the pressed key.
    pub(super) fn preview_overlay(&self, style: &Style, display: &Output) -> Option<View<Message>> {
        if self.shown != Shown::Keys || self.resizing || self.offered.is_some() {
            return None;
        }
        let index = self.previewed?;
        let text = previewed(&self.grid.keys.get(index)?.key, self.upper())?;
        let key_rect = self.key_place(index)?;
        let origin = (self.grid_origin_x(display), TOOLBAR_HEIGHT + TOOLBAR_BELOW);
        let rect = preview_rect(key_rect, origin, self.content_width(display));
        Some(preview_bubble(preview_label(text), rect, style))
    }
}

fn preview_rect(
    (kx, ky, kw, kh): (f32, f32, f32, f32),
    (origin_x, origin_y): (f32, f32),
    content_width: f32,
) -> (f32, f32, f32, f32) {
    let pw = (kw * 1.25).clamp(46.0, 68.0).round();
    let ph = (kh * 1.35).clamp(52.0, 74.0).round();
    let max_x = (content_width - pw).max(0.0);
    let px = (origin_x + kx + (kw - pw) / 2.0).clamp(0.0, max_x).round();
    let py = (origin_y + ky - ph + kh * 0.25).max(0.0).round();
    (px, py, pw, ph)
}

fn preview_label<M: 'static>(text: String) -> View<M> {
    label(text)
        .font(look::font(28.0).bold())
        .align(Align::Center, Align::Center)
        .into()
}

fn preview_bubble<M: 'static>(
    inner: View<M>,
    (px, py, pw, ph): (f32, f32, f32, f32),
    style: &Style,
) -> View<M> {
    overlay![inner]
        .min_size(pw, ph)
        .radius(look::CARD_RADIUS)
        .part(Tier::Menu)
        .border(1.0, alpha(style.accent.background, 0.45))
        .position(px, py)
        .align(Align::Start, Align::Start)
        .into()
}

pub(super) fn offering(key: View<Message>, offered: &Offered) -> View<Message> {
    let (cols, rows) = accent_grid(offered.choices.len());
    let build_row = |indices: std::ops::Range<usize>| {
        row(indices.map(|index| {
            let text = &offered.choices[index];
            let choice = overlay![
                label(text.clone())
                    .font(look::font(20.0))
                    .align(Align::Center, Align::Center)
            ]
            .min_size(ACCENT.0, ACCENT.1)
            .margin(Insets::all(ACCENT_MARGIN))
            .radius(look::KEY_RADIUS);
            let choice = if offered.picked == Some(index) {
                choice.held_control(true, true)
            } else {
                choice.control(true)
            };
            choice.on_press(Message::Accent(index))
        }))
    };
    let body: View<Message> = if rows == 1 {
        build_row(0..offered.choices.len())
            .margin(Insets::all(CARD_PADDING))
            .into()
    } else {
        // Put the first row (digits and primary accents) on the bottom, closest to the key.
        let top_row = build_row(cols..offered.choices.len());
        let bottom_row = build_row(0..cols);
        column![top_row, bottom_row]
            .margin(Insets::all(CARD_PADDING))
            .into()
    };
    let card = row![body].part(Tier::Menu).radius(look::CARD_RADIUS);
    key.popover(Side::Top, card)
        .on_popover_placed(Message::AccentsPlaced)
}

impl Grid {
    pub(super) fn key_place(&self, index: usize) -> Option<(f32, f32, f32, f32)> {
        let placed = self.keys.get(index)?;
        let (width, height) = self.size;
        if width <= 0.0 || height <= 0.0 || self.columns == 0 || self.rows == 0 {
            return None;
        }
        let col_w = width / self.columns as f32;
        let row_h = height / self.rows as f32;
        let left = (placed.column as f32 * col_w).round();
        let right = ((placed.column + placed.span) as f32 * col_w).round();
        let top = (placed.row as f32 * row_h).round();
        let bottom = ((placed.row + 1) as f32 * row_h).round();
        Some((
            left + look::KEY_MARGIN,
            top + look::KEY_MARGIN,
            (right - left) - 2.0 * look::KEY_MARGIN,
            (bottom - top) - 2.0 * look::KEY_MARGIN,
        ))
    }

    fn holds(&self, key: Option<usize>) -> bool {
        key.and_then(|key| self.keys.get(key))
            .is_some_and(|placed| holds(&placed.key.action))
    }
}

pub(super) fn previewed(key: &Key, upper: bool) -> Option<String> {
    match &key.action {
        Action::Text { plain, shifted } => Some(if upper { shifted } else { plain }.clone()),
        _ => None,
    }
}

fn glide_path_moved(path: &[(f32, f32)], at: (f32, f32)) -> bool {
    path.last()
        .is_none_or(|&(lx, ly)| (at.0 - lx).hypot(at.1 - ly) >= GLIDE_MIN_STEP)
}

fn remap_press_list(presses: &mut [Press], old_grid: &Grid, new_grid: &Grid) {
    for press in presses {
        press.chord_target = None;
        press.held = None;
        let Some(old_key) = press.key else {
            continue;
        };
        let mapped = (!press.done)
            .then(|| old_grid.keys.get(old_key))
            .flatten()
            .and_then(|placed| {
                new_grid
                    .keys
                    .iter()
                    .position(|candidate| candidate.key.action == placed.key.action)
            });
        press.key = mapped;
        if mapped.is_none() {
            press.pressed = false;
            press.done = true;
            press.slide_shift = false;
        }
    }
}

fn is_repeatable_control(control: Control) -> bool {
    matches!(
        control,
        Control::Left | Control::Right | Control::Up | Control::Down | Control::Delete
    )
}

fn is_repeatable_action(action: &Action) -> bool {
    matches!(action, Action::Backspace)
        || matches!(action, Action::Control(control) if is_repeatable_control(*control))
}

fn is_chordable_page(from: Page, to: Page) -> bool {
    matches!(
        (from, to),
        (Page::Letters, Page::Numbers) | (Page::Numbers, Page::Symbols)
    )
}

fn hit_test_grid(grid: &Grid, (x, y): (f32, f32)) -> Option<usize> {
    (0..grid.keys.len())
        .filter_map(|index| {
            let (left, top, width, height) = grid.key_place(index)?;
            let away_x = (left - x).max(x - left - width).max(0.0);
            let away_y = (top - y).max(y - top - height).max(0.0);
            (away_x <= HORIZONTAL_SLOP && away_y <= VERTICAL_SLOP)
                .then_some((index, away_x.hypot(away_y * 1.25)))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(index, _)| index)
}

fn activates_space_swipe(dx: f32, dy: f32) -> bool {
    dx.abs() >= SPACE_SWIPE_DEADZONE && dx.abs() >= SPACE_AXIS_RATIO * dy.abs()
}

// Bounds a single swipe gesture so extreme drag coordinates cannot flood the
// compositor with unbounded cursor or Ctrl+Backspace events.
const MAX_CURSOR_STEPS: i32 = 256;
const MAX_DELETE_WORDS: i32 = 64;

fn space_cursor_delta(anchor_x: &mut f32, x: f32, step_px: f32) -> i32 {
    if !x.is_finite() || !anchor_x.is_finite() || !step_px.is_finite() || step_px <= 0.0 {
        return 0;
    }
    let delta = ((x - *anchor_x) / step_px)
        .trunc()
        .clamp(-MAX_CURSOR_STEPS as f32, MAX_CURSOR_STEPS as f32) as i32;
    *anchor_x += delta as f32 * step_px;
    delta
}

fn backspace_word_count(dx: f32, dy: f32, key_width: f32) -> i32 {
    if !dx.is_finite() || !dy.is_finite() || !key_width.is_finite() || key_width <= 0.0 {
        return 0;
    }
    let left = -dx;
    if left < key_width * 0.45 || dx.abs() < BACKSPACE_AXIS_RATIO * dy.abs() {
        return 0;
    }
    (((left - key_width * 0.45) / key_width).floor() as i32 + 1).clamp(0, MAX_DELETE_WORDS)
}

fn accent_grid(count: usize) -> (usize, usize) {
    if count <= ACCENTS_PER_ROW {
        (count.max(1), 1)
    } else {
        (count.div_ceil(2), 2)
    }
}

fn accent_card_size(cols: usize, rows: usize) -> (f32, f32) {
    let cell_w = ACCENT.0 + 2.0 * ACCENT_MARGIN;
    let cell_h = ACCENT.1 + 2.0 * ACCENT_MARGIN;
    (
        2.0 * CARD_PADDING + cols as f32 * cell_w,
        2.0 * CARD_PADDING + rows as f32 * cell_h,
    )
}

fn accent_choice_at(count: usize, (left, top): (f32, f32), (x, y): (f32, f32)) -> Option<usize> {
    if count == 0 {
        return None;
    }
    let (cols, rows) = accent_grid(count);
    let cell_w = ACCENT.0 + 2.0 * ACCENT_MARGIN;
    let cell_h = ACCENT.1 + 2.0 * ACCENT_MARGIN;
    let bottom = top + CARD_PADDING + rows as f32 * cell_h;
    if y > bottom + ACCENT.1 {
        return None;
    }
    (0..count)
        .map(|index| {
            let (col, visual_row) = if rows == 1 {
                (index, 0)
            } else if index < cols {
                (index, 1)
            } else {
                (index - cols, 0)
            };
            let cx = left + CARD_PADDING + ACCENT_MARGIN + col as f32 * cell_w;
            let cy = top + CARD_PADDING + ACCENT_MARGIN + visual_row as f32 * cell_h;
            let dx = (cx - x).max(x - cx - ACCENT.0).max(0.0);
            let dy = (cy - y).max(y - cy - ACCENT.1).max(0.0);
            (index, dx.hypot(dy))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(index, _)| index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::Placed;

    fn sample_grid(split: bool) -> Grid {
        let mut keys = vec![
            Placed {
                key: Key::new(Action::Control(Control::Escape), 4),
                column: 0,
                span: 4,
                row: 0,
            },
            Placed {
                key: Key::new(
                    Action::Text {
                        plain: "q".into(),
                        shifted: "Q".into(),
                    },
                    4,
                ),
                column: 4,
                span: 4,
                row: 0,
            },
        ];
        let right_col = if split { 40 } else { 8 };
        keys.push(Placed {
            key: Key::new(Action::Backspace, 6),
            column: right_col,
            span: 6,
            row: 0,
        });
        Grid {
            keys,
            columns: if split { 46 } else { 14 },
            rows: 1,
            size: (if split { 920.0 } else { 280.0 }, 50.0),
        }
    }

    #[test]
    fn gutter_hit_slop_catches_edge_taps_while_split_center_void_stays_dead() {
        let docked = sample_grid(false);
        // 10 px left of the Esc visual rect still hits Esc via horizontal slop.
        assert_eq!(hit_test_grid(&docked, (-5.0, 25.0)), Some(0));
        // Right in the 6 px gutter between Esc and Q hits the nearer key.
        assert_eq!(hit_test_grid(&docked, (79.0, 25.0)), Some(0));
        assert_eq!(hit_test_grid(&docked, (81.0, 25.0)), Some(1));

        let split = sample_grid(true);
        // Center void between column 8 (160 px) and column 40 (800 px) stays dead.
        assert_eq!(hit_test_grid(&split, (480.0, 25.0)), None);
    }

    #[test]
    fn space_swipe_requires_deadzone_and_horizontal_axis_lock() {
        assert!(!activates_space_swipe(20.0, 0.0));
        assert!(!activates_space_swipe(30.0, 25.0));
        assert!(activates_space_swipe(28.0, 5.0));
        assert!(activates_space_swipe(-30.0, -8.0));
    }

    #[test]
    fn space_cursor_reversals_across_origin_are_symmetric() {
        let step = 20.0;
        let mut anchor = 200.0;
        // Swipe right 2 steps (200 -> 240).
        assert_eq!(space_cursor_delta(&mut anchor, 219.0, step), 0);
        assert_eq!(space_cursor_delta(&mut anchor, 220.0, step), 1);
        assert_eq!(space_cursor_delta(&mut anchor, 240.0, step), 1);
        assert!((anchor - 240.0).abs() < f32::EPSILON);
        // Reverse left 1 px at a time across the origin (240 -> 180): strictly 1 step per 20 px.
        let mut left_steps = 0;
        for px in (180..240).rev() {
            let delta = space_cursor_delta(&mut anchor, px as f32, step);
            assert!(delta == 0 || delta == -1, "unexpected jump {delta} at {px}");
            left_steps += delta;
        }
        assert_eq!(left_steps, -3);
        assert!((anchor - 180.0).abs() < f32::EPSILON);
        // Reverse right again across the origin (180 -> 220): strictly +1 step per 20 px.
        let mut right_steps = 0;
        for px in 181..=220 {
            let delta = space_cursor_delta(&mut anchor, px as f32, step);
            assert!(delta == 0 || delta == 1, "unexpected jump {delta} at {px}");
            right_steps += delta;
        }
        assert_eq!(right_steps, 2);
        assert!((anchor - 220.0).abs() < f32::EPSILON);
    }

    #[test]
    fn backspace_swipe_left_ignores_tiny_jitter_and_counts_words_cleanly() {
        let width = 60.0;
        assert_eq!(backspace_word_count(-10.0, 0.0, width), 0);
        assert_eq!(backspace_word_count(-35.0, 30.0, width), 0);
        assert_eq!(backspace_word_count(-30.0, 0.0, width), 1);
        assert_eq!(backspace_word_count(-95.0, 2.0, width), 2);
    }

    #[test]
    fn wide_accents_wrap_into_two_rows_with_bottom_row_primary_and_immediate_hit_test() {
        assert_eq!(accent_grid(4), (4, 1));
        assert_eq!(accent_grid(10), (5, 2));
        let origin = (100.0, 20.0);
        // Choice 0 is at the bottom-left (visual row 1, col 0); choice 5 is at top-left (visual row 0, col 0).
        let cell_w = ACCENT.0 + 2.0 * ACCENT_MARGIN;
        let cell_h = ACCENT.1 + 2.0 * ACCENT_MARGIN;
        let bottom_left = (
            origin.0 + CARD_PADDING + ACCENT_MARGIN + 10.0,
            origin.1 + CARD_PADDING + cell_h + ACCENT_MARGIN + 10.0,
        );
        let top_second = (
            origin.0 + CARD_PADDING + cell_w + ACCENT_MARGIN + 10.0,
            origin.1 + CARD_PADDING + ACCENT_MARGIN + 10.0,
        );
        assert_eq!(accent_choice_at(10, origin, bottom_left), Some(0));
        assert_eq!(accent_choice_at(10, origin, top_second), Some(6));
    }

    #[test]
    fn key_hit_test_matches_drawn_rects_across_modes_layouts_and_extras() {
        use crate::{
            keys::build_grid,
            layout::{Extras, Page, letters, page},
        };
        use xkbcommon::xkb;

        let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        for layout_name in ["us", "ua"] {
            let keymap = xkb::Keymap::new_from_names(
                &ctx,
                "evdev",
                "pc105",
                layout_name,
                "",
                None,
                xkb::KEYMAP_COMPILE_NO_FLAGS,
            )
            .expect("keymap compiles");
            let letter_rows = letters(&keymap, 0);
            for (split, width, row_h) in [
                (false, 520.0_f32, 48.0_f32),
                (false, 580.0, 48.0),
                (false, 660.0, 48.0),
                (false, 480.0, 56.0),
                (false, 1646.0, 64.0),
                (true, 1646.0, 64.0),
            ] {
                for digits in [false, true] {
                    for extra_keys in [false, true] {
                        let extras = Extras {
                            keys: extra_keys,
                            digits,
                        };
                        let rows = page(Page::Letters, &letter_rows, 2, extras);
                        let height = rows.len() as f32 * row_h;
                        let grid = build_grid(&rows, split, (width, height));
                        let col_w = width / grid.columns as f32;
                        let cell_h = height / grid.rows as f32;
                        for (index, placed) in grid.keys.iter().enumerate() {
                            let (x, y, w, h) = grid.key_place(index).expect("placed rect");
                            let expected_left =
                                (placed.column as f32 * col_w).round() + look::KEY_MARGIN;
                            let expected_right = ((placed.column + placed.span) as f32 * col_w)
                                .round()
                                - look::KEY_MARGIN;
                            let expected_top =
                                (placed.row as f32 * cell_h).round() + look::KEY_MARGIN;
                            let expected_bottom =
                                ((placed.row + 1) as f32 * cell_h).round() - look::KEY_MARGIN;
                            assert_eq!(
                                (x, y, x + w, y + h),
                                (expected_left, expected_top, expected_right, expected_bottom),
                                "{layout_name} split={split} w={width} key {index}"
                            );
                            let center = (x + w / 2.0, y + h / 2.0);
                            assert_eq!(
                                hit_test_grid(&grid, center),
                                Some(index),
                                "center hit mismatch for {layout_name} split={split} w={width} extras={extras:?} key {index}"
                            );
                        }
                    }
                }
            }
        }
        let empty = Grid::default();
        assert_eq!(empty.key_place(0), None);
    }

    #[test]
    fn preview_rect_centers_over_key_and_clamps_to_plate_bounds() {
        let origin = (0.0, TOOLBAR_HEIGHT + TOOLBAR_BELOW);
        // Interior key on row 1.
        let (px, py, pw, ph) = preview_rect((200.0, 51.0, 40.0, 42.0), origin, 580.0);
        assert_eq!((pw, ph), (50.0, 57.0));
        assert!(((px + pw / 2.0) - (200.0 + 20.0)).abs() <= 0.5);
        assert!(py > 0.0 && py < origin.1 + 51.0);

        // Left-edge key clamps x to 0; top-row key clamps y to 0.
        let (left_x, top_y, _, _) = preview_rect((3.0, 3.0, 40.0, 42.0), origin, 580.0);
        assert!(left_x.abs() < f32::EPSILON);
        assert!(top_y.abs() < f32::EPSILON);

        // Right-edge key clamps x to content_width - pw.
        let (right_x, _, right_w, _) = preview_rect((537.0, 51.0, 40.0, 42.0), origin, 580.0);
        assert!((right_x - (580.0 - right_w)).abs() < f32::EPSILON);

        // Right-side one-handed mode offsets preview by grid_origin_x.
        let (oh_x, _, oh_w, _) = preview_rect((100.0, 51.0, 40.0, 42.0), (200.0, origin.1), 680.0);
        assert!(((oh_x + oh_w / 2.0) - (200.0 + 100.0 + 20.0)).abs() <= 0.5);
    }

    #[test]
    fn preview_bubble_centers_label_horizontally_and_vertically_in_layout() {
        use meridian_toolkit::{
            Context,
            surface::{Component, LayerOptions, Surface, layer},
            testing::Driver,
        };

        #[derive(Clone)]
        enum ProbeMsg {
            Label(PopoverPlaced),
        }

        struct PreviewProbe {
            text: String,
            rect: (f32, f32, f32, f32),
            placed: Option<PopoverPlaced>,
        }

        impl Component for PreviewProbe {
            type Message = ProbeMsg;

            fn update(&mut self, message: ProbeMsg) {
                let ProbeMsg::Label(rect) = message;
                self.placed = Some(rect);
            }

            fn view(&self, cx: &Context) -> Vec<Surface<ProbeMsg>> {
                let inner = preview_label::<ProbeMsg>(self.text.clone()).on_placed(ProbeMsg::Label);
                let bubble = preview_bubble(inner, self.rect, cx.style());
                vec![layer("probe", LayerOptions::new(), overlay![bubble])]
            }
        }

        let rect = (120.0, 24.0, 56.0, 64.0);
        for glyph in ["i", "q", "W", "g", "@", "?", "ж"] {
            let mut driver = Driver::with_size(580.0, 230.0, |_| PreviewProbe {
                text: glyph.to_owned(),
                rect,
                placed: None,
            });
            driver.settle();
            let placed = driver
                .with(|probe| probe.placed)
                .unwrap_or_else(|| panic!("label not placed for {glyph:?}"));
            let center_x = placed.x + placed.width / 2.0;
            let center_y = placed.y + placed.height / 2.0;
            let expected_x = rect.2 / 2.0;
            let expected_y = rect.3 / 2.0;
            assert!(
                placed.x > 0.0,
                "{glyph:?}: label must not be flush-left ({placed:?})"
            );
            assert!(
                (center_x - expected_x).abs() <= 1.0,
                "{glyph:?}: horizontal center {center_x} != {expected_x} ({placed:?})"
            );
            assert!(
                (center_y - expected_y).abs() <= 1.0,
                "{glyph:?}: vertical center {center_y} != {expected_y} ({placed:?})"
            );
        }
    }

    fn press_on(key: usize, done: bool, slide_shift: bool) -> Press {
        Press {
            id: key as u64,
            finger: Finger::Touch(i32::try_from(key).expect("key fits i32")),
            key: Some(key),
            from: (0.0, 0.0),
            moved: 0,
            done,
            pressed: true,
            held: None,
            gliding: false,
            path: Vec::new(),
            offering: false,
            sliding_cursor: false,
            slide_anchor_x: 0.0,
            chord_page: None,
            chord_used: false,
            chord_target: Some(key),
            slide_shift,
        }
    }

    #[test]
    fn remap_press_list_keeps_held_modifiers_and_clears_oob_keys_on_cyrillic_and_number_row() {
        use crate::{
            keys::build_grid,
            layout::{Extras, Modifier, Page, letters, page},
        };
        use xkbcommon::xkb;

        let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        for (layout_name, digits) in [("us", true), ("ru", false), ("ua", false), ("ru", true)] {
            let keymap = xkb::Keymap::new_from_names(
                &ctx,
                "evdev",
                "pc105",
                layout_name,
                "",
                None,
                xkb::KEYMAP_COMPILE_NO_FLAGS,
            )
            .expect("keymap compiles");
            let letter_rows = letters(&keymap, 0);
            let extras = Extras {
                keys: false,
                digits,
            };
            let letters_grid = build_grid(
                &page(Page::Letters, &letter_rows, 2, extras),
                false,
                (580.0, 240.0),
            );
            let numbers_grid = build_grid(
                &page(Page::Numbers, &letter_rows, 2, extras),
                false,
                (580.0, 240.0),
            );
            assert!(
                letters_grid.keys.len() > numbers_grid.keys.len(),
                "{layout_name} digits={digits}: letters {} must exceed numbers {}",
                letters_grid.keys.len(),
                numbers_grid.keys.len()
            );

            let ctrl_idx = letters_grid
                .keys
                .iter()
                .position(|p| p.key.action == Action::Modifier(Modifier::Control))
                .expect("ctrl on letters");
            let shift_idx = letters_grid
                .keys
                .iter()
                .position(|p| p.key.action == Action::Shift)
                .expect("shift on letters");
            let right_idx = letters_grid
                .keys
                .iter()
                .position(|p| p.key.action == Action::Control(Control::Right))
                .expect("right arrow on letters");
            assert!(
                right_idx >= numbers_grid.keys.len(),
                "{layout_name} digits={digits}: right_idx={right_idx} must be OOB on numbers ({})",
                numbers_grid.keys.len()
            );

            let mut presses = vec![
                press_on(ctrl_idx, false, false),
                press_on(shift_idx, false, true),
                press_on(right_idx, true, false),
            ];
            remap_press_list(&mut presses, &letters_grid, &numbers_grid);

            // Held Ctrl remaps to its new index on Page::Numbers.
            let mapped_ctrl = presses[0].key.expect("ctrl remapped");
            assert_eq!(
                numbers_grid.keys[mapped_ctrl].key.action,
                Action::Modifier(Modifier::Control)
            );
            assert!(presses[0].pressed && !presses[0].done);
            assert_eq!(presses[0].chord_target, None);

            // Shift does not exist on Page::Numbers so it is invalidated cleanly.
            assert_eq!(presses[1].key, None);
            assert!(!presses[1].pressed && presses[1].done && !presses[1].slide_shift);

            // Rolled out-of-bounds bottom-row Right arrow is cleared so moved()/held_long() cannot panic.
            assert_eq!(presses[2].key, None);
            assert!(!presses[2].pressed && presses[2].done);
        }
    }

    #[test]
    fn glide_path_moved_ignores_subpixel_stationary_jitter() {
        assert!(glide_path_moved(&[], (10.0, 20.0)));
        assert!(!glide_path_moved(&[(10.0, 20.0)], (10.2, 20.1)));
        assert!(glide_path_moved(&[(10.0, 20.0)], (10.6, 20.0)));
    }

    #[test]
    fn non_positive_or_non_finite_swipe_inputs_return_zero() {
        assert_eq!(backspace_word_count(-100.0, 0.0, 0.0), 0);
        assert_eq!(backspace_word_count(-100.0, 0.0, -5.0), 0);
        assert_eq!(backspace_word_count(-100.0, 0.0, f32::NAN), 0);
        assert_eq!(backspace_word_count(f32::NEG_INFINITY, 0.0, 50.0), 0);
        assert_eq!(backspace_word_count(-100.0, 0.0, 50.0), 2);
        let mut anchor = 0.0;
        assert_eq!(space_cursor_delta(&mut anchor, f32::NAN, 20.0), 0);
        assert_eq!(space_cursor_delta(&mut anchor, 100.0, 0.0), 0);
        assert_eq!(space_cursor_delta(&mut anchor, 50.0, 20.0), 2);
    }
}
