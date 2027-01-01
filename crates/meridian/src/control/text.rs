//! The control socket's wire format: one request a line, its words split by
//! the unit separator (or spaces, when there is none), and one line of JSON
//! back. The words are those of the `meridian` command.

use std::{path::PathBuf, time::Duration};

use serde_json::{Value, json};

use super::{
    Action, Fake, KeyAction, LayoutSwitch, Pattern, PlugMode, PointerAction, Request, Response,
    Shot, StyleAsk, StyleKind, StyleSide, Switch, TouchAction, TrayItemUpdate, WindowMatch,
    WorkspaceTarget, notation,
};
use crate::{autostart::MAX_FIELD_BYTES, window::WindowId};

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);
// evdev button codes.
const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;
const BTN_MIDDLE: u32 = 0x112;

/// A request as read off the socket. A screenshot asked for there is written
/// to a file.
#[derive(Debug, PartialEq)]
pub struct Line {
    pub requests: Vec<Request>,
    pub png: Option<Png>,
}

/// Where a screenshot is written, and whether to compress for smaller size
/// over faster encoding.
#[derive(Debug, Clone, PartialEq)]
pub struct Png {
    pub path: PathBuf,
    pub small: bool,
}

impl Line {
    fn of(request: Request) -> Self {
        Self {
            requests: vec![request],
            png: None,
        }
    }
}

/// A request that does not read as one, saying what it lacks.
#[derive(Debug, PartialEq, thiserror::Error)]
#[error("{0}")]
pub struct ParseError(String);

impl From<&str> for ParseError {
    fn from(text: &str) -> Self {
        Self(text.to_owned())
    }
}

impl From<String> for ParseError {
    fn from(text: String) -> Self {
        Self(text)
    }
}

/// What stands for a newline in a word, as a request is a line.
pub const NEWLINE: char = '\x1e';

pub fn split(line: &str) -> Vec<&str> {
    let separator = if line.contains('\x1f') { '\x1f' } else { ' ' };
    line.split(separator)
        .filter(|word| !word.is_empty())
        .collect()
}

