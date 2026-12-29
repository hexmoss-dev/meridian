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
mod keypad;
pub mod look;
#[cfg(test)]
mod tests;
mod view;

use meridian_locale::tr;
use std::{collections::HashMap, path::PathBuf, rc::Rc};

use meridian_config::{
    Group, Store,
    groups::{self, HourFormat},
};
use meridian_control::{Follower, Keys, Layouts};
use meridian_toolkit::{Display, Secret, Sender, Timer, View};

use crate::{battery::Battery, keypad::KeySound};
pub use crate::{battery::Level, keypad::PadKey};

const LOGIND: &str = "org.freedesktop.login1";
const LOGIND_PATH: &str = "/org/freedesktop/login1";
const LOGIND_MANAGER: &str = "org.freedesktop.login1.Manager";
pub(crate) const SPACING: f32 = 6.0;
pub(crate) const ICON: f32 = 16.0;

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
    Dismiss,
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
    /// A digit typed into the PIN field.
    Digit(char),
    /// Backspace in the PIN field.
    Erase,
    /// A key pressed on the on-screen PIN number pad.
    Pad(PadKey),
    /// On-screen keyboard sound settings changed.
    KeySoundChanged,
    /// The link from the PIN to the password, or back.
    SwitchEntry,
    Touchscreen(bool),
    Reveal,
    /// A menu's button pressed on the output of that name.
    Toggle {
        output: String,
        menu: Menu,
    },
    /// Pointer press outside an open menu.
    DismissMenu,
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
    key_sound: KeySound,
    play_sound: Rc<dyn Fn(&'static str, f64)>,
    _clock: Timer,
    _settings: Option<meridian_loop::Source>,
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
        let settings_tell = Rc::clone(&tell);
        let settings = meridian_loop::follow(
            &Store::desktop(),
            &[groups::Panel::NAME, groups::Keyboard::NAME],
            move |written| {
                if written.iter().any(|name| name == groups::Panel::NAME) {
                    settings_tell(Said::Tick);
                }
                if written.iter().any(|name| name == groups::Keyboard::NAME) {
                    settings_tell(Said::KeySoundChanged);
                }
            },
        );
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
            key_sound: KeySound::load(),
            play_sound: Rc::new(meridian_services::audio::play_key),
            _clock: sender.each_minute(wrap(Said::Tick)),
            _settings: settings,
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
            Said::Digit(digit) => return self.push_pin_digit(digit),
            Said::Erase => self.erase_pin_digit(),
            Said::Pad(key) => return self.press_pad_key(key),
            Said::KeySoundChanged => self.key_sound = KeySound::load(),
            Said::Touchscreen(there) => self.touchscreen = there,
            Said::Reveal => self.revealed = !self.revealed,
            Said::Toggle { output, menu } => {
                let open = self.menu.as_ref() == Some(&(output.clone(), menu));
                self.menu = (!open).then_some((output, menu));
            }
            Said::DismissMenu => {
                self.menu = None;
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
                if pressed && self.menu.is_some() {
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

    fn push_pin_digit(&mut self, digit: char) -> Option<Said> {
        let length = self.pin?;
        if self.disabled {
            return None;
        }
        keypad::push_digit(&mut self.password, &mut self.line, length, digit)
    }

    fn erase_pin_digit(&mut self) {
        if !self.disabled {
            keypad::erase_digit(&mut self.password);
        }
    }

    fn press_pad_key(&mut self, key: PadKey) -> Option<Said> {
        if self.disabled {
            return None;
        }
        match key {
            PadKey::Digit(digit) => {
                let length = self.pin?;
                if self.password.as_str().len() >= length {
                    return None;
                }
                self.play_pad_sound(key);
                keypad::push_digit(&mut self.password, &mut self.line, length, digit)
            }
            PadKey::Erase => {
                self.play_pad_sound(key);
                keypad::erase_digit(&mut self.password);
                None
            }
        }
    }

    fn play_pad_sound(&self, key: PadKey) {
        if let Some((name, volume)) = self.key_sound.sound_for(key) {
            (self.play_sound)(name, volume);
        }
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

fn is_polkit_dismissed(error: &zbus::Error) -> bool {
    let Some(name) = meridian_loop::bus::error_name(error) else {
        return false;
    };
    if name.as_str().ends_with("NotAuthorizedDismissed") {
        return true;
    }
    meridian_loop::bus::error_message(error).is_some_and(|text| {
        let lower = text.to_ascii_lowercase();
        lower.contains("dismissed") || lower.contains("canceled") || lower.contains("cancelled")
    })
}

fn logind_refusal(power: Power, error: &zbus::Error) -> Option<String> {
    if power == Power::All && is_polkit_dismissed(error) {
        return None;
    }
    Some(if power == Power::Suspend {
        tr!("not-allowed-while-locked")
    } else {
        tr!("not-allowed")
    })
}

fn ask_logind(leave: Leave, power: Power, tell: Rc<dyn Fn(Said)>) {
    let method = leave.method();
    meridian_loop::spawn(async move {
        let bus = match meridian_loop::bus::system().await {
            Ok(bus) => bus,
            Err(error) => {
                tracing::warn!("no system bus to {method} on: {error}");
                tell(Said::Refused(tr!("not-allowed")));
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
            if let Some(message) = logind_refusal(power, &error) {
                tell(Said::Refused(message));
            }
        }
    });
}
