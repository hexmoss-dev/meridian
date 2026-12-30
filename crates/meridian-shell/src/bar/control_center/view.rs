use meridian_applets::Placement;
use meridian_locale::tr;
use meridian_toolkit::{
    Align, Font, Insets, Keysym, Side, Spring, View, Widget, WidgetAccess, WidgetInput,
    WidgetLayout, WidgetLook, WidgetMotion, battery, column, empty, icon, label, overlay, paint,
    row,
    style::{Style, Tier},
    surface::WidgetMaterial,
};

use super::{
    CARD_ACROSS, CARD_BOTTOM_MARGIN, CARD_EDGE_MARGIN, CARD_PADDING, CARD_RADIUS, Center, Event,
    Page,
    parts::{TOP_BUTTON, TOP_SYMBOL, choice, page, top_button},
    percent,
};
use crate::bar::{
    Bars, CardPlace, Message, Spot,
    applets::{BarSurface, ICON, ICON_SIDES, MENU_GAP},
    privacy::is_streamed,
};

const SPACING: f32 = 10.0;
const TOP_SPACING: f32 = 7.0;
const BATTERY_FONT: Font = Font::BODY.size(11.25);
const BATTERY_OPACITY: f32 = 0.8;
const BATTERY_SIDES: f32 = 12.0;
const INDICATOR_SPACING: f32 = 8.0;
const SIDES: f32 = 12.0;
const GLIDE: Spring = Spring::SWIFT;
pub(super) const STATUS_CARD_WIDTH: f32 = 268.0;
pub(super) const BATTERY_CARD_WIDTH: f32 = 240.0;

impl Bars {
    pub(in crate::bar) fn center_view(
        &self,
        style: &Style,
        surface: BarSurface,
        spot: &Spot,
        placed: &[Placement],
    ) -> View<Message> {
        let mut indicators = Vec::new();
        if !placed.iter().any(|placement| placement.kind() == "privacy") {
            let streamed = is_streamed(&spot.output);
            indicators.extend(
                self.privacy_pill(streamed, self.stop_recording(placed))
                    .map(|pill| pill.align(Align::Start, Align::Center)),
            );
        }
        indicators.push(
            icon("control-center-symbolic", ICON)
                .align(Align::Center, Align::Center)
                .into(),
        );
        let sides = if indicators.len() > 1 {
            SIDES
        } else {
            ICON_SIDES
        };
        let placed_spot = spot.clone();
        let button = self
            .button(
                surface,
                spot,
                row(indicators).spacing(INDICATOR_SPACING).into(),
                sides,
            )
            .opens_menu()
            .tooltip(tr!("control-center"))
            .on_placed(move |placed| Message::Card(CardPlace::Button(placed_spot.clone(), placed)));
        if self.open.as_ref() != Some(spot) {
            return button;
        }
        button
            .popover(Side::Bottom, self.center_frame(style, spot))
            .popover_offset(0.0, MENU_GAP)
            .on_popover_placed(|placed| Message::Card(CardPlace::Surface(placed)))
            .on_popover_dismissed(Message::MenuClosed)
    }

    /// The card, over the room under it down to the display's bottom inset
    /// on `spot.output`, keeping the popup fixed height across pages; clicking
    /// outside the card closes it.
    fn center_frame(&self, style: &Style, spot: &Spot) -> View<Message> {
        self.card_frame(
            style,
            spot,
            self.pages_view(style),
            Some(|x, y| Message::Center(Event::PressedAt(x, y))),
            frame_escape,
        )
    }

    pub(in crate::bar) fn card_room_height(&self, spot: &Spot) -> f32 {
        let bottom = self
            .outputs
            .iter()
            .find(|shown| shown.name == spot.output)
            .map_or(0.0, |shown| {
                (shown.height as f32 - CARD_BOTTOM_MARGIN).max(0.0)
            });
        let bar_under = Self::height() + self.menu_gap(spot);
        let under = if self.is_left_out(spot) {
            bar_under + MENU_GAP + Self::button_height() + 2.0 * meridian_toolkit::MENU_PADDING
        } else {
            self.card_buttons.get(spot).map_or(bar_under, |button| {
                button.y + button.height + self.menu_gap(spot)
            })
        };
        (bottom - under).max(0.0)
    }