/// Reads a request; `windows` tells which windows a match picks, most
/// recently focused first.
///
/// # Errors
/// Returns [`ParseError`] when `words` is empty, names an unknown command, or
/// has invalid arguments.
pub fn parse(
    words: &[&str],
    windows: &dyn Fn(&WindowMatch) -> Vec<WindowId>,
) -> Result<Line, ParseError> {
    let (&noun, arguments) = words.split_first().ok_or("empty request")?;
    let single = |request| Ok(Line::of(request));
    match (noun, arguments) {
        ("window", arguments) => window(arguments, windows),
        ("workspace", arguments) => workspace(arguments),
        ("output", []) => single(Request::Outputs),
        ("output", ["power", on]) => single(Request::OutputPower {
            output: None,
            on: power(on)?,
        }),
        ("output", [name, "power", on]) => single(Request::OutputPower {
            output: (*name != "all").then(|| (*name).to_owned()),
            on: power(on)?,
        }),
        ("action", []) => single(Request::Actions),
        ("action", words) => Action::from_words(words)
            .map(|action| Line::of(Request::Action(action)))
            .ok_or_else(|| format!("no action {}", words.join(" ")).into()),
        ("shortcut", []) => single(Request::Shortcuts),
        ("rule", []) => single(Request::Rules),
        ("version", []) => single(Request::Version),
        ("input", []) => single(Request::Devices),
        ("pointer", []) => single(Request::PointerPlace),
        ("spawn", []) => Err("spawn needs a program".into()),
        ("spawn", words) => single(Request::Spawn(
            words.iter().map(|&word| word.to_owned()).collect(),
        )),
        ("lock", []) => single(Request::Action(Action::LockScreen)),
        ("layer", []) => single(Request::Layers),
        ("priority", []) => single(Request::Priority),
        ("performance", []) => single(Request::Performance),
        ("gpu-memory", []) => single(Request::GpuMemory),
        ("gpu", []) => single(Request::Gpu),
        ("stop-stream", []) => single(Request::StopStream),
        ("color", []) => single(Request::PickColor),
        ("quit", []) => single(Request::Quit),
        ("keyboard-layout", arguments) => keyboard_layout(arguments),
        ("screenshot", arguments) => screenshot(arguments),
        ("input", ["pointer", rest @ ..]) => pointer(rest),
        ("input", ["touch", rest @ ..]) => touch(rest),
        ("input", ["key", rest @ ..]) => key(rest),
        ("input", ["type"]) => Err("input type needs text".into()),
        ("input", ["type", text @ ..]) => single(Request::Type(text.join(" "))),
        ("test", ["wait", rest @ ..]) => wait(rest),
        ("test", ["plug"]) => single(Request::Plug {
            name: None,
            mode: None,
        }),
        ("test", ["plug", name]) => single(Request::Plug {
            name: Some((*name).to_owned()),
            mode: None,
        }),
        ("test", ["plug", name, mode]) => single(Request::Plug {
            name: Some((*name).to_owned()),
            mode: Some(plug_mode(mode)?),
        }),
        ("test", ["unplug", name]) => single(Request::Unplug((*name).to_owned())),
        ("test", ["unplug", ..]) => Err("test unplug needs an output name".into()),
        ("test", ["pointer", word]) => single(Request::Fake(Fake::Pointer(plugged(word)?))),
        ("test", ["touchscreen", word]) => single(Request::Fake(Fake::Touchscreen(plugged(word)?))),
        ("test", ["motor", word]) => single(Request::Fake(Fake::Motor(plugged(word)?))),
        ("test", ["felt"]) => single(Request::Felt),
        ("test", ["late", millis, "touch", rest @ ..]) => late_touch(millis, rest),
        ("on-screen-keyboard", []) => single(Request::OnScreenKeyboard(None)),
        ("on-screen-keyboard", [word]) => single(Request::OnScreenKeyboard(Some(switch(word)?))),
        ("on-screen-keyboard", _) => Err("on-screen-keyboard takes on, off or toggle".into()),
        ("style", words) => single(Request::Style(style_ask(words)?)),
        ("overview", []) => single(Request::Overview(None)),
        ("overview", [word]) => single(Request::Overview(Some(switch(word)?))),
        ("overview", _) => Err("overview takes on, off or toggle".into()),
        ("dim", ["on"]) => single(Request::Dim(true)),
        ("dim", ["off"]) => single(Request::Dim(false)),
        ("dim", _) => Err("dim takes on or off".into()),
        ("activity", []) => single(Request::Activity),
        ("activity", _) => Err("activity takes nothing".into()),
        ("dock-reach", [pixels]) => match pixels.parse::<i32>() {
            Ok(pixels) if pixels >= 0 => single(Request::DockReach(pixels)),
            _ => Err(format!("dock-reach takes a number of pixels, not {pixels}").into()),
        },
        ("dock-reach", _) => Err("dock-reach takes a number of pixels".into()),
        ("autostart-background", rest) => autostart_background(rest),
        ("tray-item", rest) => tray_item(rest),
        ("autostart-reveal", [app_id]) => {
            single(Request::AutostartReveal(bounded_field(app_id, "app id")?))
        }
        ("autostart-reveal", _) => Err("autostart-reveal takes an app id".into()),
        ("home", []) => single(Request::Home),
        ("home", _) => Err("home takes nothing".into()),
        (
            "output" | "layer" | "priority" | "performance" | "color" | "quit" | "input" | "test"
            | "shortcut" | "rule" | "version" | "pointer" | "lock" | "gpu",
            [first, ..],
        ) => Err(format!("{noun} does not take {first}").into()),
        (other, _) => Err(format!("unknown request {other}").into()),
    }
}

fn window_match(word: &str) -> Option<Result<WindowMatch, ParseError>> {
    let regex = |pattern: &str, matching: fn(Pattern) -> WindowMatch| {
        Pattern::compile(pattern)
            .map(matching)
            .map_err(|error| format!("{word} is no pattern: {error}").into())
    };
    if let Ok(id) = word.parse() {
        return Some(Ok(WindowMatch::Id(WindowId(id))));
    }
    let (kind, value) = word.split_once(':')?;
    Some(match kind {
        "app" => regex(value, WindowMatch::App),
        "title" => regex(value, WindowMatch::Title),
        "pid" => value
            .parse()
            .map(WindowMatch::Pid)
            .map_err(|_| format!("{value} is no pid").into()),
        "identifier" => (!value.is_empty())
            .then(|| WindowMatch::Identifier(value.to_owned()))
            .ok_or_else(|| "identifier cannot be empty".into()),
        _ => return None,
    })
}

