//! The window menu: what can be done with a window, shown where meridian
//! asks, over everything on that display, until one is chosen or the menu is
//! clicked away.

use meridian_locale::tr;
use std::rc::Rc;

use meridian_loop::bus::{self, Properties};
use meridian_toolkit::{
    Context, Keysym, MenuItem, Spring, WidgetInput, menu, menu_at, overlay,
    style::Choices,
    surface::{
        Anchor, Component, KeyboardInteractivity, Layer, LayerOptions, Running, Surface, layer,
    },
};

use zbus::OwnedVariant;

use crate::Shell;

const ACTION: &str = "window-menu";

#[derive(Debug, Clone, PartialEq)]
struct Asked {
    window: u32,
    output: String,
    x: f64,
    y: f64,
    above: bool,
    sticky: bool,
    maximized: bool,
    can_maximize: bool,
    workspace: u32,
    workspaces: u32,
}

impl Asked {
    fn from_value(value: OwnedVariant) -> Option<Self> {
        let told = Properties::try_from(value).ok()?;
        Some(Self {
            window: bus::get(&told, "window")?,
            output: bus::get(&told, "output")?,
            x: bus::get(&told, "x")?,
            y: bus::get(&told, "y")?,
            above: bus::get(&told, "above")?,
            sticky: bus::get(&told, "sticky")?,
            maximized: bus::get(&told, "maximized")?,
            can_maximize: bus::get(&told, "can-maximize").unwrap_or(true),
            workspace: bus::get(&told, "workspace")?,
            workspaces: bus::get(&told, "workspaces")?,
        })
    }
}

pub struct WindowMenu {
    app: Running<Shown>,
}

impl WindowMenu {
    pub fn new(shell: &Rc<Shell>, application: &crate::actions::Actions) -> Rc<Self> {
        let menu = Rc::new(Self {
            app: Running::new(&shell.display, |_| Shown::default()),
        });
        let (weak, display) = (Rc::downgrade(&menu), shell.display.clone());
        application.add(ACTION, Some("a{sv}"), move |asked| {
            let asked = asked.and_then(Asked::from_value);
            let (Some(menu), Some(asked)) = (weak.upgrade(), asked) else {
                return;
            };
            let Some(output) = display
                .outputs()
                .into_iter()
                .find(|output| output.name == asked.output)
            else {
                tracing::warn!("no display {}", asked.output);
                return;
            };
            // Into the larger part of the display, above or below the point.
            let downward = asked.y * 2.0 <= f64::from(output.height);
            menu.app.sender().send(Message::Show(asked, downward));
        });
        menu
    }
}

#[derive(Debug, Clone)]
enum Message {
    Show(Asked, bool),
    Chose(String),
    Close,
}

#[derive(Default)]
struct Shown {
    open: Option<(Asked, bool)>,
    opened: u64,
}

impl Component for Shown {
    type Message = Message;

    fn choices(&self, session: Choices) -> Choices {
        session.for_shell()
    }

    fn update(&mut self, message: Message) {
        match message {
            Message::Show(asked, downward) => {
                self.open = Some((asked, downward));
                self.opened += 1;
            }
            Message::Chose(line) => {
                self.open = None;
                meridian_control::tell(&line);
            }
            Message::Close => self.open = None,
        }
    }

    fn view(&self, cx: &Context) -> Vec<Surface<Message>> {
        let Some((asked, downward)) = &self.open else {
            return Vec::new();
        };
        let anchor = if *downward {
            crate::motion::SurfaceAnchor::Top
        } else {
            crate::motion::SurfaceAnchor::Bottom
        };
        let card = crate::motion::apply_card_pose(
            menu(sections(asked)),
            cx.style().motion_style,
            anchor,
            Spring::SWIFT,
        );
        let point = menu_at(
            (asked.x as f32, asked.y as f32),
            *downward,
            card,
            Message::Close,
        );
        let under = overlay![point]
            .on_press(Message::Close)
            .on_key(|keystroke| {
                (keystroke.pressed && keystroke.keysym == Keysym::Escape).then_some(Message::Close)
            });
        vec![layer(
            self.opened,
            LayerOptions::new()
                .layer(Layer::Overlay)
                .anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right)
                .exclusive_zone(-1)
                .keyboard(KeyboardInteractivity::Exclusive)
                .output(&asked.output)
                .namespace("window-menu"),
            under,
        )]
    }
}

fn sections(asked: &Asked) -> Vec<Vec<MenuItem<Message>>> {
    let id = asked.window;
    let on_off = |on: bool| if on { "on" } else { "off" };
    let item = |label: String, line: String| MenuItem::new(label, Message::Chose(line));
    let maximize = if asked.maximized {
        tr!("unmaximize")
    } else {
        tr!("maximize")
    };
    let mut moves = Vec::new();
    if !asked.sticky {
        if asked.workspace > 1 {
            moves.push(item(
                tr!("move-to-workspace-left"),
                format!("window workspace {id} {}", asked.workspace - 1),
            ));
        }
        if asked.workspace > 0 && asked.workspace < asked.workspaces {
            moves.push(item(
                tr!("move-to-workspace-right"),
                format!("window workspace {id} {}", asked.workspace + 1),
            ));
        }
    }
    vec![
        vec![
            item(tr!("minimize"), format!("window minimize {id} on")),
            item(
                maximize,
                format!("window maximize {id} {}", on_off(!asked.maximized)),
            )
            .enabled(asked.maximized || asked.can_maximize),
        ],
        vec![
            item(
                tr!("always-on-top"),
                format!("window above {id} {}", on_off(!asked.above)),
            )
            .checked(asked.above),
            item(
                tr!("on-every-workspace"),
                format!("window sticky {id} {}", on_off(!asked.sticky)),
            )
            .checked(asked.sticky),
        ],
        moves,
        vec![item(tr!("close"), format!("window close {id}"))],
    ]
}

#[cfg(test)]
mod tests;