    pub(in crate::bar) fn card_frame(
        &self,
        style: &Style,
        spot: &Spot,
        content: View<Message>,
        on_press_within: Option<fn(f32, f32) -> Message>,
        on_escape: fn(&meridian_toolkit::Keystroke) -> Option<Message>,
    ) -> View<Message> {
        let inside = overlay![content.margin(CARD_PADDING)]
            .radius(CARD_RADIUS)
            .clip()
            .animate(GLIDE);
        // As wide as it is whatever is on it, which is cut short.
        let width = self.card_across(&spot.output);
        card_frame_box(
            width,
            self.card_room_height(spot),
            style.motion_style,
            inside.into(),
            on_press_within,
            on_escape,
        )
    }

    pub(in crate::bar) fn framed_card(
        &self,
        style: &Style,
        spot: &Spot,
        card: View<Message>,
        on_escape: fn(&meridian_toolkit::Keystroke) -> Option<Message>,
    ) -> View<Message> {
        framed_card_box(
            self.card_room_height(spot),
            style.motion_style,
            card,
            on_escape,
        )
    }

    pub(super) fn status_card(
        &self,
        output: &str,
        max_width: f32,
        content: View<Message>,
    ) -> View<Message> {
        let output_width = self
            .outputs
            .iter()
            .find(|shown| shown.name == output)
            .map(|shown| shown.width as f32);
        let width = status_card_width(output_width, max_width);
        status_card_box(width, content)
    }

    fn card_across(&self, output: &str) -> f32 {
        self.outputs
            .iter()
            .find(|shown| shown.name == output)
            .map_or(CARD_ACROSS, |shown| {
                CARD_ACROSS.min((shown.width as f32 - 2.0 * CARD_EDGE_MARGIN).max(0.0))
            })
    }

    /// How far one page of tiles is from the next: the card's whole width,
    /// so adjacent pages align to the card edges outside its inner padding.
    pub(super) fn tile_pitch(&self) -> f32 {
        self.card_inside() + CARD_PADDING.left + CARD_PADDING.right
    }

    pub(in crate::bar) fn card_inside(&self) -> f32 {
        let across = self
            .open
            .as_ref()
            .map_or(CARD_ACROSS, |spot| self.card_across(&spot.output));
        (across - CARD_PADDING.left - CARD_PADDING.right).max(0.0)
    }

    fn pages_view(&self, style: &Style) -> View<Message> {
        let page = self.center.page;
        let pose = crate::motion::subpage_pose(style.motion_style, page != Page::Card);
        let view =
            crate::motion::apply_fade_pose(self.page_view(style, page).key(page), pose, GLIDE);
        overlay![view].into()
    }

    fn page_view(&self, style: &Style, shown: Page) -> View<Message> {
        match shown {
            Page::Card => {
                let parts = vec![self.top_row(), self.controls_view()];
                column(parts).spacing(SPACING).into()
            }
            Page::Gallery => self.gallery_page(style),
            Page::Network => self.network_page(style, Some(Message::Center(Event::Back))),
            Page::Mobile => self.mobile_page(style, Some(Message::Center(Event::Back))),
            Page::Bluetooth => self.bluetooth_page(style, Some(Message::Center(Event::Back))),
            Page::Stream => self.stream_page(style),
            Page::Connectivity => self.connectivity_page(style),
            Page::Hdr => self.hdr_page(style),
            Page::Outputs => self.devices_page(style, false),
            Page::Inputs => self.devices_page(style, true),
            Page::Power => page(
                &tr!("power"),
                None,
                Some(Message::Center(Event::Back)),
                [
                    (tr!("suspend"), "suspend"),
                    (tr!("restart-4"), "restart"),
                    (tr!("power-off-2"), "power-off"),
                    (tr!("log-out-3"), "log-out"),
                ]
                .into_iter()
                .map(|(text, action)| {
                    choice(
                        style,
                        None,
                        &text,
                        false,
                        Message::Center(Event::Run(action)),
                    )
                })
                .collect(),
            ),
        }
    }