const WINDOW_VERBS: [&str; 13] = [
    "focused",
    "focus",
    "close",
    "kill",
    "maximize",
    "minimize",
    "fullscreen",
    "above",
    "sticky",
    "move",
    "resize",
    "workspace",
    "pick",
];

fn window(
    arguments: &[&str],
    windows: &dyn Fn(&WindowMatch) -> Vec<WindowId>,
) -> Result<Line, ParseError> {
    // The window a word names, the focused one without it.
    let one = |word: Option<&&str>| -> Result<WindowId, ParseError> {
        let Some(word) = word else {
            return windows(&WindowMatch::Focused)
                .first()
                .copied()
                .ok_or_else(|| "no window is focused".into());
        };
        let matching = window_match(word).unwrap_or_else(|| {
            Err(format!("{word} names no window: give an ID, app:, title: or pid:").into())
        })?;
        windows(&matching)
            .first()
            .copied()
            .ok_or_else(|| format!("no window matches {word}").into())
    };
    let single = |request| Ok(Line::of(request));
    let Some((&verb, rest)) = arguments.split_first() else {
        return single(Request::Windows(None));
    };
    if !WINDOW_VERBS.contains(&verb) {
        return match (window_match(verb), rest) {
            (Some(matching), []) => single(Request::Windows(Some(matching?))),
            _ => Err(format!("unknown window request {verb}").into()),
        };
    }
    let numbers = |first: &str, second: &str| first.parse().ok().zip(second.parse().ok());
    match (verb, rest) {
        ("focused", []) => single(Request::Window(one(None)?)),
        ("pick", []) => single(Request::PickWindow),
        ("focus", [] | [_]) => single(Request::Focus(one(rest.first())?)),
        ("close", [] | [_]) => single(Request::Close(one(rest.first())?)),
        ("kill", [] | [_]) => single(Request::Kill(one(rest.first())?)),
        ("maximize" | "minimize" | "fullscreen" | "above" | "sticky", [] | [_] | [_, _]) => {
            let (target, state) = match rest {
                [word] if switch(word).is_ok() => (None, Some(word)),
                [target] => (Some(target), None),
                [target, state] => (Some(target), Some(state)),
                _ => (None, None),
            };
            let id = one(target)?;
            let switch = state.map_or(Ok(Switch::Toggle), |word| switch(word))?;
            single(match verb {
                "maximize" => Request::Maximize(id, switch),
                "minimize" => Request::Minimize(id, switch),
                "above" => Request::Above(id, switch),
                "sticky" => Request::Sticky(id, switch),
                _ => Request::Fullscreen(id, switch),
            })
        }
        ("move" | "resize", [.., first, second]) if rest.len() <= 3 => {
            let id = one(rest.first().filter(|_| rest.len() == 3))?;
            let (first, second) =
                numbers(first, second).ok_or_else(|| format!("window {verb} needs two numbers"))?;
            single(if verb == "move" {
                Request::Move {
                    window: id,
                    x: first,
                    y: second,
                }
            } else {
                Request::Resize {
                    window: id,
                    width: first,
                    height: second,
                }
            })
        }
        ("move" | "resize", _) => Err(format!("window {verb} needs two numbers").into()),
        ("workspace", [.., target]) if rest.len() <= 2 => {
            let id = one(rest.first().filter(|_| rest.len() == 2))?;
            single(Request::MoveToWorkspace {
                window: id,
                workspace: workspace_target(target)?,
            })
        }
        ("workspace", _) => Err("window workspace needs a workspace".into()),
        (verb, _) => Err(format!("window {verb} takes fewer words").into()),
    }
}

