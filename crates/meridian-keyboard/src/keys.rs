//! The keys, on a plate along the bottom of the display that Meridian shows
//! and fades out: pages of them, which the keys along the bottom turn to, each
//! typing what it says through the seat, and a toolbar above them. A long
//! press on a letter offers its accented ones; Backspace held goes on
//! deleting. Shift, Control, Alt and Super tapped hold for the next key,
//! tapped twice stay on, and held down hold while other fingers type.
//!
//! A finger moving across the letters glides a word, and over the keys
//! the words it or the word being typed may be are offered; space corrects
//! a mistyped word. Slid left from Backspace a finger deletes words, the
//! more the further it goes, slid down the toolbar it sends the keys down,
//! and slid along the space bar it moves the text cursor. The toolbar's
//! menu sets the plate out docked, its keys across it or in its middle,
//! floating where its handle drags it, split in two for the thumbs or
//! narrowed to one side; its resize button frames the plate with handles
//! to make it larger or smaller.

mod glide;
mod grid;
mod input;
mod look;
mod pages;
mod place;
mod press;
mod strip;
mod toolbar;
mod typed;

use std::{cell::Cell, collections::HashMap, rc::Rc, sync::Arc, time::Instant};

use meridian_control::{Follower, Layouts};
use meridian_toolkit::{
    Context, Display, Drag, Haptic, Placed as PopoverPlaced, Sender, Timer, Touch,
    style::{Choices, Scheme},
    surface::{Component, Output, Surface, layer},
};
use meridian_words::{Keys as WordKeys, Lexicon};

use crate::{
    clipboard::ClipboardPage,
    emoji::{EmojiGroup, EmojiPage},
    kept::{Floating, Kept, Mode, Orientation, Side},
    layout::{Action, Extras, Key, Modifier, Page},
    seat::{Field, Purpose, Seat},
};

use self::{
    glide::GlideFence,
    place::{Dragging, Frame, Grip, Resize},
    press::{Offered, Press},
    strip::Strip,
    toolbar::{ClipboardGate, Tool},
    typed::{OfferQueue, Replaced},
};

