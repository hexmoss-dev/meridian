//! What the lock screen and the login screen show alike on each monitor:
//! the time and the date at the top; at the bottom the person, the password
//! with the keyboard layout beside it and the line under it, or the PIN
//! with a number pad under it on a touchscreen; and in the corner the
//! battery, the desktop to start where there is a choice, the on-screen
//! keys and the power. All of it rises above the on-screen keys while they
//! are docked on its monitor. Lock surfaces have nothing a
//! popover could be put on, so the menus open on the screen itself, each
//! on the monitor it was opened on. Two taps of a finger on nothing turn
//! the displays off until the next input.

mod battery;
pub mod look;

use meridian_locale::tr;
use std::{collections::HashMap, path::PathBuf, rc::Rc};

use meridian_config::{
    Group, Store,
    groups::{self, HourFormat},
};
use meridian_control::{Follower, Keys, Layouts};
use meridian_toolkit::{
    Align, Display, Font, Insets, Keysym, Paint, Secret, Sender, Spring, Timer, View, Weight,
    Widget, WidgetAccess, WidgetInput, WidgetLayout, WidgetLook, WidgetMotion, avatar, battery,
    canvas::{DropShadow, Point},
    column, empty, grid, icon, label, overlay, paint, password_entry, radio, row, spinner, stack,
    style::Tier,
    surface::{Output, WidgetMaterial},
};

pub use crate::battery::Level;
use crate::{
    battery::Battery,
    look::{BACKDROP, CARD_RADIUS, DIM, WHITE, menu, menu_row},
};

const LOGIND: &str = "org.freedesktop.login1";
const LOGIND_PATH: &str = "/org/freedesktop/login1";
const LOGIND_MANAGER: &str = "org.freedesktop.login1.Manager";
const TOP_MARGIN: f32 = 72.0;
const BOTTOM_MARGIN: f32 = 56.0;
const SPACING: f32 = 6.0;
const AVATAR: f32 = 108.0;
const ENTRY: [f32; 2] = [308.0, 40.0];
const ENTRY_SIDE: f32 = 14.0;
const LAYOUT: f32 = 40.0;
const LAYOUT_GAP: f32 = 8.0;
/// The line under the password, always as tall, so that the prompt does
/// not jump when something shows on it.
const LINE: f32 = 32.0;
const MENU_GAP: f32 = 8.0;
/// How far the corner keeps from the monitor's edges.
const CORNER_MARGIN: f32 = 24.0;
const CAPSULE_ROOM: f32 = 3.0;
const ROUND: f32 = 34.0;
const CORNER_HEIGHT: f32 = ROUND + 2.0 * CAPSULE_ROOM;
const DIGIT: f32 = 64.0;
const DIGIT_GAP: f32 = 12.0;
const DIGIT_FONT: Font = Font::BODY.weight(Weight::LIGHT).size(26.0);
const PIN_DOT: f32 = 10.0;
const SWITCH: f32 = 32.0;
const ICON: f32 = 16.0;
const CLOCK_FONT: Font = Font::BODY.weight(Weight::LIGHT).pixel_size(96.0).tabular();
const DATE_FONT: Font = Font::BODY.weight(Weight::MEDIUM).pixel_size(20.0);
const NAME_FONT: Font = Font::HEADING.size(15.0);
const LAYOUT_FONT: Font = Font::BODY.weight(Weight::SEMI_BOLD);
const BATTERY_FONT: Font = Font::BODY.tabular();
const PEEK: f32 = 0.7;
const CAPS_LOCK: f32 = 0.3;

/// What the power button offers. The login screen offers it all, logind
/// asking for a password where it must. The lock offers only Suspend, and
/// never lets logind ask, since nothing could show above the lock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Power {
    All,
    Suspend,
}

/// One of the power button's actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leave {
    Suspend,
    Restart,
    PowerOff,
}