fn workspace_target(word: &str) -> Result<WorkspaceTarget, ParseError> {
    WorkspaceTarget::from_word(word).ok_or_else(|| format!("no workspace {word}").into())
}

fn workspace(arguments: &[&str]) -> Result<Line, ParseError> {
    let (target, output) = match arguments {
        [] => return Ok(Line::of(Request::WorkspaceList)),
        ["go", target] => (target, None),
        ["go", target, "--output", name] | ["go", "--output", name, target] => {
            (target, Some((*name).to_owned()))
        }
        ["go", ..] => return Err("workspace go needs a workspace".into()),
        _ => return Err("workspace takes go and a workspace".into()),
    };
    Ok(Line::of(Request::GoToWorkspace {
        output,
        target: workspace_target(target)?,
    }))
}

fn keyboard_layout(arguments: &[&str]) -> Result<Line, ParseError> {
    let switch = match arguments {
        [] => None,
        ["next"] => Some(LayoutSwitch::Next),
        ["prev"] => Some(LayoutSwitch::Previous),
        [number] => Some(LayoutSwitch::Number(
            number
                .parse()
                .map_err(|_| format!("no keyboard layout {number}"))?,
        )),
        _ => return Err("keyboard-layout takes next, prev or a number".into()),
    };
    Ok(Line::of(Request::KeyboardLayouts(switch)))
}

fn power(word: &str) -> Result<bool, ParseError> {
    match word {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err(format!("power is on or off, not {word}").into()),
    }
}

fn plug_mode(word: &str) -> Result<PlugMode, ParseError> {
    let parsed = word.split_once('x').and_then(|(width, rest)| {
        let (height, rate) = rest.split_once('@')?;
        let hertz: f64 = rate.parse().ok()?;
        if !hertz.is_finite() || hertz <= 0.0 {
            return None;
        }
        let rounded = (hertz * 1000.0).round();
        if !(1.0..=f64::from(i32::MAX)).contains(&rounded) {
            return None;
        }
        Some((width.parse().ok()?, height.parse().ok()?, rounded as i32))
    });
    match parsed {
        Some((width, height, millihertz)) if width > 0 && height > 0 => Ok(PlugMode {
            width,
            height,
            millihertz,
        }),
        _ => Err(format!("{word} is no mode, as 1440x900@90").into()),
    }
}

fn plugged(word: &str) -> Result<bool, ParseError> {
    match word {
        "plug" => Ok(true),
        "unplug" => Ok(false),
        _ => Err(format!("expected plug or unplug, not {word}").into()),
    }
}

fn style_ask(words: &[&str]) -> Result<StyleAsk, ParseError> {
    let Some((first, rest)) = words.split_first() else {
        return Ok(StyleAsk::InUse);
    };
    let kind = match *first {
        "dark" | "light" | "toggle" if rest.is_empty() => {
            return Ok(StyleAsk::Go(match *first {
                "dark" => Switch::On,
                "light" => Switch::Off,
                _ => Switch::Toggle,
            }));
        }
        "gtk" => StyleKind::Gtk,
        "icon" => StyleKind::Icon,
        "cursor" => StyleKind::Cursor,
        "accent" => StyleKind::Accent,
        "wallpaper" => StyleKind::Wallpaper,
        "sound" => StyleKind::Sound,
        other => {
            return Err(format!(
                "style takes light, dark, toggle, gtk, icon, cursor, accent, wallpaper or sound, not {other}"
            )
            .into());
        }
    };
    let (mut name, mut side, mut pixels) = (None, None, None);
    let mut rest = rest.iter();
    while let Some(word) = rest.next() {
        match *word {
            "--light" | "--dark" if side.is_some() => {
                return Err("--light and --dark go one at a time".into());
            }
            "--light" => side = Some(StyleSide::Light),
            "--dark" => side = Some(StyleSide::Dark),
            "--size" => {
                let given = rest.next().ok_or("--size takes a number of pixels")?;
                pixels = Some(
                    given
                        .parse::<i32>()
                        .ok()
                        .filter(|pixels| *pixels > 0)
                        .ok_or_else(|| format!("{given} is no cursor size"))?,
                );
            }
            other if name.is_none() => name = Some(other.to_owned()),
            other => return Err(format!("{other} is one word too many").into()),
        }
    }
    if side.is_some() && !matches!(kind, StyleKind::Cursor | StyleKind::Wallpaper) {
        return Err(format!("{} is the same for both styles", kind.word()).into());
    }
    if pixels.is_some() && kind != StyleKind::Cursor {
        return Err("--size is for the cursor".into());
    }
    if side.is_some() && name.is_none() {
        return Err("--light and --dark go with a name".into());
    }
    Ok(match (kind, name, side, pixels) {
        (StyleKind::Cursor, None, None, None) => StyleAsk::Choices(kind),
        (StyleKind::Cursor, name, side, pixels) => StyleAsk::Cursor {
            name,
            side,
            size: pixels,
        },
        (StyleKind::Wallpaper, Some(name), side, _) => StyleAsk::Wallpaper { name, side },
        (kind, Some(name), ..) => StyleAsk::Pick(kind, name),
        (kind, None, ..) => StyleAsk::Choices(kind),
    })
}

