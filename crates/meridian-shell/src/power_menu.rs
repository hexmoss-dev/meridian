//! Tablet long-press power popup: a compact floating glass card with Power
//! Off, Restart, Sleep, and Log Out touch targets. A tap acts at once;
//! Escape or a tap outside the card closes it.

use meridian_locale::tr;
use std::rc::Rc;

use meridian_toolkit::{
    Align, Context, Font, Insets, Keysym, Sender, Spring, View, Weight, Widget, WidgetAccess,
    WidgetInput, WidgetLayout, WidgetLook, column, label, overlay, paint, row,
    style::Choices,
    surface::{
        Anchor, Component, KeyboardInteractivity, Layer, LayerOptions, Running, Surface,
        WidgetMaterial, layer,
    },
    symbol,
};

use crate::{Shell, session};

#[cfg(test)]
mod tests;

/// The app action meridian runs as the power button is held.
pub const ACTION: &str = "power-menu";

const CARD_RADIUS: f32 = 18.5;
const CARD_PADDING: f32 = 12.0;
const CARD_MARGIN: f32 = 16.0;
const TILE_RADIUS: f32 = CARD_RADIUS - CARD_PADDING / meridian_toolkit::style::CONTINUOUS;
const TILE_WIDTH: f32 = 168.0;
const TILE_HEIGHT: f32 = 108.0;
const TILE_PADDING_X: f32 = 16.0;
const TILE_PADDING_Y: f32 = 14.0;
const TILE_GAP: f32 = 10.0;
const SYMBOL: f32 = 26.0;
const NAME_GAP: f32 = 8.0;
const NAME_FONT: Font = Font::BODY.weight(Weight::SEMI_BOLD);

/// Opens the menu while kept.
pub struct PowerMenu {
    _app: Running<Menu>,
}

impl PowerMenu {
    pub fn new(shell: &Rc<Shell>, application: &crate::actions::Actions) -> Rc<Self> {
        let app = Running::new(&shell.display, |sender| Menu {
            shell: Rc::clone(shell),
            sender,
            open: false,
            opened: 0,
        });
        let sender = app.sender();
        application.add(ACTION, None, move |_| sender.send(Message::Open));
        Rc::new(Self { _app: app })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Message {
    Open,
    Chosen(Choice),
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Choice {
    PowerOff,
    Restart,
    Suspend,
    LogOut,
}

impl Choice {
    const ALL: [Self; 4] = [Self::PowerOff, Self::Restart, Self::Suspend, Self::LogOut];

    fn icon(self) -> &'static str {
        match self {
            Self::PowerOff => "system-shutdown-symbolic",
            Self::Restart => "system-reboot-symbolic",
            Self::Suspend => "weather-clear-night-symbolic",
            Self::LogOut => "system-log-out-symbolic",
        }
    }

    fn name(self) -> String {
        match self {
            Self::PowerOff => tr!("power-off"),
            Self::Restart => tr!("restart"),
            Self::Suspend => tr!("suspend"),
            Self::LogOut => tr!("log-out-4"),
        }
    }

    fn act(self) {
        match self {
            Self::PowerOff => session::call_logind("PowerOff"),
            Self::Restart => session::call_logind("Reboot"),
            Self::Suspend => session::call_logind("Suspend"),
            // Ending meridian ends the session it is.
            Self::LogOut => meridian_control::tell("quit"),
        }
    }
}

struct Menu {
    shell: Rc<Shell>,
    sender: Sender<Message>,
    open: bool,
    opened: u64,
}

impl Menu {
    fn close(&mut self) {
        if std::mem::take(&mut self.open) {
            self.shell.overlays.closed(ACTION);
        }
    }
}

fn tile_view<M: Clone + 'static>(
    choice: Choice,
    name: String,
    on_choose: &impl Fn(Choice) -> M,
) -> View<M> {
    let icon = symbol(choice.icon(), SYMBOL).align(Align::Center, Align::Center);
    let icon = if choice == Choice::PowerOff {
        icon.foreground(paint::DESTRUCTIVE_TEXT)
    } else {
        icon
    };
    let text = label(name.clone())
        .font(NAME_FONT)
        .align(Align::Center, Align::Center);
    let content = column![icon, text]
        .spacing(NAME_GAP)
        .margin(Insets {
            top: TILE_PADDING_Y,
            right: TILE_PADDING_X,
            bottom: TILE_PADDING_Y,
            left: TILE_PADDING_X,
        })
        .align(Align::Center, Align::Center);
    overlay![content]
        .min_size(TILE_WIDTH, TILE_HEIGHT)
        .radius(TILE_RADIUS)
        .crystal_control()
        .accessible_name(name)
        .on_press(on_choose(choice))
        .key(("power-tile", choice))
        .into()
}

fn popup_card<M: Clone + 'static>(on_choose: impl Fn(Choice) -> M) -> View<M> {
    popup_card_with(on_choose, Choice::name)
}

fn popup_card_with<M: Clone + 'static>(
    on_choose: impl Fn(Choice) -> M,
    label_for: impl Fn(Choice) -> String,
) -> View<M> {
    let [first, second, third, fourth] =
        Choice::ALL.map(|choice| tile_view(choice, label_for(choice), &on_choose));
    let tiles = column![
        row![first, second].spacing(TILE_GAP).homogeneous(),
        row![third, fourth].spacing(TILE_GAP).homogeneous(),
    ]
    .spacing(TILE_GAP);
    overlay![tiles.margin(Insets::all(CARD_PADDING))]
        .radius(CARD_RADIUS)
        .frosted_frame()
        .absorbs_presses()
        .margin(Insets::all(CARD_MARGIN))
        .align(Align::Center, Align::Center)
        .into()
}

fn popup_card_for_style<M: Clone + 'static>(
    style: meridian_motion::MotionStyle,
    on_choose: impl Fn(Choice) -> M,
) -> View<M> {
    crate::motion::apply_card_pose(
        popup_card(on_choose),
        style,
        crate::motion::SurfaceAnchor::Center,
        Spring::SWIFT,
    )
}

fn popup_backdrop<M: Clone + 'static>(card: View<M>, close: M) -> View<M> {
    let escape = close.clone();
    overlay![card]
        .on_press(close)
        .on_key(move |keystroke| {
            (keystroke.pressed && keystroke.keysym == Keysym::Escape).then(|| escape.clone())
        })
        .into()
}

impl Component for Menu {
    type Message = Message;

    fn choices(&self, session: Choices) -> Choices {
        session.for_shell()
    }

    fn update(&mut self, message: Message) {
        match message {
            Message::Open if !self.open => {
                let sender = self.sender.clone();
                self.shell
                    .overlays
                    .opening(ACTION, move || sender.send(Message::Close));
                self.open = true;
                self.opened += 1;
            }
            Message::Open => {}
            Message::Chosen(choice) => {
                self.close();
                choice.act();
            }
            Message::Close => self.close(),
        }
    }

    fn view(&self, cx: &Context) -> Vec<Surface<Message>> {
        if !self.open {
            return Vec::new();
        }
        let backdrop = popup_backdrop(
            popup_card_for_style(cx.style().motion_style, Message::Chosen),
            Message::Close,
        );
        vec![
            layer(
                ("power-menu", self.opened),
                LayerOptions::new()
                    .layer(Layer::Overlay)
                    .anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right)
                    .exclusive_zone(-1)
                    .keyboard(KeyboardInteractivity::Exclusive)
                    .namespace(ACTION),
                backdrop,
            )
            .fading(Spring::SWIFT),
        ]
    }
}