    fn top_row(&self) -> View<Message> {
        let backed = Center::top_row_backed();
        let button = |name: &str, tooltip: String, pressed: Event| {
            top_button(backed, name, tooltip, Message::Center(pressed))
        };
        let screenshot = button(
            "camera-photo-symbolic",
            tr!("take-a-screenshot-2"),
            Event::Screenshot,
        );
        let mut top = Vec::new();
        let mut after = Vec::new();
        if let Some(level) = self.battery_level() {
            top.extend(level);
            after.push(screenshot);
        } else {
            top.push(screenshot);
        }
        top.push(empty().expand_width());
        top.extend(after);
        top.push(self.edit_button());
        top.push(button(
            "emblem-system-symbolic",
            tr!("settings-2"),
            Event::Run("settings"),
        ));
        top.push(button(
            "system-lock-screen-symbolic",
            tr!("lock-screen"),
            Event::Run("lock"),
        ));
        top.push(button(
            "system-shutdown-symbolic",
            tr!("power-off-or-log-out"),
            Event::Open(Page::Power),
        ));
        row(top).spacing(TOP_SPACING).into()
    }

    fn battery_level(&self) -> Option<Vec<View<Message>>> {
        let (level, charge) = self.charge(false)?;
        let shown = vec![
            battery(&charge, TOP_SYMBOL).align(Align::Center, Align::Center),
            label(
                std::iter::once(percent(level))
                    .chain(self.center.time_left())
                    .collect::<Vec<_>>()
                    .join(" · "),
            )
            .font(BATTERY_FONT)
            .opacity(BATTERY_OPACITY)
            .align(Align::Start, Align::Center)
            .into(),
        ];
        if !Center::top_row_backed() {
            return Some(shown);
        }
        Some(vec![
            overlay![row(shown).spacing(TOP_SPACING).margin(Insets {
                top: 0.0,
                right: BATTERY_SIDES,
                bottom: 0.0,
                left: BATTERY_SIDES,
            })]
            .min_size(0.0, TOP_BUTTON)
            .radius(meridian_toolkit::style::control_radius(TOP_BUTTON))
            .background(paint::GLASS_CONTROL)
            .inset()
            .into(),
        ])
    }
}

pub(super) fn status_card_width(output_width: Option<f32>, max_width: f32) -> f32 {
    output_width.map_or(max_width, |width| {
        let inner_limit =
            (width - 2.0 * CARD_EDGE_MARGIN - 2.0 * meridian_toolkit::MENU_PADDING).max(0.0);
        max_width.min(inner_limit)
    })
}

pub(super) fn status_card_box(width: f32, content: View<Message>) -> View<Message> {
    meridian_toolkit::menu_card(content.min_size(width, 0.0).max_width(width))
}

pub(super) fn card_frame_box(
    width: f32,
    room_height: f32,
    motion_style: meridian_motion::MotionStyle,
    inside: View<Message>,
    on_press_within: Option<fn(f32, f32) -> Message>,
    on_escape: fn(&meridian_toolkit::Keystroke) -> Option<Message>,
) -> View<Message> {
    let mut card = overlay![inside]
        .min_size(width, 0.0)
        .max_width(width)
        .radius(CARD_RADIUS)
        .part(Tier::Card);
    if let Some(pressed) = on_press_within {
        card = card.on_press_within(pressed);
    }
    framed_card_box(room_height, motion_style, card.into(), on_escape)
}

pub(super) fn framed_card_box(
    room_height: f32,
    motion_style: meridian_motion::MotionStyle,
    card: View<Message>,
    on_escape: fn(&meridian_toolkit::Keystroke) -> Option<Message>,
) -> View<Message> {
    let card = crate::motion::apply_card_pose(
        card.animate(GLIDE)
            .absorbs_presses()
            .on_placed(|placed| Message::Card(CardPlace::Body(placed)))
            .align(Align::Fill, Align::Start),
        motion_style,
        crate::motion::SurfaceAnchor::Top,
        GLIDE,
    );
    overlay![card]
        .min_size(0.0, room_height)
        .max_height(room_height)
        .focusable(false)
        .on_press(Message::MenuClosed)
        .on_key(on_escape)
        .on_placed(|placed| Message::Card(CardPlace::Frame(placed)))
        .into()
}

pub(in crate::bar) fn close_on_escape(keystroke: &meridian_toolkit::Keystroke) -> Option<Message> {
    (keystroke.pressed && keystroke.keysym == Keysym::Escape).then_some(Message::MenuClosed)
}

pub(super) fn frame_escape(keystroke: &meridian_toolkit::Keystroke) -> Option<Message> {
    (keystroke.pressed && keystroke.keysym == Keysym::Escape)
        .then_some(Message::Center(Event::Escape))
}