fn switch(word: &str) -> Result<Switch, ParseError> {
    match word {
        "on" | "true" => Ok(Switch::On),
        "off" | "false" => Ok(Switch::Off),
        "toggle" => Ok(Switch::Toggle),
        _ => Err("expected on, off or toggle".into()),
    }
}

fn timeout(word: Option<&&str>) -> Result<Duration, ParseError> {
    word.map_or(Ok(DEFAULT_TIMEOUT), |word| {
        word.parse()
            .map(Duration::from_millis)
            .map_err(|_| "expected a timeout in milliseconds".into())
    })
}

fn key(arguments: &[&str]) -> Result<Line, ParseError> {
    let (keysym, rest) = arguments
        .split_first()
        .ok_or("input key needs a keysym name")?;
    let action = match rest.first() {
        None | Some(&"tap") => KeyAction::Tap,
        Some(&"press") => KeyAction::Press,
        Some(&"release") => KeyAction::Release,
        Some(_) => return Err("expected press, release or tap".into()),
    };
    Ok(Line::of(Request::Key {
        keysym: (*keysym).to_owned(),
        action,
    }))
}

fn wait(arguments: &[&str]) -> Result<Line, ParseError> {
    match arguments {
        ["window", pattern, rest @ ..] => Ok(Line::of(Request::WaitWindow {
            pattern: (*pattern).to_owned(),
            timeout: timeout(rest.first())?,
        })),
        ["window"] => Err("test wait window needs a name to match".into()),
        ["idle", rest @ ..] => Ok(Line::of(Request::WaitIdle {
            timeout: timeout(rest.first())?,
        })),
        [other, ..] => Err(format!("unknown test wait request {other}").into()),
        [] => Err("test wait needs window or idle".into()),
    }
}

fn screenshot(arguments: &[&str]) -> Result<Line, ParseError> {
    let (small, arguments) = match arguments {
        ["--small", rest @ ..] => (true, rest),
        rest => (false, rest),
    };
    let (alone, words): (Vec<&str>, Vec<&str>) = arguments
        .iter()
        .copied()
        .partition(|&word| word == "--alone");
    let (shot, rest) = match words.as_slice() {
        ["--window", id, rest @ ..] if !alone.is_empty() => (
            Shot::WindowAlone(WindowId(
                id.parse().map_err(|_| format!("no window with id {id}"))?,
            )),
            rest,
        ),
        _ if !alone.is_empty() => return Err("--alone goes with --window".into()),
        ["--output", name, rest @ ..] => (Shot::Output((*name).to_owned()), rest),
        ["--window-at", x, y, rest @ ..] => {
            let at = |value: &str| value.parse().map_err(|_| format!("{value} is no place"));
            (Shot::WindowAt(at(x)?, at(y)?), rest)
        }
        ["--window", id, rest @ ..] => (
            Shot::Window(WindowId(
                id.parse().map_err(|_| format!("no window with id {id}"))?,
            )),
            rest,
        ),
        rest => (Shot::Screen, rest),
    };
    let path = rest.first().ok_or("screenshot needs a file to write")?;
    Ok(Line {
        requests: vec![Request::Screenshot(shot)],
        png: Some(Png {
            path: PathBuf::from(path),
            small,
        }),
    })
}

