//! Tablet long-press power popup: a compact floating glass card with Power
//! Off, Restart, Sleep, and Log Out touch targets. A tap acts at once;
//! Escape or a tap outside the card closes it.

use meridian_locale::tr;
use std::rc::Rc;

use meridian_toolkit::{
    Align, Context, Font, Insets, Keysym, Sender, Spring, View, Weight, WidgetAccess, WidgetInput,
    WidgetLayout, WidgetLook, WidgetMotion, column, label, overlay, paint, row,
    style::{Choices, Tier},
    surface::{
        Anchor, Component, KeyboardInteractivity, Layer, LayerOptions, Running, Surface,
        WidgetMaterial, layer,
    },
    symbol,
};

use crate::{Shell, session};

/// The app action meridian runs as the power button is held.
pub const ACTION: &str = "power-menu";

const CARD_RADIUS: f32 = 18.5;
const CARD_PADDING: f32 = 12.0;
const CARD_MARGIN: f32 = 16.0;
const TILE_RADIUS: f32 = CARD_RADIUS - CARD_PADDING / meridian_toolkit::style::CONTINUOUS;
const TILE_WIDTH: f32 = 132.0;
const TILE_HEIGHT: f32 = 96.0;
const TILE_GAP: f32 = 10.0;
const SYMBOL: f32 = 26.0;
const NAME_GAP: f32 = 8.0;
const NAME_FONT: Font = Font::BODY.weight(Weight::SEMI_BOLD);
const OPEN_SCALE: f32 = 0.94;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

fn tile_view<M: Clone + 'static>(choice: Choice, on_choose: &impl Fn(Choice) -> M) -> View<M> {
    let name = choice.name();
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
        .align(Align::Center, Align::Center);
    overlay![content]
        .min_size(TILE_WIDTH, TILE_HEIGHT)
        .radius(TILE_RADIUS)
        .control(true)
        .accessible_name(name)
        .on_press(on_choose(choice))
        .into()
}

fn popup_card<M: Clone + 'static>(on_choose: impl Fn(Choice) -> M) -> View<M> {
    let [first, second, third, fourth] = Choice::ALL.map(|choice| tile_view(choice, &on_choose));
    let tiles = column![
        row![first, second].spacing(TILE_GAP).homogeneous(),
        row![third, fourth].spacing(TILE_GAP).homogeneous(),
    ]
    .spacing(TILE_GAP);
    overlay![tiles.margin(Insets::all(CARD_PADDING))]
        .radius(CARD_RADIUS)
        .part(Tier::Card)
        .absorbs_presses()
        .fade_scaled(Spring::SWIFT, OPEN_SCALE)
        .margin(Insets::all(CARD_MARGIN))
        .align(Align::Center, Align::Center)
        .into()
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

    fn view(&self, _: &Context) -> Vec<Surface<Message>> {
        if !self.open {
            return Vec::new();
        }
        let backdrop = popup_backdrop(popup_card(Message::Chosen), Message::Close);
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
            .fading_out(Spring::SWIFT),
        ]
    }
}

#[cfg(test)]
mod tests {
    use meridian_toolkit::{
        Placed,
        surface::{WindowOptions, window},
        testing::Driver,
    };

    use super::*;

    #[derive(Debug, Clone, PartialEq)]
    enum ProbeMsg {
        Chosen(Choice),
        Close,
        CardPlaced(Placed),
    }

    struct Probe {
        chosen: Option<Choice>,
        closed: bool,
        card: Option<Placed>,
    }

    impl Component for Probe {
        type Message = ProbeMsg;

        fn choices(&self, session: Choices) -> Choices {
            session.for_shell()
        }

        fn update(&mut self, message: ProbeMsg) {
            match message {
                ProbeMsg::Chosen(choice) => self.chosen = Some(choice),
                ProbeMsg::Close => self.closed = true,
                ProbeMsg::CardPlaced(placed) => self.card = Some(placed),
            }
        }

        fn view(&self, _: &Context) -> Vec<Surface<ProbeMsg>> {
            let card = popup_card(ProbeMsg::Chosen).on_placed(ProbeMsg::CardPlaced);
            let backdrop = popup_backdrop(card, ProbeMsg::Close);
            vec![window(
                "power-menu-probe",
                WindowOptions::default(),
                backdrop,
            )]
        }
    }

    fn start_probe() -> Driver<Probe> {
        Driver::with_size(1280.0, 800.0, |_| Probe {
            chosen: None,
            closed: false,
            card: None,
        })
    }

    #[test]
    fn power_popup_is_compact_centered_card_with_comfortable_touch_targets() {
        let driver = start_probe();
        let card = driver.with(|probe| probe.card).expect("card placed");
        assert!(
            card.width < 420.0 && card.height < 320.0,
            "power popup must be a compact floating card, got {card:?}"
        );
        assert!(
            card.x > 300.0 && card.y > 200.0,
            "power popup card must be centered in viewport, got {card:?}"
        );
        assert!(
            card.width >= 2.0 * 96.0 && card.height >= 2.0 * 72.0,
            "touch targets inside card must remain comfortable for tablet taps, got {card:?}"
        );
        for label_text in ["Power Off", "Restart", "Sleep", "Log Out"] {
            assert!(
                driver.shows(label_text),
                "power popup missing action {label_text}"
            );
        }
    }

    #[test]
    fn power_popup_dispatches_choice_and_dismisses_on_escape_or_outside_tap() {
        let mut driver = start_probe();
        driver.press("Restart");
        assert_eq!(driver.with(|probe| probe.chosen), Some(Choice::Restart));

        let mut driver = start_probe();
        driver.shortcut("Escape");
        assert!(driver.with(|probe| probe.closed));

        let mut driver = start_probe();
        let card = driver.with(|probe| probe.card).expect("card placed");
        // Tap inside the card's inner padding: absorbed, must not dismiss.
        driver.click_at(card.x + 2.0, card.y + 2.0);
        assert!(
            !driver.with(|probe| probe.closed),
            "tap inside card padding must be absorbed"
        );
        // Tap outside the floating card: dismisses the popup.
        driver.click_at(16.0, 16.0);
        assert!(
            driver.with(|probe| probe.closed),
            "tap outside floating card must dismiss popup"
        );
    }
}