pub use self::look::{KEY_MARGIN, KEY_RADIUS, font};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shift {
    Off,
    Capital,
    Once,
    Locked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Latch {
    Once,
    Locked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Shown {
    Keys,
    Emoji,
    Clipboard,
}

#[derive(Debug, Clone)]
struct Placed {
    key: Key,
    column: u32,
    span: u32,
    row: u32,
}

#[derive(Debug, Default)]
struct Grid {
    keys: Vec<Placed>,
    columns: u32,
    rows: u32,
    size: (f32, f32),
}

type Built = (Vec<Vec<Key>>, String, bool);
type PageKey = (u64, u32, usize, String, Page, Extras, bool);
type GridSignature = (usize, u32, u32, i32, i32);

#[derive(Debug, Clone)]
pub enum Message {
    /// A finger or the pointer on the grid.
    Finger(Touch),
    /// The press numbered so was held still long enough.
    Held(u64),
    /// Backspace held long enough to go on deleting, and each time it does.
    Repeating,
    Repeat,
    /// A key off the grid, as the emoji page's, pressed.
    Act(Action),
    /// Backspace off the grid, down or lifted.
    Delete(bool),
    /// One of the accents offered tapped, and where they went.
    Accent(usize),
    AccentsPlaced(PopoverPlaced),
    /// The key grid's laid-out rectangle, kept in sync across page and size changes.
    GridPlaced(PopoverPlaced),
    Tool(Tool),
    ModesDismissed,
    Mode(Mode),
    FloatingWidth(i32),
    SwapSides,
    Resize(Resize),
    /// A finger on the floating plate's handle, or on the frame round it.
    Grip(Grip, Touch),
    Emoji(String),
    EmojiGroup(usize),
    EmojiLoaded(Rc<Vec<EmojiGroup>>, Vec<String>),
    EmojiRecent(Vec<String>),
    Paste(String),
    Entries(Vec<String>),
    ClipboardChanged,
    ClearClipboard,
    /// Settings, the field, the layouts or the displays changed.
    Kept,
    Field,
    Layouts(Layouts),
    Outputs(Vec<Output>),
    /// The words of the layout described so, read, or none for it.
    Words(String, Option<Arc<Lexicon>>),
    /// Word suggestions or corrections computed off-thread for a generation.
    Offered(u64, Option<Strip>),
    /// Glide word candidates computed off-thread for a generation.
    Glided(u64, Option<usize>, Vec<String>),
    /// The toolbar dragged.
    ToolbarDragged(Drag),
    /// A word on the strip tapped, or held.
    Pick(usize),
    Keep(usize),
    /// Compositor on-screen keyboard state update (shown, edge-pulled floating,
    /// and edge-dropped coordinates).
    KeyboardState(meridian_control::Keys),
    /// Whether the session lock screen is currently active.
    Locked(bool),
}

pub struct Keys {
    display: Display,
    sender: Sender<Message>,
    seat: Rc<Seat>,
    kept: Kept,
    _follower: Option<Follower>,
    layouts: Layouts,
    outputs: Vec<Output>,
    orientation: Orientation,
    mode: Mode,
    one_handed_side: Side,
    height: f64,
    centred: Option<i32>,
    floating: Floating,
    pulled: bool,
    resizing: bool,
    dragging: Option<Dragging>,
    drawn: Cell<Frame>,
    modes_open: bool,
    shown: Shown,
    page: Page,
    extras: Extras,
    page_key: Option<PageKey>,
    built: Option<Built>,
    grid: Grid,
    presses: Vec<Press>,
    pressed: u64,
    previewed: Option<usize>,
    offered: Option<Offered>,
    shift: Shift,
    tapped: Option<(Action, Instant)>,
    modifiers: HashMap<Modifier, Latch>,
    repeating: Option<Timer>,
    repeating_action: Option<Action>,
    repeat_ticks: u32,
    active: bool,
    taken_up: u32,
    words: Option<Arc<Lexicon>>,
    words_of: Option<String>,
    letter_keys: Option<(GridSignature, Arc<WordKeys>)>,
    offers: OfferQueue,
    glide: GlideFence,
    replaced: Option<Replaced>,
    word: String,
    strip: Option<Strip>,
    last_typed: Option<char>,
    emoji: Option<EmojiPage>,
    recent_writer: meridian_emoji::RecentWriter,
    clipboard: Option<ClipboardPage>,
    clipboard_gate: ClipboardGate,
    login_screen: bool,
    locked: bool,
}

impl Keys {
    pub fn new(
        display: &Display,
        seat: Rc<Seat>,
        sender: Sender<Message>,
        login_screen: bool,
    ) -> Self {
        let kept = Kept::new(login_screen);
        let told = sender.clone();
        kept.connect_changed(move || told.send(Message::Kept));
        let told = sender.clone();
        seat.connect_changed(move || told.send(Message::Field));
        let told = sender.clone();
        display.on_outputs(move |outputs| told.send(Message::Outputs(outputs.to_vec())));
        let told = sender.clone();
        let follower = meridian_control::follow(
            &["keyboard-layout", "on-screen-keyboard", "lock"],
            move |event| {
                if event["event"] == "on-screen-keyboard" {
                    told.send(Message::KeyboardState(meridian_control::Keys::told(event)));
                } else if event["event"] == "lock" {
                    told.send(Message::Locked(event["locked"].as_bool().unwrap_or(false)));
                } else {
                    told.send(Message::Layouts(Layouts::told(event)));
                }
            },
        );
        let mut emoji = EmojiPage::new(sender.clone());
        emoji.preload(!login_screen);
        let clipboard_gate = ClipboardGate::new(kept.clipboard_history());
        let mut keys = Self {
            display: display.clone(),
            sender,
            seat,
            one_handed_side: kept.side(),
            kept,
            _follower: follower,
            layouts: Layouts::default(),
            outputs: display.outputs(),
            orientation: Orientation::Landscape,
            mode: Mode::Docked,
            height: 1.0,
            centred: None,
            floating: Floating::default(),
            pulled: false,
            resizing: false,
            dragging: None,
            drawn: Cell::default(),
            modes_open: false,
            shown: Shown::Keys,
            page: Page::Letters,
            extras: Extras::default(),
            page_key: None,
            built: None,
            grid: Grid::default(),
            presses: Vec::new(),
            pressed: 0,
            previewed: None,
            offered: None,
            shift: Shift::Off,
            tapped: None,
            modifiers: HashMap::new(),
            repeating: None,
            repeating_action: None,
            repeat_ticks: 0,
            active: false,
            taken_up: 0,
            words: None,
            words_of: None,
            letter_keys: None,
            offers: OfferQueue::default(),
            glide: GlideFence::default(),
            replaced: None,
            word: String::new(),
            strip: None,
            last_typed: None,
            emoji: Some(emoji),
            recent_writer: meridian_emoji::RecentWriter::new(),
            clipboard: None,
            clipboard_gate,
            login_screen,
            locked: false,
        };
        keys.take_up_kept();
        keys
    }

    pub(super) fn restricted(&self) -> bool {
        self.login_screen || self.locked
    }

    pub(super) fn clipboard_enabled(&self) -> bool {
        self.clipboard_gate.active(self.restricted())
    }

    fn follow_field(&mut self) -> bool {
        let before = (
            self.active,
            self.page,
            self.shown,
            self.shift,
            self.presses.len(),
            self.offered.is_some(),
            self.previewed,
        );
        let strip_before = self.strip.clone();
        let field = self.seat.field();
        if field.active && !self.active {
            self.let_go_of_presses();
            self.page = match field.purpose {
                Purpose::Digits => Page::Numbers,
                Purpose::Text | Purpose::Terminal => Page::Letters,
            };
            self.shown = Shown::Keys;
        }
        if !field.active {
            self.let_go_of_presses();
        }
        let field_changed = field.active != self.active || field.taken_up != self.taken_up;
        if field_changed {
            self.typed_other();
        } else if field.secret || (field.active && !field.words) {
            self.glide.cancel();
        }
        self.active = field.active;
        self.taken_up = field.taken_up;
        self.shift = shift_for_field(self.shift, &field, field_changed);
        self.follow_word(&field);
        let page_changed = self.show_page();
        let after = (
            self.active,
            self.page,
            self.shown,
            self.shift,
            self.presses.len(),
            self.offered.is_some(),
            self.previewed,
        );
        page_changed || before != after || self.strip != strip_before
    }

    fn group(&self) -> (u32, usize, String) {
        let active = self.layouts.active.max(1);
        let short = self
            .layouts
            .short
            .get(active - 1)
            .cloned()
            .unwrap_or_default();
        (
            u32::try_from(active - 1).unwrap_or(0),
            self.layouts.names.len().max(1),
            short,
        )
    }

    pub(super) fn feedback(&self, haptic: Haptic, sound_name: &'static str) {
        self.display.feel(haptic);
        if self.kept.key_sound() {
            meridian_services::audio::play_key(sound_name, self.kept.key_sound_volume());
        }
    }

    fn apply_keyboard_state(&mut self, state: &meridian_control::Keys) -> bool {
        let mut changed = false;
        if self.pulled != state.floating {
            self.pulled = state.floating;
            self.take_up_kept();
            changed = true;
        }
        if state.shown {
            if let Some((left, bottom)) = state.placed {
                changed |= self.apply_placed(left, bottom);
            }
        } else {
            changed |=
                !self.presses.is_empty() || self.offered.is_some() || self.previewed.is_some();
            self.let_go_of_presses();
            if self.shown != Shown::Keys {
                self.shown = Shown::Keys;
                changed = true;
            }
            changed |= self.restore_floating();
        }
        changed
    }

    fn apply_locked(&mut self, locked: bool) -> bool {
        if self.locked == locked {
            return false;
        }
        self.locked = locked;
        self.pulled = false;
        self.modes_open = false;
        self.resizing = false;
        self.dragging = None;
        self.let_go_of_presses();
        if locked && self.shown == Shown::Clipboard {
            self.shown = Shown::Keys;
        }
        self.take_up_kept();
        true
    }

    fn update_input(&mut self, message: Message) -> Result<bool, Message> {
        match message {
            Message::Finger(touch) => Ok(self.finger(touch)),
            Message::Held(press) => Ok(self.held_long(press)),
            Message::Repeating => Ok(self.on_repeating(true)),
            Message::Repeat => Ok(self.on_repeating(false)),
            Message::Act(action) => {
                self.act(&action);
                Ok(true)
            }
            Message::Delete(down) => {
                self.on_delete(down);
                Ok(true)
            }
            Message::Accent(index) => {
                self.type_accent(index);
                Ok(true)
            }
            Message::AccentsPlaced(placed) => {
                if let Some(offered) = &mut self.offered {
                    offered.placed = Some(placed);
                }
                Ok(false)
            }
            Message::GridPlaced(placed) => {
                if placed.width > 0.0 && placed.height > 0.0 {
                    let next = (placed.width, placed.height);
                    let changed = self.grid.size != next;
                    self.grid.size = next;
                    return Ok(changed
                        && (self.previewed.is_some() || self.presses.iter().any(|p| p.gliding)));
                }
                Ok(false)
            }
            Message::Grip(grip, touch) => Ok(self.grip(grip, touch)),
            Message::Words(layout, words) => {
                self.take_words(&layout, words);
                Ok(false)
            }
            Message::Offered(generation, strip) => Ok(self.take_offered(generation, strip)),
            Message::Glided(generation, fallback, found) => {
                Ok(self.take_glided(generation, fallback, &found))
            }
            Message::ToolbarDragged(drag) => {
                toolbar::dragged(drag);
                Ok(false)
            }
            Message::KeyboardState(state) => Ok(self.apply_keyboard_state(&state)),
            Message::Locked(locked) => Ok(self.apply_locked(locked)),
            other => Err(other),
        }
    }

    fn update_controls(&mut self, message: Message) -> Result<bool, Message> {
        match message {
            Message::Tool(tool) => {
                if tool == Tool::Hide {
                    self.let_go_of_presses();
                }
                self.use_tool(tool);
                Ok(true)
            }
            Message::ModesDismissed => Ok(std::mem::take(&mut self.modes_open)),
            Message::Mode(_)
            | Message::FloatingWidth(_)
            | Message::SwapSides
            | Message::Resize(_)
            | Message::ClearClipboard
                if self.restricted() =>
            {
                Ok(std::mem::take(&mut self.modes_open))
            }
            Message::Mode(mode) => {
                self.modes_open = false;
                self.set_mode(mode);
                Ok(true)
            }
            Message::FloatingWidth(width) => {
                self.modes_open = false;
                self.set_floating_width(width);
                Ok(true)
            }
            Message::SwapSides => {
                self.swap_sides();
                Ok(true)
            }
            Message::Resize(step) => {
                self.modes_open = false;
                self.resize(step);
                Ok(true)
            }
            other => Err(other),
        }
    }

    fn apply_kept(&mut self) -> bool {
        let clipboard_changed = self.clipboard_gate.set_enabled(
            self.kept.clipboard_history(),
            &mut self.shown,
            &mut self.clipboard,
        );
        if !self.resizing && self.dragging.is_none() {
            self.take_up_kept();
        } else if !clipboard_changed {
            self.follow_own_words();
            return false;
        }
        self.follow_own_words();
        true
    }

    fn update_session(&mut self, message: Message) -> bool {
        match message {
            Message::Kept => self.apply_kept(),
            Message::Field => self.follow_field(),
            Message::Layouts(layouts) => {
                self.layouts = layouts;
                let _ = self.show_page();
                self.read_words();
                true
            }
            Message::Outputs(outputs) => {
                if self.outputs == outputs {
                    return false;
                }
                self.outputs = outputs;
                self.take_up_kept();
                true
            }
            Message::Pick(index) => {
                self.pick(index);
                true
            }
            Message::Keep(index) => {
                self.keep(index);
                true
            }
            _ => false,
        }
    }
}

impl Component for Keys {
    type Message = Message;

    fn update(&mut self, message: Message) {
        let _ = self.update_changed(message);
    }

    fn update_changed(&mut self, message: Message) -> bool {
        self.update_input(message)
            .or_else(|rest| self.update_controls(rest))
            .or_else(|rest| self.update_pages(rest))
            .unwrap_or_else(|rest| self.update_session(rest))
    }

    fn choices(&self, session: Choices) -> Choices {
        if self.login_screen {
            session.for_login_screen()
        } else if self.locked {
            Choices {
                scheme: Scheme::Dark,
                ..session
            }
        } else {
            session
        }
    }

    fn view(&self, cx: &Context) -> Vec<Surface<Message>> {
        let style = cx.style();
        let Some(output) = self.output() else {
            return Vec::new();
        };
        self.drawn.set(self.frame(output));
        vec![layer(
            place::NAMESPACE,
            self.layer_options(output),
            self.plate(style, output),
        )]
    }
}

fn shift_for_field(current: Shift, field: &Field, field_changed: bool) -> Shift {
    if current == Shift::Locked || (!field_changed && current == Shift::Once) {
        return current;
    }
    let before = field.before.trim_end_matches(' ');
    let starts =
        before.is_empty() || before.ends_with(['.', '!', '?', '\n']) && field.before.ends_with(' ');
    let capital = field.active && field.capitalized && starts;
    if capital { Shift::Capital } else { Shift::Off }
}

#[cfg(test)]
mod tests;