fn pointer(arguments: &[&str]) -> Result<Line, ParseError> {
    let number = |word: &str| word.parse::<f64>().ok().filter(|number| number.is_finite());
    let requests = match arguments {
        ["move", x, y] => {
            let (Some(x), Some(y)) = (number(x), number(y)) else {
                return Err("input pointer move needs x and y".into());
            };
            vec![PointerAction::MoveTo { x, y }]
        }
        ["move-by", dx, dy] => {
            let (Some(dx), Some(dy)) = (number(dx), number(dy)) else {
                return Err("input pointer move-by needs dx and dy".into());
            };
            vec![PointerAction::MoveBy { dx, dy }]
        }
        ["scroll", dx, dy] => {
            let (Some(dx), Some(dy)) = (number(dx), number(dy)) else {
                return Err("input pointer scroll needs dx and dy".into());
            };
            vec![PointerAction::Scroll { dx, dy }]
        }
        ["swipe", fingers, dx, dy] => {
            let (Ok(fingers), Some(dx), Some(dy)) = (fingers.parse(), number(dx), number(dy))
            else {
                return Err("input pointer swipe needs fingers, dx and dy".into());
            };
            vec![PointerAction::Swipe { fingers, dx, dy }]
        }
        ["swipe-begin", fingers] => {
            let Ok(fingers) = fingers.parse() else {
                return Err("input pointer swipe-begin needs fingers".into());
            };
            vec![PointerAction::SwipeBegin { fingers }]
        }
        ["swipe-by", dx, dy] => {
            let (Some(dx), Some(dy)) = (number(dx), number(dy)) else {
                return Err("input pointer swipe-by needs dx and dy".into());
            };
            vec![PointerAction::SwipeBy { dx, dy }]
        }
        ["swipe-end"] => vec![PointerAction::SwipeEnd { cancelled: false }],
        ["swipe-cancel"] => vec![PointerAction::SwipeEnd { cancelled: true }],
        ["scroll-fingers", dx, dy] => {
            let (Some(dx), Some(dy)) = (number(dx), number(dy)) else {
                return Err("input pointer scroll-fingers needs dx and dy".into());
            };
            vec![PointerAction::ScrollFingers { dx, dy }]
        }
        ["scroll-lifted"] => vec![PointerAction::ScrollLifted],
        ["pinch", fingers, scale, rotation] => {
            let (Ok(fingers), Some(scale), Some(rotation)) =
                (fingers.parse(), number(scale), number(rotation))
            else {
                return Err("input pointer pinch needs fingers, scale and rotation".into());
            };
            vec![PointerAction::Pinch {
                fingers,
                scale,
                rotation,
            }]
        }
        ["button", name, rest @ ..] => {
            let button = match *name {
                "left" => BTN_LEFT,
                "right" => BTN_RIGHT,
                "middle" => BTN_MIDDLE,
                code => code
                    .parse()
                    .ok()
                    .filter(|&code| code != 0)
                    .ok_or(format!("unknown button {code}"))?,
            };
            match rest.first().copied().unwrap_or("click") {
                "press" => vec![PointerAction::Press(button)],
                "release" => vec![PointerAction::Release(button)],
                "click" => vec![PointerAction::Press(button), PointerAction::Release(button)],
                _ => return Err("expected press, release or click".into()),
            }
        }
        ["button"] => return Err("input pointer button needs a button name".into()),
        [other, ..] => return Err(format!("unknown input pointer request {other}").into()),
        [] => {
            return Err("input pointer needs move, move-by, button, scroll, swipe or pinch".into());
        }
    };
    Ok(Line {
        requests: requests.into_iter().map(Request::Pointer).collect(),
        png: None,
    })
}

fn touch(arguments: &[&str]) -> Result<Line, ParseError> {
    Ok(Line::of(Request::Touch(touch_action(arguments)?)))
}