impl Leave {
    fn method(self) -> &'static str {
        match self {
            Self::Suspend => "Suspend",
            Self::Restart => "Reboot",
            Self::PowerOff => "PowerOff",
        }
    }

    fn label(self) -> String {
        match self {
            Self::Suspend => tr!("suspend"),
            Self::Restart => tr!("restart"),
            Self::PowerOff => tr!("power-off"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Menu {
    Layouts,
    Desktops,
    Power,
}

#[derive(Hash)]
enum Part {
    Backdrop,
    Picture,
    Content,
    Layouts,
    Corner,
    Curtain,
    Menu,
}

/// What the line under the password says: the hint, a spinner while what
/// was typed is checked, or what went wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    Hint,
    Busy,
    Status(String),
}

/// What the face and what it follows tell it. Those the face does not take
/// itself, it hands back to the program.
#[derive(Clone)]
pub enum Said {
    Tick,
    Typed(Secret),
    /// Enter in the password, or the PIN's last digit.
    Submitted,
    /// A digit pressed on the number pad.
    Digit(char),
    /// The number pad's key that takes the last digit back.
    Erase,
    /// The link from the PIN to the password, or back.
    SwitchEntry,
    Touchscreen(bool),
    Reveal,
    /// A menu's button pressed on the output of that name.
    Toggle {
        output: String,
        menu: Menu,
    },
    Layout(usize),
    Desktop(usize),
    Leave(Leave),
    /// logind would not, for this.
    Refused(String),
    /// The on-screen keys' button.
    Keys,
    /// The name pressed.
    Person,
    /// Two taps of a finger on nothing.
    DoubleTapped,
    Escape {
        output: String,
        pressed: bool,
    },
    CapsLock(bool),
    Layouts(Layouts),
    OnScreenKeys(Keys),
    Battery(Option<Level>),
    /// How tall the top and the prompt are laid out on the output of that
    /// name.
    Sized {
        output: String,
        top: bool,
        height: f32,
    },
}

/// What a program puts on the face besides what is always on it.
pub struct Parts<M> {
    /// Over the backdrop, under everything else.
    pub backdrop: Option<View<M>>,
    /// Under the date.
    pub cards: Vec<View<M>>,
    /// Who else can log in, shown in place of the prompt while
    /// `showing_people`.
    pub people: Option<View<M>>,
    pub showing_people: bool,
    /// Black over it all, drawn while true and fading as it changes.
    pub curtain: Option<bool>,
}

impl<M> Default for Parts<M> {
    fn default() -> Self {
        Self {
            backdrop: None,
            cards: Vec::new(),
            people: None,
            showing_people: false,
            curtain: None,
        }
    }
}

/// The face's state, one for every monitor: they share the password, so
/// whichever has the keyboard takes the typing. It follows the clock, the
/// keyboard's layouts, the on-screen keys and the battery while it is kept.
pub struct Face {
    power: Power,
    tell: Rc<dyn Fn(Said)>,
    time: (String, String),
    pub name: String,
    pub picture: Option<PathBuf>,
    /// The name picks someone else.
    pub pickable: bool,
    pub password: Secret,
    pub placeholder: String,
    /// What is typed shows as dots, which a peek reveals.
    pub secret: bool,
    revealed: bool,
    refusals: u32,
    pub line: Line,
    pub hint: String,
    caps_lock: bool,
    /// The password is being checked; typing stays enabled so the next
    /// attempt can start without losing keystrokes.
    pub waiting: bool,
    /// Input is disabled outright (for example once login succeeds or while
    /// hidden behind another terminal).
    pub disabled: bool,
    /// How many digits the PIN has, while it is asked for in place of the
    /// password.
    pub pin: Option<usize>,
    /// A PIN may be asked for: a link under the line switches.
    pub pin_offered: bool,
    touchscreen: bool,
    menu: Option<(String, Menu)>,
    layouts: Layouts,
    keys: Keys,
    battery: Option<Level>,
    heights: HashMap<String, [f32; 2]>,
    /// The desktops to start, and the one picked.
    pub desktops: Vec<String>,
    pub desktop: usize,
    _clock: Timer,
    _clock_format: Option<meridian_loop::Source>,
    _keyboard: Option<Follower>,
    _battery: Battery,
}

impl Face {
    /// A face with `power` in its corner, telling the component what it
    /// follows through `sender` as `wrap` makes messages of it. The
    /// component tells it Caps Lock as `display` does, and hands it all it
    /// is told this way.
    pub fn new<M: Clone + 'static>(
        power: Power,
        display: &Display,
        sender: &Sender<M>,
        wrap: fn(Said) -> M,
    ) -> Self {
        let told = sender.clone();
        let tell: Rc<dyn Fn(Said)> = Rc::new(move |said| told.send(wrap(said)));
        let clock = Rc::clone(&tell);
        let clock_format =
            meridian_loop::follow(&Store::desktop(), &[groups::Panel::NAME], move |_| {
                clock(Said::Tick);
            });
        let keyboard = Rc::clone(&tell);
        let battery = Rc::clone(&tell);
        let touch = Rc::clone(&tell);
        display.on_touchscreen(move |there| touch(Said::Touchscreen(there)));
        Self {
            power,
            time: time_and_date(),
            name: String::new(),
            picture: None,
            pickable: false,
            password: Secret::default(),
            placeholder: tr!("password"),
            secret: true,
            revealed: false,
            refusals: 0,
            line: Line::Hint,
            hint: String::new(),
            caps_lock: display.caps_lock(),
            waiting: false,
            disabled: false,
            pin: None,
            pin_offered: false,
            touchscreen: display.touchscreen(),
            menu: None,
            layouts: Layouts::default(),
            keys: Keys::default(),
            battery: None,
            heights: HashMap::new(),
            desktops: Vec::new(),
            desktop: 0,
            _clock: sender.each_minute(wrap(Said::Tick)),
            _clock_format: clock_format,
            _keyboard: meridian_control::follow(
                &["keyboard-layout", "on-screen-keyboard"],
                move |told| {
                    if told["event"] == "keyboard-layout" {
                        keyboard(Said::Layouts(Layouts::told(told)));
                    } else if told["event"] == "on-screen-keyboard" {
                        keyboard(Said::OnScreenKeys(Keys::told(told)));
                    }
                },
            ),
            _battery: Battery::follow(move |level| battery(Said::Battery(level))),
            tell,
        }
    }

    /// Takes what the face said or was told; hands back what is for the
    /// program: the password submitted, or the PIN once all its digits are
    /// in, the name pressed, the switch between them, Escape with no menu
    /// to close.
    pub fn update(&mut self, said: Said) -> Option<Said> {
        match said {
            Said::Tick => {
                self.time = time_and_date();
            }
            Said::Typed(text) => {
                if self.disabled {
                    return None;
                }
                if !text.is_empty() && matches!(self.line, Line::Status(_)) {
                    self.line = Line::Hint;
                }
                self.password = text;
            }
            Said::Digit(digit) => {
                let length = self.pin?;
                let typed = self.password.as_str();
                if self.disabled || typed.len() >= length {
                    return None;
                }
                if matches!(self.line, Line::Status(_)) {
                    self.line = Line::Hint;
                }
                // As long as the PIN from the start, so that no copy of it
                // is left behind growing.
                let mut digits = String::with_capacity(length);
                digits.push_str(typed);
                digits.push(digit);
                self.password = Secret::from(digits);
                return (self.password.as_str().len() == length).then_some(Said::Submitted);
            }
            Said::Erase => {
                if self.disabled {
                    return None;
                }
                let typed = self.password.as_str();
                let kept = typed.char_indices().last().map_or(0, |(at, _)| at);
                self.password = Secret::from(&typed[..kept]);
            }
            Said::Touchscreen(there) => self.touchscreen = there,
            Said::Reveal => self.revealed = !self.revealed,
            Said::Toggle { output, menu } => {
                let open = self.menu.as_ref() == Some(&(output.clone(), menu));
                self.menu = (!open).then_some((output, menu));
            }
            Said::Layout(index) => {
                self.menu = None;
                meridian_control::switch_layout(index + 1);
            }
            Said::Desktop(index) => {
                self.menu = None;
                self.desktop = index;
            }
            Said::Leave(leave) => {
                self.menu = None;
                ask_logind(leave, self.power, Rc::clone(&self.tell));
            }
            Said::Refused(text) => self.line = Line::Status(text),
            Said::Keys => meridian_control::tell("on-screen-keyboard toggle"),
            Said::DoubleTapped => meridian_control::tell("output power off"),
            Said::Escape { output, pressed } => {
                if pressed && self.menu.as_ref().is_some_and(|(on, _)| *on == output) {
                    self.menu = None;
                } else {
                    return Some(Said::Escape { output, pressed });
                }
            }
            Said::CapsLock(on) => self.caps_lock = on,
            Said::Layouts(layouts) => self.layouts = layouts,
            Said::OnScreenKeys(keys) => self.keys = keys,
            Said::Battery(level) => self.battery = level,
            Said::Sized {
                output,
                top,
                height,
            } => self.heights.entry(output).or_default()[usize::from(!top)] = height,
            Said::Submitted | Said::Person | Said::SwitchEntry => return Some(said),
        }
        None
    }

    /// Asks for the PIN of `length` digits in place of the password, or the
    /// password again; what was typed is let go either way.
    pub fn ask_pin(&mut self, length: Option<usize>) {
        self.pin = length;
        self.password = Secret::default();
        self.revealed = false;
    }

    /// Shakes the password: what it held was refused.
    pub fn refuse(&mut self) {
        self.refusals = self.refusals.wrapping_add(1);
    }

    pub fn close_menu(&mut self) {
        self.menu = None;
    }

    pub fn hide_keys(&self) {
        meridian_control::tell("on-screen-keyboard off");
    }

    /// The face on `output`, in `style`, with `parts` on it; what it says
    /// going to the component as `wrap` makes messages of it.
    pub fn view<M: Clone + 'static>(
        &self,
        output: &Output,
        wrap: fn(Said) -> M,
        parts: Parts<M>,
    ) -> View<M> {
        let lift = if self.keys.output.as_deref() == Some(output.name.as_str()) {
            self.keys.height.max(0) as f32
        } else {
            0.0
        };
        let open = self
            .menu
            .as_ref()
            .filter(|(on, _)| *on == output.name)
            .map(|(_, menu)| *menu);
        let prompt = self.prompt(output, open, wrap);
        let bottom = match parts.people {
            Some(people) => stack(parts.showing_people, [prompt.key(false), people.key(true)])
                .crossfade(Spring::QUICK)
                .into(),
            None => prompt,
        };
        let mut layers = vec![
            empty()
                .background(BACKDROP)
                .on_double_tap(wrap(Said::DoubleTapped))
                .key(Part::Backdrop),
        ];
        layers.extend(parts.backdrop.map(|backdrop| backdrop.key(Part::Picture)));
        // The prompt keeps to the foot, and the top fades away where there
        // is not room for both: above the on-screen keys, or over a number
        // pad.
        let room = output.height as f32 - TOP_MARGIN - BOTTOM_MARGIN - lift;
        let crowded = self
            .heights
            .get(&output.name)
            .is_some_and(|[top, prompt]| top + prompt > room);
        let sized = |top: bool| {
            let output = output.name.clone();
            move |_, height| {
                wrap(Said::Sized {
                    output: output.clone(),
                    top,
                    height,
                })
            }
        };
        layers.push(
            overlay![
                self.top(parts.cards)
                    .on_sized(sized(true))
                    .opacity(if crowded { 0.0 } else { 1.0 })
                    .animate(Spring::SMOOTH)
                    .enabled(!crowded)
                    .align(Align::Center, Align::Start),
                bottom
                    .on_sized(sized(false))
                    .align(Align::Center, Align::End),
            ]
            .margin(Insets {
                top: TOP_MARGIN,
                bottom: BOTTOM_MARGIN + lift,
                ..Insets::default()
            })
            .key(Part::Content)
            .into(),
        );
        if open == Some(Menu::Layouts) {
            layers.push(self.layouts_menu(wrap, lift).key(Part::Layouts));
        }
        if let Some(menu) = self.corner_menu(open, wrap, lift) {
            layers.push(menu.key(Part::Menu));
        }
        layers.push(self.corner(output, open, wrap, lift).key(Part::Corner));
        if let Some(drawn) = parts.curtain {
            layers.push(
                empty()
                    .background([0.0, 0.0, 0.0, 1.0])
                    .opacity(if drawn { 1.0 } else { 0.0 })
                    .animate(Spring::SMOOTH)
                    .key(Part::Curtain),
            );
        }
        let output = output.name.clone();
        overlay(layers)
            .foreground(WHITE)
            .on_key(move |struck| {
                (struck.keysym == Keysym::Escape && !struck.repeat).then(|| {
                    wrap(Said::Escape {
                        output: output.clone(),
                        pressed: struck.pressed,
                    })
                })
            })
            .into()
    }

    fn top<M>(&self, cards: Vec<View<M>>) -> View<M> {
        let shadowed = |text: &str, font: Font, y: f32, blur: f32, alpha: f32| {
            label(text)
                .font(font)
                .align(Align::Center, Align::Start)
                .drop_shadow(DropShadow {
                    offset: Point { x: 0.0, y },
                    blur,
                    color: [0.0, 0.0, 0.0, alpha],
                })
        };
        let (time, date) = &self.time;
        column![
            shadowed(time, CLOCK_FONT, 2.0, 12.0, 0.25),
            shadowed(date, DATE_FONT, 1.0, 6.0, 0.3),
            ..cards,
        ]
        .spacing(SPACING)
        .into()
    }

    fn prompt<M: Clone + 'static>(
        &self,
        output: &Output,
        open: Option<Menu>,
        wrap: fn(Said) -> M,
    ) -> View<M> {
        let name = overlay![
            label(&self.name)
                .font(NAME_FONT)
                .align(Align::Center, Align::Center)
                .margin(Insets {
                    top: 5.0,
                    right: 10.0,
                    bottom: 5.0,
                    left: 10.0,
                })
        ]
        .min_size(0.0, ROUND)
        .radius(6.0)
        .align(Align::Center, Align::Start)
        .margin(Insets {
            bottom: 4.0,
            ..Insets::default()
        });
        let name = if self.pickable {
            name.flat_control()
                .on_press(wrap(Said::Person))
                .focusable(false)
        } else {
            name
        };
        let password = match self.pin {
            Some(length) => self.pin_field(length, wrap),
            None => self.password_field(wrap),
        };
        let typing = if self.layouts.names.len() > 1 && self.pin.is_none() {
            let shown = self.layouts.active.saturating_sub(1);
            let short = self.layouts.short.get(shown).map_or("", String::as_str);
            let layout_radius = meridian_toolkit::style::control_radius(LAYOUT);
            let inner_size = LAYOUT - 2.0 * CAPSULE_ROOM;
            let face = overlay![
                label(short)
                    .font(LAYOUT_FONT)
                    .align(Align::Center, Align::Center)
            ]
            .min_size(inner_size, inner_size)
            .radius_within(layout_radius, CAPSULE_ROOM)
            .bar_control(true, open == Some(Menu::Layouts))
            .on_press(wrap(Said::Toggle {
                output: output.name.clone(),
                menu: Menu::Layouts,
            }))
            .focusable(false)
            .margin(Insets::all(CAPSULE_ROOM));
            let button = overlay![face]
                .min_size(LAYOUT, LAYOUT)
                .radius(layout_radius)
                .part(Tier::Bar)
                .align(Align::Start, Align::Center)
                .margin(Insets {
                    left: LAYOUT_GAP,
                    ..Insets::default()
                })
                .key("face-layout-pill");
            // As wide on the other side, so that the password stays in the
            // middle.
            row![empty().min_size(LAYOUT + LAYOUT_GAP, 0.0), password, button].into()
        } else {
            password
        };
        let line = self.hint_line();
        let pad = (self.pin.is_some() && self.touchscreen).then(|| self.number_pad(wrap));
        column![
            avatar(&self.name, AVATAR)
                .when_some(self.picture.as_deref(), meridian_toolkit::Avatar::picture),
            name,
            typing.align(Align::Center, Align::Start),
            line,
            ..pad,
            ..self.switch_entry(wrap),
        ]
        .spacing(SPACING)
        .into()
    }

    fn hint_line<M: 'static>(&self) -> View<M> {
        let hint = if self.caps_lock && self.pin.is_none() {
            tr!("caps-lock-is-on")
        } else {
            self.hint.clone()
        };
        let (shown, status) = match &self.line {
            Line::Hint => (0, ""),
            Line::Busy => (1, ""),
            Line::Status(status) => (2, status.as_str()),
        };
        stack(
            shown,
            [
                label(hint)
                    .wrap()
                    .opacity(DIM)
                    .align(Align::Center, Align::Center)
                    .key(0)
                    .into(),
                spinner().key(1),
                label(status)
                    .wrap()
                    .color(paint::ERROR_TEXT)
                    .align(Align::Center, Align::Center)
                    .key(2)
                    .into(),
            ],
        )
        .min_size(0.0, LINE)
        .margin(Insets {
            top: SPACING,
            ..Insets::default()
        })
        .into()
    }

    fn switch_entry<M: Clone + 'static>(&self, wrap: fn(Said) -> M) -> Option<View<M>> {
        if !self.pin_offered {
            return None;
        }
        let text = if self.pin.is_some() {
            tr!("use-password")
        } else {
            tr!("use-pin")
        };
        Some(
            overlay![
                label(text)
                    .opacity(DIM)
                    .align(Align::Center, Align::Center)
                    .margin(Insets {
                        right: 12.0,
                        left: 12.0,
                        ..Insets::default()
                    })
            ]
            .min_size(0.0, SWITCH)
            .radius(meridian_toolkit::style::control_radius(SWITCH))
            .flat_control()
            .on_press(wrap(Said::SwitchEntry))
            .focusable(false)
            .align(Align::Center, Align::Start)
            .into(),
        )
    }

    fn number_pad<M: Clone + 'static>(&self, wrap: fn(Said) -> M) -> View<M> {
        let key = |view: View<M>, pressed: Said, name: String, slot: usize| {
            overlay![view.align(Align::Center, Align::Center)]
                .min_size(DIGIT, DIGIT)
                .radius(meridian_toolkit::style::control_radius(DIGIT))
                .control(true)
                .accessible_name(name)
                .on_press(wrap(pressed))
                .focusable(false)
                .enabled(!self.disabled)
                .key(("face-pin-key", slot))
        };
        let mut keys: Vec<View<M>> = ('1'..='9')
            .chain(['0'])
            .enumerate()
            .map(|(place, digit)| {
                let (column, row) = if digit == '0' {
                    (1, 3)
                } else {
                    (place % 3, place / 3)
                };
                key(
                    label(digit.to_string()).font(DIGIT_FONT).into(),
                    Said::Digit(digit),
                    digit.to_string(),
                    place,
                )
                .cell(column, row, 1, 1)
                .into()
            })
            .collect();
        keys.push(
            key(
                icon("edit-clear-symbolic", ICON * 1.5).into(),
                Said::Erase,
                tr!("delete"),
                10,
            )
            .cell(2, 3, 1, 1)
            .into(),
        );
        overlay![
            grid(keys)
                .grid_spacing(DIGIT_GAP, DIGIT_GAP)
                .margin(Insets::all(DIGIT_GAP))
        ]
        .radius(CARD_RADIUS)
        .part(Tier::Card)
        .align(Align::Center, Align::Start)
        .margin(Insets {
            top: SPACING,
            bottom: SPACING,
            ..Insets::default()
        })
        .key("face-pin-pad")
        .into()
    }

    /// A dot for each of the PIN's digits in the password's pill, those
    /// typed lit. It takes the digits and Backspace from the keyboard
    /// directly instead of using a text field, so no input method or
    /// on-screen keys come up for it.
    fn pin_field<M: Clone + 'static>(&self, length: usize, wrap: fn(Said) -> M) -> View<M> {
        let typed = self.password.as_str().len();
        let dots = (0..length).map(|place| {
            empty()
                .min_size(PIN_DOT, PIN_DOT)
                .radius(PIN_DOT / 2.0)
                .background(Paint::Foreground(if place < typed { 1.0 } else { 0.3 }))
        });
        self.pill(
            row(dots)
                .spacing(PIN_DOT)
                .align(Align::Center, Align::Center)
                .into(),
        )
        .key("face-pin-pill")
        .accessible_name(tr!("pin"))
        .autofocus()
        .on_key(move |struck| {
            if !struck.pressed {
                return None;
            }
            if struck.keysym == Keysym::BackSpace {
                return Some(wrap(Said::Erase));
            }
            let mut chars = struck.text.chars();
            match (chars.next(), chars.next()) {
                (Some(digit), None) if digit.is_ascii_digit() => Some(wrap(Said::Digit(digit))),
                _ => None,
            }
        })
    }

    fn password_field<M: Clone + 'static>(&self, wrap: fn(Said) -> M) -> View<M> {
        let revealed = self.revealed || !self.secret;
        let mut inside: Vec<View<_>> = vec![
            password_entry(&self.password)
                .placeholder(&self.placeholder)
                .show_password(revealed)
                .on_password_input(move |text| wrap(Said::Typed(text)))
                .on_submit(wrap(Said::Submitted))
                .autofocus()
                .expand_width()
                .align(Align::Fill, Align::Center)
                .into(),
        ];
        if self.secret && self.caps_lock && !self.disabled && self.pin.is_none() {
            inside.push(
                icon("caps-lock-symbolic", ICON)
                    .opacity(CAPS_LOCK)
                    .align(Align::Center, Align::Center)
                    .into(),
            );
        }
        if self.secret && self.pin.is_none() {
            let peek = if revealed {
                "view-conceal-symbolic"
            } else {
                "view-reveal-symbolic"
            };
            inside.push(
                icon(peek, ICON)
                    .opacity(PEEK)
                    .accessible_name(tr!("show-text"))
                    .toggled(revealed)
                    .on_press(wrap(Said::Reveal))
                    .focusable(false)
                    .align(Align::Center, Align::Center)
                    .into(),
            );
        }
        self.pill(
            row(inside)
                .spacing(SPACING)
                .margin(Insets {
                    right: ENTRY_SIDE,
                    left: ENTRY_SIDE,
                    ..Insets::default()
                })
                .into(),
        )
        .key("face-password-pill")
    }

    fn pill<M: Clone + 'static>(&self, inside: View<M>) -> View<M> {
        let radius = meridian_toolkit::style::control_radius(ENTRY[1]);
        overlay![inside]
            .min_size(ENTRY[0], ENTRY[1])
            .radius(radius)
            .part(Tier::Bar)
            .focus_within()
            .refused(self.refusals)
            .enabled(!self.disabled)
            .into()
    }

    fn layouts_menu<M: Clone + 'static>(&self, wrap: fn(Said) -> M, lift: f32) -> View<M> {
        let shown = self.layouts.active.saturating_sub(1);
        let rows = self.layouts.names.iter().enumerate().map(|(index, name)| {
            menu_row(
                row![
                    radio(index == shown),
                    label(name).align(Align::Start, Align::Center),
                ]
                .spacing(4.0)
                .into(),
            )
            .flat_control()
            .on_press(wrap(Said::Layout(index)))
        });
        // Centered on the layout's button, which is beside the password,
        // which is in the middle.
        let middle = ENTRY[0] / 2.0 + LAYOUT_GAP + LAYOUT / 2.0;
        menu(rows.collect())
            .align(Align::Center, Align::End)
            .margin(Insets {
                left: 2.0 * middle,
                bottom: BOTTOM_MARGIN
                    + lift
                    + LINE
                    + 2.0 * SPACING
                    + ENTRY[1]
                    + MENU_GAP
                    + if self.pin_offered {
                        SWITCH + SPACING
                    } else {
                        0.0
                    },
                ..Insets::default()
            })
    }

    fn corner<M: Clone + 'static>(
        &self,
        output: &Output,
        open: Option<Menu>,
        wrap: fn(Said) -> M,
        lift: f32,
    ) -> View<M> {
        let toggle = |menu: Menu| {
            wrap(Said::Toggle {
                output: output.name.clone(),
                menu,
            })
        };
        let capsule_radius = meridian_toolkit::style::control_radius(CORNER_HEIGHT);
        let mut buttons: Vec<View<_>> = Vec::new();
        if let Some(level) = &self.battery {
            buttons.push(
                row![
                    battery(&level.charge, ICON).align(Align::Center, Align::Center),
                    label(format!("{} %", level.percentage.round()))
                        .font(BATTERY_FONT)
                        .align(Align::Start, Align::Center),
                ]
                .spacing(4.0)
                .align(Align::Start, Align::Center)
                .margin(Insets {
                    left: 8.0,
                    right: 4.0,
                    ..Insets::default()
                })
                .into(),
            );
        }
        if self.desktops.len() > 1 {
            let name = self.desktops.get(self.desktop).map_or("", String::as_str);
            let desktop = overlay![
                row![
                    label(name).align(Align::Start, Align::Center),
                    icon("pan-up-symbolic", ICON).align(Align::Center, Align::Center),
                ]
                .spacing(SPACING)
                .margin(Insets {
                    right: 12.0,
                    left: 12.0,
                    ..Insets::default()
                })
            ]
            .min_size(0.0, ROUND)
            .radius_within(capsule_radius, CAPSULE_ROOM)
            .bar_control(true, open == Some(Menu::Desktops))
            .on_press(toggle(Menu::Desktops))
            .focusable(false)
            .align(Align::Start, Align::Center);
            buttons.push(desktop.into());
        }
        if self.keys.available {
            buttons.push(
                round("input-keyboard-symbolic", capsule_radius, false).on_press(wrap(Said::Keys)),
            );
        }
        buttons.push(
            round(
                "system-shutdown-symbolic",
                capsule_radius,
                open == Some(Menu::Power),
            )
            .on_press(toggle(Menu::Power)),
        );
        overlay![row(buttons).spacing(4.0).margin(Insets::all(CAPSULE_ROOM))]
            .min_size(0.0, CORNER_HEIGHT)
            .radius(capsule_radius)
            .part(Tier::Bar)
            .align(Align::End, Align::End)
            .margin(Insets {
                right: CORNER_MARGIN,
                bottom: CORNER_MARGIN + lift,
                ..Insets::default()
            })
            .into()
    }

    fn corner_menu<M: Clone + 'static>(
        &self,
        open: Option<Menu>,
        wrap: fn(Said) -> M,
        lift: f32,
    ) -> Option<View<M>> {
        let menu = match open {
            Some(Menu::Desktops) => Some(menu(
                self.desktops
                    .iter()
                    .enumerate()
                    .map(|(index, name)| {
                        menu_row(
                            row![
                                radio(index == self.desktop),
                                label(name).align(Align::Start, Align::Center),
                            ]
                            .spacing(4.0)
                            .into(),
                        )
                        .flat_control()
                        .on_press(wrap(Said::Desktop(index)))
                    })
                    .collect(),
            )),
            Some(Menu::Power) => {
                let mut leaving = vec![Leave::Suspend];
                if self.power == Power::All {
                    leaving.extend([Leave::Restart, Leave::PowerOff]);
                }
                Some(menu(
                    leaving
                        .into_iter()
                        .map(|leave| {
                            menu_row(
                                label(leave.label())
                                    .align(Align::Center, Align::Center)
                                    .into(),
                            )
                            .min_size(0.0, 36.0)
                            .flat_control()
                            .on_press(wrap(Said::Leave(leave)))
                        })
                        .collect(),
                ))
            }
            Some(Menu::Layouts) | None => None,
        };
        menu.map(|menu| {
            menu.align(Align::End, Align::End).margin(Insets {
                right: CORNER_MARGIN,
                bottom: CORNER_MARGIN + lift + CORNER_HEIGHT + MENU_GAP,
                ..Insets::default()
            })
        })
    }
}