fn late_touch(millis: &str, arguments: &[&str]) -> Result<Line, ParseError> {
    let ago = millis
        .parse::<f64>()
        .ok()
        .filter(|millis| millis.is_finite() && *millis >= 0.0)
        .ok_or_else(|| format!("{millis} is no number of milliseconds"))?;
    let ago = Duration::try_from_secs_f64(ago / 1000.0)
        .map_err(|_| format!("{millis} milliseconds ago is too long ago"))?;
    Ok(Line::of(Request::LateTouch(touch_action(arguments)?, ago)))
}

fn touch_action(arguments: &[&str]) -> Result<TouchAction, ParseError> {
    let finger = |word: &str| {
        word.parse::<u32>()
            .map_err(|_| format!("{word} is no finger"))
    };
    let place = |x: &str, y: &str| match (x.parse::<f64>(), y.parse::<f64>()) {
        (Ok(x), Ok(y)) if x.is_finite() && y.is_finite() => Ok((x, y)),
        _ => Err(format!("{x} {y} is no place")),
    };
    let action = match arguments {
        ["down", f, x, y] => {
            let (x, y) = place(x, y)?;
            TouchAction::Down {
                finger: finger(f)?,
                x,
                y,
            }
        }
        ["move", f, x, y] => {
            let (x, y) = place(x, y)?;
            TouchAction::Move {
                finger: finger(f)?,
                x,
                y,
            }
        }
        ["up", f] => TouchAction::Up { finger: finger(f)? },
        ["cancel", f] => TouchAction::Cancel { finger: finger(f)? },
        _ => {
            return Err(
                "input touch needs down FINGER X Y, move FINGER X Y, up FINGER or cancel FINGER"
                    .into(),
            );
        }
    };
    Ok(action)
}

pub fn encode(response: &Response) -> Value {
    match response {
        Response::Done => json!({ "ok": true }),
        Response::Windows(windows) => json!({ "ok": true, "windows": windows }),
        Response::Window(window) => json!({ "ok": true, "window": window }),
        Response::Outputs(outputs) => json!({ "ok": true, "outputs": outputs }),
        Response::Output(output) => json!({ "ok": true, "output": output }),
        Response::Screenshot { image, frame } => {
            json!({ "ok": true, "width": image.width, "height": image.height, "frame": frame })
        }
        Response::StyleIs { dark } => {
            json!({ "ok": true, "style": if *dark { "dark" } else { "light" } })
        }
        Response::StyleInUse(in_use) => json!({
            "ok": true,
            "style": in_use.style,
            "accent": in_use.accent,
            "gtk": in_use.gtk,
            "icon": in_use.icon,
            "cursor": in_use.cursor,
            "wallpaper": in_use.wallpaper,
            "sound": in_use.sound,
        }),
        Response::StyleChoices(choices) => json!({ "ok": true, "choices": choices }),
        Response::Overview {
            active,
            selected,
            places,
        } => json!({ "ok": true, "active": active, "selected": selected, "places": places }),
        Response::Workspaces { count, active } => {
            json!({ "ok": true, "count": count, "active": active })
        }
        Response::WorkspaceList(workspaces) => json!({ "ok": true, "workspaces": workspaces }),
        Response::Layers(layers) => json!({ "ok": true, "layers": layers }),
        Response::Priority { cpu, vram } => {
            json!({ "ok": true, "priority": { "cpu": cpu, "vram": vram } })
        }
        Response::Performance(numbers) => {
            let ms = |(average, most): (Duration, Duration)| {
                [average.as_secs_f64() * 1000.0, most.as_secs_f64() * 1000.0]
            };
            json!({
                "ok": true,
                "performance": {
                    "frames": numbers.frames,
                    "drawing_ms": ms(numbers.drawing),
                    "gpu_ms": numbers.gpu.map(ms),
                    "input_ms": numbers.input.map(ms),
                    "late": numbers.late,
                    "hitch_ms": numbers.hitch.as_secs_f64() * 1000.0,
                    "skipped": numbers.skipped,
                }
            })
        }
        Response::GpuMemory { held, spare } => {
            let held: Vec<Value> = held
                .iter()
                .map(|holding| {
                    json!({
                        "what": holding.what,
                        "textures": holding.textures,
                        "bytes": holding.bytes,
                    })
                })
                .collect();
            json!({ "ok": true, "gpu_memory": { "held": held, "spare_bytes": spare } })
        }
        Response::KeyboardLayouts {
            names,
            short,
            active,
        } => {
            json!({ "ok": true, "layouts": names, "short": short, "active": active })
        }
        Response::Color(rgb) => {
            let formats: serde_json::Map<_, _> = notation::written(*rgb)
                .into_iter()
                .map(|(name, text)| (name.to_owned(), Value::String(text)))
                .collect();
            json!({ "ok": true, "color": formats["hex"], "formats": formats })
        }
        Response::Actions(actions) => json!({ "ok": true, "actions": actions }),
        Response::Shortcuts(shortcuts) => json!({ "ok": true, "shortcuts": shortcuts }),
        Response::Rules(rules) => json!({ "ok": true, "rules": rules }),
        Response::Version(version) => json!({ "ok": true, "version": version }),
        Response::Gpu(name) => json!({ "ok": true, "gpu": name }),
        Response::Devices(devices) => json!({ "ok": true, "devices": devices }),
        Response::PointerPlace { x, y, output } => {
            json!({ "ok": true, "pointer": { "x": x, "y": y, "output": output } })
        }
        Response::OnScreenKeyboard { shown } => json!({ "ok": true, "shown": shown }),
        Response::Felt(felt) => json!({ "ok": true, "felt": felt }),
        Response::Revealed(revealed) => json!({ "ok": true, "revealed": revealed }),
        Response::Error(message) => json!({ "ok": false, "error": message }),
    }
}

fn bounded_field(value: &str, kind: &str) -> Result<String, ParseError> {
    if value.is_empty() || value.len() > MAX_FIELD_BYTES {
        return Err(format!("{kind} must be 1..={MAX_FIELD_BYTES} bytes").into());
    }
    Ok(value.to_owned())
}

fn optional_field(value: &str, kind: &str) -> Result<Option<String>, ParseError> {
    if value == "-" {
        return Ok(None);
    }
    Ok(Some(bounded_field(value, kind)?))
}

fn optional_pid(value: &str) -> Result<Option<u32>, ParseError> {
    let pid: u32 = value.parse().map_err(|_| format!("{value} is no pid"))?;
    Ok((pid > 0).then_some(pid))
}

fn autostart_background(arguments: &[&str]) -> Result<Line, ParseError> {
    match arguments {
        ["register", mode, app_id, wm_class, pid, scope] => {
            let mode = match *mode {
                "minimized" => meridian_desktop::StartupWindowMode::Minimized,
                "hidden" => meridian_desktop::StartupWindowMode::Hidden,
                _ => {
                    return Err(format!(
                        "autostart-background mode must be minimized or hidden, not {mode}"
                    )
                    .into());
                }
            };
            Ok(Line::of(Request::AutostartBackground {
                mode,
                app_id: bounded_field(app_id, "app id")?,
                wm_class: optional_field(wm_class, "wm class")?,
                pid: optional_pid(pid)?,
                scope: optional_field(scope, "scope")?,
            }))
        }
        ["attach", app_id, pid, scope] => Ok(Line::of(Request::AutostartAttach {
            app_id: bounded_field(app_id, "app id")?,
            pid: optional_pid(pid)?,
            scope: optional_field(scope, "scope")?,
        })),
        _ => Err("autostart-background takes register or attach".into()),
    }
}

fn tray_item(arguments: &[&str]) -> Result<Line, ParseError> {
    match arguments {
        ["add", key, pid, app_id, scope] => Ok(Line::of(Request::TrayItem(TrayItemUpdate::Add {
            key: bounded_field(key, "tray key")?,
            pid: optional_pid(pid)?,
            app_id: optional_field(app_id, "app id")?,
            scope: optional_field(scope, "scope")?,
        }))),
        ["remove", key] => Ok(Line::of(Request::TrayItem(TrayItemUpdate::Remove(
            bounded_field(key, "tray key")?,
        )))),
        ["clear"] => Ok(Line::of(Request::TrayItem(TrayItemUpdate::Clear))),
        _ => Err("tray-item takes add, remove or clear".into()),
    }
}

#[cfg(test)]
mod tests;