fn round<M>(name: &str, capsule_radius: f32, open: bool) -> View<M> {
    overlay![icon(name, ICON).align(Align::Center, Align::Center)]
        .min_size(ROUND, ROUND)
        .radius_within(capsule_radius, CAPSULE_ROOM)
        .bar_control(true, open)
        .focusable(false)
        .align(Align::Start, Align::Center)
        .into()
}

fn time_and_date() -> (String, String) {
    let now = meridian_time::now();
    let clock = match Store::desktop().get::<groups::Panel>().clock_format {
        HourFormat::TwelveHour => meridian_time::Clock::TwelveHour,
        HourFormat::TwentyFourHour => meridian_time::Clock::TwentyFourHour,
    };
    let time = meridian_time::time(now.time(), clock, false);
    let date = meridian_time::date(now.date(), meridian_time::Written::WeekdayDayMonth);
    (time, date)
}

fn ask_logind(leave: Leave, power: Power, tell: Rc<dyn Fn(Said)>) {
    let method = leave.method();
    meridian_loop::spawn(async move {
        let bus = match meridian_loop::bus::system().await {
            Ok(bus) => bus,
            Err(error) => {
                tracing::warn!("no system bus to {method} on: {error}");
                return;
            }
        };
        let interactive = power == Power::All;
        if let Err(error) = bus
            .call_method(
                Some(LOGIND),
                LOGIND_PATH,
                Some(LOGIND_MANAGER),
                method,
                &(interactive,),
            )
            .await
        {
            tracing::warn!("logind refused to {method}: {error}");
            if !interactive {
                tell(Said::Refused(tr!("not-allowed-while-locked")));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use meridian_toolkit::{
        Context,
        style::{Choices, Scheme, Style, Tier},
        surface::{Component, Surface, WindowOptions, window},
        testing::Driver,
    };

    use super::*;

    struct FaceProbe {
        face: Face,
        output: Output,
        choices: Choices,
        with_card: bool,
    }

    impl FaceProbe {
        fn new(
            sender: &Sender<Said>,
            choices: Choices,
            pin: Option<usize>,
            open_menu: Option<Menu>,
        ) -> Self {
            let output = Output::new("eDP-1", 1280, 800);
            let told = sender.clone();
            let face = Face {
                power: Power::All,
                tell: Rc::new(move |said| told.send(said)),
                time: ("12:34".to_owned(), "Monday, December 21".to_owned()),
                name: "Alex".to_owned(),
                picture: None,
                pickable: false,
                password: Secret::default(),
                placeholder: "Password".to_owned(),
                secret: true,
                revealed: false,
                refusals: 0,
                line: Line::Hint,
                hint: String::new(),
                caps_lock: false,
                waiting: false,
                disabled: false,
                pin,
                pin_offered: pin.is_some(),
                touchscreen: pin.is_some(),
                menu: open_menu.map(|menu| (output.name.clone(), menu)),
                layouts: Layouts {
                    names: vec!["English".to_owned(), "German".to_owned()],
                    short: vec!["en".to_owned(), "de".to_owned()],
                    active: 1,
                },
                keys: Keys {
                    available: true,
                    ..Keys::default()
                },
                battery: None,
                heights: HashMap::new(),
                desktops: vec!["Meridian".to_owned(), "Fallback".to_owned()],
                desktop: 0,
                _clock: sender.after(Duration::from_secs(3600), Said::Tick),
                _clock_format: None,
                _keyboard: None,
                _battery: Battery::inert(),
            };
            Self {
                face,
                output,
                choices,
                with_card: true,
            }
        }
    }

    impl Component for FaceProbe {
        type Message = Said;

        fn choices(&self, _session: Choices) -> Choices {
            self.choices
        }

        fn update(&mut self, _message: Said) {}

        fn view(&self, _cx: &Context) -> Vec<Surface<Said>> {
            let cards = if self.with_card {
                vec![look::card(label("Now Playing").into()).key("face-test-card")]
            } else {
                Vec::new()
            };
            let parts = Parts {
                cards,
                ..Parts::default()
            };
            vec![window(
                "face-probe",
                WindowOptions::new(),
                self.face.view(&self.output, |said| said, parts),
            )]
        }
    }

    fn close_color(left: [f32; 4], right: [f32; 4]) -> bool {
        left.into_iter()
            .zip(right)
            .all(|(a, b)| (a - b).abs() < 0.002)
    }

    #[test]
    fn pill_layout_corner_card_and_menu_use_shell_glass_when_enabled() {
        let choices = Choices {
            scheme: Scheme::Dark,
            glass: true,
            ..Choices::default()
        };
        let style = Style::new(choices);
        let driver = Driver::with_size(1280.0, 800.0, move |sender| {
            FaceProbe::new(&sender, choices, None, Some(Menu::Power))
        });

        let bar_glass = style.glass(Tier::Bar).fill;
        let card_glass = style.glass(Tier::Card).fill;
        let menu_glass = style.glass(Tier::Menu).fill;

        for key in ["face-password-pill", "face-layout-pill"] {
            let bg = driver
                .drawn_background_of_key(key)
                .unwrap_or_else(|| panic!("expected background for {key}"));
            assert!(
                close_color(bg.color, bar_glass),
                "{key} should paint Tier::Bar glass fill: got {:?}, expected {:?}",
                bg.color,
                bar_glass
            );
            assert!(
                bg.border.is_none(),
                "{key} on shell glass must rely on shader rim, not a 1 px border"
            );
        }

        let corner_bg = driver
            .drawn_background_of_key(Part::Corner)
            .expect("expected background for Part::Corner");
        assert!(
            close_color(corner_bg.color, bar_glass),
            "corner capsule should paint Tier::Bar glass fill: got {:?}, expected {:?}",
            corner_bg.color,
            bar_glass
        );
        assert!(corner_bg.border.is_none());

        let card_bg = driver
            .drawn_background_of_key("face-test-card")
            .expect("media/notifications card background");
        assert!(
            close_color(card_bg.color, card_glass),
            "look::card should paint Tier::Card glass fill"
        );
        assert!(card_bg.border.is_none());

        let menu_bg = driver
            .drawn_background_of_key(Part::Menu)
            .expect("open power menu background");
        assert!(
            close_color(menu_bg.color, menu_glass),
            "open power menu should paint Tier::Menu glass fill: got {:?}, expected {:?}",
            menu_bg.color,
            menu_glass
        );
        assert!(menu_bg.border.is_none());
    }

    #[test]
    fn face_surfaces_fall_back_to_solid_rimmed_chrome_when_glass_is_off() {
        let choices = Choices {
            scheme: Scheme::Dark,
            glass: false,
            ..Choices::default()
        };
        let style = Style::new(choices);
        let driver = Driver::with_size(1280.0, 800.0, move |sender| {
            FaceProbe::new(&sender, choices, None, Some(Menu::Power))
        });

        for key in ["face-password-pill", "face-layout-pill", "face-test-card"] {
            let bg = driver
                .drawn_background_of_key(key)
                .unwrap_or_else(|| panic!("expected solid background for {key}"));
            assert!(
                close_color(bg.color, style.overlay.background),
                "{key} with glass off should paint solid overlay fill: got {:?}, expected {:?}",
                bg.color,
                style.overlay.background
            );
            assert!(
                bg.border.is_some(),
                "{key} with glass off should draw a 1 px rim"
            );
        }

        let corner_bg = driver
            .drawn_background_of_key(Part::Corner)
            .expect("expected solid background for Part::Corner");
        assert!(close_color(corner_bg.color, style.overlay.background));
        assert!(corner_bg.border.is_some());

        let menu_bg = driver
            .drawn_background_of_key(Part::Menu)
            .expect("open power menu solid background");
        assert!(
            close_color(menu_bg.color, style.floating.background),
            "open power menu with glass off should paint solid floating fill"
        );
        assert!(menu_bg.border.is_some());
    }

    #[test]
    fn touch_pin_pad_uses_one_glass_card_with_flat_un_nested_digit_keys() {
        let choices = Choices {
            scheme: Scheme::Dark,
            glass: true,
            ..Choices::default()
        };
        let style = Style::new(choices);
        let driver = Driver::with_size(1280.0, 800.0, move |sender| {
            let mut probe = FaceProbe::new(&sender, choices, Some(4), None);
            probe.with_card = false;
            probe
        });

        let card_glass = style.glass(Tier::Card).fill;
        let pad_bg = driver
            .drawn_background_of_key("face-pin-pad")
            .expect("PIN pad card background");
        assert!(
            close_color(pad_bg.color, card_glass),
            "PIN pad container should paint Tier::Card glass fill"
        );
        assert!(pad_bg.border.is_none());

        let control_fill = style.controls(true).fill;
        let expected_key_color = [
            style.glass(Tier::Card).foreground[0],
            style.glass(Tier::Card).foreground[1],
            style.glass(Tier::Card).foreground[2],
            style.glass(Tier::Card).foreground[3] * control_fill,
        ];
        for slot in 0_usize..11 {
            let key_bg = driver
                .drawn_background_of_key(("face-pin-key", slot))
                .unwrap_or_else(|| panic!("expected PIN key {slot}"));
            assert!(
                close_color(key_bg.color, expected_key_color),
                "PIN key {slot} should use flat on-glass control shade, not nested glass: got {:?}, expected {:?}",
                key_bg.color,
                expected_key_color
            );
            assert!(
                key_bg.border.is_some(),
                "PIN key {slot} should carry subtle inset rim on glass"
            );
        }

        let shell_glass_rects = driver
            .drawn_backgrounds()
            .into_iter()
            .filter(|bg| close_color(bg.color, card_glass) && bg.border.is_none())
            .count();
        assert_eq!(
            shell_glass_rects, 3,
            "only face-pill, corner capsule, and the single PIN pad card should paint shell glass (never 11 digit keys)"
        );
    }

    #[test]
    fn face_glass_tracks_light_scheme_tokens_without_hardcoded_white_fills() {
        let choices = Choices {
            scheme: Scheme::Light,
            glass: true,
            ..Choices::default()
        };
        let style = Style::new(choices);
        let driver = Driver::with_size(1280.0, 800.0, move |sender| {
            FaceProbe::new(&sender, choices, None, Some(Menu::Layouts))
        });

        let bar_glass = style.glass(Tier::Bar).fill;
        let menu_glass = style.glass(Tier::Menu).fill;
        for key in ["face-password-pill", "face-layout-pill"] {
            let bg = driver
                .drawn_background_of_key(key)
                .unwrap_or_else(|| panic!("expected light glass background for {key}"));
            assert!(close_color(bg.color, bar_glass));
            assert!(bg.border.is_none());
        }
        let layouts_bg = driver
            .drawn_background_of_key(Part::Layouts)
            .expect("open layouts menu background");
        assert!(close_color(layouts_bg.color, menu_glass));
        assert!(layouts_bg.border.is_none());
    }
}
